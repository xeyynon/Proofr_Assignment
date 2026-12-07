//! Google sign-in (OAuth 2.0), Gmail send, and Calendar events with Google Meet.
//! Contract shared by two lanes (2026-12-07). Backend lane owns this file; the frontend lane
//! may only call `status()` and `redirect_uri()`, and must not hold a store lock while calling them.
//!
//! Tokens and the client secret never reach a log line, a page or an error message: errors carry
//! only the HTTP status and Google's short `error` code.

use crate::mail::{self, urlencode};
use crate::store::{civil_from_days, GoogleAccount};
use crate::web::{err, page, App, Shared};
use askama::Template;
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub(crate) const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub(crate) const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
pub(crate) const USERINFO_URL: &str = "https://openidconnect.googleapis.com/v1/userinfo";
const REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";
const GMAIL_SEND_URL: &str = "https://gmail.googleapis.com/gmail/v1/users/me/messages/send";
const EVENTS_URL: &str = "https://www.googleapis.com/calendar/v3/calendars/primary/events?conferenceDataVersion=1";
pub const SCOPES: &str = "openid email https://www.googleapis.com/auth/gmail.send https://www.googleapis.com/auth/calendar.events";
const STATE_TTL_SECS: u64 = 600;
/// India Standard Time has no daylight saving: a fixed +05:30.
const IST_OFFSET_SECS: i64 = 19_800;
const TZ: &str = "Asia/Kolkata";

/// What the UI needs to know about the Google connection.
#[derive(Debug, Clone, Default)]
pub struct GoogleStatus {
    /// GOOGLE_CLIENT_ID and GOOGLE_CLIENT_SECRET are set on the server.
    pub configured: bool,
    /// The connected Google account's email, empty when not connected.
    pub connected_email: String,
}

impl GoogleStatus {
    pub fn connected(&self) -> bool {
        !self.connected_email.is_empty()
    }
}

/// The redirect URI to register in Google Cloud (env GOOGLE_REDIRECT_URI, default for local use).
pub fn redirect_uri() -> String {
    std::env::var("GOOGLE_REDIRECT_URI").unwrap_or_else(|_| "http://localhost:8080/oauth/google/callback".into())
}

pub(crate) fn env_nonempty(k: &str) -> Option<String> {
    std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// (client_id, client_secret) when both are set.
fn client() -> Option<(String, String)> {
    // A shared public demo must never send from, or book into, the host's Google account.
    if crate::web::public_demo() {
        return None;
    }
    Some((env_nonempty("GOOGLE_CLIENT_ID")?, env_nonempty("GOOGLE_CLIENT_SECRET")?))
}

/// Current status. Takes its own short store lock (backend lane); never call it while holding one.
pub fn status(app: &App) -> GoogleStatus {
    let connected_email = app.store.lock().unwrap().google_email();
    GoogleStatus { configured: client().is_some(), connected_email }
}

/// True when Send can really send: SMTP is set up or a Google account is connected.
/// Takes its own short store lock; never call it while holding one.
pub fn can_send(app: &App) -> bool {
    app.mailer.smtp_ready() || status(app).connected()
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/oauth/google/start", get(start))
        .route("/oauth/google/callback", get(callback))
        .route("/oauth/google/disconnect", post(disconnect))
        // One route for both: GET /calendar/{id}.ics downloads, POST /calendar/{id} schedules.
        .route("/calendar/{id}", get(ics).post(schedule))
}

// ---------- small helpers (no extra crates) ----------

pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// `n` random bytes from the OS, hex-encoded (the app runs in Linux Docker).
pub(crate) fn random_hex(n: usize) -> anyhow::Result<String> {
    use std::io::Read;
    let mut buf = vec![0u8; n];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

/// RFC 4648 base64url without padding.
pub fn base64url(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(A[(n >> 18) as usize & 63] as char);
        out.push(A[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(A[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(A[n as usize & 63] as char);
        }
    }
    out
}

pub(crate) fn form_body(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", urlencode(k), urlencode(v))).collect::<Vec<_>>().join("&")
}

pub(crate) fn http() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).build().unwrap_or_default())
}

/// POST a form and parse the JSON answer. Errors name only the status and Google's `error` code.
pub(crate) async fn post_form(url: &str, body: String) -> anyhow::Result<Value> {
    let res = http()
        .post(url)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("could not reach Google ({})", e.without_url()))?;
    read_json(res).await
}

