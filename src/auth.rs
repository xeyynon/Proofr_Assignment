//! Sign-in for the hosted public demo (PUBLIC_DEMO=true): "Sign in with Google" (name and email
//! only) or "Continue with a demo account". Every signed-in user and every demo visitor gets a
//! private space: their own in-memory database, gone when the server restarts. The local copy
//! (your own computer) has no sign-in and keeps one database, as before.
//!
//! How a request finds its space: the middleware in main.rs reads the session cookie and runs the
//! handler inside `USER.scope(key, ..)`; `Stores::lock()` then picks that user's database. Code that
//! runs outside a request (startup, a spawned task) uses the default database.

use crate::google::{self, form_body, now_secs, post_form, put_state, random_hex, read_json, states, take_state};
use crate::mail::urlencode;
use crate::store::Store;
use crate::web::{load_sample, page, public_demo, Shared};
use askama::Template;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::Router;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{LockResult, Mutex, MutexGuard, OnceLock};

tokio::task_local! {
    /// The space ("g:<email>" or "d:<id>") the current request belongs to.
    pub static USER: String;
}

/// Most private spaces one server keeps. Each is a small in-memory SQLite database; past the cap a
/// new visitor is asked to try again after the next restart rather than share someone's data.
const MAX_SPACES: usize = 120;
const COOKIE: &str = "sj_sid";
/// Ties a Google sign-in to the browser that started it (login CSRF; security review 2026-12-07).
const STATE_COOKIE: &str = "sj_oauth";
const SESSION_SECS: u64 = 86_400;
const MAX_SESSIONS: usize = 5_000;
/// New demo accounts or Google sign-ins one client may start per window.
const STARTS_PER_WINDOW: u32 = 10;
const WINDOW_SECS: u64 = 600;
const SIGNIN_SCOPES: &str = "openid email profile";

/// The default database plus one private database per space.
pub struct Stores {
    default: Mutex<Store>,
    // Leaked on purpose: a space lives until the process ends, which a public demo does often
    // (it sleeps after 15 idle minutes). Bounded by MAX_SPACES.
    spaces: Mutex<HashMap<String, &'static Mutex<Store>>>,
}

impl Stores {
    pub fn new(store: Store) -> Stores {
        Stores { default: Mutex::new(store), spaces: Mutex::new(HashMap::new()) }
    }

    /// The current request's database: its private space when it has one, else the default.
    pub fn lock(&self) -> LockResult<MutexGuard<'_, Store>> {
        if let Ok(key) = USER.try_with(|k| k.clone()) {
            // A request in a space never falls back to the shared default database: if the space
            // is missing (it should not be), make it, and only if that fails use an empty one.
            if let Some(space) = self.space(&key).or_else(|| self.ensure(&key).then(|| self.space(&key)).flatten()) {
                return space.lock();
            }
            static VOID: OnceLock<Mutex<Store>> = OnceLock::new();
            return VOID.get_or_init(|| Mutex::new(Store::open(":memory:").expect("in-memory store"))).lock();
        }
        self.default.lock()
    }

    fn space(&self, key: &str) -> Option<&'static Mutex<Store>> {
        self.spaces.lock().unwrap().get(key).copied()
    }

    /// Create the space if needed. False when the server is full.
    fn ensure(&self, key: &str) -> bool {
        let mut spaces = self.spaces.lock().unwrap();
        if spaces.contains_key(key) {
            return true;
        }
        if spaces.len() >= MAX_SPACES {
            return false;
        }
        match Store::open(":memory:") {
            Ok(s) => {
                spaces.insert(key.to_string(), Box::leak(Box::new(Mutex::new(s))));
                true
            }
            Err(_) => false,
        }
    }
}

/// session id -> (space key, expiry in unix seconds). Expired sessions stop working on the server,
/// not only in the browser.
fn sessions() -> &'static Mutex<HashMap<String, (String, u64)>> {
    static S: OnceLock<Mutex<HashMap<String, (String, u64)>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|kv| kv.trim().strip_prefix(&format!("{name}=")).map(str::to_string))
}

