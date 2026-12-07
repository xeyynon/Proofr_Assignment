//! Route-level tests: the production router (build_router, with its guard and layers) served on a
//! free port on 127.0.0.1, the real data/ pool, an in-memory database, and plain HTTP requests.
//!
//! Hosted mode: each test runs on its own thread with a current-thread runtime, so the server
//! and every handler run on that thread too. `web::PUBLIC_DEMO_OVERRIDE` (a thread-local) switches
//! public_demo() for that test only; setting PUBLIC_DEMO in the process environment would leak
//! into the other tests that run in parallel (version cap, mailer, pass checks).

use crate::{auth, build_router, llm, mail, pool, store, web};
use reqwest::header::HeaderMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

/// A founder from data/founders.csv (row 1).
const FOUNDER: &str = "yenmo--ashutosh-purohit";
const FOUNDER_NAME: &str = "Ashutosh Purohit";

struct Res {
    status: u16,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Res {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    fn location(&self) -> String {
        self.headers.get("location").and_then(|v| v.to_str().ok()).unwrap_or("").to_string()
    }
    /// The `sj_sid=<value>` pair from the Set-Cookie headers, and the whole header line.
    fn session_cookie(&self) -> Option<(String, String)> {
        self.headers
            .get_all("set-cookie")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find(|v| v.starts_with("sj_sid="))
            .map(|line| (line.split(';').next().unwrap_or("").to_string(), line.to_string()))
    }
}

struct Client {
    http: reqwest::Client,
    base: String,
}

impl Client {
    async fn send(&self, method: reqwest::Method, path: &str, body: Option<&str>, headers: &[(&str, &str)]) -> Res {
        let mut req = self.http.request(method, format!("{}{path}", self.base));
        if let Some(b) = body {
            req = req.header("content-type", "application/x-www-form-urlencoded").body(b.to_string());
        }
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let r = req.send().await.unwrap_or_else(|e| panic!("request {path}: {e}"));
        let status = r.status().as_u16();
        let headers = r.headers().clone();
        let body = r.bytes().await.unwrap().to_vec();
        Res { status, headers, body }
    }
    async fn get(&self, path: &str, headers: &[(&str, &str)]) -> Res {
        self.send(reqwest::Method::GET, path, None, headers).await
    }
    async fn post(&self, path: &str, body: &str, headers: &[(&str, &str)]) -> Res {
        self.send(reqwest::Method::POST, path, Some(body), headers).await
    }
}

/// A form body from pairs (no form feature in reqwest here, so built by hand).
fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", mail::urlencode(k), mail::urlencode(v))).collect::<Vec<_>>().join("&")
}