pub(crate) async fn read_json(res: reqwest::Response) -> anyhow::Result<Value> {
    let code = res.status();
    let v: Value = res.json().await.unwrap_or(Value::Null);
    if !code.is_success() {
        anyhow::bail!("Google answered {}{}", code.as_u16(), google_error(&v));
    }
    Ok(v)
}

/// Google's short error code (e.g. "invalid_grant"), kept to safe characters.
fn google_error(v: &Value) -> String {
    let e = match &v["error"] {
        Value::String(s) => s.clone(),
        Value::Object(o) => o.get("status").and_then(|s| s.as_str()).unwrap_or("").to_string(),
        _ => String::new(),
    };
    let e: String = e.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(40).collect();
    if e.is_empty() { String::new() } else { format!(" ({e})") }
}

fn settings_msg(msg: &str) -> Response {
    Redirect::to(&format!("/settings?msg={}", urlencode(msg))).into_response()
}

/// Same as settings_msg, shown as an error.
fn settings_err(msg: &str) -> Response {
    Redirect::to(&format!("/settings?err=1&msg={}", urlencode(msg))).into_response()
}

// ---------- OAuth state ----------

pub(crate) fn states() -> &'static Mutex<HashMap<String, u64>> {
    static S: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Remember a new state for 10 minutes, dropping expired ones. When full it refuses the new one
/// rather than wiping everyone's pending sign-ins (security review, 2026-12-07). False = refused.
pub(crate) fn put_state(map: &mut HashMap<String, u64>, state: &str, now: u64) -> bool {
    map.retain(|_, exp| *exp > now);
    if map.len() >= 1000 {
        return false;
    }
    map.insert(state.to_string(), now + STATE_TTL_SECS);
    true
}

/// Exact match, unexpired, single use: the state is removed whether or not it is still valid.
pub(crate) fn take_state(map: &mut HashMap<String, u64>, state: &str, now: u64) -> bool {
    if state.is_empty() {
        return false;
    }
    matches!(map.remove(state), Some(exp) if exp > now)
}

pub fn auth_url(client_id: &str, redirect: &str, state: &str) -> String {
    format!(
        "{AUTH_URL}?client_id={}&redirect_uri={}&response_type=code&scope={}&access_type=offline&prompt=consent&state={}",
        urlencode(client_id),
        urlencode(redirect),
        urlencode(SCOPES),
        urlencode(state)
    )
}

// ---------- OAuth routes ----------

async fn start() -> Response {
    let Some((client_id, _)) = client() else {
        return settings_err(
            "Google is not set up on this server. Create an OAuth client (Web application) in Google Cloud, add the redirect URI shown here, put GOOGLE_CLIENT_ID and GOOGLE_CLIENT_SECRET in .env, then restart the app.",
        );
    };
    let state = match random_hex(16) {
        Ok(s) => s,
        Err(_) => return settings_err("Could not start Google sign-in: no random source on this server."),
    };
    if !put_state(&mut states().lock().unwrap(), &state, now_secs()) {
        return settings_err("Too many sign-ins are in progress. Try again in a few minutes.");
    }
    Redirect::to(&auth_url(&client_id, &redirect_uri(), &state)).into_response()
}

#[derive(Deserialize)]
struct CallbackQuery {
    #[serde(default)]
    code: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    error: String,
}