/// The client's address as the host's proxy reports it (Render sits behind Cloudflare).
fn client_ip(headers: &HeaderMap) -> String {
    let h = |k: &str| headers.get(k).and_then(|v| v.to_str().ok()).map(|v| v.split(',').next().unwrap_or("").trim().to_string());
    h("cf-connecting-ip").or_else(|| h("x-forwarded-for")).filter(|v| !v.is_empty()).unwrap_or_else(|| "local".into())
}

/// A small per-client limit on starting demo accounts and sign-ins, so one visitor cannot fill
/// the server. True = allowed.
fn allow_start(ip: &str) -> bool {
    static L: OnceLock<Mutex<HashMap<String, (u64, u32)>>> = OnceLock::new();
    let mut m = L.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap();
    let now = now_secs();
    if m.len() > 10_000 {
        m.retain(|_, (start, _)| now < *start + WINDOW_SECS);
    }
    let e = m.entry(ip.to_string()).or_insert((now, 0));
    if now >= e.0 + WINDOW_SECS {
        *e = (now, 0);
    }
    e.1 += 1;
    e.1 <= STARTS_PER_WINDOW
}

/// The space key for this request's session cookie, if it is a live session.
pub fn session_user(headers: &HeaderMap) -> Option<String> {
    let sid = cookie_value(headers, COOKIE)?;
    let now = now_secs();
    let mut map = sessions().lock().unwrap();
    match map.get(&sid) {
        Some((key, exp)) if *exp > now => Some(key.clone()),
        Some(_) => {
            map.remove(&sid);
            None
        }
        None => None,
    }
}

/// Paths a visitor can open before signing in.
pub fn is_open_path(path: &str) -> bool {
    path == "/signin" || path == "/privacy" || path == "/health" || path.starts_with("/auth/") || path.starts_with("/static/")
}

/// Who is signed in, for the menu: the Google email, "Demo account", or empty when there is no space.
pub fn current_label() -> String {
    USER.try_with(|k| {
        if let Some(email) = k.strip_prefix("g:") {
            email.to_string()
        } else if k.starts_with("d:") {
            "Demo account".to_string()
        } else {
            String::new()
        }
    })
    .unwrap_or_default()
}

/// True when this request runs in a private space (so personal data stays with its owner).
pub fn in_private_space() -> bool {
    USER.try_with(|_| ()).is_ok()
}

/// Sign-in exists only on the hosted demo; a local copy has no accounts.
async fn hosted_only(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    if public_demo() {
        next.run(req).await
    } else {
        (StatusCode::NOT_FOUND, "Not found: sign-in exists only on the hosted demo.").into_response()
    }
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/signin", get(signin))
        .route("/privacy", get(privacy))
        .route("/auth/demo", post(demo))
        .route("/auth/google/start", get(google_start))
        .route("/auth/google/callback", get(google_callback))
        .route("/auth/logout", post(logout))
        .route_layer(axum::middleware::from_fn(hosted_only))
}

#[derive(Template)]
#[template(path = "signin.html")]
struct SigninPage {
    google_ready: bool,
    msg: String,
    err: bool,
}

#[derive(Template)]
#[template(path = "privacy.html")]
struct PrivacyPage {}

#[derive(Deserialize, Default)]
struct MsgQuery {
    #[serde(default)]
    msg: String,
    #[serde(default)]
    err: String,
}

fn google_client() -> Option<(String, String)> {
    Some((google::env_nonempty("GOOGLE_CLIENT_ID")?, google::env_nonempty("GOOGLE_CLIENT_SECRET")?))
}

/// Where Google sends the visitor back: GOOGLE_SIGNIN_REDIRECT_URI, else the public host, else localhost.
fn signin_redirect_uri() -> String {
    if let Some(u) = google::env_nonempty("GOOGLE_SIGNIN_REDIRECT_URI") {
        return u;
    }
    match ["PUBLIC_HOST", "RENDER_EXTERNAL_HOSTNAME"].iter().find_map(|k| google::env_nonempty(k)) {
        Some(h) => format!("https://{h}/auth/google/callback"),
        None => "http://localhost:8080/auth/google/callback".into(),
    }
}

