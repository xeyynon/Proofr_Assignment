//! HTTP handlers and page templates for the five screens.

use crate::pool::{EmailCandidate, Fact, Pool};
use crate::rank::{rank, Match};
use crate::store::{Claim, Draft, DraftVersion, Outreach, Profile, Store, UserFact, STAGES};
use crate::{draft, extract, llm::Llm, mail};
use askama::Template;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub struct App {
    pub pool: Pool,
    /// One database, or one per private space on the hosted demo (see auth.rs).
    pub store: crate::auth::Stores,
    pub llm: Llm,
    pub mailer: mail::Mailer,
    /// True while the local model is reading a CV in the background.
    pub reading: AtomicBool,
}

pub type Shared = Arc<App>;

pub(crate) fn page<T: Template>(t: T) -> Response {
    match t.render() {
        Ok(html) => Html(html).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, format!("template error: {e}")).into_response(),
    }
}

/// The warning triangle every error carries, so an error never relies on colour alone.
pub(crate) const WARN_ICON: &str = "<svg class=\"icon\" viewBox=\"0 0 16 16\" aria-hidden=\"true\"><path d=\"M8 2l6.5 11.5h-13z M8 6.5v3.2 M8 11.6v.1\"/></svg>";

/// One look for every error (owner's request, 2026-12-07): warn ink, outline, icon, role=alert.
pub(crate) fn err(msg: impl std::fmt::Display) -> Response {
    (StatusCode::BAD_REQUEST, Html(format!("<p class=\"error\" role=\"alert\">{WARN_ICON}<span>{}</span></p>", askama_escape(&msg.to_string())))).into_response()
}

fn askama_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub struct Nav {
    pub active: &'static str,
    pub model: String,
    pub model_ok: bool,
    pub demo_mode: bool,
    pub founders: usize,
    pub companies: usize,
    pub collected: String,
    pub pro: bool,
    /// "Week pass" or "Month pass" while one runs, with its last day.
    pub pass_name: String,
    pub pass_until: String,
    pub drafts_used: i64,
    pub drafts_limit: i64,
    pub drafts_pct: i64,
    pub sample: bool,
    pub public_demo: bool,
    /// Who is signed in on the hosted demo (an email or "Demo account"); empty on a local copy.
    pub signed_in: String,
}

#[cfg(test)]
thread_local! {
    /// Tests only: forces public_demo() on this thread. Route tests run the server on a
    /// current-thread runtime, so every handler sees it, while setting PUBLIC_DEMO in the process
    /// environment would leak into the other tests running in parallel.
    pub static PUBLIC_DEMO_OVERRIDE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// A hosted copy shared by everyone with the link (env PUBLIC_DEMO=true): sample profile only,
/// no CV upload or personal details, no Gmail or SMTP, demo mode forced on.
pub fn public_demo() -> bool {
    #[cfg(test)]
    if let Some(v) = PUBLIC_DEMO_OVERRIDE.with(|c| c.get()) {
        return v;
    }
    matches!(std::env::var("PUBLIC_DEMO").map(|v| v.trim().to_ascii_lowercase()).as_deref(), Ok("true") | Ok("1"))
}

const PUBLIC_DEMO_MSG: &str = "This public demo is shared by everyone with the link, so it uses the sample profile only and never stores a CV or personal details. To use your own, run Sanjog on your computer (see the README on GitHub).";

pub(crate) async fn nav(app: &App, active: &'static str) -> Nav {
    let ok = app.llm.available().await;
    let (used, pass, limit) = {
        let s = app.store.lock().unwrap();
        (s.drafts_this_month(), s.active_pass(), FREE_DRAFTS + s.bonus_drafts())
    };
    Nav {
        active,
        model: if ok { app.llm.model.clone() } else { "no model, template mode".into() },
        model_ok: ok,
        demo_mode: app.mailer.demo_mode,
        founders: app.pool.founders.len(),
        companies: app.pool.companies.len(),
        collected: app.pool.collected(),
        pro: pass.is_some() || public_demo(),
        pass_name: if pass.is_none() && public_demo() { "Demo pass".to_string() } else { pass.as_ref().map(|(k, _)| pass_label(k).to_string()).unwrap_or_default() },
        pass_until: if pass.is_none() && public_demo() { "the demo server restarts".to_string() } else { pass.map(|(_, u)| u).unwrap_or_default() },
        drafts_used: used,
        drafts_limit: limit,
        drafts_pct: (used * 100 / limit.max(1)).min(100),
        sample: app.store.lock().unwrap().is_sample(),
        public_demo: public_demo(),
        signed_in: crate::auth::current_label(),
    }
}

/// Pricing for a price-sensitive market (owner's pick, 2026-12-07; see MD/decisions.md DEC-009):
/// Free = 10 template drafts a month, forever. Passes unlock everything for a fixed time and never
/// renew by themselves. Prices are final, GST included. Students pay half with a college email.
/// No payment is taken in this demo: "Pay via UPI" starts the pass locally and says so.
pub const FREE_DRAFTS: i64 = 10;
pub const INVITE_BONUS: i64 = 5;
pub struct Pass {
    pub kind: &'static str,
    pub name: &'static str,
    pub days: i64,
    pub price: i64,
    pub student_price: i64,
}
pub const PASSES: &[Pass] = &[
    Pass { kind: "week", name: "Week pass", days: 7, price: 79, student_price: 39 },
    Pass { kind: "month", name: "Month pass", days: 30, price: 199, student_price: 99 },
];

fn pass_label(kind: &str) -> &'static str {
    PASSES.iter().find(|p| p.kind == kind).map(|p| p.name).unwrap_or("Pass")
}

/// Free limit this month, including drafts earned by redeeming a friend's code.
fn draft_limit(app: &App) -> i64 {
    FREE_DRAFTS + app.store.lock().unwrap().bonus_drafts()
}

pub fn is_pro(app: &App) -> bool {
    // The hosted demo gives every visitor a free demo pass, so reviewers see the call prep sheet,
    // follow-ups and model features without a checkout detour (owner's call, 2026-12-07).
    public_demo() || app.store.lock().unwrap().active_pass().is_some()
}

/// True when the user's email looks like a college address. The only check in this demo.
pub fn is_student_email(email: &str) -> bool {
    let e = email.trim().to_lowercase();
    e.contains('@') && (e.ends_with(".ac.in") || e.ends_with(".edu") || e.ends_with(".edu.in"))
}

const PRO_ONLY: &str = "Rewriting with the model needs a pass (from \u{20b9}39 for students). In this demo a pass starts at once, with no payment. <a href=\"/plan\">See plans</a>";

/// A sourced reason to write now: hiring, a funding round, or an open-roles page.
pub struct Signal {
    pub label: &'static str,
    pub text: String,
    pub url: String,
}

pub fn signals(pool: &Pool, company_id: &str) -> Vec<Signal> {
    let mut out = Vec::new();
    for f in pool.company_facts(company_id) {
        match f.fact_type.as_str() {
            "hiring" => {
                let n = crate::text::norm(&f.value);
                let text = if n.contains("open") || n.contains("roles") || n.contains("positions") {
                    "open roles listed".to_string()
                } else {
                    f.value.clone()
                };
                out.push(Signal { label: "Hiring", text, url: f.source_url.clone() });
            }
            "stage" => {
                let round = match crate::text::norm(&f.value).as_str() {
                    "seed" => "Seed round".to_string(),
                    "series a" => "Series A round".to_string(),
                    "series b" => "Series B round".to_string(),
                    other => format!("{other} round"),
                };
                out.push(Signal { label: "Raised", text: round, url: f.source_url.clone() });
            }
            _ => {}
        }
    }
    if out.iter().all(|s| s.label != "Hiring") {
        if let Some(c) = pool.company(company_id) {
            if !c.careers_url.is_empty() {
                out.push(Signal { label: "Careers page", text: "open roles page".into(), url: c.careers_url.clone() });
            }
        }
    }
    out
}

pub struct FactGroup {
    pub key: &'static str,
    pub label: &'static str,
    pub facts: Vec<UserFact>,
}

const GROUPS: &[(&str, &str)] = &[
    ("school", "Education"),
    ("past_company", "Companies"),
    ("skill", "Skills"),
    ("city", "Places"),
    ("hometown", "Hometown"),
    ("interest", "Interests"),
];

fn groups(facts: Vec<UserFact>) -> Vec<FactGroup> {
    GROUPS
        .iter()
        .map(|(k, l)| FactGroup { key: k, label: l, facts: facts.iter().filter(|f| f.fact_type == *k).cloned().collect() })
        .collect()
}

// ---------- Screen 1: background ----------

#[derive(Template)]
#[template(path = "background.html")]
struct BackgroundPage {
    nav: Nav,
    p: Profile,
    groups: Vec<FactGroup>,
    msg: String,
    /// The message is an error (shown in the error colour, announced as an alert).
    err: bool,
    n_facts: usize,
    reading: bool,
    /// The stored CV file, if any: name, size in KB (rounded up) and when it was uploaded.
    cv_name: String,
    cv_kb: i64,
    cv_uploaded: String,
    /// False on the full page; true in htmx responses, which also refresh the call to action (audit F19).
    oob: bool,
}

/// Size in KB, rounded up so a small file is not shown as 0 KB.
fn kb(size: i64) -> i64 {
    (size + 1023) / 1024
}

#[derive(Template)]
#[template(path = "chips.html")]
struct Chips {
    groups: Vec<FactGroup>,
    n_facts: usize,
    oob: bool,
}

#[derive(Deserialize, Default)]
pub struct Msg {
    #[serde(default)]
    msg: String,
    /// "1" when the message reports a problem, so it shows as an error, not as news.
    #[serde(default)]
    err: String,
}

pub async fn background(State(app): State<Shared>, Query(q): Query<Msg>) -> Response {
    let nav = nav(&app, "background").await;
    let (p, facts, cv) = {
        let s = app.store.lock().unwrap();
        (s.profile(), s.facts(), s.cv_file_meta())
    };
    let n_facts = facts.len();
    let reading = app.reading.load(Ordering::SeqCst);
    let (cv_name, cv_kb, cv_uploaded) = cv.map(|m| (m.filename, kb(m.size), m.uploaded_at)).unwrap_or_default();
    page(BackgroundPage { nav, p, groups: groups(facts), msg: q.msg, err: q.err == "1", n_facts, reading, cv_name, cv_kb, cv_uploaded, oob: false })
}

/// Keep only [A-Za-z0-9._-], at most 80 characters; empty becomes `fallback`.
fn safe_filename(name: &str, fallback: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(80)
        .collect();
    // A name with nothing usable before the extension (e.g. all Devanagari) becomes the fallback, not ".pdf".
    let stem = clean.rsplit_once('.').map(|(s, _)| s).unwrap_or(&clean);
    if stem.chars().any(|c| c.is_ascii_alphanumeric()) { clean } else { fallback.to_string() }
}

/// GET /cv/file: the stored CV, shown inline so the user can check what will be attached.
pub async fn cv_file(State(app): State<Shared>) -> Response {
    let Some((name, mime, bytes)) = app.store.lock().unwrap().cv_file() else {
        return (StatusCode::NOT_FOUND, "No CV file is stored. Upload a PDF or .txt on the Background screen.").into_response();
    };
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CONTENT_DISPOSITION, format!("inline; filename=\"{name}\"")),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        bytes,
    )
        .into_response()
}