async fn callback(State(app): State<Shared>, Query(q): Query<CallbackQuery>) -> Response {
    if !q.error.is_empty() {
        // Spend the state so it cannot be replayed; the error itself needs no proof.
        take_state(&mut states().lock().unwrap(), &q.state, now_secs());
        return if q.error == "access_denied" {
            settings_err("Google sign-in was cancelled, so nothing was connected.")
        } else {
            settings_err("Google sign-in did not finish, so nothing was connected. Try again.")
        };
    }
    if !take_state(&mut states().lock().unwrap(), &q.state, now_secs()) {
        return (StatusCode::BAD_REQUEST, "This sign-in link is invalid, expired or already used. Start again from Settings.").into_response();
    }
    if q.code.is_empty() {
        return (StatusCode::BAD_REQUEST, "Google did not return a sign-in code. Start again from Settings.").into_response();
    }
    let Some((client_id, secret)) = client() else {
        return settings_err("Google is not set up on this server.");
    };
    match connect(&app, &q.code, &client_id, &secret).await {
        Ok((email, granted)) => {
            let missing = missing_scopes(&granted);
            if missing.is_empty() {
                settings_msg(&format!("Connected as {email}"))
            } else {
                settings_err(&format!(
                    "Connected as {email}, but Google did not allow {}. Disconnect, then connect again and tick every box.",
                    missing.join(" or ")
                ))
            }
        }
        Err(e) => settings_err(&format!("Could not connect Google: {e}")),
    }
}

/// What the user can untick on Google's consent screen, in plain words, if it was not granted.
pub fn missing_scopes(granted: &str) -> Vec<&'static str> {
    let has = |s: &str| granted.split_whitespace().any(|g| g == s);
    let mut out = Vec::new();
    if !has("https://www.googleapis.com/auth/gmail.send") {
        out.push("sending email");
    }
    if !has("https://www.googleapis.com/auth/calendar.events") {
        out.push("calendar events");
    }
    out
}

/// Exchange the code, read the email, store the account. Returns the email and the granted scopes.
async fn connect(app: &App, code: &str, client_id: &str, secret: &str) -> anyhow::Result<(String, String)> {
    let redirect = redirect_uri();
    let tok = post_form(
        TOKEN_URL,
        form_body(&[
            ("code", code),
            ("client_id", client_id),
            ("client_secret", secret),
            ("redirect_uri", &redirect),
            ("grant_type", "authorization_code"),
        ]),
    )
    .await?;
    let access = tok["access_token"].as_str().unwrap_or("").to_string();
    if access.is_empty() {
        anyhow::bail!("Google returned no access token");
    }
    let expires_at = now_secs() as i64 + tok["expires_in"].as_i64().unwrap_or(3600);
    let info = http()
        .get(USERINFO_URL)
        .bearer_auth(&access)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("could not reach Google ({})", e.without_url()))?;
    let info = read_json(info).await?;
    let email = info["email"].as_str().unwrap_or("").trim().to_string();
    if email.is_empty() {
        anyhow::bail!("Google did not share the account's email");
    }
    let acct = GoogleAccount {
        email: email.clone(),
        access_token: access,
        refresh_token: tok["refresh_token"].as_str().unwrap_or("").to_string(),
        expires_at,
        scope: tok["scope"].as_str().unwrap_or("").to_string(),
    };
    let granted = acct.scope.clone();
    app.store.lock().unwrap().save_google(&acct)?;
    Ok((email, granted))
}

/// Revoke the stored grant at Google, then delete the tokens here whatever Google answered.
/// Returns false only when an account was stored and Google did not confirm the revoke.
/// Takes the store lock itself, so call it without holding the lock.
pub async fn forget(app: &App) -> bool {
    let acct = app.store.lock().unwrap().google_account();
    let mut revoked = true;
    if let Some(a) = acct {
        // Revoking the refresh token also ends its access tokens. The token goes in the body, never the URL.
        let token = if a.refresh_token.is_empty() { a.access_token } else { a.refresh_token };
        revoked = post_form(REVOKE_URL, form_body(&[("token", &token)])).await.is_ok();
    }
    let _ = app.store.lock().unwrap().delete_google();
    revoked
}

/// Said when the local tokens are gone but Google did not confirm the revoke.
pub const REVOKE_UNCONFIRMED: &str =
    "Google did not confirm the revoke, so also remove Sanjog at myaccount.google.com/permissions.";

async fn disconnect(State(app): State<Shared>) -> Response {
    if forget(&app).await {
        settings_msg("Google disconnected. Sanjog no longer holds any Google tokens.")
    } else {
        settings_err(&format!("Google disconnected here and its tokens were deleted. {REVOKE_UNCONFIRMED}"))
    }
}