async fn signin(Query(q): Query<MsgQuery>) -> Response {
    page(SigninPage { google_ready: google_client().is_some(), msg: q.msg.chars().take(300).collect(), err: q.err == "1" })
}

async fn privacy() -> Response {
    page(PrivacyPage {})
}

fn to_signin(msg: &str) -> Response {
    Redirect::to(&format!("/signin?err=1&msg={}", urlencode(msg))).into_response()
}

/// Start a session for `key` and send the visitor to `to`, with the session cookie set.
fn start_session(key: &str, to: &str) -> Response {
    let Ok(sid) = random_hex(16) else { return to_signin("Could not start a session on this server. Try again.") };
    {
        let now = now_secs();
        let mut map = sessions().lock().unwrap();
        map.retain(|_, (_, exp)| *exp > now);
        if map.len() >= MAX_SESSIONS {
            return to_signin("This demo server has too many sessions right now. Try again later, or run Sanjog on your computer.");
        }
        map.insert(sid.clone(), (key.to_string(), now + SESSION_SECS));
    }
    let secure = if public_demo() { "; Secure" } else { "" };
    let cookie = format!("{COOKIE}={sid}; Path=/; HttpOnly; SameSite=Lax; Max-Age={SESSION_SECS}{secure}");
    // The sign-in state cookie has done its job; clear it.
    let clear = format!("{STATE_COOKIE}=; Path=/auth/google; HttpOnly; SameSite=Lax; Max-Age=0{secure}");
    // AppendHeaders, not a plain array: an array *replaces* a repeated header, which dropped the
    // session cookie (caught by the final check, 2026-12-07).
    (axum::response::AppendHeaders([(header::SET_COOKIE, cookie), (header::SET_COOKIE, clear)]), Redirect::to(to)).into_response()
}

/// "Continue with a demo account": a fresh private space preloaded with the synthetic sample.
async fn demo(State(app): State<Shared>, headers: HeaderMap) -> Response {
    if !allow_start(&client_ip(&headers)) {
        return to_signin("Too many demo accounts from this connection. Try again in a few minutes.");
    }
    let Ok(id) = random_hex(8) else { return to_signin("Could not start a demo account. Try again.") };
    let key = format!("d:{id}");
    if !app.store.ensure(&key) {
        return to_signin("This demo server is full right now. Try again after it restarts, or run Sanjog on your computer.");
    }
    let _ = USER.scope(key.clone(), load_sample(State(app.clone()))).await;
    start_session(&key, "/people")
}

