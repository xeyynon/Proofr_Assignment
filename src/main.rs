mod draft;
mod extract;
mod llm;
mod mail;
mod pool;
mod rank;
mod store;
mod text;
mod web;
// One module per lane (2026-12-07): each owns its handlers and routes.
mod board;
mod onboard;
mod settings;
mod google;
mod auth;
#[cfg(test)]
mod route_tests;

use axum::routing::{get, post};
use axum::{extract::DefaultBodyLimit, response::Redirect, Router};
use axum::extract::Request;
use axum::http::{header, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::services::ServeDir;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let root = PathBuf::from(std::env::var("APP_ROOT").unwrap_or_else(|_| ".".into()));
    let data_dir = root.join("data");
    let pool = pool::Pool::load(&data_dir)?;
    let db_path = std::env::var("DB_PATH").unwrap_or_else(|_| data_dir.join("app.db").to_string_lossy().into_owned());
    let store = store::Store::open(&db_path)?;
    let app = Arc::new(web::App {
        pool,
        store: auth::Stores::new(store),
        llm: llm::Llm::from_env(),
        mailer: mail::Mailer::from_env(),
        reading: std::sync::atomic::AtomicBool::new(false),
    });
    println!(
        "pool: {} companies, {} founders, {} facts, {} email candidates; demo mode: {}",
        app.pool.companies.len(),
        app.pool.founders.len(),
        app.pool.facts.len(),
        app.pool.emails.len(),
        app.mailer.demo_mode
    );

    let router = build_router(app, root);

    // Hosts such as Render say which port to listen on through PORT.
    let addr = match std::env::var("PORT") {
        Ok(p) if !p.trim().is_empty() => format!("0.0.0.0:{}", p.trim()),
        _ => std::env::var("BIND").unwrap_or_else(|_| "0.0.0.0:8080".into()),
    };
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    println!("listening on http://{addr}");
    axum::serve(listener, router).await?;
    Ok(())
}

/// The whole app: every route, the body limit and the local_only guard. main() serves it; the
/// route tests build the same router.
pub fn build_router(app: web::Shared, root: PathBuf) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/background", get(web::background))
        .route("/background/cv", post(web::upload_cv))
        .route("/background/profile", post(web::save_profile))
        .route("/background/sample", post(web::load_sample))
        .route("/facts", post(web::add_fact))
        .route("/facts/live", get(web::live_chips))
        .route("/facts/{id}/delete", post(web::delete_fact))
        .route("/data/delete", post(web::delete_all))
        .route("/people", get(web::people))
        .route("/people/{id}", get(web::profile))
        .route("/drafts/bulk", post(web::bulk_draft))
        .route("/drafts/{id}/generate", post(web::generate))
        .route("/drafts/{id}/save", post(web::save_draft))
        .route("/drafts/{id}/restore/{vid}", post(web::restore_draft))
        .route("/drafts/{id}/mix", post(web::mix_rewrite))
        .route("/drafts/{id}/send", post(web::send))
        .route("/drafts/{id}/mark-sent", post(web::mark_sent))
        .route("/drafts/{id}/attach", post(web::set_attach))
        .route("/cv/file", get(web::cv_file))
        .route("/drafts/{id}/follow-up", post(web::follow_up))
        .route("/prep/{id}", get(web::prep))
        .route("/plan", get(web::plan))
        .route("/plan/buy", post(web::buy_pass))
        .route("/plan/end", post(web::end_pass))
        .route("/plan/redeem", post(web::redeem))
        .route("/review", get(web::review))
        .route("/track", get(web::track))
        .route("/track.csv", get(web::track_csv))
        .route("/track/{id}", post(web::update_track))
        .merge(board::routes())
        .merge(onboard::routes())
        .merge(settings::routes())
        .merge(google::routes())
        .merge(auth::routes())
        .nest_service("/static", ServeDir::new(root.join("static")))
        .layer(DefaultBodyLimit::max(6 * 1024 * 1024))
        .layer(middleware::from_fn(local_only))
        .with_state(app)
}