/// A usable access token, refreshed when it expires within 60 seconds.
pub async fn access_token(app: &App) -> anyhow::Result<String> {
    let acct = app.store.lock().unwrap().google_account();
    let Some(a) = acct else { anyhow::bail!("Google is not connected") };
    let now = now_secs() as i64;
    if a.expires_at > now + 60 {
        return Ok(a.access_token);
    }
    let Some((client_id, secret)) = client() else { anyhow::bail!("Google is not set up on this server") };
    if a.refresh_token.is_empty() {
        anyhow::bail!("Google sign-in expired. Disconnect and connect again in Settings");
    }
    let tok = post_form(
        TOKEN_URL,
        form_body(&[
            ("client_id", &client_id),
            ("client_secret", &secret),
            ("refresh_token", &a.refresh_token),
            ("grant_type", "refresh_token"),
        ]),
    )
    .await
    .map_err(|e| anyhow::anyhow!("Google sign-in could not be renewed, reconnect in Settings: {e}"))?;
    let access = tok["access_token"].as_str().unwrap_or("").to_string();
    if access.is_empty() {
        anyhow::bail!("Google sign-in could not be renewed, reconnect in Settings");
    }
    let expires_at = now + tok["expires_in"].as_i64().unwrap_or(3600);
    app.store.lock().unwrap().set_google_access(&access, expires_at)?;
    Ok(access)
}

// ---------- Gmail ----------

/// Send through the connected Gmail account. The caller has already applied the demo-mode guard
/// (resolved recipient, "[TEST, would go to ...]" subject).
pub async fn send_gmail(app: &App, to: &str, subject: &str, body: &str, attachment: Option<(String, String, Vec<u8>)>) -> anyhow::Result<()> {
    let from = app.store.lock().unwrap().google_email();
    if from.is_empty() {
        anyhow::bail!("Google is not connected");
    }
    let msg = mail::build_message(&from, to, subject, body, attachment)?;
    let raw = base64url(&msg.formatted());
    let token = access_token(app).await?;
    let res = http()
        .post(GMAIL_SEND_URL)
        .bearer_auth(&token)
        .json(&json!({ "raw": raw }))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("could not reach Gmail ({})", e.without_url()))?;
    read_json(res).await?;
    Ok(())
}

// ---------- Calendar ----------

/// A validated call slot in India time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slot {
    /// Local (IST) start as seconds since 1970-01-01T00:00 local.
    start: i64,
    minutes: i64,
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        _ => 28,
    }
}

fn digits(s: &str) -> Option<i64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// date = YYYY-MM-DD, time = HH:MM (24 h), minutes = 5..=480 (empty means 30).
pub fn parse_slot(date: &str, time: &str, minutes: &str) -> Result<Slot, &'static str> {
    let d: Vec<&str> = date.trim().split('-').collect();
    let bad_date = "Pick a date as YYYY-MM-DD.";
    if d.len() != 3 || d[0].len() != 4 || d[1].len() != 2 || d[2].len() != 2 {
        return Err(bad_date);
    }
    let (y, m, day) = (digits(d[0]).ok_or(bad_date)?, digits(d[1]).ok_or(bad_date)? as u32, digits(d[2]).ok_or(bad_date)? as u32);
    if !(2000..=2100).contains(&y) || !(1..=12).contains(&m) || day < 1 || day > days_in_month(y, m) {
        return Err(bad_date);
    }
    let t: Vec<&str> = time.trim().split(':').collect();
    let bad_time = "Pick a time as HH:MM (24-hour).";
    if t.len() != 2 || t[0].len() != 2 || t[1].len() != 2 {
        return Err(bad_time);
    }
    let (hh, mm) = (digits(t[0]).ok_or(bad_time)?, digits(t[1]).ok_or(bad_time)?);
    if hh > 23 || mm > 59 {
        return Err(bad_time);
    }
    let minutes = if minutes.trim().is_empty() { 30 } else { digits(minutes.trim()).ok_or("Length must be a number of minutes.")? };
    if !(5..=480).contains(&minutes) {
        return Err("Length must be between 5 and 480 minutes.");
    }
    Ok(Slot { start: days_from_civil(y, m, day) * 86_400 + hh * 3600 + mm * 60, minutes })
}