async fn google_start(headers: HeaderMap) -> Response {
    let Some((client_id, _)) = google_client() else { return to_signin("Google sign-in is not set up on this server.") };
    if !allow_start(&client_ip(&headers)) {
        return to_signin("Too many sign-in attempts from this connection. Try again in a few minutes.");
    }
    let Ok(state) = random_hex(16) else { return to_signin("Could not start Google sign-in. Try again.") };
    if !put_state(&mut states().lock().unwrap(), &state, now_secs()) {
        return to_signin("Too many sign-ins are in progress. Try again in a few minutes.");
    }
    let url = format!(
        "{}?client_id={}&redirect_uri={}&response_type=code&scope={}&prompt=select_account&state={}",
        google::AUTH_URL,
        urlencode(&client_id),
        urlencode(&signin_redirect_uri()),
        urlencode(SIGNIN_SCOPES),
        urlencode(&state)
    );
    let secure = if public_demo() { "; Secure" } else { "" };
    let cookie = format!("{STATE_COOKIE}={state}; Path=/auth/google; HttpOnly; SameSite=Lax; Max-Age=600{secure}");
    ([(header::SET_COOKIE, cookie)], Redirect::to(&url)).into_response()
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

async fn google_callback(State(app): State<Shared>, headers: HeaderMap, Query(q): Query<CallbackQuery>) -> Response {
    // The state must also match the cookie set in this browser by google_start, so a callback link
    // made by someone else cannot sign this browser into their space (login CSRF).
    let same_browser = cookie_value(&headers, STATE_COOKIE).is_some_and(|c| !c.is_empty() && c == q.state);
    let fresh = take_state(&mut states().lock().unwrap(), &q.state, now_secs()) && same_browser;
    if !q.error.is_empty() {
        return to_signin("Google sign-in was cancelled. You can use the demo account instead.");
    }
    if !fresh || q.code.is_empty() {
        return to_signin("That sign-in link is invalid, expired or was started in another browser. Please sign in again.");
    }
    let Some((client_id, secret)) = google_client() else { return to_signin("Google sign-in is not set up on this server.") };
    let redirect = signin_redirect_uri();
    let email = async {
        let tok = post_form(
            google::TOKEN_URL,
            form_body(&[
                ("code", &q.code),
                ("client_id", &client_id),
                ("client_secret", &secret),
                ("redirect_uri", &redirect),
                ("grant_type", "authorization_code"),
            ]),
        )
        .await?;
        let access = tok["access_token"].as_str().unwrap_or("").to_string();
        // The token is used once to read the email and then dropped: nothing is stored.
        let res = google::http()
            .get(google::USERINFO_URL)
            .bearer_auth(&access)
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("could not reach Google ({})", e.without_url()))?;
        let info = read_json(res).await?;
        let email = info["email"].as_str().unwrap_or("").trim().to_lowercase();
        if email.is_empty() || info["email_verified"].as_bool() != Some(true) {
            anyhow::bail!("Google did not share a verified email");
        }
        Ok::<String, anyhow::Error>(email)
    }
    .await;
    match email {
        Ok(email) => {
            let key = format!("g:{email}");
            if !app.store.ensure(&key) {
                return to_signin("This demo server is full right now. Try the demo account later, or run Sanjog on your computer.");
            }
            start_session(&key, "/background")
        }
        Err(e) => to_signin(&format!("Could not sign in with Google: {e}")),
    }
}

async fn logout(headers: HeaderMap) -> Response {
    if let Some(sid) = cookie_value(&headers, COOKIE) {
        sessions().lock().unwrap().remove(&sid);
    }
    let cookie = format!("{COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0");
    ([(header::SET_COOKIE, cookie)], Redirect::to("/signin?msg=Signed+out.")).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn each_space_has_its_own_database() {
        let stores = Stores::new(Store::open(":memory:").unwrap());
        assert!(stores.ensure("d:a") && stores.ensure("d:b"));
        USER.scope("d:a".to_string(), async { stores.lock().unwrap().set_sample(true).unwrap() }).await;
        assert!(USER.scope("d:a".to_string(), async { stores.lock().unwrap().is_sample() }).await);
        assert!(!USER.scope("d:b".to_string(), async { stores.lock().unwrap().is_sample() }).await);
        assert!(!stores.lock().unwrap().is_sample(), "the default database is untouched");
    }

    #[test]
    fn a_new_session_sets_the_session_cookie_and_clears_the_state_cookie() {
        let res = start_session("d:test", "/people");
        let cookies: Vec<String> = res.headers().get_all(header::SET_COOKIE).iter().map(|v| v.to_str().unwrap().to_string()).collect();
        assert_eq!(cookies.len(), 2, "{cookies:?}");
        assert!(cookies.iter().any(|c| c.starts_with("sj_sid=") && c.contains("HttpOnly")), "{cookies:?}");
        assert!(cookies.iter().any(|c| c.starts_with("sj_oauth=;") && c.contains("Max-Age=0")), "{cookies:?}");
    }

    #[test]
    fn starts_are_limited_per_client() {
        let ip = "203.0.113.9";
        for _ in 0..STARTS_PER_WINDOW {
            assert!(allow_start(ip));
        }
        assert!(!allow_start(ip));
        assert!(allow_start("203.0.113.10"), "another client is not affected");
    }

    #[test]
    fn open_paths_are_only_signin_auth_static_health_privacy() {
        for p in ["/signin", "/privacy", "/health", "/auth/demo", "/static/app.css"] {
            assert!(is_open_path(p), "{p}");
        }
        for p in ["/", "/people", "/background/cv", "/track.csv", "/signin2"] {
            assert!(!is_open_path(p), "{p}");
        }
    }
}
