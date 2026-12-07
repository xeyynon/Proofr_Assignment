//! Lane B: welcome screen, onboarding and empty states. Owned by one builder.
//! Owns "/" (moved here from main.rs so lane B can send first-time users to a welcome page).

use crate::web::Shared;
use axum::response::Redirect;
use axum::routing::get;
use axum::Router;

pub fn routes() -> Router<Shared> {
    Router::new().route("/", get(|| async { Redirect::to("/background") }))
}