fn parts(secs: i64) -> (i64, u32, u32, i64, i64, i64) {
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let r = secs.rem_euclid(86_400);
    (y, m, d, r / 3600, (r % 3600) / 60, r % 60)
}

/// YYYYMMDDTHHMMSS
fn compact(secs: i64) -> String {
    let (y, m, d, h, mi, s) = parts(secs);
    format!("{y:04}{m:02}{d:02}T{h:02}{mi:02}{s:02}")
}

impl Slot {
    fn end(&self) -> i64 {
        self.start + self.minutes * 60
    }
    /// RFC 3339 in India time, e.g. 2026-12-08T15:00:00+05:30.
    fn rfc3339(secs: i64) -> String {
        let (y, m, d, h, mi, s) = parts(secs);
        format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}+05:30")
    }
    /// "2026-12-08 15:00"
    fn label(&self) -> String {
        let (y, m, d, h, mi, _) = parts(self.start);
        format!("{y:04}-{m:02}-{d:02} {h:02}:{mi:02}")
    }
    /// Local start/end for a Calendar template link (with ctz=Asia/Kolkata).
    fn template_dates(&self) -> String {
        format!("{}/{}", compact(self.start), compact(self.end()))
    }
}

pub fn template_url(slot: &Slot, title: &str, details: &str) -> String {
    format!(
        "https://calendar.google.com/calendar/render?action=TEMPLATE&text={}&dates={}&ctz={TZ}&details={}",
        urlencode(title),
        slot.template_dates(),
        urlencode(details)
    )
}

fn ics_text(s: &str) -> String {
    s.replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace('\n', "\\n").replace('\r', "")
}

/// Fold a content line at 75 octets (RFC 5545), never splitting a UTF-8 character.
fn fold(line: &str) -> String {
    let mut out = String::new();
    let mut n = 0;
    for ch in line.chars() {
        let w = ch.len_utf8();
        if n + w > 75 {
            out.push_str("\r\n ");
            n = 1;
        }
        out.push(ch);
        n += w;
    }
    out
}

/// One VEVENT in UTC times, CRLF line endings.
pub fn ics_body(slot: &Slot, title: &str, details: &str, uid: &str, now_utc: i64) -> String {
    let lines = [
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".into(),
        "PRODID:-//Sanjog//Call//EN".into(),
        "CALSCALE:GREGORIAN".into(),
        "METHOD:PUBLISH".into(),
        "BEGIN:VEVENT".into(),
        format!("UID:{uid}@sanjog"),
        format!("DTSTAMP:{}Z", compact(now_utc)),
        format!("DTSTART:{}Z", compact(slot.start - IST_OFFSET_SECS)),
        format!("DTEND:{}Z", compact(slot.end() - IST_OFFSET_SECS)),
        format!("SUMMARY:{}", ics_text(title)),
        format!("DESCRIPTION:{}", ics_text(details)),
        "END:VEVENT".into(),
        "END:VCALENDAR".into(),
    ];
    lines.iter().map(|l| fold(l) + "\r\n").collect()
}

/// (founder name, title, details) for a founder, or None when the founder is unknown.
fn call_text(app: &App, founder_id: &str) -> Option<(String, String, String)> {
    let f = app.pool.founder(founder_id)?;
    let company = app.pool.company(&f.company_id).map(|c| c.name.clone()).unwrap_or_default();
    let title = if company.is_empty() { format!("Call with {}", f.name) } else { format!("Call with {} ({company})", f.name) };
    let details = format!("Intro call with {}. Prepared with Sanjog", f.name);
    Some((f.name.clone(), title, details))
}

#[derive(Deserialize)]
struct ScheduleForm {
    #[serde(default)]
    date: String,
    #[serde(default)]
    time: String,
    #[serde(default)]
    minutes: String,
    #[serde(default)]
    meet: String,
}