pub async fn upload_cv(State(app): State<Shared>, mut mp: Multipart) -> Response {
    if public_demo() && !crate::auth::in_private_space() {
        return Redirect::to(&format!("/background?err=1&msg={}", mail::urlencode(PUBLIC_DEMO_MSG))).into_response();
    }
    let mut text = String::new();
    let mut answers: HashMap<String, String> = HashMap::new();
    // The uploaded file itself (filename, mime, bytes), kept only once the text is accepted below.
    let mut file: Option<(String, String, Vec<u8>)> = None;
    loop {
        let field = match mp.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            // Usually the 6 MB body limit cutting the upload off.
            Err(_) => return Redirect::to("/background?err=1&msg=That+upload+could+not+be+read.+Files+must+be+under+5+MB.").into_response(),
        };
        let name = field.name().unwrap_or("").to_string();
        let original_name = field.file_name().unwrap_or("").to_string();
        let file_name = original_name.to_lowercase();
        let Ok(bytes) = field.bytes().await else { continue };
        if name == "cv" && !bytes.is_empty() {
            // A shared hosted demo keeps every space in memory, so it takes smaller files.
            let cap = if public_demo() { 1024 * 1024 } else { 5 * 1024 * 1024 };
            if bytes.len() > cap {
                return Redirect::to(if public_demo() { "/background?err=1&msg=That+file+is+over+1+MB%2C+the+limit+on+this+hosted+demo." } else { "/background?err=1&msg=That+file+is+over+5+MB." }).into_response();
            }
            if file_name.ends_with(".pdf") || bytes.starts_with(b"%PDF") {
                let b = bytes.to_vec();
                match tokio::task::spawn_blocking(move || extract::pdf_to_text(&b)).await {
                    Ok(Ok(t)) => text.push_str(&t),
                    _ => return Redirect::to("/background?err=1&msg=Could+not+read+text+from+that+PDF.+Is+it+a+scan%3F+Paste+the+text+instead.").into_response(),
                }
                file = Some((safe_filename(&original_name, "cv.pdf"), "application/pdf".into(), bytes.to_vec()));
            } else {
                // Word files and other binaries would turn into garbage text and replace the CV.
                if bytes.contains(&0u8) || std::str::from_utf8(&bytes).is_err() {
                    return Redirect::to("/background?err=1&msg=Sanjog+reads+PDF+and+plain-text+CVs.+Save+it+as+a+PDF%2C+or+paste+the+text.").into_response();
                }
                text.push_str(&String::from_utf8_lossy(&bytes));
                if file_name.ends_with(".txt") {
                    file = Some((safe_filename(&original_name, "cv.txt"), "text/plain".into(), bytes.to_vec()));
                }
            }
        } else if name == "cv_text" {
            text.push_str(&String::from_utf8_lossy(&bytes));
        } else if ["name", "email", "headline", "ask", "hometown", "time_on", "other", "sectors", "stages", "cities", "remote"].contains(&name.as_str()) {
            answers.insert(name, String::from_utf8_lossy(&bytes).into_owned());
        }
    }
    // Your own CV replaces the sample completely: clear Asha's profile, drafts and tracking first,
    // before your answers are applied below (bug hunt, 2026-12-07).
    if text.trim().len() >= 40 {
        let s = app.store.lock().unwrap();
        if s.is_sample() {
            let _ = s.delete_all();
            let _ = s.set_sample(false);
        }
    }
    // The About-you fields ride along with the CV (app.js copies them in), so typed answers are saved, not lost.
    if answers.contains_key("headline") {
        let g = |k: &str| answers.get(k).cloned().unwrap_or_default();
        let f = ProfileForm {
            name: g("name"),
            email: g("email"),
            headline: g("headline"),
            ask: g("ask"),
            hometown: g("hometown"),
            time_on: g("time_on"),
            other: g("other"),
            sectors: g("sectors"),
            stages: g("stages"),
            cities: g("cities"),
            remote: answers.get("remote").cloned(),
        };
        let _ = apply_profile(&app, &f);
    }
    if text.trim().len() < 40 {
        return Redirect::to("/background?err=1&msg=Add+a+CV+PDF+or+paste+at+least+a+few+lines+of+profile+text.").into_response();
    }
    let mut dropped_file = String::new();
    {
        let s = app.store.lock().unwrap();
        let _ = s.set_sample(false);
        match &file {
            // An accepted PDF or .txt upload becomes the file attached to emails.
            Some((name, mime, bytes)) => {
                let _ = s.save_cv_file(name, mime, bytes);
            }
            // Pasted text replaces the CV, so an older uploaded file no longer matches it: drop it
            // rather than attach a file the facts did not come from (review finding, 2026-12-07).
            None => {
                if let Some(old) = s.cv_file_meta() {
                    let _ = s.delete_cv_file();
                    dropped_file = old.filename;
                }
            }
        }
    }
    let mut msg = ingest_cv(&app, text).await;
    if !dropped_file.is_empty() {
        msg.push_str(&format!(" Your earlier file {dropped_file} was removed because the pasted text replaces it; upload a PDF to attach a CV to emails."));
    }
    Redirect::to(&format!("/background?msg={}", mail::urlencode(&msg))).into_response()
}

/// A clearly labelled synthetic profile so a reviewer can run the whole flow in one click (audit F13).
const SAMPLE_CV: &str = "Asha Test (SAMPLE PROFILE - synthetic, not a real person)
asha.test@example.com

Education
B.Tech Computer Science, Indian Institute of Technology Kanpur, 2022-2026

Experience
Software Engineering Intern, Swiggy, Bangalore, May-July 2025
Built backend services in Rust and Python; Kafka pipelines; Postgres.
Research Intern, IBM Research, 2024. Machine learning for speech and NLP.

Projects
Voice AI agent in Rust using LLMs and RAG.

Skills: Rust, Python, React, Docker, Kubernetes, machine learning, NLP, LLM
Interests: making games, chess, trail running";

pub async fn load_sample(State(app): State<Shared>) -> Response {
    {
        let s = app.store.lock().unwrap();
        // Never wipe real work to load the sample: refuse if anything of the user's exists
        // (drafts, tracking, facts or a stored CV file). Reported by the UI/UX session, 2026-12-07.
        let has_work = !s.drafts().is_empty() || !s.outreach_all().is_empty() || !s.facts().is_empty() || s.cv_file_meta().is_some();
        if has_work && !s.is_sample() {
            drop(s);
            return Redirect::to(
                "/background?err=1&msg=The+sample+profile+would+replace+your+own+drafts%2C+tracking+and+CV%2C+so+it+was+not+loaded.+Use+%22Delete+my+data%22+first+if+you+really+want+it.",
            )
            .into_response();
        }
        let _ = s.delete_all();
        let _ = s.set_sample(true);
    }
    let f = ProfileForm {
        name: "Asha Test".into(),
        email: String::new(),
        headline: "a final-year CS student who builds backend services in Rust".into(),
        ask: "a 15-minute call about a backend internship".into(),
        hometown: "Lucknow".into(),
        time_on: "making games, chess".into(),
        other: "trail running".into(),
        sectors: "AI, voice".into(),
        stages: "seed, series-a".into(),
        cities: "Bangalore".into(),
        remote: Some("on".into()),
    };
    let _ = apply_profile(&app, &f);
    let msg = ingest_cv(&app, SAMPLE_CV.to_string()).await;
    Redirect::to(&format!(
        "/background?msg={}",
        mail::urlencode(&format!("Loaded the sample profile (synthetic). {msg} Add your own email to try a test email."))
    ))
    .into_response()
}

/// Facts from CV text: rules at once, the local model in the background. Returns the status line.
async fn ingest_cv(app: &Shared, text: String) -> String {
    let rules = extract::rules(&text, &app.pool);
    let b = extract::basics(&text);
    {
        let s = app.store.lock().unwrap();
        let _ = s.set_cv_text(&text);
        let _ = s.set_name_if_empty(&b.name, &b.email);
        let _ = s.clear_facts_from("cv");
        let _ = s.clear_facts_from("model");
        for e in &rules {
            let _ = s.add_fact(&e.fact_type, &e.value, "cv");
        }
    }
    let mut msg = format!("Read {} characters and found {} facts with rules.", text.len(), rules.len());
    if app.llm.available().await {
        // A CPU model takes minutes on a CV; read in the background and let the fact list refresh itself.
        app.reading.store(true, Ordering::SeqCst);
        let bg = app.clone();
        tokio::spawn(async move {
            let more = extract::with_model(&text, &bg.llm).await;
            {
                let s = bg.store.lock().unwrap();
                // Deleted, replaced or switched to the sample meanwhile: drop these facts (bug hunt).
                if s.cv_text() != text {
                    drop(s);
                    bg.reading.store(false, Ordering::SeqCst);
                    return;
                }
                let existing = s.facts();
                for e in &more {
                    if !already_known(&existing, &e.fact_type, &e.value) {
                        let _ = s.add_fact(&e.fact_type, &e.value, "model");
                    }
                }
            }
            bg.reading.store(false, Ordering::SeqCst);
        });
        msg.push_str(" The local model is reading it too; new facts appear on the right when it finishes.");
    } else {
        msg.push_str(" No model is running, so rules only.");
    }
    msg.push_str(" Remove anything wrong.");
    msg
}

/// True when a fact with the same meaning is already stored ("Rust" = "rust", "Indian Institute of
/// Technology Kanpur" = "IIT Kanpur"), so the model does not add duplicates of rule-found facts.
fn already_known(existing: &[UserFact], fact_type: &str, value: &str) -> bool {
    let cat = crate::text::category(fact_type).unwrap_or(fact_type);
    let key = crate::text::canonical(cat, value);
    existing.iter().any(|f| {
        let fc = crate::text::category(&f.fact_type).unwrap_or(&f.fact_type);
        fc == cat && crate::text::canonical(fc, &f.value) == key
    })
}

#[derive(Template)]
#[template(path = "chips_live.html")]
struct LiveChips {
    groups: Vec<FactGroup>,
    n_facts: usize,
    reading: bool,
    oob: bool,
}

/// Polled while the model reads a CV; stops polling once it is done.
pub async fn live_chips(State(app): State<Shared>) -> Response {
    let facts = app.store.lock().unwrap().facts();
    let n_facts = facts.len();
    page(LiveChips { groups: groups(facts), n_facts, reading: app.reading.load(Ordering::SeqCst), oob: true })
}

#[derive(Deserialize)]
pub struct ProfileForm {
    name: String,
    email: String,
    headline: String,
    ask: String,
    hometown: String,
    time_on: String,
    other: String,
    #[serde(default)]
    sectors: String,
    #[serde(default)]
    stages: String,
    #[serde(default)]
    cities: String,
    #[serde(default)]
    remote: Option<String>,
}

pub async fn save_profile(State(app): State<Shared>, Form(f): Form<ProfileForm>) -> Response {
    if public_demo() && !crate::auth::in_private_space() {
        return Redirect::to(&format!("/background?err=1&msg={}", mail::urlencode(PUBLIC_DEMO_MSG))).into_response();
    }
    if let Err(e) = apply_profile(&app, &f) {
        return err(e);
    }
    Redirect::to("/background?msg=Saved.").into_response()
}

