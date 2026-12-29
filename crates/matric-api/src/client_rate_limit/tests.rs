//! Exercise admission, CORS and the status handler together without a live database.
use super::*;
use axum::{
    body::Body,
    http::{header, HeaderValue, StatusCode},
    middleware::from_fn_with_state,
    routing::get,
    Router,
};
use std::sync::Arc;
use tower::ServiceExt;

const STATUS: &str = "/api/v1/rate-limit/status";
const OVERRIDES: &str = r#"{"web":1,"batch":3}"#;

fn config(overrides: Option<&str>) -> anyhow::Result<RateLimitConfig> {
    crate::parse_rate_limit_config_with_env(|name| match name {
        "RATE_LIMIT_REQUESTS" => Some("2".into()),
        "RATE_LIMIT_PERIOD_SECS" => Some("600".into()),
        "RATE_LIMIT_CLIENT_OVERRIDES" => overrides.map(str::to_owned),
        _ => None,
    })
}

#[test]
fn configuration_validates_before_constructing_any_buckets() {
    for raw in [
        "",
        "[]",
        "null",
        r#"{"a":0}"#,
        r#"{"a":-1}"#,
        r#"{"a":1.5}"#,
        r#"{"a":"2"}"#,
        r#"{"a":1000001}"#,
        r#"{"a":4294967296}"#,
        r#"{"":1}"#,
        r#"{"a b":1}"#,
        r#"{"a":1,"a":2}"#,
        r#"{"a":1}{}"#,
    ] {
        assert!(
            config(Some(raw))
                .unwrap_err()
                .to_string()
                .contains("RATE_LIMIT_CLIENT_OVERRIDES"),
            "{raw}"
        );
    }
    assert!(config(None).unwrap().overrides.is_empty());
    assert!(config(Some("{}")).unwrap().overrides.is_empty());
    let cfg = config(Some(r#"{"web":1,"batch":1000000}"#)).unwrap();
    assert_eq!(cfg.overrides["batch"], 1_000_000);
    assert_eq!(cfg.requests, 2);
}

async fn app(limits: Option<RateLimits>, hosted: bool) -> Router {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://unused:unused@127.0.0.1:9/unused")
        .unwrap();
    let mut state =
        crate::tests::build_call_api_test_state(matric_db::Database::new(pool), "unused").await;
    state.multi_tenant = hosted;
    let keyed = limits.as_ref().is_some_and(RateLimits::has_overrides);
    state.rate_limiter = limits.map(Arc::new);
    Router::new()
        .route(STATUS, get(crate::rate_limit_status))
        .route("/health", get(|| async { StatusCode::OK }))
        .route("/livez", get(|| async { StatusCode::OK }))
        .layer(from_fn_with_state(
            state.clone(),
            crate::rate_limit_middleware,
        ))
        .layer(crate::cors_layer(
            vec![HeaderValue::from_static("https://ui.example")],
            keyed,
        ))
        .with_state(state)
}

fn limits() -> RateLimits {
    RateLimits::new(config(Some(OVERRIDES)).unwrap()).unwrap()
}

fn request(path: &str, client: Option<&str>) -> Request {
    let mut req = Request::builder()
        .uri(path)
        .header(header::ORIGIN, "https://ui.example")
        .body(Body::empty())
        .unwrap();
    if let Some(client_id) = client {
        req.extensions_mut().insert(Auth {
            principal: AuthPrincipal::OAuthClient {
                client_id: client_id.into(),
                scope: "read".into(),
                user_id: Some("same-user".into()),
            },
        });
    }
    req
}

async fn call(router: &Router, id: Option<&str>) -> Response {
    router.clone().oneshot(request(STATUS, id)).await.unwrap()
}

fn assert_capacity(response: &Response, limit: u32, remaining: u32, denied: bool) {
    let headers = response.headers();
    assert_eq!(
        headers["ratelimit-policy"],
        format!("\"api\";q={limit};w=600")
    );
    assert!(!headers.contains_key("x-ratelimit-limit"));
    assert!(headers
        .get_all(header::VARY)
        .iter()
        .any(|h| h == "Authorization"));
    let exposed = headers[header::ACCESS_CONTROL_EXPOSE_HEADERS]
        .to_str()
        .unwrap();
    assert!(exposed.split(',').any(|h| h.trim() == "ratelimit"));
    assert!(exposed.contains("ratelimit-policy"));
    if denied {
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        let retry = headers[header::RETRY_AFTER].to_str().unwrap();
        assert_eq!(headers["ratelimit"], format!("\"api\";r=0;t={retry}"));
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    } else {
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(headers["ratelimit"], format!("\"api\";r={remaining}"));
        assert!(!headers.contains_key(header::RETRY_AFTER));
    }
}

#[tokio::test]
async fn independent_quotas_and_caller_only_status() {
    let router = app(Some(limits()), false).await;
    assert_capacity(&call(&router, Some("web")).await, 1, 0, false);
    let batch = call(&router, Some("batch")).await;
    assert_capacity(&batch, 3, 2, false);
    let body = axum::body::to_bytes(batch.into_body(), 4096).await.unwrap();
    let status: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        status["quota"],
        serde_json::json!({"limit":3, "remaining":2, "period_secs":600})
    );
    assert!(!status.to_string().contains("batch"));
    assert!(!status.to_string().contains("web"));
    assert_capacity(&call(&router, Some("web")).await, 1, 0, true);
    for left in [1, 0] {
        assert_capacity(&call(&router, Some("batch")).await, 3, left, false);
    }
    assert_capacity(&call(&router, Some("batch")).await, 3, 0, true);
    assert_capacity(&call(&router, None).await, 2, 1, false);
}

#[tokio::test]
async fn unknown_anonymous_and_public_requests_share_one_default() {
    let router = app(Some(limits()), false).await;
    let probe = router
        .clone()
        .oneshot(request("/livez", None))
        .await
        .unwrap();
    assert!(!probe.headers().contains_key("ratelimit"));
    let mut unknown = request(STATUS, Some("unlisted"));
    unknown
        .headers_mut()
        .insert("azp", HeaderValue::from_static("batch"));
    assert_capacity(&router.clone().oneshot(unknown).await.unwrap(), 2, 1, false);
    let mut anonymous = request(STATUS, None);
    anonymous.extensions_mut().insert(Auth {
        principal: AuthPrincipal::Anonymous,
    });
    assert_capacity(
        &router.clone().oneshot(anonymous).await.unwrap(),
        2,
        0,
        false,
    );
    for id in [None, Some("other"), Some("Batch")] {
        assert_capacity(&call(&router, id).await, 2, 0, true);
    }
    let mut api_key = request(STATUS, None);
    api_key.extensions_mut().insert(Auth {
        principal: AuthPrincipal::ApiKey {
            key_id: uuid::Uuid::new_v4(),
            scope: "read".into(),
        },
    });
    assert_capacity(&router.clone().oneshot(api_key).await.unwrap(), 2, 0, true);
    let public = router
        .clone()
        .oneshot(request("/health", Some("batch")))
        .await
        .unwrap();
    assert_capacity(&public, 2, 0, true);
    assert_capacity(&call(&router, Some("batch")).await, 3, 2, false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_requests_cannot_spend_another_clients_capacity() {
    let router = app(Some(limits()), false).await;
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..10 {
        for id in ["batch", "web", "unknown"] {
            let app = router.clone();
            tasks.spawn(async move { (id, call(&app, Some(id)).await.status()) });
        }
    }
    let mut admitted = BTreeMap::<_, usize>::new();
    while let Some(result) = tasks.join_next().await {
        let (id, status) = result.unwrap();
        match status {
            StatusCode::OK => *admitted.entry(id).or_default() += 1,
            StatusCode::TOO_MANY_REQUESTS => {}
            _ => panic!("unexpected status {status}"),
        }
    }
    assert_eq!(
        admitted,
        BTreeMap::from([("batch", 3), ("web", 1), ("unknown", 2)])
    );
}

#[tokio::test]
async fn large_batch_override_is_reported_without_hosted_clamping() {
    let cfg = config(Some(r#"{"batch":12000}"#)).unwrap();
    let router = app(Some(RateLimits::new(cfg).unwrap()), false).await;
    assert_capacity(&call(&router, Some("batch")).await, 12_000, 11_999, false);
}

#[tokio::test]
async fn hosted_protected_routes_still_require_the_shared_gate() {
    let router = app(Some(limits()), true).await;
    let response = call(&router, Some("batch")).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(!response.headers().contains_key("ratelimit"));
}

#[tokio::test]
async fn current_rate_limit_rejection_covers_disabled_allowed_and_denied() {
    let disabled = app(None, false).await;
    for _ in 0..3 {
        let response = call(&disabled, Some("web")).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(!response.headers().contains_key("ratelimit"));
    }

    let mut cfg = config(None).unwrap();
    cfg.requests = 1;
    let router = app(Some(RateLimits::new(cfg).unwrap()), false).await;
    let allowed = call(&router, Some("web")).await;
    assert_eq!(allowed.status(), StatusCode::OK);
    assert!(!allowed.headers().contains_key("ratelimit"));
    assert!(!allowed.headers().contains_key("ratelimit-policy"));
    let body = axum::body::to_bytes(allowed.into_body(), 4096)
        .await
        .unwrap();
    let status: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(status.get("quota").is_none());
    let response = call(&router, Some("batch")).await;
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.headers()[header::RETRY_AFTER], "600");
    assert_eq!(
        response
            .headers()
            .get_all(header::RETRY_AFTER)
            .iter()
            .count(),
        1
    );
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert!(!response.headers().contains_key("ratelimit"));
    assert!(!response.headers().contains_key("ratelimit-policy"));
    assert!(!response.headers().contains_key("x-ratelimit-limit"));

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        problem["type"],
        "https://fortemi.com/problems/rate-limit-exceeded"
    );
    assert_eq!(problem["status"], 429);
    assert!(problem.get("retry_after").is_none());
}

#[cfg(any(feature = "hosted-auth", feature = "otel"))]
mod features;