#[derive(Template)]
#[template(path = "schedule_result.html")]
struct ScheduleResult {
    /// The event was created in Google Calendar.
    booked: bool,
    founder_name: String,
    when: String,
    minutes: i64,
    /// Connected path: links from the created event.
    event_link: String,
    meet_link: String,
    meet_requested: bool,
    demo_mode: bool,
    /// Fallback path.
    template_url: String,
    ics_url: String,
    configured: bool,
    /// Why the fallback is shown after a failed Google call; plain text.
    note: String,
}

async fn schedule(State(app): State<Shared>, Path(id): Path<String>, Form(f): Form<ScheduleForm>) -> Response {
    let slot = match parse_slot(&f.date, &f.time, &f.minutes) {
        Ok(s) => s,
        Err(m) => return err(m),
    };
    let meet = match f.meet.as_str() {
        "on" => true,
        "" => false,
        _ => return err("Meet must be on or left out."),
    };
    let Some((name, title, details)) = call_text(&app, &id) else { return err("Unknown founder.") };
    let st = status(&app);
    let mut r = ScheduleResult {
        booked: false,
        founder_name: name,
        when: slot.label(),
        minutes: slot.minutes,
        event_link: String::new(),
        meet_link: String::new(),
        meet_requested: meet,
        demo_mode: app.mailer.demo_mode,
        template_url: template_url(&slot, &title, &details),
        ics_url: format!(
            "/calendar/{}.ics?date={}&time={}&minutes={}",
            urlencode(&id),
            urlencode(f.date.trim()),
            urlencode(f.time.trim()),
            slot.minutes
        ),
        configured: st.configured,
        note: String::new(),
    };
    if st.connected() {
        match create_event(&app, &slot, &title, &details, meet).await {
            Ok((html, hangout)) => {
                r.booked = true;
                r.event_link = html;
                r.meet_link = hangout;
                let s = app.store.lock().unwrap();
                let _ = s.set_stage(&id, "Call booked");
                let _ = s.log(&id, &format!("Call scheduled for {}", slot.label()));
            }
            Err(e) => r.note = format!("Google Calendar did not take the event: {e}. Use one of these instead."),
        }
    }
    page(r)
}

/// Create the event; returns (htmlLink, hangoutLink). No attendees are ever added in this version.
async fn create_event(app: &App, slot: &Slot, title: &str, details: &str, meet: bool) -> anyhow::Result<(String, String)> {
    let token = access_token(app).await?;
    let mut ev = json!({
        "summary": title,
        "description": details,
        "start": { "dateTime": Slot::rfc3339(slot.start), "timeZone": TZ },
        "end": { "dateTime": Slot::rfc3339(slot.end()), "timeZone": TZ },
    });
    if meet {
        ev["conferenceData"] = json!({
            "createRequest": { "requestId": random_hex(12)?, "conferenceSolutionKey": { "type": "hangoutsMeet" } }
        });
    }
    let res = http()
        .post(EVENTS_URL)
        .bearer_auth(&token)
        .json(&ev)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("could not reach Google Calendar ({})", e.without_url()))?;
    let v = read_json(res).await?;
    let link = |k: &str| v[k].as_str().filter(|s| s.starts_with("https://")).unwrap_or("").to_string();
    Ok((link("htmlLink"), link("hangoutLink")))
}

#[derive(Deserialize)]
struct IcsQuery {
    #[serde(default)]
    date: String,
    #[serde(default)]
    time: String,
    #[serde(default)]
    minutes: String,
}