/// Save the About-you answers and turn them into facts. Shared by "Save answers" and
/// "Read my CV", so reading a CV never drops answers typed but not yet saved (audit F2).
fn apply_profile(app: &App, f: &ProfileForm) -> anyhow::Result<()> {
    let p = Profile {
        name: f.name.trim().into(),
        email: f.email.trim().into(),
        headline: f.headline.trim().into(),
        ask: f.ask.trim().into(),
        hometown: f.hometown.trim().into(),
        time_on: f.time_on.trim().into(),
        other: f.other.trim().into(),
        sectors: f.sectors.trim().into(),
        stages: f.stages.trim().into(),
        cities: f.cities.trim().into(),
        remote: f.remote.is_some(),
        cv_chars: 0,
    };
    let s = app.store.lock().unwrap();
    s.save_profile(&p)?;
    let _ = s.clear_facts_from("answers");
    if !p.hometown.is_empty() {
        let _ = s.add_fact("hometown", &p.hometown, "answers");
    }
    for part in format!("{},{}", p.time_on, p.other).split([',', ';', '\n']) {
        let v = part.trim();
        if v.len() >= 3 {
            let _ = s.add_fact("interest", v, "answers");
        }
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct AddFact {
    fact_type: String,
    value: String,
}

fn chips(app: &App) -> Response {
    let facts = app.store.lock().unwrap().facts();
    let n_facts = facts.len();
    page(Chips { groups: groups(facts), n_facts, oob: true })
}

pub async fn add_fact(State(app): State<Shared>, Form(f): Form<AddFact>) -> Response {
    if public_demo() && !crate::auth::in_private_space() {
        return err(PUBLIC_DEMO_MSG);
    }
    if GROUPS.iter().any(|(k, _)| *k == f.fact_type) {
        let s = app.store.lock().unwrap();
        // "Rust" typed by hand is the same fact as "rust" read from the CV (audit F16).
        if !already_known(&s.facts(), &f.fact_type, &f.value) {
            let _ = s.add_fact(&f.fact_type, &f.value, "you");
        }
    }
    chips(&app)
}

pub async fn delete_fact(State(app): State<Shared>, Path(id): Path<i64>) -> Response {
    {
        let s = app.store.lock().unwrap();
        // A fact made from an answer is removed from the answer too, so the next "Save answers"
        // does not bring it back (audit F17). app.js clears the same item from the open form.
        if let Some(f) = s.facts().into_iter().find(|f| f.id == id && f.source == "answers") {
            let mut p = s.profile();
            if f.fact_type == "hometown" && p.hometown.trim().eq_ignore_ascii_case(f.value.trim()) {
                p.hometown.clear();
            }
            p.time_on = drop_item(&p.time_on, &f.value);
            p.other = drop_item(&p.other, &f.value);
            let _ = s.save_profile(&p);
        }
        let _ = s.delete_fact(id);
    }
    chips(&app)
}

/// A comma list without one item (case-insensitive): "chess, go" minus "Chess" = "go".
fn drop_item(list: &str, item: &str) -> String {
    list.split([',', ';', '\n'])
        .map(str::trim)
        .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case(item.trim()))
        .collect::<Vec<_>>()
        .join(", ")
}

pub async fn delete_all(State(app): State<Shared>) -> Response {
    // Revoke and drop the Google tokens too; forget() takes the store lock itself, so it runs first.
    let revoked = crate::google::forget(&app).await;
    let _ = app.store.lock().unwrap().delete_all();
    let _ = app.store.lock().unwrap().set_sample(false);
    let mut msg = String::from("All your data was deleted from this server, including any Google connection.");
    if !revoked {
        msg.push(' ');
        msg.push_str(crate::google::REVOKE_UNCONFIRMED);
    }
    Redirect::to(&format!("/background?msg={}", mail::urlencode(&msg))).into_response()
}

// ---------- Screen 2: people ----------

#[derive(Template)]
#[template(path = "people.html")]
struct PeoplePage {
    nav: Nav,
    /// A message after a redirect here (e.g. a stale founder link), and whether it is an error.
    msg: String,
    msg_err: bool,
    matches: Vec<Match>,
    /// Founders with a score of 0, listed separately in name order (audit F7).
    rest: Vec<Match>,
    total: usize,
    n_facts: usize,
    q: String,
    stage_of: HashMap<String, String>,
    signals_of: HashMap<String, Vec<Signal>>,
    only_now: bool,
}

#[derive(Deserialize, Default)]
pub struct PeopleQuery {
    #[serde(default)]
    msg: String,
    #[serde(default)]
    err: String,
    #[serde(default)]
    q: String,
    #[serde(default)]
    now: String,
}

pub(crate) fn ranked(app: &App) -> (Vec<Match>, Profile, Vec<UserFact>) {
    let (p, facts) = {
        let s = app.store.lock().unwrap();
        (s.profile(), s.facts())
    };
    (rank(&app.pool, &p, &facts), p, facts)
}

pub async fn people(State(app): State<Shared>, Query(q): Query<PeopleQuery>) -> Response {
    let nav = nav(&app, "people").await;
    let (mut matches, _, facts) = ranked(&app);
    let total = matches.len();
    let needle = crate::text::norm(&q.q);
    if !needle.is_empty() {
        matches.retain(|m| {
            let hay = crate::text::norm(&format!("{} {} {} {} {}", m.founder.name, m.company.name, m.company.sector, m.company.hq_city, m.company.one_liner));
            hay.contains(&needle)
        });
    }
    let signals_of: HashMap<String, Vec<Signal>> =
        app.pool.companies.iter().map(|c| (c.company_id.clone(), signals(&app.pool, &c.company_id))).collect();
    let only_now = q.now == "1";
    if only_now {
        matches.retain(|m| signals_of.get(&m.company.company_id).map(|v| !v.is_empty()).unwrap_or(false));
    }
    let stage_of = app.store.lock().unwrap().outreach_all().into_iter().map(|o| (o.founder_id, o.stage)).collect();
    let (matches, mut rest): (Vec<Match>, Vec<Match>) = matches.into_iter().partition(|m| m.score_pct() > 0);
    rest.sort_by(|a, b| a.founder.name.cmp(&b.founder.name));
    page(PeoplePage { nav, msg: q.msg.chars().take(300).collect(), msg_err: q.err == "1", matches, rest, total, n_facts: facts.len(), q: q.q, stage_of, signals_of, only_now })
}

// ---------- Screen 3: profile ----------

pub struct Cited {
    pub label: &'static str,
    pub value: String,
    pub cite: usize,
}

impl Cited {
    pub fn has_cite(&self) -> bool {
        self.cite > 0
    }
}

#[derive(Default)]
pub struct Sources {
    pub urls: Vec<String>,
}

impl Sources {
    /// 1-based footnote number for a URL; 0 when there is no URL.
    pub fn cite(&mut self, url: &str) -> usize {
        let url = url.trim();
        if url.is_empty() {
            return 0;
        }
        if let Some(i) = self.urls.iter().position(|u| u == url) {
            return i + 1;
        }
        self.urls.push(url.to_string());
        self.urls.len()
    }
}

#[derive(Template)]
#[template(path = "profile.html")]
struct ProfileView {
    m: Match,
    rank: usize,
    total: usize,
    shared_rows: Vec<(crate::rank::Shared, Cited)>,
    founder_rows: Vec<Cited>,
    company_rows: Vec<Cited>,
    one_liner_cite: Cited,
    sources: Vec<String>,
    email: Option<EmailCandidate>,
    email_cite: Cited,
    has_draft: bool,
    why_now: Vec<Signal>,
    pro: bool,
    /// "Outreach so far" (lane A); empty when the founder was never drafted.
    timeline: Vec<crate::board::Step>,
}

/// A stale founder link opened as a page (not an htmx swap) goes back to People with an error,
/// instead of a bare one-line fragment (edge test, 2026-12-07).
fn no_such_founder(headers: &axum::http::HeaderMap) -> Response {
    if headers.contains_key("hx-request") {
        err("No such founder.")
    } else {
        Redirect::to("/people?err=1&msg=That+founder+is+not+in+the+list+any+more.").into_response()
    }
}

pub async fn profile(State(app): State<Shared>, headers: axum::http::HeaderMap, Path(id): Path<String>) -> Response {
    let (matches, _, _) = ranked(&app);
    let total = matches.len();
    let Some((i, m)) = matches.into_iter().enumerate().find(|(_, m)| m.founder.founder_id == id) else {
        return no_such_founder(&headers);
    };
    // Opened as a page (a shared or bookmarked link), not an htmx swap: show the full People page
    // with this profile open, instead of a bare fragment.
    if !headers.contains_key("hx-request") {
        return Redirect::to(&format!("/people?open={}", mail::urlencode(&id))).into_response();
    }
    let id_company = m.company.company_id.clone();
    let mut src = Sources::default();
    let shared_rows = m
        .shared
        .iter()
        .map(|s| (s.clone(), Cited { label: "", value: s.value.clone(), cite: src.cite(&s.source_url) }))
        .collect();
    let founder_facts: Vec<Fact> = app.pool.founder_facts(&id).cloned().collect();
    let founder_rows = founder_facts
        .iter()
        .map(|f| Cited { label: label(&f.fact_type), value: f.value.clone(), cite: src.cite(&f.source_url) })
        .collect();
    let one_liner_cite = Cited { label: "", value: String::new(), cite: src.cite(&m.company.source_url) };
    let company_facts: Vec<Fact> = app.pool.company_facts(&m.company.company_id).cloned().collect();
    let fact_cite = |t: &str, src: &mut Sources| {
        company_facts.iter().find(|f| f.fact_type == t).map(|f| src.cite(&f.source_url)).unwrap_or(0)
    };
    let mut company_rows = Vec::new();
    for (t, l, v) in [
        ("sector", "Sector", m.company.sector.clone()),
        ("stage", "Stage", m.company.stage.clone()),
        ("founded_year", "Founded", m.company.founded_year.clone()),
        ("city", "City", m.company.hq_city.clone()),
    ] {
        if !v.is_empty() {
            let c = fact_cite(t, &mut src);
            company_rows.push(Cited { label: l, value: v, cite: c });
        }
    }
    for f in &company_facts {
        if !["sector", "stage", "founded_year", "city"].contains(&f.fact_type.as_str()) {
            company_rows.push(Cited { label: label(&f.fact_type), value: f.value.clone(), cite: src.cite(&f.source_url) });
        }
    }
    let email = app.pool.best_email(&id).cloned();
    let email_cite = Cited { label: "", value: String::new(), cite: email.as_ref().map(|e| src.cite(&e.evidence_url)).unwrap_or(0) };
    let has_draft = app.store.lock().unwrap().draft(&id).is_some();
    let (events, outreach) = {
        let s = app.store.lock().unwrap();
        (s.events(&id), s.outreach(&id))
    };
    let timeline = match &outreach {
        Some(o) => crate::board::timeline(&events, &o.stage, &o.follow_up),
        None => crate::board::timeline(&events, "", ""),
    };
    let pro = is_pro(&app);
    page(ProfileView {
        m,
        rank: i + 1,
        total,
        shared_rows,
        founder_rows,
        company_rows,
        one_liner_cite,
        sources: src.urls,
        email,
        email_cite,
        has_draft,
        why_now: signals(&app.pool, &id_company),
        pro,
        timeline,
    })
}

// ---------- Screen 4: review and send ----------

pub struct QueueItem {
    pub founder_id: String,
    pub name: String,
    pub company: String,
    pub stage: String,
    pub flagged: usize,
}

pub struct DraftView {
    pub d: Draft,
    pub founder_name: String,
    pub company: String,
    pub to: String,
    pub to_status: String,
    pub sends_to: String,
    pub flagged: usize,
    pub stage: String,
    /// The stored CV file's name (empty when none) and size in KB, and whether this draft attaches it.
    pub cv_name: String,
    pub cv_kb: i64,
    pub attach: bool,
    /// Display-only reminders before sending; they never block Send.
    pub checks: Vec<String>,
    /// Short subject lines from the same facts; clicking one fills the subject field.
    pub subject_options: Vec<String>,
    /// Length meter, display only: words in the body, question marks, words in the subject.
    pub words: usize,
    pub questions: usize,
    pub subject_words: usize,
    /// Sentences that make a checkable claim (greetings and sign-offs excluded), and how many are backed.
    pub checkable: usize,
    pub backed: usize,
    /// Earlier texts of this draft, newest first, each with a Restore button.
    pub versions: Vec<VersionRow>,
    /// Fact-check rows with numbered citations, and the cited URLs in number order (each once).
    pub claim_rows: Vec<draft::ClaimRow>,
    pub sources: Vec<String>,
    /// Shared facts (you and this founder) the draft uses, split into rare and common, and the
    /// pool size. `depth_known` is false when the founder is not in the ranked pool.
    pub depth_known: bool,
    pub shared_used: usize,
    pub shared_rare: usize,
    pub shared_common: usize,
    /// How many facts you and this founder share at all (the draft may use fewer).
    pub shared_total: usize,
    pub pool_size: usize,
    /// wa.me link with the saved draft as text and no phone number.
    pub whatsapp: String,
    /// Sentence comparison with the text a model rewrite replaced. Set only on the response to a
    /// model rewrite (generate), never on a page load, so it shows once, right after the rewrite.
    pub rewrite: Option<RewriteView>,
}

/// One sentence of the rewrite comparison. `n` is its number in the list; `k` numbers the changes
/// (the form field `s{k}`). Unchanged rows have `same` and only `new`; a change has one or both sides.
pub struct RewriteRow {
    pub n: usize,
    pub k: usize,
    pub same: bool,
    pub old: String,
    pub new: String,
}

/// The rewrite comparison: the rows, and both full texts, posted back as hidden fields so the mix
/// can be rebuilt from the same alignment (the new text must still be the stored draft).
pub struct RewriteView {
    pub rows: Vec<RewriteRow>,
    pub subject_changed: bool,
    pub old_subject: String,
    pub old_body: String,
    pub new_subject: String,
    pub new_body: String,
}

/// The comparison between the replaced text and the rewrite, or None when nothing differs.
pub fn rewrite_view(old_subject: &str, old_body: &str, d: &Draft) -> Option<RewriteView> {
    let subject_changed = old_subject.trim() != d.subject.trim();
    let mut rows = Vec::new();
    if let Some((o, n, steps)) = draft::compare(old_body, &d.body) {
        let mut k = 0;
        for (i, st) in steps.iter().enumerate() {
            let text = |p: Option<&(String, String)>| p.map(|x| x.0.clone()).unwrap_or_default();
            rows.push(match *st {
                draft::Step::Same(_, j) => RewriteRow { n: i + 1, k: 0, same: true, old: String::new(), new: n[j].0.clone() },
                draft::Step::Change(a, b) => {
                    k += 1;
                    RewriteRow { n: i + 1, k: k - 1, same: false, old: text(a.map(|a| &o[a])), new: text(b.map(|b| &n[b])) }
                }
            });
        }
    }
    if !subject_changed && rows.is_empty() {
        return None;
    }
    Some(RewriteView {
        rows,
        subject_changed,
        old_subject: old_subject.to_string(),
        old_body: old_body.to_string(),
        new_subject: d.subject.clone(),
        new_body: d.body.clone(),
    })
}

/// Plain-words reminders for one draft: an unfilled name, a repeat send, a co-founder already
/// contacted, then deliverability reminders (draft::deliverability). Built only from stored data.
/// `contacted` is (founder_id, stage, updated_at); `own` is the user's own fact text, so an
/// acronym they wrote (and the pool's, e.g. BITS) is not called shouting.
pub fn presend_checks(d: &Draft, company_id: &str, pool: &Pool, contacted: &[(String, String, String)], own: &[String]) -> Vec<String> {
    let (body, founder_id) = (d.body.as_str(), d.founder_id.as_str());
    let mut out = Vec::new();
    if body.contains("[your name]") {
        out.push("The sign-off still says [your name]. Add your name on Background, or edit it here.".to_string());
    }
    let reached = |stage: &str| matches!(stage, "Sent" | "Replied" | "Call booked" | "Closed");
    if let Some((_, stage, when)) = contacted.iter().find(|(id, st, _)| id == founder_id && reached(st)) {
        let day = when.get(..10).unwrap_or(when);
        out.push(format!("Already marked {stage} ({day}). Sending again sends another email."));
    }
    for (id, stage, _) in contacted.iter().filter(|(id, st, _)| id != founder_id && reached(st)) {
        if let Some(f) = pool.founder(id).filter(|f| !company_id.is_empty() && f.company_id == company_id) {
            out.push(format!("You already contacted {}, at the same company ({stage}). Founders compare notes, so say why you're writing to both.", f.name));
        }
    }
    let first_email = !d.mode.starts_with("follow-up") && !contacted.iter().any(|(id, st, _)| id == founder_id && reached(st));
    let mut known: Vec<&str> = own.iter().map(String::as_str).collect();
    known.extend(pool.facts.iter().map(|f| f.value.as_str()));
    known.extend(pool.companies.iter().flat_map(|c| [c.name.as_str(), c.one_liner.as_str(), c.sector.as_str()]));
    known.extend(pool.founders.iter().map(|f| f.name.as_str()));
    out.extend(draft::deliverability(&d.subject, body, first_email, &known.join(" ")));
    out
}

#[derive(Template)]
#[template(path = "review.html")]
struct ReviewPage {
    nav: Nav,
    queue: Vec<QueueItem>,
    current: Option<DraftView>,
    smtp_ready: bool,
    limit_note: String,
}

#[derive(Template)]
#[template(path = "draft.html")]
struct DraftPartial {
    v: DraftView,
    model_ok: bool,
    pro_plan: bool,
    smtp_ready: bool,
    demo_mode: bool,
    note: String,
    /// The note reports a problem (shown like every other error).
    note_err: bool,
}

/// One line in the Versions list.
pub struct VersionRow {
    pub id: i64,
    /// "Template", "Your edit", "Model" or "Follow-up", from the version's mode.
    pub kind: &'static str,
    /// Stored UTC time ("14:02 UTC", with the date when not today) and its ISO form for the browser.
    pub at: String,
    pub iso: String,
    /// The newest version with the same subject and body as the draft shown.
    pub current: bool,
}

fn version_kind(mode: &str) -> &'static str {
    if mode.contains("edited") {
        "Your edit"
    } else if mode.starts_with("model") {
        "Model"
    } else if mode.starts_with("follow-up") {
        "Follow-up"
    } else {
        "Template"
    }
}