/// Sanjog has no login: it trusts whoever can reach it, so it only answers this computer.
/// A Host other than localhost blocks DNS rebinding; a changing request whose Origin is not
/// this server blocks any web page from posting forms here (send mail, change the profile).
async fn local_only(req: Request, next: Next) -> Response {
    // Owned values only: a borrow of the request held across the await would make the future !Send.
    let allowed = {
        let h = req.headers();
        let get = |k: header::HeaderName| h.get(k).and_then(|v| v.to_str().ok()).map(str::to_string);
        let safe = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
        request_allowed(safe, get(header::HOST).as_deref(), get(header::ORIGIN).as_deref(), public_host().as_deref())
    };
    if !allowed {
        return (StatusCode::FORBIDDEN, "Sanjog only accepts requests from its own pages on this computer.").into_response();
    }
    let path = req.uri().path().to_string();
    let is_static = path.starts_with("/static/");
    // The hosted demo: every request runs in its visitor's private space; without a session,
    // only the sign-in, privacy, static and health paths open (see auth.rs).
    let mut res = if web::public_demo() {
        match auth::session_user(req.headers()) {
            Some(key) => auth::USER.scope(key, next.run(req)).await,
            None if auth::is_open_path(&path) => next.run(req).await,
            None => Redirect::to("/signin").into_response(),
        }
    } else {
        next.run(req).await
    };
    if is_static {
        // Revalidate CSS and JS on every load (a cheap 304 via the ETag), so an update is never
        // hidden behind a stale cached stylesheet.
        res.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-cache"));
    }
    // Basic hardening on every response (security review, 2026-12-07): no framing (clickjacking),
    // no MIME sniffing, and no full URLs leaked to other sites in the Referer.
    let h = res.headers_mut();
    h.insert(header::X_FRAME_OPTIONS, header::HeaderValue::from_static("DENY"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, header::HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, header::HeaderValue::from_static("strict-origin-when-cross-origin"));
    res
}

/// The host part of a Host header, without the port ("[::1]:8080" -> "[::1]").
fn host_name(host: &str) -> &str {
    if host.starts_with('[') {
        return host.split(']').next().map(|h| &host[..h.len() + 1]).unwrap_or(host);
    }
    host.split(':').next().unwrap_or(host)
}

/// The public host name a hosted demo answers to (PUBLIC_HOST, or Render's RENDER_EXTERNAL_HOSTNAME).
/// Only in public demo mode: a personal copy with your CV and Gmail never answers a public name.
fn public_host() -> Option<String> {
    if !web::public_demo() {
        return None;
    }
    ["PUBLIC_HOST", "RENDER_EXTERNAL_HOSTNAME"]
        .iter()
        .find_map(|k| std::env::var(k).ok().map(|v| v.trim().to_ascii_lowercase()).filter(|v| !v.is_empty()))
}

/// `safe` is true for GET, HEAD and OPTIONS. A missing Host (in-process tests) or a missing
/// Origin (curl, a top-level navigation) is allowed; browsers send Origin on cross-site POSTs.
/// `public` is the hosted demo's own name, if any (see public_host).
pub fn request_allowed(safe: bool, host: Option<&str>, origin: Option<&str>, public: Option<&str>) -> bool {
    let Some(host) = host else { return true };
    let name = host_name(host).to_ascii_lowercase();
    let local = matches!(name.as_str(), "localhost" | "127.0.0.1" | "[::1]");
    if !local && public != Some(name.as_str()) {
        return false;
    }
    match origin {
        _ if safe => true,
        None => true,
        Some(o) => o.eq_ignore_ascii_case(&format!("http://{host}")) || (!local && o.eq_ignore_ascii_case(&format!("https://{host}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::request_allowed;

    #[test]
    fn local_pages_pass_and_other_sites_are_refused() {
        // Own pages, any port (parallel lanes run on other ports).
        assert!(request_allowed(false, Some("localhost:8080"), Some("http://localhost:8080"), None));
        assert!(request_allowed(false, Some("127.0.0.1:8091"), Some("http://127.0.0.1:8091"), None));
        assert!(request_allowed(false, Some("[::1]:8080"), Some("http://[::1]:8080"), None));
        assert!(request_allowed(false, Some("localhost:8080"), None, None));
        assert!(request_allowed(true, Some("localhost:8080"), Some("https://accounts.google.com"), None));
        assert!(request_allowed(false, None, None, None));
        // A web page posting a form here.
        assert!(!request_allowed(false, Some("localhost:8080"), Some("https://evil.example"), None));
        assert!(!request_allowed(false, Some("localhost:8080"), Some("null"), None));
        assert!(!request_allowed(false, Some("localhost:8080"), Some("http://localhost:9999"), None));
        // DNS rebinding: an attacker's name pointed at 127.0.0.1, even for GET.
        assert!(!request_allowed(true, Some("evil.example:8080"), None, None));
        assert!(!request_allowed(false, Some("localhost.evil.example"), Some("http://localhost.evil.example"), None));
        // A hosted public demo answers its own name over HTTPS, and still refuses other sites.
        let p = Some("sanjog.onrender.com");
        assert!(request_allowed(true, Some("sanjog.onrender.com"), None, p));
        assert!(request_allowed(false, Some("sanjog.onrender.com"), Some("https://sanjog.onrender.com"), p));
        assert!(!request_allowed(false, Some("sanjog.onrender.com"), Some("https://evil.example"), p));
        assert!(!request_allowed(true, Some("evil.example"), None, p));
        assert!(!request_allowed(false, Some("localhost:8080"), Some("https://localhost:8080"), p));
    }
}
