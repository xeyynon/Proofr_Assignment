//! Lane B: welcome screen, onboarding and empty states. Owned by one builder.
//! Owns "/" (moved here from main.rs so lane B can send first-time users to a welcome page).
//! First-time user = no facts and no drafts. Returning users go straight to /background.

use crate::web::{page, Shared};
use askama::Template;
use axum::extract::State;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::Router;

pub fn routes() -> Router<Shared> {
    Router::new().route("/", get(home))
}

/// Standalone page (does not extend base.html): no app rail, its own fat footer.
#[derive(Template)]
#[template(path = "welcome.html")]
struct Welcome {
    companies: usize,
    founders: usize,
    collected: String,
    demo_mode: bool,
    /// The shared hosted demo (PUBLIC_DEMO), where data lives in a private space on the server.
    hosted: bool,
}

async fn home(State(app): State<Shared>) -> Response {
    // Short lock block only (lock rule): read, drop, then decide.
    let first_time = {
        let s = app.store.lock().unwrap();
        s.facts().is_empty() && s.drafts().is_empty()
    };
    if !first_time {
        return Redirect::to("/background").into_response();
    }
    page(Welcome {
        companies: app.pool.companies.len(),
        founders: app.pool.founders.len(),
        collected: app.pool.collected(),
        demo_mode: app.mailer.demo_mode, hosted: crate::web::public_demo() })
}