/// "2026-12-07 14:02 UTC" -> ("14:02 UTC" today, else the full text; "2026-12-07T14:02Z").
fn version_time(at: &str) -> (String, String) {
    match at.strip_suffix(" UTC").filter(|t| t.len() == 16 && t.is_ascii()) {
        Some(t) => {
            let shown = if t[..10] == crate::store::today() { format!("{} UTC", &t[11..]) } else { at.to_string() };
            (shown, format!("{}T{}Z", &t[..10], &t[11..]))
        }
        None => (at.to_string(), String::new()),
    }
}

fn version_rows(versions: Vec<DraftVersion>, d: &Draft) -> Vec<VersionRow> {
    let mut seen_current = false;
    versions
        .into_iter()
        .map(|ver| {
            let current = !seen_current && ver.subject == d.subject && ver.body == d.body;
            seen_current |= current;
            let (at, iso) = version_time(&ver.created_at);
            VersionRow { id: ver.id, kind: version_kind(&ver.mode), at, iso, current }
        })
        .collect()
}

fn draft_view(app: &App, d: Draft) -> DraftView {
    let f = app.pool.founder(&d.founder_id);
    let c = f.and_then(|f| app.pool.company(&f.company_id));
    let email = app.pool.best_email(&d.founder_id);
    let (store_email, stage, cv, attach, contacted, versions) = {
        let s = app.store.lock().unwrap();
        let contacted: Vec<(String, String, String)> =
            s.outreach_all().into_iter().map(|o| (o.founder_id, o.stage, o.updated_at)).collect();
        (s.profile().email, s.outreach(&d.founder_id).map(|o| o.stage).unwrap_or_default(), s.cv_file_meta(), s.attach_cv(&d.founder_id), contacted, s.versions(&d.founder_id))
    };
    let versions = version_rows(versions, &d);
    // ranked() takes its own short store lock; nothing is held here.
    let (matches, profile, user_facts) = ranked(app);
    let m = matches.into_iter().find(|m| m.founder.founder_id == d.founder_id);
    let subject_options = m.as_ref().map(|m| draft::subject_options(m, &d.subject)).unwrap_or_default();
    let depth = m.as_ref().map(|m| draft::shared_used(m, &d.subject, &d.body));
    let shared_total = m.as_ref().map(|m| m.shared.len()).unwrap_or(0);
    let (claim_rows, sources) = draft::cite_rows(&d.claims);
    let whatsapp = draft::whatsapp_href(&d.subject, &d.body);
    let own: Vec<String> = user_facts.into_iter().map(|f| f.value).chain([profile.headline, profile.name]).collect();
    let (words, questions, subject_words) =
        (d.body.split_whitespace().count(), d.body.matches('?').count(), d.subject.split_whitespace().count());
    let checkable = d.claims.iter().filter(|c| !(c.supported && c.basis.is_empty())).count();
    let backed = d.claims.iter().filter(|c| c.supported && !c.basis.is_empty()).count();
    let checks = presend_checks(&d, f.map(|f| f.company_id.as_str()).unwrap_or(""), &app.pool, &contacted, &own);
    let (cv_name, cv_kb) = cv.map(|m| (m.filename, kb(m.size))).unwrap_or_default();
    let to = email.map(|e| e.address.clone()).unwrap_or_default();
    let flagged = d.claims.iter().filter(|c| !c.supported).count();
    DraftView {
        founder_name: f.map(|f| f.name.clone()).unwrap_or_default(),
        company: c.map(|c| c.name.clone()).unwrap_or_default(),
        to_status: email
            .map(|e| email_note(&e.method, &e.smtp_status, &e.address))
            .unwrap_or_else(|| "No address found.".into()),
        // Same rule as send(): in demo mode a connected Gmail sends only to itself.
        sends_to: {
            let g = crate::google::status(app);
            if app.mailer.demo_mode && g.connected() { g.connected_email } else { app.mailer.resolve(&to, &store_email) }
        },
        to,
        flagged,
        stage,
        cv_name,
        cv_kb,
        attach,
        checks,
        subject_options,
        words,
        questions,
        subject_words,
        checkable,
        backed,
        d,
        versions,
        claim_rows,
        sources,
        depth_known: depth.is_some(),
        shared_used: depth.map(|x| x.0).unwrap_or(0),
        shared_rare: depth.map(|x| x.1).unwrap_or(0),
        shared_common: depth.map(|x| x.0 - x.1).unwrap_or(0),
        shared_total,
        pool_size: app.pool.n_founders(),
        whatsapp,
        rewrite: None,
    }
}

#[derive(Deserialize, Default)]
pub struct ReviewQuery {
    #[serde(default)]
    f: String,
    #[serde(default)]
    limit: String,
}

pub async fn review(State(app): State<Shared>, Query(q): Query<ReviewQuery>) -> Response {
    let nav = nav(&app, "review").await;
    let drafts = app.store.lock().unwrap().drafts();
    let queue: Vec<QueueItem> = drafts
        .iter()
        .map(|d| {
            let f = app.pool.founder(&d.founder_id);
            QueueItem {
                founder_id: d.founder_id.clone(),
                name: f.map(|f| f.name.clone()).unwrap_or_else(|| d.founder_id.clone()),
                company: f.and_then(|f| app.pool.company(&f.company_id)).map(|c| c.name.clone()).unwrap_or_default(),
                stage: app.store.lock().unwrap().outreach(&d.founder_id).map(|o| o.stage).unwrap_or_default(),
                flagged: d.claims.iter().filter(|c| !c.supported).count(),
            }
        })
        .collect();
    let pick = drafts.iter().find(|d| d.founder_id == q.f).or(drafts.first()).cloned();
    let current = pick.map(|d| draft_view(&app, d));
    let limit_note = if q.limit == "1" {
        format!("You reached your {} free drafts for this month, so some selected founders were not drafted. A week pass is \u{20b9}79 (\u{20b9}39 for students). <a href=\"/plan\">See plans</a>", draft_limit(&app))
    } else {
        String::new()
    };
    page(ReviewPage { nav, queue, current, smtp_ready: crate::google::can_send(&app), limit_note })
}

#[derive(Deserialize)]
pub struct GenForm {
    #[serde(default)]
    mode: String,
    /// The editor's current text, kept in Versions before the draft is replaced.
    #[serde(default)]
    subject: Option<String>,
    #[serde(default)]
    body: Option<String>,
}

/// Why a draft could not be written.
enum NoDraft {
    Unknown,
    Limit,
    ProOnly,
}

impl NoDraft {
    fn message(&self) -> String {
        match self {
            NoDraft::Unknown => "No such founder.".into(),
            NoDraft::Limit => "You have used this month's free drafts. A pass has no cap: \u{20b9}79 a week, \u{20b9}39 for students. <a href=\"/plan\">See plans</a>".to_string(),
            NoDraft::ProOnly => PRO_ONLY.into(),
        }
    }
}

fn check_quota(app: &App) -> Result<(), NoDraft> {
    // Read the limit first: a lock guard in the condition lives to its end, and draft_limit locks too (deadlock).
    let limit = draft_limit(app);
    let used = app.store.lock().unwrap().drafts_this_month();
    if !is_pro(app) && used >= limit {
        return Err(NoDraft::Limit);
    }
    Ok(())
}

