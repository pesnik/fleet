//! Local HTTP API: 127.0.0.1 only, bearer token, Host-header check.

use anyhow::{Context, Result};
use axum::extract::{Query, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use fleet_core::store::Store;
use fleet_core::LimitMode;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub struct AppState {
    store: Mutex<Store>,
    token: String,
    port: u16,
}

pub fn token_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("fleet")
        .join("token")
}

/// Read the API token, generating it (mode 0600) on first use.
pub fn load_or_create_token(path: &Path) -> Result<String> {
    if let Ok(t) = std::fs::read_to_string(path) {
        let t = t.trim().to_string();
        if t.len() >= 32 {
            return Ok(t);
        }
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut raw = [0u8; 32];
    getrandom::getrandom(&mut raw).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    write_private(path, &token)?;
    Ok(token)
}

#[cfg(unix)]
fn write_private(path: &Path, content: &str) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(content.as_bytes())?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
fn write_private(path: &Path, content: &str) -> Result<()> {
    Ok(std::fs::write(path, content)?)
}

/// DNS-rebinding guard: only our own literal origins are accepted.
pub fn host_allowed(host: Option<&str>, port: u16) -> bool {
    host.is_some_and(|h| h == format!("127.0.0.1:{port}") || h == format!("localhost:{port}"))
}

fn token_matches(header: Option<&str>, token: &str) -> bool {
    let Some(given) = header.and_then(|h| h.strip_prefix("Bearer ")) else {
        return false;
    };
    // Constant-time comparison.
    given.len() == token.len()
        && given
            .bytes()
            .zip(token.bytes())
            .fold(0u8, |a, (x, y)| a | (x ^ y))
            == 0
}

fn header_str(h: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    h.get(name).and_then(|v| v.to_str().ok())
}

async fn guard(State(st): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    if !host_allowed(header_str(req.headers(), header::HOST), st.port) {
        return (StatusCode::FORBIDDEN, "bad host").into_response();
    }
    if req.uri().path() != "/healthz"
        && !token_matches(header_str(req.headers(), header::AUTHORIZATION), &st.token)
    {
        return (StatusCode::UNAUTHORIZED, "missing or invalid bearer token").into_response();
    }
    next.run(req).await
}

fn flag(q: &HashMap<String, String>, k: &str) -> bool {
    q.get(k)
        .is_some_and(|v| matches!(v.as_str(), "" | "1" | "true" | "yes"))
}

type ApiResult = Result<Json<Value>, (StatusCode, Json<Value>)>;

fn api(r: Result<Value>) -> ApiResult {
    r.map(Json).map_err(|e| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": format!("{e:#}")})),
        )
    })
}

pub fn router(st: Arc<AppState>) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route(
            "/v1/status",
            get(|State(s): State<Arc<AppState>>| async move {
                api(crate::status_json(&s.store.lock().unwrap(), &[]))
            }),
        )
        .route(
            "/v1/accounts",
            get(|State(s): State<Arc<AppState>>| async move {
                api(crate::accounts_json(&s.store.lock().unwrap()))
            }),
        )
        .route(
            "/v1/homes",
            get(|State(s): State<Arc<AppState>>| async move {
                api(crate::homes_json(&s.store.lock().unwrap()))
            }),
        )
        .route(
            "/v1/sessions",
            get(
                |State(s): State<Arc<AppState>>, Query(q): Query<HashMap<String, String>>| async move {
                    api(crate::sessions_json(
                        &s.store.lock().unwrap(),
                        flag(&q, "all"),
                        flag(&q, "waiting"),
                    ))
                },
            ),
        )
        .route(
            "/v1/pick",
            get(|State(s): State<Arc<AppState>>| async move {
                api(crate::pick_json(&s.store.lock().unwrap(), None))
            }),
        )
        .route(
            "/v1/conversations",
            get(
                |State(s): State<Arc<AppState>>, Query(q): Query<HashMap<String, String>>| async move {
                    let since = q.get("since").map_or("7d", String::as_str);
                    let limit = q.get("limit").and_then(|l| l.parse().ok()).unwrap_or(30usize).min(200);
                    api(crate::recent_json(&s.store.lock().unwrap(), since, limit))
                },
            ),
        )
        .route(
            "/v1/usage",
            get(
                |State(s): State<Arc<AppState>>, Query(q): Query<HashMap<String, String>>| async move {
                    let since = q.get("since").map_or("7d", String::as_str);
                    let by = q.get("by").map_or("account", String::as_str);
                    api(crate::usage_json(&s.store.lock().unwrap(), since, by, q.get("agent").map(String::as_str)))
                },
            ),
        )
        .layer(middleware::from_fn_with_state(st.clone(), guard))
        .with_state(st)
}

