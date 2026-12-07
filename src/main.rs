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

use axum::routing::{get, post};
use axum::{extract::DefaultBodyLimit, response::Redirect, Router};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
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
        store: Mutex::new(store),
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

    let router = Router::new()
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
        .nest_service("/static", ServeDir::new(root.join("static")))
        .layer(DefaultBodyLimit::max(6 * 1024 * 1024))
        .with_state(app);

    let addr = std::env::var("BIND").unwrap_or_else(|_| "0.0.0.0:8080".into());
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    println!("listening on http://{addr}");
    axum::serve(listener, router).await?;
    Ok(())
}
