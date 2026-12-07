//! HTTP handlers and page templates for the five screens.

use crate::pool::{EmailCandidate, Fact, Pool};
use crate::rank::{rank, Match};
use crate::store::{Claim, Draft, Outreach, Profile, Store, UserFact, STAGES};
use crate::{draft, extract, llm::Llm, mail};
use askama::Template;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub struct App {
    pub pool: Pool,
    pub store: Mutex<Store>,
    pub llm: Llm,
    pub mailer: mail::Mailer,
    /// True while the local model is reading a CV in the background.
    pub reading: AtomicBool,
}

pub type Shared = Arc<App>;

fn page<T: Template>(t: T) -> Response {
    match t.render() {
        Ok(html) => Html(html).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, format!("template error: {e}")).into_response(),
    }
}

fn err(msg: impl std::fmt::Display) -> Response {
    (StatusCode::BAD_REQUEST, Html(format!("<p class=\"error\" role=\"alert\">{}</p>", askama_escape(&msg.to_string())))).into_response()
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
}

async fn nav(app: &App, active: &'static str) -> Nav {
    let ok = app.llm.available().await;
    Nav {
        active,
        model: if ok { app.llm.model.clone() } else { "no model, template mode".into() },
        model_ok: ok,
        demo_mode: app.mailer.demo_mode,
        founders: app.pool.founders.len(),
        companies: app.pool.companies.len(),
        collected: app.pool.collected(),
    }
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
    n_facts: usize,
    reading: bool,
}

#[derive(Template)]
#[template(path = "chips.html")]
struct Chips {
    groups: Vec<FactGroup>,
    n_facts: usize,
}

#[derive(Deserialize, Default)]
pub struct Msg {
    #[serde(default)]
    msg: String,
}

pub async fn background(State(app): State<Shared>, Query(q): Query<Msg>) -> Response {
    let nav = nav(&app, "background").await;
    let (p, facts) = {
        let s = app.store.lock().unwrap();
        (s.profile(), s.facts())
    };
    let n_facts = facts.len();
    let reading = app.reading.load(Ordering::SeqCst);
    page(BackgroundPage { nav, p, groups: groups(facts), msg: q.msg, n_facts, reading })
}