async fn generate_one(app: &App, founder_id: &str, use_model: bool) -> Result<Draft, NoDraft> {
    if use_model && !is_pro(app) {
        return Err(NoDraft::ProOnly);
    }
    // Rewriting or starting over on a founder who already has a draft is not a new draft:
    // only the first draft per founder counts toward the free cap (research review, 2026-12-07).
    let is_new = app.store.lock().unwrap().draft(founder_id).is_none();
    if is_new {
        check_quota(app)?;
    }
    let (matches, p, facts) = ranked(app);
    let m = matches.into_iter().find(|m| m.founder.founder_id == founder_id).ok_or(NoDraft::Unknown)?;
    let d = if use_model && app.llm.available().await {
        draft::with_model(&m, &p, &facts, &app.pool, &app.llm).await
    } else {
        let (s, b) = draft::template(&m, &p, &app.pool);
        draft::build(&m, &p, &facts, &app.pool, s, b, "template")
    };
    {
        let s = app.store.lock().unwrap();
        let _ = s.save_draft(&d);
        if is_new {
            let _ = s.count_draft();
        }
    }
    app.store.lock().unwrap().draft(founder_id).ok_or(NoDraft::Unknown)
}

/// Unsaved text from the editor goes to Versions before the draft is replaced (rewrite, start over,
/// restore), so it is never lost. Nothing happens when it equals the stored draft or is blank.
/// Longest subject and body a draft may have. A cold email is a few hundred characters; the caps
/// keep one request from pinning the server or filling a hosted space's memory (security review).
pub const MAX_SUBJECT: usize = 300;
pub const MAX_BODY: usize = 5_000;
pub const TOO_LONG: &str = "That email is too long for Sanjog (subject up to 300 characters, message up to 5,000). Cold emails work best short; trim it and save again.";

pub fn too_long(subject: &str, body: &str) -> bool {
    subject.chars().count() > MAX_SUBJECT || body.chars().count() > MAX_BODY
}

fn keep_unsaved(app: &App, id: &str, subject: Option<String>, body: Option<String>) {
    if too_long(subject.as_deref().unwrap_or(""), body.as_deref().unwrap_or("")) {
        return;
    }
    let stored = app.store.lock().unwrap().draft(id);
    if let (Some(stored), Some(subject), Some(body)) = (stored, subject, body) {
        if !subject.trim().is_empty() && !body.trim().is_empty() && (subject != stored.subject || body != stored.body) {
            let mode = if stored.mode.contains("edited") { stored.mode } else { format!("{}, edited", stored.mode) };
            let edit = Draft { founder_id: id.to_string(), subject, body, claims: Vec::new(), mode, updated_at: String::new() };
            let _ = app.store.lock().unwrap().save_version(&edit);
        }
    }
}

pub async fn generate(State(app): State<Shared>, Path(id): Path<String>, Form(g): Form<GenForm>) -> Response {
    // The text a model rewrite replaces: the editor's text when it came with the request (what the
    // user saw), else the stored draft. Shown beside the rewrite; it is also kept in Versions.
    let before = match (&g.subject, &g.body) {
        (Some(s), Some(b)) if !s.trim().is_empty() && !b.trim().is_empty() && !too_long(s, b) => Some((s.clone(), b.clone())),
        _ => app.store.lock().unwrap().draft(&id).map(|d| (d.subject, d.body)),
    };
    keep_unsaved(&app, &id, g.subject, g.body);
    let (d, note, note_err) = match generate_one(&app, &id, g.mode == "model").await {
        Ok(d) => (d, String::new(), false),
        Err(e) => match app.store.lock().unwrap().draft(&id) {
            Some(existing) => (existing, e.message(), true),
            // 200 so htmx swaps it in where the draft would go; the message is a trusted constant.
            None => return (StatusCode::OK, Html(format!("<p class=\"error\" role=\"alert\">{WARN_ICON}<span>{}</span></p>", e.message()))).into_response(),
        },
    };
    // Only a draft the model actually wrote gets the comparison (not its template fallback).
    let rewrite = match &before {
        Some((s, b)) if g.mode == "model" && !note_err && d.mode.starts_with("model") => rewrite_view(s, b, &d),
        _ => None,
    };
    let mut v = draft_view(&app, d);
    v.rewrite = rewrite;
    page(DraftPartial {
            v,
            model_ok: app.llm.available().await, pro_plan: is_pro(&app), smtp_ready: crate::google::can_send(&app), demo_mode: app.mailer.demo_mode, note, note_err })
}

