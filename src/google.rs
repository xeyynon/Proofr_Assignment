//! Google sign-in (OAuth 2.0), Gmail send, and Calendar events with Google Meet.
//! Contract shared by two lanes (2026-12-07). Backend lane owns this file; the frontend lane
//! may only call `status()` and `redirect_uri()`, and must not hold a store lock while calling them.

use crate::web::{App, Shared};
use axum::Router;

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

/// Current status. Takes its own short store lock (backend lane); never call it while holding one.
pub fn status(_app: &App) -> GoogleStatus {
    let set = |k: &str| std::env::var(k).map(|v| !v.trim().is_empty()).unwrap_or(false);
    GoogleStatus { configured: set("GOOGLE_CLIENT_ID") && set("GOOGLE_CLIENT_SECRET"), connected_email: String::new() }
}

pub fn routes() -> Router<Shared> {
    Router::new()
}