pub async fn upload_cv(State(app): State<Shared>, mut mp: Multipart) -> Response {
    let mut text = String::new();
    while let Ok(Some(field)) = mp.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        let file_name = field.file_name().unwrap_or("").to_lowercase();
        let Ok(bytes) = field.bytes().await else { continue };
        if name == "cv" && !bytes.is_empty() {
            if bytes.len() > 5 * 1024 * 1024 {
                return Redirect::to("/background?msg=That+file+is+over+5+MB.").into_response();
            }
            if file_name.ends_with(".pdf") || bytes.starts_with(b"%PDF") {
                let b = bytes.to_vec();
                match tokio::task::spawn_blocking(move || extract::pdf_to_text(&b)).await {
                    Ok(Ok(t)) => text.push_str(&t),
                    _ => return Redirect::to("/background?msg=Could+not+read+text+from+that+PDF.+Is+it+a+scan%3F+Paste+the+text+instead.").into_response(),
                }
            } else {
                text.push_str(&String::from_utf8_lossy(&bytes));
            }
        } else if name == "cv_text" {
            text.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    if text.trim().len() < 40 {
        return Redirect::to("/background?msg=Add+a+CV+PDF+or+paste+at+least+a+few+lines+of+profile+text.").into_response();
    }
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
    Redirect::to(&format!("/background?msg={}", mail::urlencode(&msg))).into_response()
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
}

/// Polled while the model reads a CV; stops polling once it is done.
pub async fn live_chips(State(app): State<Shared>) -> Response {
    let facts = app.store.lock().unwrap().facts();
    let n_facts = facts.len();
    page(LiveChips { groups: groups(facts), n_facts, reading: app.reading.load(Ordering::SeqCst) })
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
    {
        let s = app.store.lock().unwrap();
        if let Err(e) = s.save_profile(&p) {
            return err(e);
        }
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
    }
    Redirect::to("/background?msg=Saved.").into_response()
}

#[derive(Deserialize)]
pub struct AddFact {
    fact_type: String,
    value: String,
}

fn chips(app: &App) -> Response {
    let facts = app.store.lock().unwrap().facts();
    let n_facts = facts.len();
    page(Chips { groups: groups(facts), n_facts })
}

pub async fn add_fact(State(app): State<Shared>, Form(f): Form<AddFact>) -> Response {
    if GROUPS.iter().any(|(k, _)| *k == f.fact_type) {
        let _ = app.store.lock().unwrap().add_fact(&f.fact_type, &f.value, "you");
    }
    chips(&app)
}

pub async fn delete_fact(State(app): State<Shared>, Path(id): Path<i64>) -> Response {
    let _ = app.store.lock().unwrap().delete_fact(id);
    chips(&app)
}

pub async fn delete_all(State(app): State<Shared>) -> Response {
    let _ = app.store.lock().unwrap().delete_all();
    Redirect::to("/background?msg=All+your+data+was+deleted+from+this+server.").into_response()
}

// ---------- Screen 2: people ----------

#[derive(Template)]
#[template(path = "people.html")]
struct PeoplePage {
    nav: Nav,
    matches: Vec<Match>,
    total: usize,
    n_facts: usize,
    q: String,
    stage_of: HashMap<String, String>,
}

#[derive(Deserialize, Default)]
pub struct PeopleQuery {
    #[serde(default)]
    q: String,
}

fn ranked(app: &App) -> (Vec<Match>, Profile, Vec<UserFact>) {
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
    let stage_of = app.store.lock().unwrap().outreach_all().into_iter().map(|o| (o.founder_id, o.stage)).collect();
    page(PeoplePage { nav, matches, total, n_facts: facts.len(), q: q.q, stage_of })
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
}

pub async fn profile(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let (matches, _, _) = ranked(&app);
    let total = matches.len();
    let Some((i, m)) = matches.into_iter().enumerate().find(|(_, m)| m.founder.founder_id == id) else {
        return err("No such founder.");
    };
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
}

#[derive(Template)]
#[template(path = "review.html")]
struct ReviewPage {
    nav: Nav,
    queue: Vec<QueueItem>,
    current: Option<DraftView>,
    smtp_ready: bool,
}

#[derive(Template)]
#[template(path = "draft.html")]
struct DraftPartial {
    v: DraftView,
    model_ok: bool,
    smtp_ready: bool,
    demo_mode: bool,
    note: String,
}

fn draft_view(app: &App, d: Draft) -> DraftView {
    let f = app.pool.founder(&d.founder_id);
    let c = f.and_then(|f| app.pool.company(&f.company_id));
    let email = app.pool.best_email(&d.founder_id);
    let (store_email, stage) = {
        let s = app.store.lock().unwrap();
        (s.profile().email, s.outreach(&d.founder_id).map(|o| o.stage).unwrap_or_default())
    };
    let to = email.map(|e| e.address.clone()).unwrap_or_default();
    let flagged = d.claims.iter().filter(|c| !c.supported).count();
    DraftView {
        founder_name: f.map(|f| f.name.clone()).unwrap_or_default(),
        company: c.map(|c| c.name.clone()).unwrap_or_default(),
        to_status: email
            .map(|e| format!("{}{}", e.method, if e.smtp_status.is_empty() { String::new() } else { format!(", {}", e.smtp_status) }))
            .unwrap_or_else(|| "no address found".into()),
        sends_to: app.mailer.resolve(&to, &store_email),
        to,
        flagged,
        stage,
        d,
    }
}

#[derive(Deserialize, Default)]
pub struct ReviewQuery {
    #[serde(default)]
    f: String,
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
    let pick = if q.f.is_empty() { drafts.first().cloned() } else { drafts.iter().find(|d| d.founder_id == q.f).cloned() };
    let current = pick.map(|d| draft_view(&app, d));
    page(ReviewPage { nav, queue, current, smtp_ready: app.mailer.smtp_ready() })
}

#[derive(Deserialize)]
pub struct GenForm {
    #[serde(default)]
    mode: String,
}

async fn generate_one(app: &App, founder_id: &str, use_model: bool) -> Option<Draft> {
    let (matches, p, facts) = ranked(app);
    let m = matches.into_iter().find(|m| m.founder.founder_id == founder_id)?;
    let d = if use_model && app.llm.available().await {
        draft::with_model(&m, &p, &facts, &app.pool, &app.llm).await
    } else {
        let (s, b) = draft::template(&m, &p);
        draft::build(&m, &p, &facts, &app.pool, s, b, "template")
    };
    let _ = app.store.lock().unwrap().save_draft(&d);
    app.store.lock().unwrap().draft(founder_id)
}

pub async fn generate(State(app): State<Shared>, Path(id): Path<String>, Form(g): Form<GenForm>) -> Response {
    let Some(d) = generate_one(&app, &id, g.mode == "model").await else { return err("No such founder.") };
    let v = draft_view(&app, d);
    page(DraftPartial {
            v,
            model_ok: app.llm.available().await, smtp_ready: app.mailer.smtp_ready(), demo_mode: app.mailer.demo_mode, note: String::new() })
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
    for id in &ids {
        // Never overwrite a draft the user may have edited; template drafts keep bulk fast,
        // and the model can rewrite any one of them on the review screen.
        let exists = app.store.lock().unwrap().draft(id).is_some();
        if !exists {
            generate_one(&app, id, false).await;
        }
    }
    Redirect::to(&format!("/review?f={}", mail::urlencode(&ids[0]))).into_response()
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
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
    let (matches, p, facts) = ranked(&app);
    let Some(m) = matches.into_iter().find(|m| m.founder.founder_id == id) else { return err("No such founder.") };
    let mode = app.store.lock().unwrap().draft(&id).map(|d| d.mode).unwrap_or_else(|| "edited".into());
    let mode = if mode.contains("edited") { mode } else { format!("{mode}, edited") };
    let d = draft::build(&m, &p, &facts, &app.pool, f.subject, f.body, &mode);
    let _ = app.store.lock().unwrap().save_draft(&d);
    let d = app.store.lock().unwrap().draft(&id).unwrap_or(d);
    let v = draft_view(&app, d);
    page(DraftPartial {
            v,
            model_ok: app.llm.available().await, smtp_ready: app.mailer.smtp_ready(), demo_mode: app.mailer.demo_mode, note: "Saved and re-checked.".into() })
}

#[derive(Deserialize)]
pub struct SendForm {
    #[serde(default)]
    confirm_flagged: Option<String>,
}

pub async fn send(State(app): State<Shared>, Path(id): Path<String>, Form(f): Form<SendForm>) -> Response {
    let Some(d) = app.store.lock().unwrap().draft(&id) else { return err("Save a draft first.") };
    let v = draft_view(&app, d.clone());
    if v.flagged > 0 && f.confirm_flagged.is_none() {
        return page(DraftPartial {
            v,
            model_ok: app.llm.available().await,
            smtp_ready: app.mailer.smtp_ready(),
            demo_mode: app.mailer.demo_mode,
            note: "Some sentences are not backed by a stored fact. Edit them, or tick the box to confirm they are true.".into(),
        });
    }
    let profile_email = app.store.lock().unwrap().profile().email;
    let note = match app.mailer.send(&v.to, &profile_email, &v.founder_name, &d.subject, &d.body).await {
        Ok(mail::Outcome::Sent { to }) => {
            let s = app.store.lock().unwrap();
            let _ = s.set_stage(&id, "Sent");
            let _ = s.log(&id, &format!("Test email sent to {to}"));
            format!("Sent a test copy to {to}. Marked as Sent.")
        }
        Ok(mail::Outcome::NotConfigured { compose_url }) => {
            format!("SMTP is not set up on this server, so nothing was sent. <a href=\"{}\">Open it in your mail app</a> (addressed to you), then mark it Sent on the Track screen.", askama_escape(&compose_url))
        }
        Err(e) => format!("Send failed: {}", askama_escape(&e.to_string())),
    };
    let d = app.store.lock().unwrap().draft(&id).unwrap_or(d);
    let v = draft_view(&app, d);
    page(DraftPartial {
            v,
            model_ok: app.llm.available().await, smtp_ready: app.mailer.smtp_ready(), demo_mode: app.mailer.demo_mode, note })
}

// ---------- Screen 5: track ----------

pub struct TrackRow {
    pub o: Outreach,
    pub name: String,
    pub company: String,
    pub last_event: String,
}

#[derive(Template)]
#[template(path = "track.html")]
struct TrackPage {
    nav: Nav,
    rows: Vec<TrackRow>,
    counts: Vec<(&'static str, usize)>,
    stages: &'static [&'static str],
}

#[derive(Template)]
#[template(path = "track_row.html")]
struct TrackRowPartial {
    r: TrackRow,
    stages: &'static [&'static str],
    saved: bool,
}