pub async fn bulk_draft(State(app): State<Shared>, body: String) -> Response {
    let ids: Vec<String> = body
        .split('&')
        .filter_map(|kv| kv.strip_prefix("f="))
        .map(|v| percent_decode(v))
        .collect();
    if ids.is_empty() {
        return Redirect::to("/people").into_response();
    }
    let mut stopped = false;
    for id in &ids {
        // Never overwrite a draft the user may have edited; template drafts keep bulk fast,
        // and the model can rewrite any one of them on the review screen.
        let exists = app.store.lock().unwrap().draft(id).is_some();
        if !exists {
            if let Err(NoDraft::Limit) = generate_one(&app, id, false).await {
                stopped = true;
                break;
            }
        }
    }
    let first = ids.iter().find(|id| app.store.lock().unwrap().draft(id).is_some()).cloned();
    match (first, stopped) {
        (Some(f), false) => Redirect::to(&format!("/review?f={}", mail::urlencode(&f))).into_response(),
        (Some(f), true) => Redirect::to(&format!("/review?f={}&limit=1", mail::urlencode(&f))).into_response(),
        (None, _) => Redirect::to("/plan?limit=1").into_response(),
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                // get() rather than slicing: a multibyte char after '%' must not panic (bug hunt).
                if let Some(Ok(v)) = s.get(i + 1..i + 3).map(|h| u8::from_str_radix(h, 16)) {
                    out.push(v);
                    i += 2;
                } else {
                    out.push(b'%');
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Deserialize)]
pub struct SaveForm {
    subject: String,
    body: String,
}

pub async fn save_draft(State(app): State<Shared>, Path(id): Path<String>, Form(f): Form<SaveForm>) -> Response {
    save_text(&app, &id, f.subject, f.body, "Saved and re-checked.").await
}

/// The one save path (Save and check, Apply choices): checks the text, re-runs the fact check,
/// stores it as "<mode>, edited" and returns the draft with `note`.
async fn save_text(app: &App, id: &str, subject: String, body: String, note: &str) -> Response {
    if subject.trim().is_empty() || body.trim().is_empty() {
        return err("Write a subject and a message first.");
    }
    if too_long(&subject, &body) {
        return err(TOO_LONG);
    }
    let (matches, p, facts) = ranked(app);
    let Some(m) = matches.into_iter().find(|m| m.founder.founder_id == id) else { return err("No such founder.") };
    let mode = app.store.lock().unwrap().draft(id).map(|d| d.mode).unwrap_or_else(|| "edited".into());
    let mode = if mode.contains("edited") { mode } else { format!("{mode}, edited") };
    let d = draft::build(&m, &p, &facts, &app.pool, subject, body, &mode);
    let _ = app.store.lock().unwrap().save_draft(&d);
    let d = app.store.lock().unwrap().draft(id).unwrap_or(d);
    let v = draft_view(app, d);
    page(DraftPartial {
            v,
            model_ok: app.llm.available().await, pro_plan: is_pro(app), smtp_ready: crate::google::can_send(app), demo_mode: app.mailer.demo_mode, note: note.into(), note_err: false })
}

pub const REWRITE_STALE: &str = "This draft changed after the rewrite, so these choices no longer line up with it. Nothing was changed; your text is in Versions.";

/// Apply the per-sentence choices from the rewrite comparison (or keep the whole rewrite). The
/// mix is rebuilt from the posted old and new texts with the same alignment the comparison used,
/// and saved through the normal save path, so the fact check runs on it.
pub async fn mix_rewrite(State(app): State<Shared>, Path(id): Path<String>, Form(f): Form<Vec<(String, String)>>) -> Response {
    let field = |k: &str| f.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let get = |k: &str| field(k).unwrap_or_default();
    let (old_subject, old_body, new_subject, new_body) = (get("old_subject"), get("old_body"), get("new_subject"), get("new_body"));
    if old_body.trim().is_empty() || new_body.trim().is_empty() {
        return err("That comparison is not available. Your draft is unchanged.");
    }
    if too_long(&old_subject, &old_body) || too_long(&new_subject, &new_body) {
        return err(TOO_LONG);
    }
    keep_unsaved(&app, &id, field("subject"), field("body"));
    let Some(stored) = app.store.lock().unwrap().draft(&id) else { return err("No such draft.") };
    // Browsers may send line ends as CRLF; the stored text and the posted copy are compared without them.
    let same = |a: &str, b: &str| a.replace("\r\n", "\n") == b.replace("\r\n", "\n");
    if !same(&stored.subject, &new_subject) || !same(&stored.body, &new_body) {
        return err(REWRITE_STALE);
    }
    let old_pick = |k: &str| field(k).as_deref() == Some("old");
    let any_old = f.iter().any(|(n, v)| (n == "pick_subject" || n.starts_with('s') && n[1..].parse::<usize>().is_ok()) && v == "old");
    if get("act") == "keep" || !any_old {
        let v = draft_view(&app, stored);
        return page(DraftPartial {
            v,
            model_ok: app.llm.available().await, pro_plan: is_pro(&app), smtp_ready: crate::google::can_send(&app), demo_mode: app.mailer.demo_mode, note: "Kept the whole rewrite. Your earlier text is in Versions.".into(), note_err: false });
    }
    let subject = if old_pick("pick_subject") { old_subject } else { stored.subject.clone() };
    let body = match draft::compare(&old_body, &stored.body) {
        Some((o, n, steps)) => draft::mix(&o, &n, &steps, |k| old_pick(&format!("s{k}"))),
        None => stored.body.clone(),
    };
    save_text(&app, &id, subject, body, "Applied your choices and re-checked.").await
}

/// Put an earlier version back. It is rebuilt like a save, so the fact check runs on it again.
/// The body may carry the editor's unsaved subject and body; it is read raw (like bulk_draft) so a
/// POST with no form body still works.
pub async fn restore_draft(State(app): State<Shared>, Path((id, vid)): Path<(String, String)>, form: String) -> Response {
    let ver = vid.parse::<i64>().ok().and_then(|n| app.store.lock().unwrap().version(n));
    let Some(ver) = ver.filter(|v| v.founder_id == id) else { return err("That version is not available.") };
    let field = |k: &str| form.split('&').find_map(|kv| kv.strip_prefix(k).and_then(|v| v.strip_prefix('='))).map(percent_decode);
    keep_unsaved(&app, &id, field("subject"), field("body"));
    let (matches, p, facts) = ranked(&app);
    let Some(m) = matches.into_iter().find(|m| m.founder.founder_id == id) else { return err("No such founder.") };
    let (at, iso) = version_time(&ver.created_at);
    let d = draft::build(&m, &p, &facts, &app.pool, ver.subject, ver.body, &ver.mode);
    let _ = app.store.lock().unwrap().save_draft(&d);
    let d = app.store.lock().unwrap().draft(&id).unwrap_or(d);
    let v = draft_view(&app, d);
    let note = format!(
        "Restored the version from <time datetime=\"{}\" data-utc>{}</time>. The fact check ran again.",
        askama_escape(&iso),
        askama_escape(&at)
    );
    page(DraftPartial {
            v,
            model_ok: app.llm.available().await, pro_plan: is_pro(&app), smtp_ready: crate::google::can_send(&app), demo_mode: app.mailer.demo_mode, note, note_err: false })
}

#[derive(Deserialize)]
pub struct SendForm {
    #[serde(default)]
    confirm_flagged: Option<String>,
    /// The editor's current text, so unsaved edits are what gets sent (audit F1).
    #[serde(default)]
    subject: Option<String>,
    #[serde(default)]
    body: Option<String>,
}

/// After a mail-app send (no SMTP here): mark the founder Sent from the review screen, keeping the
/// note and any follow-up date (audit F26). Returns one status line that replaces the button.
pub async fn mark_sent(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let due = {
        let s = app.store.lock().unwrap();
        if s.draft(&id).is_none() {
            return err("Save a draft first.");
        }
        let _ = s.set_stage(&id, "Sent");
        s.outreach(&id).map(|o| o.follow_up).unwrap_or_default()
    };
    let tail = if due.is_empty() { String::new() } else { format!(" Follow-up due {}.", askama_escape(&due)) };
    Html(format!("<span class=\"caption-1\" role=\"status\">Marked as Sent.{tail}</span>")).into_response()
}

pub async fn send(State(app): State<Shared>, Path(id): Path<String>, Form(f): Form<SendForm>) -> Response {
    let Some(stored) = app.store.lock().unwrap().draft(&id) else { return err("Save a draft first.") };
    let empty = |o: &Option<String>, stored: &str| o.as_deref().unwrap_or(stored).trim().is_empty();
    if empty(&f.subject, &stored.subject) || empty(&f.body, &stored.body) {
        return err("Write a subject and a message first.");
    }
    if too_long(f.subject.as_deref().unwrap_or(""), f.body.as_deref().unwrap_or("")) {
        return err(TOO_LONG);
    }
    if let (Some(subject), Some(body)) = (f.subject.clone(), f.body.clone()) {
        if subject != stored.subject || body != stored.body {
            let (matches, p, facts) = ranked(&app);
            if let Some(m) = matches.into_iter().find(|m| m.founder.founder_id == id) {
                let mode = if stored.mode.contains("edited") { stored.mode.clone() } else { format!("{}, edited", stored.mode) };
                let d = draft::build(&m, &p, &facts, &app.pool, subject, body, &mode);
                let _ = app.store.lock().unwrap().save_draft(&d);
            }
        }
    }
    let Some(d) = app.store.lock().unwrap().draft(&id) else { return err("Save a draft first.") };
    let v = draft_view(&app, d.clone());
    if v.flagged > 0 && f.confirm_flagged.is_none() {
        return page(DraftPartial {
            v,
            model_ok: app.llm.available().await, pro_plan: is_pro(&app),
            smtp_ready: crate::google::can_send(&app),
            demo_mode: app.mailer.demo_mode,
            note: "Some sentences are not backed by a stored fact. Edit them, or tick the box to confirm they are true.".into(),
            note_err: true,
        });
    }
    let (profile_email, attachment) = {
        let s = app.store.lock().unwrap();
        (s.profile().email, if v.attach { s.cv_file() } else { None })
    };
    let attached = attachment.as_ref().map(|(name, _, _)| askama_escape(name));
    // A connected Google account sends through Gmail, with the same demo-mode guard as SMTP.
    let google = crate::google::status(&app);
    let gmail = google.connected();
    let result = if gmail {
        // Demo mode through Gmail sends only to the connected account itself, never to the
        // profile email: that is free text a cross-site form could have changed (security review).
        let to = if app.mailer.demo_mode { google.connected_email.clone() } else { v.to.clone() };
        let subject = if app.mailer.demo_mode { format!("[TEST, would go to {}] {}", v.founder_name, d.subject) } else { d.subject.clone() };
        if to.is_empty() {
            Err(anyhow::anyhow!("No address to send the test to. Add your email on the Background screen."))
        } else {
            crate::google::send_gmail(&app, &to, &subject, &d.body, attachment).await.map(|_| mail::Outcome::Sent { to })
        }
    } else {
        app.mailer.send(&v.to, &profile_email, &v.founder_name, &d.subject, &d.body, attachment).await
    };
    let via = if gmail { " through Gmail" } else { "" };
    let note_err = result.is_err();
    let note = match result {
        Ok(mail::Outcome::Sent { to }) => {
            let s = app.store.lock().unwrap();
            let _ = s.set_stage(&id, "Sent");
            let _ = s.log(&id, &format!("Test email sent to {to}{via}"));
            let to = askama_escape(&to);
            match &attached {
                Some(name) => format!("Sent a test copy to {to}{via} with your CV ({name}) attached. Marked as Sent."),
                None => format!("Sent a test copy to {to}{via}. Marked as Sent."),
            }
        }
        Ok(mail::Outcome::NotConfigured { compose_url }) => {
            let mut n = format!("SMTP is not set up on this server, so nothing was sent. <a href=\"{}\">Open it in your mail app</a> (addressed to you), then mark it Sent on the Track screen.", askama_escape(&compose_url));
            if let Some(name) = &attached {
                n.push_str(&format!(" A mail link cannot carry files, so attach {name} yourself."));
            }
            n
        }
        Err(e) => format!("Send failed: {}", askama_escape(&e.to_string())),
    };
    let d = app.store.lock().unwrap().draft(&id).unwrap_or(d);
    let v = draft_view(&app, d);
    page(DraftPartial {
            v,
            model_ok: app.llm.available().await, pro_plan: is_pro(&app), smtp_ready: crate::google::can_send(&app), demo_mode: app.mailer.demo_mode, note, note_err })
}

#[derive(Deserialize)]
pub struct AttachForm {
    #[serde(default)]
    attach: String,
}

/// POST /drafts/{id}/attach: choose whether this draft's send carries the stored CV file.
pub async fn set_attach(State(app): State<Shared>, Path(id): Path<String>, Form(f): Form<AttachForm>) -> Response {
    let on = f.attach == "on";
    let d = {
        let s = app.store.lock().unwrap();
        let Some(d) = s.draft(&id) else { return err("Save a draft first.") };
        let _ = s.set_attach(&id, on);
        d
    };
    let v = draft_view(&app, d);
    let note_err = v.cv_name.is_empty();
    let note = if v.cv_name.is_empty() { "No CV file stored yet." } else if on { "CV will be attached." } else { "CV will not be attached." };
    page(DraftPartial {
            v,
            model_ok: app.llm.available().await, pro_plan: is_pro(&app), smtp_ready: crate::google::can_send(&app), demo_mode: app.mailer.demo_mode, note: note.into(), note_err })
}

/// Pro: replace the draft with a short follow-up and open it in review.
pub async fn follow_up(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    if !is_pro(&app) {
        return Redirect::to(&format!("/plan?need=follow-up&next={}", mail::urlencode(&format!("/review?f={id}")))).into_response();
    }
    let (matches, p, facts) = ranked(&app);
    let Some(m) = matches.into_iter().find(|m| m.founder.founder_id == id) else { return err("No such founder.") };
    let prev = app.store.lock().unwrap().draft(&id).map(|d| d.subject).unwrap_or_default();
    let (subject, body) = draft::follow_up(&m, &p, &app.pool, &prev);
    let d = draft::build(&m, &p, &facts, &app.pool, subject, body, "follow-up template");
    {
        let s = app.store.lock().unwrap();
        let _ = s.save_draft(&d);
        let _ = s.count_draft();
        let _ = s.log(&id, "Follow-up drafted");
    }
    Redirect::to(&format!("/review?f={}", mail::urlencode(&id))).into_response()
}

// ---------- Call prep sheet (Pro) ----------

pub struct Question {
    pub text: String,
    pub why: String,
}

#[derive(Template)]
#[template(path = "prep.html")]
struct PrepPage {
    nav: Nav,
    m: Match,
    shared_rows: Vec<(crate::rank::Shared, Cited)>,
    why_now: Vec<(Signal, Cited)>,
    founder_rows: Vec<Cited>,
    company_rows: Vec<Cited>,
    pitch: String,
    questions: Vec<Question>,
    sources: Vec<String>,
    today: String,
}

/// Questions to ask on the call, each built from a stored fact (questions make no claims).
fn questions(app: &App, m: &Match) -> Vec<Question> {
    let mut q = Vec::new();
    let cf: Vec<_> = app.pool.company_facts(&m.company.company_id).collect();
    let ff: Vec<_> = app.pool.founder_facts(&m.founder.founder_id).collect();
    if let Some(h) = cf.iter().find(|f| f.fact_type == "hiring") {
        let n = crate::text::norm(&h.value);
        let what = if n.contains("open") || n.contains("roles") || n.contains("positions") { "the roles you have open".to_string() } else { format!("the {} roles", h.value) };
        q.push(Question { text: format!("What would someone in {what} own in their first three months?"), why: "They are hiring".into() });
    }
    if let Some(pc) = ff.iter().find(|f| f.fact_type == "past_company") {
        q.push(Question { text: format!("What from your time at {} shaped how you run {}?", pc.value, m.company.name), why: format!("{} worked at {}", first_name_of(&m.founder.name), pc.value) });
    }
    if let Some(y) = cf.iter().find(|f| f.fact_type == "founded_year") {
        q.push(Question { text: format!("What has changed most at {} since you started in {}?", m.company.name, y.value), why: format!("Founded {}", y.value) });
    }
    if let Some(s) = cf.iter().find(|f| f.fact_type == "stage") {
        q.push(Question { text: "What does the team need to get right before the next round?".into(), why: format!("Stage: {}", s.value) });
    }
    if !m.company.sector.is_empty() {
        q.push(Question { text: format!("Where do you think {} in India goes over the next two years?", m.company.sector), why: format!("Sector: {}", m.company.sector) });
    }
    if let Some(s) = m.skills_met.first() {
        q.push(Question { text: format!("Where does {s} come up in the work day to day?"), why: format!("You work with {s}") });
    }
    q.push(Question { text: "What does a great first month look like for someone joining now?".into(), why: "Always worth asking".into() });
    q.truncate(6);
    q
}

fn first_name_of(full: &str) -> &str {
    full.split_whitespace().next().unwrap_or(full)
}

pub async fn prep(State(app): State<Shared>, headers: axum::http::HeaderMap, Path(id): Path<String>) -> Response {
    if !is_pro(&app) {
        return Redirect::to(&format!("/plan?need=prep&next={}", mail::urlencode(&format!("/prep/{id}")))).into_response();
    }
    let nav = nav(&app, "people").await;
    let (matches, p, _) = ranked(&app);
    let Some(m) = matches.into_iter().find(|m| m.founder.founder_id == id) else { return no_such_founder(&headers) };
    let mut src = Sources::default();
    let shared_rows = m.shared.iter().map(|s| (s.clone(), Cited { label: "", value: s.value.clone(), cite: src.cite(&s.source_url) })).collect();
    let why_now = signals(&app.pool, &m.company.company_id)
        .into_iter()
        .map(|s| {
            let c = Cited { label: "", value: String::new(), cite: src.cite(&s.url) };
            (s, c)
        })
        .collect();
    let founder_rows = app
        .pool
        .founder_facts(&id)
        .map(|f| Cited { label: label(&f.fact_type), value: f.value.clone(), cite: src.cite(&f.source_url) })
        .collect();
    let mut company_rows = vec![];
    if !m.company.one_liner.is_empty() {
        company_rows.push(Cited { label: "What they do", value: m.company.one_liner.clone(), cite: src.cite(&m.company.source_url) });
    }
    for f in app.pool.company_facts(&m.company.company_id) {
        if f.fact_type != "hiring" && f.fact_type != "stage" {
            company_rows.push(Cited { label: label(&f.fact_type), value: f.value.clone(), cite: src.cite(&f.source_url) });
        }
    }
    let h = p.headline.trim().trim_end_matches('.');
    let mut pitch = if h.is_empty() { String::new() } else { format!("I am {h}") };
    if !m.skills_met.is_empty() {
        let skills = m.skills_met.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
        pitch = if pitch.is_empty() { format!("I work with {skills}") } else { format!("{pitch}; I work with {skills}") };
    }
    let questions = questions(&app, &m);
    let _ = app.store.lock().unwrap().log(&id, "Call prep sheet opened");
    page(PrepPage { nav, m, shared_rows, why_now, founder_rows, company_rows, pitch, questions, sources: src.urls, today: crate::store::today() })
}

// ---------- Plans ----------

#[derive(Template)]
#[template(path = "plan.html")]
struct PlanPage {
    nav: Nav,
    note: String,
    note_err: bool,
    /// Where the visitor came from (a prep sheet or a draft), to return to after a pass starts.
    next: String,
    passes: &'static [Pass],
    student: bool,
    email: String,
    invite_code: String,
    redeemed: String,
    bonus: i64,
}

#[derive(Deserialize, Default)]
pub struct PlanQuery {
    #[serde(default)]
    next: String,
    #[serde(default)]
    err: String,
    #[serde(default)]
    need: String,
    #[serde(default)]
    limit: String,
    #[serde(default)]
    msg: String,
}

pub async fn plan(State(app): State<Shared>, Query(q): Query<PlanQuery>) -> Response {
    let nav = nav(&app, "plan").await;
    let limit = draft_limit(&app);
    let note = match (q.need.as_str(), q.limit.as_str()) {
        ("follow-up", _) => "Follow-up drafts come with a pass.".to_string(),
        ("prep", _) => "Call prep sheets come with a pass.".to_string(),
        (_, "1") => format!("You have used the {limit} free drafts for this month."),
        _ => q.msg.clone(),
    };
    let (email, invite_code, redeemed, bonus) = {
        let s = app.store.lock().unwrap();
        (s.profile().email, s.invite_code(), s.redeemed_code(), s.bonus_drafts())
    };
    let note_err = q.err == "1" || q.limit == "1";
    let next = safe_next(&q.next);
    page(PlanPage { nav, note, note_err, next, passes: PASSES, student: is_student_email(&email), email, invite_code, redeemed, bonus })
}

#[derive(Deserialize)]
pub struct BuyForm {
    pass: String,
    #[serde(default)]
    next: String,
}

/// Where to go back to after a pass starts: only the call prep sheet or a draft in Review, as a
/// relative path, so it can never send anyone off-site (audit 2026-12-07d, UI-57).
pub fn safe_next(next: &str) -> String {
    let ok = (next.starts_with("/prep/") || next.starts_with("/review?f="))
        && !next.contains("//")
        && !next.contains('\\')
        && next.chars().all(|c| c.is_ascii_graphic());
    if ok { next.to_string() } else { String::new() }
}

/// Demo checkout: no money moves. Starts the pass locally and says so on the page.
pub async fn buy_pass(State(app): State<Shared>, Form(f): Form<BuyForm>) -> Response {
    let Some(p) = PASSES.iter().find(|p| p.kind == f.pass) else { return err("Unknown pass.") };
    let s = app.store.lock().unwrap();
    let price = if is_student_email(&s.profile().email) { p.student_price } else { p.price };
    let (msg, failed) = match s.start_pass(p.kind, p.days) {
        Ok(until) => (format!(
            "{} started, valid until {until}. In the real app this is a \u{20b9}{price} UPI payment; in this demo no money moved. It will not renew by itself.",
            p.name
        ), false),
        Err(e) => (format!("Could not start the pass: {e}"), true),
    };
    let next = safe_next(&f.next);
    if !failed && !next.is_empty() {
        return Redirect::to(&next).into_response();
    }
    Redirect::to(&format!("/plan?{}msg={}", if failed { "err=1&" } else { "" }, mail::urlencode(&msg))).into_response()
}

pub async fn end_pass(State(app): State<Shared>) -> Response {
    let _ = app.store.lock().unwrap().end_pass();
    Redirect::to("/plan?msg=Pass+ended.+You+are+on+Free.").into_response()
}

#[derive(Deserialize)]
pub struct RedeemForm {
    code: String,
}

pub async fn redeem(State(app): State<Shared>, Form(f): Form<RedeemForm>) -> Response {
    let code = f.code.trim().to_uppercase();
    let ok_shape = code.starts_with("SANJOG-") && code.len() == 12;
    let (msg, failed) = if !ok_shape {
        ("That does not look like an invite code (SANJOG- and 5 letters or digits).".to_string(), true)
    } else {
        match app.store.lock().unwrap().redeem(&code, INVITE_BONUS) {
            Ok(true) => (format!("Code accepted: {INVITE_BONUS} extra free drafts for you this month. (Demo: with no accounts here, the code's owner is not credited.)"), false),
            Ok(false) => ("You have already used an invite code, or this is your own code.".to_string(), true),
            Err(e) => (format!("Could not redeem: {e}"), true),
        }
    };
    Redirect::to(&format!("/plan?{}msg={}", if failed { "err=1&" } else { "" }, mail::urlencode(&msg))).into_response()
}

// ---------- Screen 5: track ----------

pub struct TrackRow {
    pub o: Outreach,
    pub name: String,
    pub company: String,
    pub last_event: String,
    /// Sent, not answered, and the follow-up date has come.
    pub due: bool,
    pub pro: bool,
    /// Oldest first, for the board card (lane A).
    pub timeline: Vec<crate::board::Step>,
}

#[derive(Template)]
#[template(path = "track.html")]
struct TrackPage {
    nav: Nav,
    rows: Vec<TrackRow>,
    counts: Vec<(&'static str, usize)>,
    stages: &'static [&'static str],
    due_count: usize,
}

#[derive(Template)]
#[template(path = "track_row.html")]
struct TrackRowPartial {
    r: TrackRow,
    stages: &'static [&'static str],
    saved: bool,
    /// Sent out of band so the stage counts stay true after a row save (audit F11).
    counts: Vec<(&'static str, usize)>,
}

fn track_row(app: &App, o: Outreach) -> TrackRow {
    let f = app.pool.founder(&o.founder_id);
    let events = app.store.lock().unwrap().events(&o.founder_id);
    let last_event = events.first().map(|(w, a)| format!("{w} ({a})")).unwrap_or_default();
    let timeline = crate::board::timeline(&events, &o.stage, &o.follow_up);
    let due = o.stage == "Sent" && !o.follow_up.is_empty() && o.follow_up.as_str() <= crate::store::today().as_str();
    TrackRow {
        name: f.map(|f| f.name.clone()).unwrap_or_else(|| o.founder_id.clone()),
        company: f.and_then(|f| app.pool.company(&f.company_id)).map(|c| c.name.clone()).unwrap_or_default(),
        last_event,
        due,
        pro: is_pro(app),
        timeline,
        o,
    }
}

pub async fn track(State(app): State<Shared>) -> Response {
    let nav = nav(&app, "track").await;
    let all = app.store.lock().unwrap().outreach_all();
    let counts = STAGES.iter().map(|s| (*s, all.iter().filter(|o| o.stage == *s).count())).collect();
    let mut rows: Vec<TrackRow> = all.into_iter().map(|o| track_row(&app, o)).collect();
    rows.sort_by_key(|r| !r.due); // due follow-ups first
    let due_count = rows.iter().filter(|r| r.due).count();
    page(TrackPage { nav, rows, counts, stages: STAGES, due_count })
}

#[derive(Deserialize)]
pub struct TrackForm {
    stage: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    follow_up: String,
}

pub async fn update_track(State(app): State<Shared>, Path(id): Path<String>, Form(f): Form<TrackForm>) -> Response {
    if !STAGES.contains(&f.stage.as_str()) {
        return err("Unknown stage.");
    }
    let fu = f.follow_up.trim();
    let is_date = fu.len() == 10
        && fu.char_indices().all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() })
        && matches!(fu[5..7].parse::<u32>(), Ok(1..=12))
        && matches!(fu[8..10].parse::<u32>(), Ok(1..=31));
    if !fu.is_empty() && !is_date {
        return err("Use a follow-up date like 2026-12-14, or leave it empty.");
    }
    // update_outreach is an upsert: check the founder exists first, or a typo creates a ghost row.
    if app.pool.founder(&id).is_none() {
        return err("Not found.");
    }
    let _ = app.store.lock().unwrap().update_outreach(&id, &f.stage, f.note.trim(), f.follow_up.trim());
    let Some(o) = app.store.lock().unwrap().outreach(&id) else { return err("Not found.") };
    let r = track_row(&app, o);
    let all = app.store.lock().unwrap().outreach_all();
    let counts = STAGES.iter().map(|s| (*s, all.iter().filter(|o| o.stage == *s).count())).collect();
    page(TrackRowPartial { r, stages: STAGES, saved: true, counts })
}