pub async fn run(port: u16) -> Result<()> {
    let token = load_or_create_token(&token_path())?;
    let state = Arc::new(AppState {
        store: Mutex::new(Store::open_default()?),
        token,
        port,
    });

    // Background cached sync on its own connection so reads aren't blocked.
    tokio::spawn(async {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            tick.tick().await;
            let res = tokio::task::spawn_blocking(|| -> Result<()> {
                crate::run_sync(&Store::open_default()?, LimitMode::Cached, true)?;
                Ok(())
            })
            .await;
            match res {
                Ok(Ok(())) => {}
                Ok(Err(e)) => eprintln!("fleet: background sync failed: {e:#}"),
                Err(e) => eprintln!("fleet: background sync panicked: {e}"),
            }
        }
    });

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .with_context(|| format!("binding 127.0.0.1:{port}"))?;
    eprintln!(
        "fleet: listening on http://127.0.0.1:{port} (token in {})",
        token_path().display()
    );
    axum::serve(listener, router(state))
        .with_graceful_shutdown(async {
            tokio::signal::ctrl_c().await.ok();
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use tower::ServiceExt;

    fn app() -> Router {
        router(Arc::new(AppState {
            store: Mutex::new(Store::open_in_memory().unwrap()),
            token: "t".repeat(64),
            port: 7878,
        }))
    }

    async fn get_status(path: &str, host: Option<&str>, auth: Option<&str>) -> StatusCode {
        let mut b = axum::http::Request::builder().uri(path);
        if let Some(h) = host {
            b = b.header("host", h);
        }
        if let Some(a) = auth {
            b = b.header("authorization", a);
        }
        app()
            .oneshot(b.body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    }

    #[test]
    fn host_header_check() {
        assert!(host_allowed(Some("127.0.0.1:7878"), 7878));
        assert!(host_allowed(Some("localhost:7878"), 7878));
        assert!(!host_allowed(Some("evil.example:7878"), 7878));
        assert!(!host_allowed(Some("127.0.0.1:1"), 7878));
        assert!(!host_allowed(Some("localhost"), 7878));
        assert!(!host_allowed(None, 7878));
    }

    #[tokio::test]
    async fn auth_and_host_enforced() {
        let good = format!("Bearer {}", "t".repeat(64));
        assert_eq!(
            get_status("/healthz", Some("localhost:7878"), None).await,
            StatusCode::OK
        );
        assert_eq!(
            get_status("/healthz", Some("evil.com"), None).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            get_status("/v1/status", Some("localhost:7878"), None).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            get_status("/v1/status", Some("localhost:7878"), Some("Bearer nope")).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            get_status("/v1/status", Some("evil.com"), Some(&good)).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            get_status("/v1/status", Some("127.0.0.1:7878"), Some(&good)).await,
            StatusCode::OK
        );
        assert_eq!(
            get_status("/v1/usage?by=bogus", Some("127.0.0.1:7878"), Some(&good)).await,
            StatusCode::BAD_REQUEST
        );
        for path in ["/v1/accounts", "/v1/homes", "/v1/usage?by=home"] {
            assert_eq!(
                get_status(path, Some("127.0.0.1:7878"), Some(&good)).await,
                StatusCode::OK,
                "{path}"
            );
        }
        assert_eq!(
            get_status(
                "/v1/sessions?all=&waiting=true",
                Some("127.0.0.1:7878"),
                Some(&good)
            )
            .await,
            StatusCode::OK
        );
    }

    #[test]
    fn token_is_generated_once_with_private_mode() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("fleet/token");
        let a = load_or_create_token(&p).unwrap();
        assert_eq!(a.len(), 64);
        assert_eq!(load_or_create_token(&p).unwrap(), a);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
}