fn track_row(app: &App, o: Outreach) -> TrackRow {
    let f = app.pool.founder(&o.founder_id);
    let last_event = app.store.lock().unwrap().events(&o.founder_id).first().map(|(w, a)| format!("{w} ({a})")).unwrap_or_default();
    TrackRow {
        name: f.map(|f| f.name.clone()).unwrap_or_else(|| o.founder_id.clone()),
        company: f.and_then(|f| app.pool.company(&f.company_id)).map(|c| c.name.clone()).unwrap_or_default(),
        last_event,
        o,
    }
}

pub async fn track(State(app): State<Shared>) -> Response {
    let nav = nav(&app, "track").await;
    let all = app.store.lock().unwrap().outreach_all();
    let counts = STAGES.iter().map(|s| (*s, all.iter().filter(|o| o.stage == *s).count())).collect();
    let rows = all.into_iter().map(|o| track_row(&app, o)).collect();
    page(TrackPage { nav, rows, counts, stages: STAGES })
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
    let _ = app.store.lock().unwrap().update_outreach(&id, &f.stage, f.note.trim(), f.follow_up.trim());
    let Some(o) = app.store.lock().unwrap().outreach(&id) else { return err("Not found.") };
    let r = track_row(&app, o);
    page(TrackRowPartial { r, stages: STAGES, saved: true })
}

pub async fn track_csv(State(app): State<Shared>) -> Response {
    let all = app.store.lock().unwrap().outreach_all();
    let mut w = csv::Writer::from_writer(Vec::new());
    let _ = w.write_record(["founder", "company", "stage", "follow_up", "note", "updated_at"]);
    for o in all {
        let r = track_row(&app, o);
        let _ = w.write_record([&r.name, &r.company, &r.o.stage, &r.o.follow_up, &r.o.note, &r.o.updated_at]);
    }
    let bytes = w.into_inner().unwrap_or_default();
    (
        [(header::CONTENT_TYPE, "text/csv; charset=utf-8"), (header::CONTENT_DISPOSITION, "attachment; filename=\"outreach.csv\"")],
        bytes,
    )
        .into_response()
}

// Helpers used from templates.
pub fn claim_class(c: &Claim) -> &'static str {
    if c.supported { "claim ok" } else { "claim flagged" }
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
