//! Lane C: settings page and command-palette data. Owned by one builder.

use crate::web::Shared;
use axum::Router;

pub fn routes() -> Router<Shared> {
    Router::new()
}