/// Serve the production router with a fresh in-memory database; `hosted` sets public_demo() for
/// this test's thread (before the App is built, since the mailer reads it).
async fn start(hosted: bool) -> Client {
    web::PUBLIC_DEMO_OVERRIDE.with(|c| c.set(Some(hosted)));
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let app = Arc::new(web::App {
        pool: pool::Pool::load(&root.join("data")).expect("data/ pool"),
        store: auth::Stores::new(store::Store::open(":memory:").unwrap()),
        llm: llm::Llm::from_env(),
        mailer: mail::Mailer::from_env(),
        reading: AtomicBool::new(false),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = build_router(app, root);
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .unwrap();
    Client { http, base: format!("http://{addr}") }
}

/// Version ids offered for restore in a draft partial (`/drafts/<id>/restore/<vid>`).
fn restore_ids(html: &str) -> Vec<String> {
    let needle = format!("/drafts/{FOUNDER}/restore/");
    html.match_indices(&needle)
        .map(|(i, _)| html[i + needle.len()..].chars().take_while(|c| c.is_ascii_digit()).collect::<String>())
        .filter(|s| !s.is_empty())
        .collect()
}

#[tokio::test]
async fn local_mode_routes() {
    let c = start(false).await;

    let r = c.get("/health", &[]).await;
    assert_eq!((r.status, r.text().as_str()), (200, "ok"));
    // The hardening headers from local_only are on every response.
    assert_eq!(r.headers.get("x-frame-options").unwrap(), "DENY");

    let r = c.post("/background/sample", "", &[]).await;
    assert_eq!(r.status, 303, "{}", r.text());
    assert!(r.location().starts_with("/background?msg=Loaded"), "{}", r.location());

    let r = c.get("/people", &[]).await;
    assert_eq!(r.status, 200);
    let html = r.text();
    assert!(html.contains(&format!("/people/{FOUNDER}")) && html.contains(FOUNDER_NAME), "founder missing from /people");

    // A fact template draft: fact check shown, nothing flagged.
    let r = c.post(&format!("/drafts/{FOUNDER}/generate"), "mode=template", &[]).await;
    assert_eq!(r.status, 200);
    let html = r.text();
    assert!(html.contains("Fact check") && html.contains(&format!("id=\"draft-{FOUNDER}\"")), "{html}");
    assert!(!html.contains("not backed by a fact"), "template draft flagged: {html}");

    // An invented claim is flagged on save.
    let body = form(&[("subject", "Quick question"), ("body", "Hi Ashutosh,\n\nCongratulations on your 2024 Series B.\n\nAsha")]);
    let r = c.post(&format!("/drafts/{FOUNDER}/save"), &body, &[]).await;
    assert_eq!(r.status, 200);
    let saved = r.text();
    assert!(saved.contains("Saved and re-checked.") && saved.contains("not backed by a fact"), "{saved}");

    // Sending a flagged draft without the confirm box is refused, with the reason.
    let r = c.post(&format!("/drafts/{FOUNDER}/send"), "", &[]).await;
    assert_eq!(r.status, 200);
    assert!(r.text().contains("tick the box to confirm they are true"), "{}", r.text());

    // Restore the template version: the fact check runs again and the flag is gone.
    let ids = restore_ids(&saved);
    assert_eq!(ids.len(), 1, "one earlier version to restore: {ids:?}");
    let r = c.post(&format!("/drafts/{FOUNDER}/restore/{}", ids[0]), "", &[]).await;
    assert_eq!(r.status, 200);
    let html = r.text();
    assert!(html.contains("Restored the version from") && !html.contains("not backed by a fact"), "{html}");
    // A version id that does not exist is refused.
    let r = c.post(&format!("/drafts/{FOUNDER}/restore/999999"), "", &[]).await;
    assert_eq!(r.status, 400);

    // Prep needs a pass: the wall keeps where to come back to.
    let r = c.get(&format!("/prep/{FOUNDER}"), &[]).await;
    assert_eq!(r.status, 303);
    assert_eq!(r.location(), "/plan?need=prep&next=%2Fprep%2Fyenmo--ashutosh-purohit");
    let r = c.get(&r.location(), &[]).await;
    assert_eq!(r.status, 200);
    assert!(r.text().contains("Call prep sheets come with a pass."));

    // Buying a week pass with that next goes straight back to the prep sheet, which now opens.
    let r = c.post("/plan/buy", "pass=week&next=%2Fprep%2Fyenmo--ashutosh-purohit", &[]).await;
    assert_eq!((r.status, r.location().as_str()), (303, "/prep/yenmo--ashutosh-purohit"));
    let r = c.get(&format!("/prep/{FOUNDER}"), &[]).await;
    assert_eq!(r.status, 200);
    assert!(r.text().contains(FOUNDER_NAME));
    // An off-site next is dropped.
    let r = c.post("/plan/buy", "pass=week&next=%2F%2Fevil.example", &[]).await;
    assert_eq!(r.status, 303);
    assert!(r.location().starts_with("/plan?msg="), "{}", r.location());

    // Tracking export: UTF-8 BOM, header row, the drafted founder.
    let r = c.get("/track.csv", &[]).await;
    assert_eq!(r.status, 200);
    assert_eq!(&r.body[..3], &[0xEF, 0xBB, 0xBF]);
    let csv = String::from_utf8(r.body[3..].to_vec()).unwrap();
    assert!(csv.starts_with("founder,company,stage,follow_up,note,updated_at"), "{csv}");
    assert!(csv.contains(FOUNDER_NAME), "{csv}");

    // An unknown founder link goes back to People with an error.
    let r = c.get("/people/nope", &[]).await;
    assert_eq!(r.status, 303);
    assert!(r.location().starts_with("/people?err=1"), "{}", r.location());

    // Sign-in routes do not exist on a local copy.
    let r = c.post("/auth/demo", "", &[]).await;
    assert_eq!(r.status, 404);
}

#[tokio::test]
async fn guard_refuses_other_sites() {
    let c = start(false).await;
    // A web page posting a form here.
    let r = c.post("/background/sample", "", &[("origin", "https://evil.example")]).await;
    assert_eq!(r.status, 403);
    // DNS rebinding: another host name pointed at this server, even for GET.
    let r = c.get("/people", &[("host", "evil.example")]).await;
    assert_eq!(r.status, 403);
    let r = c.get("/health", &[("host", "evil.example:8080")]).await;
    assert_eq!(r.status, 403);
    // Control: the same POST from its own page passes.
    let own = c.base.clone();
    let r = c.post("/background/sample", "", &[("origin", own.as_str())]).await;
    assert_eq!(r.status, 303);
}

#[tokio::test]
async fn hosted_demo_routes() {
    let c = start(true).await;

    // No session: only the open paths answer.
    let r = c.get("/people", &[]).await;
    assert_eq!((r.status, r.location().as_str()), (303, "/signin"));
    let r = c.get("/health", &[]).await;
    assert_eq!(r.status, 200);

    // A demo account: session cookie, HttpOnly and Secure, then People as "Demo account".
    let r = c.post("/auth/demo", "", &[("x-forwarded-for", "203.0.113.1")]).await;
    assert_eq!((r.status, r.location().as_str()), (303, "/people"));
    let (a, line) = r.session_cookie().expect("sj_sid cookie");
    assert!(line.contains("HttpOnly") && line.contains("Secure"), "{line}");
    let a = a.as_str();
    let r = c.get("/people", &[("cookie", a)]).await;
    assert_eq!(r.status, 200);
    let html = r.text();
    assert!(html.contains("Demo account") && html.contains(FOUNDER_NAME), "{html}");

    // A second demo account is a separate space.
    let r = c.post("/auth/demo", "", &[("x-forwarded-for", "203.0.113.2")]).await;
    let (b, _) = r.session_cookie().expect("second sj_sid cookie");
    let b = b.as_str();
    assert_ne!(a, b);
    let r = c.post(&format!("/drafts/{FOUNDER}/generate"), "mode=template", &[("cookie", a)]).await;
    assert_eq!(r.status, 200);
    assert!(r.text().contains("Fact check"));
    let draft_link = format!("/review?f={FOUNDER}");
    let r = c.get("/review", &[("cookie", a)]).await;
    assert_eq!(r.status, 200);
    assert!(r.text().contains(&draft_link), "A's draft missing from A's review");
    let r = c.get("/review", &[("cookie", b)]).await;
    assert_eq!(r.status, 200);
    assert!(!r.text().contains(FOUNDER), "A's draft leaked into B's review");

    // Every visitor has the free demo pass, so prep opens.
    let r = c.get(&format!("/prep/{FOUNDER}"), &[("cookie", a)]).await;
    assert_eq!(r.status, 200);
    assert!(r.text().contains(FOUNDER_NAME));

    // Log out: the old cookie no longer opens anything; B is untouched.
    let r = c.post("/auth/logout", "", &[("cookie", a)]).await;
    assert_eq!(r.status, 303);
    assert!(r.location().starts_with("/signin"), "{}", r.location());
    let r = c.get("/people", &[("cookie", a)]).await;
    assert_eq!((r.status, r.location().as_str()), (303, "/signin"));
    let r = c.get("/people", &[("cookie", b)]).await;
    assert_eq!(r.status, 200);

    // Ten demo accounts per connection per window; the eleventh is refused.
    for i in 1..=10 {
        let r = c.post("/auth/demo", "", &[("x-forwarded-for", "203.0.113.99")]).await;
        assert_eq!((r.status, r.location().as_str()), (303, "/people"), "demo start {i}");
    }
    let r = c.post("/auth/demo", "", &[("x-forwarded-for", "203.0.113.99")]).await;
    assert_eq!(r.status, 303);
    assert!(r.session_cookie().is_none(), "no session for a refused start");
    let to = r.location();
    assert!(to.starts_with("/signin?err=1"), "{to}");
    let r = c.get(&to, &[]).await;
    assert_eq!(r.status, 200);
    assert!(r.text().contains("Too many demo accounts from this connection."), "{}", r.text());
}
