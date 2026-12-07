//! Lane A: tracking dashboard (kanban board, timeline). Owned by one builder.

use crate::web::Shared;
use axum::Router;

pub fn routes() -> Router<Shared> {
    Router::new()
}