async fn ics(State(app): State<Shared>, Path(file): Path<String>, Query(q): Query<IcsQuery>) -> Response {
    let Some(id) = file.strip_suffix(".ics") else { return StatusCode::NOT_FOUND.into_response() };
    let slot = match parse_slot(&q.date, &q.time, &q.minutes) {
        Ok(s) => s,
        Err(m) => return err(m),
    };
    let Some((_, title, details)) = call_text(&app, id) else { return err("Unknown founder.") };
    let uid = random_hex(16).unwrap_or_else(|_| format!("{}-{}", now_secs(), slot.start));
    let body = ics_body(&slot, &title, &details, &uid, now_secs() as i64);
    (
        [
            (header::CONTENT_TYPE, "text/calendar; charset=utf-8"),
            (header::CONTENT_DISPOSITION, "attachment; filename=\"sanjog-call.ics\""),
        ],
        body,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        App {
            pool: crate::pool::Pool::default(),
            store: crate::auth::Stores::new(crate::store::Store::open(":memory:").unwrap()),
            llm: crate::llm::Llm::from_env(),
            mailer: mail::Mailer::from_env(),
            reading: std::sync::atomic::AtomicBool::new(false),
        }
    }

    fn acct(email: &str, access: &str, expires_at: i64) -> GoogleAccount {
        GoogleAccount { email: email.into(), access_token: access.into(), refresh_token: "r-tok-1".into(), expires_at, scope: SCOPES.into() }
    }

    #[tokio::test]
    async fn token_store_round_trip_and_status() {
        let app = app();
        assert!(!status(&app).connected());
        let far = now_secs() as i64 + 3600;
        app.store.lock().unwrap().save_google(&acct("a@example.com", "a-tok-1", far)).unwrap();
        app.store.lock().unwrap().save_google(&acct("b@example.com", "a-tok-2", far)).unwrap(); // upsert
        assert_eq!(status(&app).connected_email, "b@example.com");
        assert!(can_send(&app));
        assert_eq!(access_token(&app).await.unwrap(), "a-tok-2");
        app.store.lock().unwrap().set_google_access("a-tok-3", far + 10).unwrap();
        let a = app.store.lock().unwrap().google_account().unwrap();
        assert_eq!((a.access_token.as_str(), a.refresh_token.as_str(), a.expires_at), ("a-tok-3", "r-tok-1", far + 10));
        // Expiring within 60 s: a refresh is needed; without a client (or network) it fails, naming no token.
        app.store.lock().unwrap().set_google_access("a-tok-4", now_secs() as i64 + 30).unwrap();
        if client().is_none() {
            let e = access_token(&app).await.unwrap_err().to_string();
            assert!(!e.contains("tok"), "{e}");
        }
        app.store.lock().unwrap().delete_google().unwrap();
        assert!(!status(&app).connected());
        assert_eq!(can_send(&app), app.mailer.smtp_ready());
        assert!(access_token(&app).await.is_err());
    }

    #[test]
    fn unticked_scopes_are_named() {
        assert!(missing_scopes(SCOPES).is_empty());
        assert_eq!(missing_scopes("openid email https://www.googleapis.com/auth/calendar.events"), vec!["sending email"]);
        assert_eq!(missing_scopes(""), vec!["sending email", "calendar events"]);
    }

    #[test]
    fn google_errors_keep_only_the_short_code() {
        let v = json!({"error": "invalid_grant", "error_description": "Bad token ya29.secret-token-value"});
        assert_eq!(google_error(&v), " (invalid_grant)");
        let v = json!({"error": {"code": 401, "message": "token ya29.abc expired", "status": "UNAUTHENTICATED"}});
        assert_eq!(google_error(&v), " (UNAUTHENTICATED)");
        let v = json!({"error": "ya29.a0-long.token/with+chars"});
        assert!(!google_error(&v).contains('.'));
    }

    #[test]
    fn base64url_matches_rfc4648_vectors_without_padding() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(b"foob"), "Zm9vYg");
        assert_eq!(base64url(b"fooba"), "Zm9vYmE");
        assert_eq!(base64url(b"foobar"), "Zm9vYmFy");
        // The URL-safe alphabet: 0xfb 0xff -> "-_8" (standard base64 would be "+/8=").
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn auth_url_carries_scopes_state_and_encoded_redirect() {
        let u = auth_url("test-id", "http://localhost:8080/oauth/google/callback", "abc123");
        assert!(u.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"), "{u}");
        assert!(u.contains("client_id=test-id"));
        assert!(u.contains("redirect_uri=http%3A%2F%2Flocalhost%3A8080%2Foauth%2Fgoogle%2Fcallback"), "{u}");
        assert!(u.contains("scope=openid%20email%20https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fgmail.send%20https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fcalendar.events"), "{u}");
        assert!(u.contains("state=abc123"));
        assert!(!u.contains("include_granted_scopes"), "{u}");
        for p in ["response_type=code", "access_type=offline", "prompt=consent"] {
            assert!(u.contains(p), "{p} missing in {u}");
        }
        assert!(!u.contains("secret"));
    }

    #[test]
    fn state_check_rejects_wrong_expired_and_reused_state() {
        let mut m = HashMap::new();
        put_state(&mut m, "good", 1_000);
        assert!(!take_state(&mut m, "wrong", 1_001));
        assert!(!take_state(&mut m, "", 1_001));
        assert!(take_state(&mut m, "good", 1_001));
        assert!(!take_state(&mut m, "good", 1_002), "reused");
        put_state(&mut m, "old", 1_000);
        assert!(!take_state(&mut m, "old", 1_000 + STATE_TTL_SECS), "expired");
        assert_eq!(random_hex(16).unwrap().len(), 32);
    }

    #[test]
    fn ics_has_times_summary_and_crlf() {
        let slot = parse_slot("2026-12-08", "15:00", "30").unwrap();
        let body = ics_body(&slot, "Call with Asha (Acme, Inc)", "Prepared with Sanjog", "u1", 0);
        assert!(body.contains("DTSTART:20261208T093000Z\r\n"), "{body}");
        assert!(body.contains("DTEND:20261208T100000Z\r\n"), "{body}");
        assert!(body.contains("SUMMARY:Call with Asha (Acme\\, Inc)\r\n"), "{body}");
        assert!(body.contains("UID:u1@sanjog\r\nDTSTAMP:19700101T000000Z\r\n"));
        assert!(body.starts_with("BEGIN:VCALENDAR\r\n") && body.ends_with("END:VCALENDAR\r\n"));
        assert!(!body.replace("\r\n", "").contains('\n'), "bare LF");
        // Early morning in India is the previous day in UTC.
        let early = parse_slot("2026-01-01", "02:00", "").unwrap();
        assert!(ics_body(&early, "x", "y", "u", 0).contains("DTSTART:20251231T203000Z"));
        // Long lines fold at 75 octets.
        let long = ics_body(&slot, &"a".repeat(200), "d", "u", 0);
        assert!(long.split("\r\n").all(|l| l.len() <= 75));
    }

    #[test]
    fn template_url_dates_are_local_compact_and_roll_over_midnight() {
        let slot = parse_slot("2026-12-08", "15:00", "45").unwrap();
        let u = template_url(&slot, "Call with Asha", "Prepared with Sanjog");
        assert!(u.contains("&dates=20261208T150000/20261208T154500&ctz=Asia/Kolkata"), "{u}");
        assert!(u.contains("text=Call%20with%20Asha"));
        let late = parse_slot("2026-12-31", "23:45", "30").unwrap();
        assert_eq!(late.template_dates(), "20261231T234500/20270101T001500");
        assert_eq!(Slot::rfc3339(late.end()), "2027-01-01T00:15:00+05:30");
    }

    #[test]
    fn slot_validation_rejects_bad_dates_times_and_lengths() {
        assert!(parse_slot("2026-02-29", "10:00", "").is_err(), "not a leap year");
        assert!(parse_slot("2028-02-29", "10:00", "").is_ok());
        for d in ["2026-13-01", "2026-04-31", "26-12-08", "2026/12/08", "2026-12-8", "", "2026-12-0a"] {
            assert!(parse_slot(d, "10:00", "30").is_err(), "{d}");
        }
        for t in ["24:00", "10:60", "9:00", "10-00", "", "1000", "ab:cd"] {
            assert!(parse_slot("2026-12-08", t, "30").is_err(), "{t}");
        }
        for m in ["0", "4", "481", "-5", "abc", "30.5"] {
            assert!(parse_slot("2026-12-08", "10:00", m).is_err(), "{m}");
        }
        assert_eq!(parse_slot("2026-12-08", "10:00", "").unwrap().minutes, 30);
    }
}
