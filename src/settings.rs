//! Lane C: settings page and command-palette data. Owned by one builder.

use crate::google::{self, GoogleStatus};
use crate::web::{nav, page, Nav, Shared};
use askama::Template;
use axum::extract::{Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

pub fn routes() -> Router<Shared> {
    Router::new().route("/settings", get(settings)).route("/palette.json", get(palette))
}

#[derive(Template)]
#[template(path = "settings.html")]
struct SettingsPage {
    nav: Nav,
    name: String,
    email: String,
    demo_mode: bool,
    /// Where a test email really goes; empty when demo mode is off or no address is known.
    test_to: String,
    smtp_ready: bool,
    /// Only the part of SMTP_USER before "@". The password is never read here.
    smtp_user_part: String,
    cv_name: String,
    cv_kb: i64,
    cv_uploaded: String,
    model: String,
    invite_code: String,
    /// Only `configured` and `connected_email`; no client secret or token ever reaches the page.
    google: GoogleStatus,
    /// The callback URL to register in Google Cloud (shown only while Google is not configured).
    redirect_uri: String,
    /// Result of the last Google connect or disconnect, shown once at the top.
    msg: String,
    /// The message reports a problem.
    msg_err: bool,
}

/// The part of an address before "@", so the page never shows a full login.
fn user_part(addr: &str) -> String {
    addr.trim().split('@').next().unwrap_or("").to_string()
}

async fn settings(State(app): State<Shared>, Query(q): Query<std::collections::HashMap<String, String>>) -> Response {
    // nav() locks the store itself: call it before taking the lock below.
    let nav = nav(&app, "settings").await;
    // google::status takes its own short store lock, so it also runs before the lock below.
    let google = google::status(&app);
    let (p, cv, invite_code) = {
        let s = app.store.lock().unwrap();
        (s.profile(), s.cv_file_meta(), s.invite_code())
    };
    let m = &app.mailer;
    // With Google connected, demo sends go to the connected Gmail address (see web::send).
    let test_to = if !m.demo_mode {
        String::new()
    } else if google.connected() {
        google.connected_email.clone()
    } else {
        m.resolve("", &p.email)
    };
    let smtp_ready = m.smtp_ready();
    let smtp_user_part = if smtp_ready { user_part(&std::env::var("SMTP_USER").unwrap_or_default()) } else { String::new() };
    let (cv_name, cv_kb, cv_uploaded) = cv.map(|c| (c.filename, (c.size + 1023) / 1024, c.uploaded_at)).unwrap_or_default();
    page(SettingsPage {
        nav,
        name: p.name,
        email: p.email,
        demo_mode: m.demo_mode,
        test_to,
        smtp_ready,
        smtp_user_part,
        cv_name,
        cv_kb,
        cv_uploaded,
        model: app.llm.model.clone(),
        invite_code,
        google,
        redirect_uri: google::redirect_uri(),
        msg_err: q.get("err").map(|e| e == "1").unwrap_or(false),
        msg: q.get("msg").map(|m| m.trim().chars().take(300).collect()).unwrap_or_default(),
    })
}

/// GET /palette.json: every founder in the pool (name, company, id), name order, for the Ctrl+K palette.
async fn palette(State(app): State<Shared>) -> Response {
    let mut rows: Vec<serde_json::Value> = app
        .pool
        .founders
        .iter()
        .map(|f| {
            let company = app.pool.companies.iter().find(|c| c.company_id == f.company_id).map(|c| c.name.as_str()).unwrap_or("");
            serde_json::json!({ "id": f.founder_id, "name": f.name, "company": company })
        })
        .collect();
    rows.sort_by_key(|r| r["name"].as_str().unwrap_or("").to_lowercase());
    let body = serde_json::Value::Array(rows).to_string();
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

#[cfg(test)]
mod tests {
    use super::user_part;

    #[test]
    fn user_part_drops_the_domain() {
        assert_eq!(user_part("me@example.com"), "me");
        assert_eq!(user_part(" plain "), "plain");
        assert_eq!(user_part(""), "");
    }
}