pub async fn track_csv(State(app): State<Shared>) -> Response {
    let all = app.store.lock().unwrap().outreach_all();
    let mut w = csv::Writer::from_writer(Vec::new());
    let _ = w.write_record(["founder", "company", "stage", "follow_up", "note", "updated_at"]);
    for o in all {
        let r = track_row(&app, o);
        let _ = w.write_record([csv_cell(&r.name), csv_cell(&r.company), csv_cell(&r.o.stage), csv_cell(&r.o.follow_up), csv_cell(&r.o.note), csv_cell(&r.o.updated_at)]);
    }
    // A UTF-8 byte-order mark so Excel shows Devanagari and emoji correctly.
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend(w.into_inner().unwrap_or_default());
    (
        [(header::CONTENT_TYPE, "text/csv; charset=utf-8"), (header::CONTENT_DISPOSITION, "attachment; filename=\"outreach.csv\"")],
        bytes,
    )
        .into_response()
}

/// A spreadsheet cell that cannot run as a formula: text starting with = + - @ tab or CR gets a
/// leading apostrophe (OWASP CSV injection guidance). Found by the bug hunt, 2026-12-07.
pub fn csv_cell(s: &str) -> String {
    if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{s}") } else { s.to_string() }
}

// Helpers used from templates.
/// "plain" = a sentence with no name or number to check (greeting, sign-off): no mark, so the
/// ticks mean something (audit F24).
pub fn claim_class(c: &Claim) -> &'static str {
    if !c.supported {
        "claim flagged"
    } else if c.basis.is_empty() {
        "claim plain"
    } else {
        "claim ok"
    }
}

pub fn host(url: &str) -> String {
    url.split("//").nth(1).unwrap_or(url).split('/').next().unwrap_or("").trim_start_matches("www.").to_string()
}

pub fn label(fact_type: &str) -> &'static str {
    match fact_type {
        "school" => "Studied at",
        "past_company" => "Worked at",
        "city" => "Based in",
        "hometown" => "From",
        "skill" => "Works with",
        "interest" => "Interested in",
        "role" => "Role",
        "sector" => "Sector",
        "stage" => "Stage",
        "founded_year" => "Founded",
        "hiring" => "Hiring",
        _ => "Fact",
    }
}

/// How an address was found and checked, in plain words (audit F25).
pub fn email_note(method: &str, status: &str, address: &str) -> String {
    let how = match method {
        "published" => "Published on a public page",
        "pattern" => "Guessed from the usual name pattern",
        _ => "Found",
    };
    let check = match status {
        "valid" => "the mail server confirmed it exists",
        "risky" => "the mail server accepts any address, so it cannot be confirmed",
        "invalid" => "the mail server rejected it",
        _ => "not confirmed",
    };
    let masked = if address.contains("***") { " Masked in this public build." } else { "" };
    format!("{how}; {check}.{masked}")
}

pub fn source_label(source: &str) -> &'static str {
    match source {
        "cv" => "from CV",
        "model" => "read by model",
        "answers" => "your answer",
        "you" => "added by you",
        _ => "",
    }
}

pub fn cat_label(cat: &str) -> &'static str {
    match cat {
        "school" => "School",
        "past_company" => "Company",
        "place" => "Place",
        "interest" => "Interest",
        "skill" => "Skill",
        _ => "Fact",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    fn test_app() -> Arc<App> {
        Arc::new(App {
            pool: Pool::default(),
            store: crate::auth::Stores::new(Store::open(":memory:").unwrap()),
            llm: Llm::from_env(),
            mailer: mail::Mailer::from_env(),
            reading: AtomicBool::new(false),
        })
    }

    /// Run `check_quota` on its own thread so a deadlock fails the test instead of hanging it.
    fn quota_within_5s(app: &Arc<App>) -> Result<(), NoDraft> {
        let (tx, rx) = mpsc::channel();
        let a = app.clone();
        std::thread::spawn(move || {
            let _ = tx.send(check_quota(&a));
        });
        rx.recv_timeout(Duration::from_secs(5)).expect("check_quota deadlocked on the store lock")
    }

    #[test]
    fn free_quota_check_returns_and_stops_at_the_cap() {
        let app = test_app();
        for _ in 0..FREE_DRAFTS {
            assert!(quota_within_5s(&app).is_ok());
            app.store.lock().unwrap().count_draft().unwrap();
        }
        assert!(matches!(quota_within_5s(&app), Err(NoDraft::Limit)));
    }

    #[test]
    fn invite_code_raises_the_free_cap_by_five() {
        let app = test_app();
        assert!(app.store.lock().unwrap().redeem("SANJOG-FRIEND", INVITE_BONUS).unwrap());
        for _ in 0..(FREE_DRAFTS + INVITE_BONUS) {
            assert!(quota_within_5s(&app).is_ok());
            app.store.lock().unwrap().count_draft().unwrap();
        }
        assert!(matches!(quota_within_5s(&app), Err(NoDraft::Limit)));
    }

    #[test]
    fn return_paths_stay_on_site() {
        assert_eq!(safe_next("/prep/clueso--akash-anand"), "/prep/clueso--akash-anand");
        assert_eq!(safe_next("/review?f=clueso--akash-anand"), "/review?f=clueso--akash-anand");
        for bad in ["https://evil.example", "//evil.example", "/prep//evil.example", "/\\evil.example", "/settings", "/prep/a b", "javascript:alert(1)", ""] {
            assert_eq!(safe_next(bad), "", "{bad:?}");
        }
    }

    #[test]
    fn whatsapp_link_caps_the_body() {
        let long = "क".repeat(5_000);
        let href = draft::whatsapp_href("Hi", &long);
        assert!(href.starts_with("https://wa.me/?text="));
        assert!(href.len() < 1_500 * 9 + 400, "{}", href.len());
        assert!(!draft::whatsapp_href("Hi", "Short body").contains("%E2%80%A6"), "no ellipsis on a short body");
    }

    #[test]
    fn drafts_over_the_size_caps_are_refused() {
        assert!(!too_long("Short subject", &"a".repeat(MAX_BODY)));
        assert!(too_long("Short subject", &"a".repeat(MAX_BODY + 1)));
        assert!(too_long(&"s".repeat(MAX_SUBJECT + 1), "body"));
        // Characters, not bytes: 5,000 Devanagari letters are allowed.
        assert!(!too_long("विषय", &"क".repeat(MAX_BODY)));
    }

    #[test]
    fn csv_cells_never_start_a_formula() {
        assert_eq!(csv_cell("=HYPERLINK(\"http://x\",\"a\")"), "'=HYPERLINK(\"http://x\",\"a\")");
        for s in ["+1", "-2", "@SUM(A1)", "\tx", "\rx"] {
            assert!(csv_cell(s).starts_with('\''), "{s:?}");
        }
        assert_eq!(csv_cell("Asha, hi"), "Asha, hi");
        assert_eq!(percent_decode("%a\u{e9}"), "%a\u{e9}");
    }

    fn draft_of(subject: &str, body: &str, mode: &str) -> Draft {
        Draft { founder_id: "f1".into(), subject: subject.into(), body: body.into(), claims: vec![], mode: mode.into(), updated_at: String::new() }
    }

    #[test]
    fn presend_checks_name_placeholder_and_repeat_send() {
        let pool = Pool::default();
        let t = |b: &str| draft_of("Hello", b, "template");
        assert!(presend_checks(&t("Hi,\n\nBest,\nAsha"), "c1", &pool, &[], &[]).is_empty());
        let c = presend_checks(&t("Best,\n[your name]"), "c1", &pool, &[], &[]);
        assert_eq!(c.len(), 1);
        assert!(c[0].contains("[your name]"));
        let sent = vec![("f1".to_string(), "Sent".to_string(), "2026-12-07 10:00:00".to_string())];
        let c = presend_checks(&t("Best,\nAsha"), "c1", &pool, &sent, &[]);
        assert_eq!(c, vec!["Already marked Sent (2026-12-07). Sending again sends another email.".to_string()]);
        let drafted = vec![("f1".to_string(), "Drafted".to_string(), "2026-12-07".to_string())];
        assert!(presend_checks(&t("Best,\nAsha"), "c1", &pool, &drafted, &[]).is_empty());
    }

    #[test]
    fn presend_checks_add_deliverability_reminders() {
        let pool = Pool::default();
        let c = presend_checks(&draft_of("Re: HELLO!!", "Hi,\n\nBest,\nAsha", "template"), "c1", &pool, &[], &[]);
        assert_eq!(c.len(), 3, "{c:?}");
        assert!(c.iter().all(|m| m.contains("may")), "{c:?}");
        // The app's own follow-up replies on the thread, so "Re:" is expected there.
        let f = presend_checks(&draft_of("Re: Hello", "Hi", "follow-up template"), "c1", &pool, &[], &[]);
        assert!(f.is_empty(), "{f:?}");
        // An acronym from the user's own facts is not shouting.
        assert!(presend_checks(&draft_of("Hello", "I worked at NPCI.", "template"), "c1", &pool, &[], &["NPCI".to_string()]).is_empty());
    }

    #[test]
    fn removing_an_answer_fact_drops_it_from_the_answer() {
        assert_eq!(drop_item("open-source compilers, Chess", "chess"), "open-source compilers");
        assert_eq!(drop_item("chess", "chess"), "");
        assert_eq!(drop_item("go; chess\ntrail running", "Go"), "chess, trail running");
        assert_eq!(drop_item("", "chess"), "");
    }

    async fn restore_status(app: &Arc<App>, id: &str, vid: &str) -> (StatusCode, String) {
        let res = restore_draft(State(app.clone()), Path((id.to_string(), vid.to_string())), String::new()).await;
        let status = res.status();
        let body = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
        (status, String::from_utf8_lossy(&body).into_owned())
    }

    async fn mix_status(app: &Arc<App>, id: &str, form: &[(&str, &str)]) -> (StatusCode, String) {
        let f = form.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let res = mix_rewrite(State(app.clone()), Path(id.to_string()), Form(f)).await;
        let status = res.status();
        let body = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
        (status, String::from_utf8_lossy(&body).into_owned())
    }

    fn rewritten(app: &Arc<App>) -> Draft {
        let d = Draft { founder_id: "a".into(), subject: "New hello".into(), body: "Hi Asha,\n\nI read about Coupl. Can we talk?".into(), claims: Vec::new(), mode: "model (m)".into(), updated_at: String::new() };
        app.store.lock().unwrap().save_draft(&d).unwrap();
        d
    }

    #[tokio::test]
    async fn mix_refuses_a_missing_draft_a_changed_draft_and_an_empty_comparison() {
        let app = test_app();
        let form = [("old_subject", "Hello"), ("old_body", "Hi Asha,\n\nI saw Coupl."), ("new_subject", "New hello"), ("new_body", "Hi Asha,\n\nI read about Coupl. Can we talk?"), ("s0", "old")];
        let (status, body) = mix_status(&app, "a", &form).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.contains("No such draft."), "{body}");
        let d = rewritten(&app);
        let mut stale = form;
        stale[3] = ("new_body", "Something else.");
        let (status, body) = mix_status(&app, "a", &stale).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.contains(REWRITE_STALE), "{body}");
        let (status, body) = mix_status(&app, "a", &[("new_subject", "New hello")]).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.contains("That comparison is not available."), "{body}");
        let long = "a".repeat(MAX_BODY + 1);
        let mut big = form;
        big[1] = ("old_body", &long);
        assert!(mix_status(&app, "a", &big).await.1.contains(TOO_LONG));
        // None of these touched the stored draft.
        let after = app.store.lock().unwrap().draft("a").unwrap();
        assert_eq!((after.body, after.mode), (d.body, d.mode));
    }

    #[tokio::test]
    async fn keeping_the_whole_rewrite_saves_nothing() {
        let app = test_app();
        let d = rewritten(&app);
        let base = [("old_subject", "Hello"), ("old_body", "Hi Asha,\n\nI saw Coupl."), ("new_subject", "New hello"), ("new_body", d.body.as_str())];
        let n = app.store.lock().unwrap().versions("a").len();
        // "Keep the whole rewrite" wins over a pick, and all-new picks change nothing either.
        for extra in [[("act", "keep"), ("s0", "old")], [("act", "apply"), ("s0", "new")]] {
            let form: Vec<(&str, &str)> = base.iter().chain(extra.iter()).copied().collect();
            let (status, body) = mix_status(&app, "a", &form).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            assert!(body.contains("Kept the whole rewrite."), "{body}");
            assert!(!body.contains("class=\"rewrite\""), "the comparison closes");
        }
        let after = app.store.lock().unwrap().draft("a").unwrap();
        assert_eq!((after.body, after.mode), (d.body, d.mode));
        assert_eq!(app.store.lock().unwrap().versions("a").len(), n);
    }

    #[test]
    fn rewrite_view_numbers_rows_and_changes_and_renders_named_choices() {
        let app = test_app();
        let d = rewritten(&app);
        let rw = rewrite_view("Hello", "Hi Asha,\n\nI saw Coupl.", &d).unwrap();
        assert!(rw.subject_changed);
        let rows: Vec<(usize, usize, bool, &str, &str)> = rw.rows.iter().map(|r| (r.n, r.k, r.same, r.old.as_str(), r.new.as_str())).collect();
        assert_eq!(rows, vec![(1, 0, true, "", "Hi Asha,"), (2, 0, false, "I saw Coupl.", "I read about Coupl."), (3, 1, false, "", "Can we talk?")]);
        assert!(rewrite_view(&d.subject, &d.body, &d).is_none(), "no comparison when nothing changed");
        let mut v = draft_view(&app, d);
        v.rewrite = Some(rw);
        let html = DraftPartial { v, model_ok: true, pro_plan: true, smtp_ready: false, demo_mode: true, note: String::new(), note_err: false }.render().unwrap();
        for want in [
            "<del><span class=\"sr-only\">Removed: </span>I saw Coupl.</del>",
            "<ins><span class=\"sr-only\">Added: </span>I read about Coupl.</ins>",
            "name=\"s0\" value=\"new\" checked> Keep new<span class=\"sr-only\"> sentence 2</span>",
            "name=\"s1\" value=\"old\"> Use old<span class=\"sr-only\"> sentence 3</span>",
            "The rewrite adds this sentence",
            "name=\"pick_subject\" value=\"old\"",
            "Apply choices",
            "Keep the whole rewrite",
        ] {
            assert!(html.contains(want), "missing {want}");
        }
    }

    #[tokio::test]
    async fn restore_refuses_unknown_and_other_founders_versions() {
        let app = test_app();
        let d = |f: &str| Draft { founder_id: f.into(), subject: "Hi".into(), body: "Text".into(), claims: Vec::new(), mode: "template".into(), updated_at: String::new() };
        let other = {
            let s = app.store.lock().unwrap();
            s.save_draft(&d("a")).unwrap();
            s.save_draft(&d("b")).unwrap();
            s.versions("b")[0].id
        };
        for vid in ["999999", "abc", &other.to_string()] {
            let (status, body) = restore_status(&app, "a", vid).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{vid}");
            assert!(body.contains("That version is not available."), "{vid}: {body}");
        }
    }

    #[test]
    fn version_rows_mark_only_the_newest_match_current() {
        let v = |id: i64, body: &str, mode: &str| DraftVersion { id, founder_id: "a".into(), subject: "Hi".into(), body: body.into(), mode: mode.into(), created_at: "2026-12-07 14:02 UTC".into() };
        let d = Draft { founder_id: "a".into(), subject: "Hi".into(), body: "one".into(), claims: Vec::new(), mode: "template".into(), updated_at: String::new() };
        let rows = version_rows(vec![v(3, "one", "template"), v(2, "two", "template, edited"), v(1, "one", "model (x)")], &d);
        assert_eq!(rows.iter().map(|r| r.current).collect::<Vec<_>>(), [true, false, false]);
        assert_eq!(rows.iter().map(|r| r.kind).collect::<Vec<_>>(), ["Template", "Your edit", "Model"]);
        assert_eq!(rows[0].iso, "2026-12-07T14:02Z");
        assert!(rows[0].at.ends_with("14:02 UTC"));
    }
}
