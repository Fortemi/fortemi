//! Endpoint-level tests for the chat model list and chat POST paths (#1347).
//!
//! Every provider here is an in-process mock bound to loopback; no real
//! provider, Ollama or production service is contacted.

use super::*;
use crate::InferenceRuntime;
use axum::routing::{get, post};
use axum::Router;
use matric_db::Database;
use matric_inference::provider::ProviderConfig;
use matric_inference::{ProviderCapability, ProviderHealth, ProviderRegistry};
use std::net::SocketAddr;
use std::sync::atomic::AtomicUsize;
use std::sync::Mutex;

/// Request counters and observed headers for one mock provider.
#[derive(Clone, Default)]
struct MockLog {
    models_hits: Arc<AtomicUsize>,
    chat_hits: Arc<AtomicUsize>,
    tags_hits: Arc<AtomicUsize>,
    auth_headers: Arc<Mutex<Vec<String>>>,
}

async fn serve(router: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    addr
}

/// OpenAI-compatible mock: `/v1/models` lists `models` (id, context_length),
/// `/v1/chat/completions` answers with fixed content.
async fn openai_mock(models: Vec<(&'static str, usize)>) -> (SocketAddr, MockLog) {
    let log = MockLog::default();
    let models_log = log.clone();
    let chat_log = log.clone();
    let body = serde_json::json!({
        "data": models
            .iter()
            .map(|(id, ctx)| serde_json::json!({"id": id, "context_length": ctx}))
            .collect::<Vec<_>>()
    });
    let router = Router::new()
        .route(
            "/v1/models",
            get(move |headers: HeaderMap| {
                let log = models_log.clone();
                let body = body.clone();
                async move {
                    log.models_hits.fetch_add(1, Ordering::SeqCst);
                    if let Some(auth) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
                        log.auth_headers.lock().unwrap().push(auth.to_string());
                    }
                    Json(body)
                }
            }),
        )
        .route(
            "/v1/chat/completions",
            post(move || {
                let log = chat_log.clone();
                async move {
                    log.chat_hits.fetch_add(1, Ordering::SeqCst);
                    Json(serde_json::json!({
                        "id": "chatcmpl-test",
                        "choices": [{
                            "index": 0,
                            "message": {"role": "assistant", "content": "ok"},
                            "finish_reason": "stop"
                        }]
                    }))
                }
            }),
        );
    (serve(router).await, log)
}

/// Ollama mock answering `/api/tags` with `names`.
async fn ollama_mock(names: Vec<&'static str>) -> (SocketAddr, MockLog) {
    let log = MockLog::default();
    let tags_log = log.clone();
    let body = serde_json::json!({
        "models": names
            .iter()
            .map(|n| serde_json::json!({"name": n, "size": 1}))
            .collect::<Vec<_>>()
    });
    let router = Router::new().route(
        "/api/tags",
        get(move || {
            let log = tags_log.clone();
            let body = body.clone();
            async move {
                log.tags_hits.fetch_add(1, Ordering::SeqCst);
                Json(body)
            }
        }),
    );
    (serve(router).await, log)
}

/// A listener that accepts connections and never answers.
async fn hung_endpoint() -> SocketAddr {
    use tokio::io::AsyncReadExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf).await;
                tokio::time::sleep(Duration::from_secs(60)).await;
            });
        }
    });
    addr
}

fn provider(id: &str, base_url: String, key: Option<&str>, is_default: bool) -> ProviderConfig {
    ProviderConfig {
        id: id.to_string(),
        base_url,
        api_key: key.map(str::to_string),
        capabilities: vec![ProviderCapability::Generation],
        timeout: Duration::from_secs(30),
        is_default,
        health: ProviderHealth::Unknown,
        http_referer: None,
        x_title: None,
    }
}

/// Build an `AppState` whose registry holds `providers`, with `default_id`
/// default and its generation backend on `default_model`.
async fn state_with(
    providers: Vec<ProviderConfig>,
    default_id: &str,
    default_model: &str,
) -> AppState {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://unused:unused@127.0.0.1:9/unused")
        .expect("lazy pool");
    let mut state = crate::tests::build_call_api_test_state(Database::new(pool), "unused").await;
    let mut registry = ProviderRegistry::new(default_id.to_string());
    for p in providers {
        registry.register(p);
    }
    let backend = registry
        .resolve_generation_boxed(&format!("{default_id}:{default_model}"))
        .expect("default backend");
    state.inference_runtime = Arc::new(std::sync::RwLock::new(InferenceRuntime {
        generation_backend: Some(Arc::from(backend)),
        provider_registry: Arc::new(registry),
    }));
    state.chat_semaphore = Some(Arc::new(tokio::sync::Semaphore::new(4)));
    state.inference_available = Arc::new(std::sync::atomic::AtomicBool::new(true));
    state
}

fn closed_ollama() -> ProviderConfig {
    // Port 1 refuses connections immediately: discovery fails fast.
    provider("ollama", "http://127.0.0.1:1".to_string(), None, false)
}

async fn body_json(response: Response) -> (StatusCode, serde_json::Value) {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

async fn list(state: &AppState) -> (StatusCode, serde_json::Value) {
    body_json(list_chat_models(State(state.clone())).await.into_response()).await
}

fn entry<'a>(body: &'a serde_json::Value, model: &str) -> &'a serde_json::Value {
    body["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["model"] == model)
        .unwrap_or_else(|| panic!("model {model} not listed in {body}"))
}

// ---------------------------------------------------------------------------
// F1: metadata fetch goes through the destination policy
// ---------------------------------------------------------------------------

#[tokio::test]
async fn list_fetches_metadata_through_policy_client_and_caches_it() {
    let (addr, log) = openai_mock(vec![("proxy-model", 272_000)]).await;
    let state = state_with(
        vec![
            closed_ollama(),
            provider(
                "llamacpp",
                format!("http://{addr}/v1"),
                Some("test-key"),
                true,
            ),
        ],
        "llamacpp",
        "proxy-model",
    )
    .await;

    let (status, body) = list(&state).await;
    assert_eq!(status, StatusCode::OK);
    let info = entry(&body, "proxy-model");
    assert_eq!(info["context_window"], 272_000);
    assert_eq!(info["context_window_source"], "provider");
    assert_eq!(body["default_model"], "proxy-model");

    // A second list is served from the shared catalog: no new outbound call.
    let (_, again) = list(&state).await;
    assert_eq!(entry(&again, "proxy-model")["context_window"], 272_000);
    assert_eq!(log.models_hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        log.auth_headers.lock().unwrap().as_slice(),
        ["Bearer test-key"]
    );
}

#[tokio::test]
async fn list_does_not_contact_destination_the_policy_denies() {
    // Hosted policy: loopback plain-http destinations are not approved, so the
    // metadata fetch must not be made (and no credential sent) even though the
    // provider is registered. The entry is still listed from fallbacks.
    let (addr, log) = openai_mock(vec![("proxy-model", 272_000)]).await;
    let mut state = state_with(
        vec![
            closed_ollama(),
            provider(
                "llamacpp",
                format!("http://{addr}/v1"),
                Some("test-key"),
                true,
            ),
        ],
        "llamacpp",
        "proxy-model",
    )
    .await;
    state.inference_destination_policy = Arc::new(
        matric_inference::destination_policy::OutboundDestinationPolicy::new(true, None).unwrap(),
    );

    let (status, body) = list(&state).await;
    assert_eq!(status, StatusCode::OK);
    let info = entry(&body, "proxy-model");
    assert_eq!(info["context_window_source"], "default");
    assert!(info["context_window"].as_u64().unwrap() > 0);
    assert_eq!(log.models_hits.load(Ordering::SeqCst), 0);
    assert!(log.auth_headers.lock().unwrap().is_empty());
}

#[tokio::test]
async fn list_override_skips_the_metadata_fetch_entirely() {
    let (addr, log) = openai_mock(vec![("override-model", 111_111)]).await;
    let state = state_with(
        vec![
            closed_ollama(),
            provider("llamacpp", format!("http://{addr}/v1"), None, true),
        ],
        "llamacpp",
        "override-model",
    )
    .await;
    // Provider-specific key so the process-global env of other tests is unused.
    let config = ContextWindowConfig::parse(Some("llamacpp:override-model=5000"), None);
    let reported = provider_reported_context(
        &state,
        &config,
        state.provider_registry().get_provider("llamacpp").unwrap(),
        "override-model",
    )
    .await;
    assert_eq!(reported, ProviderContextReport::default());
    assert_eq!(log.models_hits.load(Ordering::SeqCst), 0);
}

// ---------------------------------------------------------------------------
// F4: a hung Ollama does not stall the other providers' entries
// ---------------------------------------------------------------------------

#[tokio::test]
async fn hung_ollama_is_bounded_and_does_not_drop_other_entries() {
    let hung = hung_endpoint().await;
    let (addr, _) = openai_mock(vec![("proxy-model", 64_000)]).await;
    let state = state_with(
        vec![
            provider("ollama", format!("http://{hung}"), None, false),
            provider("llamacpp", format!("http://{addr}/v1"), None, true),
        ],
        "llamacpp",
        "proxy-model",
    )
    .await;

    let started = std::time::Instant::now();
    let (status, body) = list(&state).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "bounded by the discovery deadline, took {:?}",
        started.elapsed()
    );
    assert_eq!(entry(&body, "proxy-model")["context_window"], 64_000);
}

#[tokio::test]
async fn hung_metadata_provider_does_not_delay_the_default_entry_beyond_the_cold_wait() {
    let hung = hung_endpoint().await;
    let (addr, _) = openai_mock(vec![("gpt-default", 99_000)]).await;
    let configured_openai_model = configured_generation_model("openai").unwrap();
    let state = state_with(
        vec![
            closed_ollama(),
            provider("llamacpp", format!("http://{addr}/v1"), None, true),
            provider("openai", format!("http://{hung}/v1"), Some("k"), false),
        ],
        "llamacpp",
        "gpt-default",
    )
    .await;

    let started = std::time::Instant::now();
    let (status, body) = list(&state).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "cold wait bounds the hung provider, took {:?}",
        started.elapsed()
    );
    assert_eq!(entry(&body, "gpt-default")["context_window"], 99_000);
    let openai = entry(&body, &format!("openai:{configured_openai_model}"));
    assert_eq!(openai["context_window_source"], "default");
}

// ---------------------------------------------------------------------------
// F7: classification and embedding filtering on the endpoint
// ---------------------------------------------------------------------------

#[tokio::test]
async fn list_excludes_embedding_only_ollama_models_and_keeps_aliases() {
    let (ollama, _) = ollama_mock(vec!["nomic-embed-text", "Nomic-Embed-Large", "qwen3:8b"]).await;
    let (addr, _) = openai_mock(vec![]).await;
    let state = state_with(
        vec![
            provider("ollama", format!("http://{ollama}"), None, false),
            provider("llamacpp", format!("http://{addr}/v1"), None, true),
        ],
        "llamacpp",
        // Configured generation model whose name looks like an embedder.
        "team-embed-assistant",
    )
    .await;

    let (status, body) = list(&state).await;
    assert_eq!(status, StatusCode::OK);
    let models: Vec<&str> = body["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["model"].as_str().unwrap())
        .collect();
    assert!(models.contains(&"team-embed-assistant"), "{models:?}");
    assert!(models.contains(&"ollama:qwen3:8b"), "{models:?}");
    assert!(!models.iter().any(|m| m.to_lowercase().contains("nomic")));
    let alias = entry(&body, "team-embed-assistant");
    assert_eq!(alias["kind"], "chat");
    assert!(alias["context_window"].as_u64().unwrap() > 0);
    for m in body["models"].as_array().unwrap() {
        assert_eq!(m["kind"], "chat");
        assert!(m["context_window"].as_u64().unwrap() > 0);
    }
}

#[tokio::test]
async fn list_is_200_when_only_ollama_is_down_and_a_provider_is_configured() {
    let (addr, _) = openai_mock(vec![]).await;
    let state = state_with(
        vec![
            closed_ollama(),
            provider("llamacpp", format!("http://{addr}/v1"), None, true),
        ],
        "llamacpp",
        "m",
    )
    .await;
    let (status, body) = list(&state).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(entry(&body, "m")["context_window_source"], "default");
}

// ---------------------------------------------------------------------------
// F2: qualified slugs advertised by GET work on both POST endpoints
// ---------------------------------------------------------------------------

fn chat_request(model: Option<&str>) -> ChatRequest {
    ChatRequest {
        input: "hello".to_string(),
        model: model.map(str::to_string),
        context: None,
    }
}

async fn sync_post(state: &AppState, model: Option<&str>) -> (StatusCode, serde_json::Value) {
    body_json(
        chat_handler(State(state.clone()), Json(chat_request(model)))
            .await
            .into_response(),
    )
    .await
}

async fn stream_post(state: &AppState, model: Option<&str>) -> StatusCode {
    chat_stream_handler(
        State(state.clone()),
        HeaderMap::new(),
        Json(chat_request(model)),
    )
    .await
    .status()
}

async fn target_status(state: &AppState, slug: &str) -> Result<(String, String), StatusCode> {
    let backend = state.generation_backend().unwrap();
    match resolve_chat_target(state, Some(slug), &backend).await {
        Ok(target) => Ok((target.provider_id, target.model)),
        Err(response) => Err(response.status()),
    }
}

/// Default provider llama.cpp (non-Ollama), Ollama with an installed model, and
/// a non-default OpenAI provider. Returns the state and the OpenAI model name.
async fn matrix_state() -> (AppState, String) {
    let (ollama, _) = ollama_mock(vec!["qwen3:8b", "nomic-embed-text"]).await;
    let (llama, _) = openai_mock(vec![("proxy-model", 131_072)]).await;
    let openai_model = configured_generation_model("openai").unwrap();
    let openai_models: Vec<(&'static str, usize)> =
        vec![(Box::leak(openai_model.clone().into_boxed_str()), 272_000)];
    let (openai, _) = openai_mock(openai_models).await;
    let state = state_with(
        vec![
            provider("ollama", format!("http://{ollama}"), None, false),
            provider("llamacpp", format!("http://{llama}/v1"), None, true),
            provider("openai", format!("http://{openai}/v1"), Some("k"), false),
        ],
        "llamacpp",
        "proxy-model",
    )
    .await;
    (state, openai_model)
}

#[tokio::test]
async fn qualified_ollama_slug_validates_the_parsed_model_with_a_non_ollama_default() {
    let (state, _) = matrix_state().await;

    // The slug GET advertises for a non-default Ollama model resolves.
    assert_eq!(
        target_status(&state, "ollama:qwen3:8b").await,
        Ok(("ollama".to_string(), "qwen3:8b".to_string()))
    );
    // A bare name routes to the default (non-Ollama) provider, unvalidated
    // against Ollama's catalog.
    assert_eq!(
        target_status(&state, "qwen3:8b").await,
        Ok(("llamacpp".to_string(), "qwen3:8b".to_string()))
    );
    // Not installed / embedding-only are still rejected, by parsed name.
    assert_eq!(
        target_status(&state, "ollama:not-installed").await,
        Err(StatusCode::BAD_REQUEST)
    );
    assert_eq!(
        target_status(&state, "ollama:nomic-embed-text").await,
        Err(StatusCode::BAD_REQUEST)
    );
}

#[tokio::test]
async fn ollama_default_provider_still_validates_bare_names() {
    let (ollama, _) = ollama_mock(vec!["qwen3:8b", "nomic-embed-text"]).await;
    let mut ollama_cfg = provider("ollama", format!("http://{ollama}"), None, true);
    ollama_cfg.capabilities = vec![ProviderCapability::Generation];
    let state = state_with(vec![ollama_cfg], "ollama", "qwen3:8b").await;
    assert_eq!(
        target_status(&state, "qwen3:8b").await,
        Ok(("ollama".to_string(), "qwen3:8b".to_string()))
    );
    assert_eq!(
        target_status(&state, "ollama:qwen3:8b").await,
        Ok(("ollama".to_string(), "qwen3:8b".to_string()))
    );
    assert_eq!(
        target_status(&state, "ghost:1b").await,
        Err(StatusCode::BAD_REQUEST)
    );
}

#[tokio::test]
async fn every_advertised_slug_is_accepted_by_sync_and_stream_post() {
    let (state, openai_model) = matrix_state().await;
    let (status, listed) = list(&state).await;
    assert_eq!(status, StatusCode::OK);
    let slugs: Vec<String> = listed["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["model"].as_str().unwrap().to_string())
        .collect();
    for expected in [
        "proxy-model".to_string(),
        "ollama:qwen3:8b".to_string(),
        format!("openai:{openai_model}"),
    ] {
        assert!(
            slugs.contains(&expected),
            "{expected} missing from {slugs:?}"
        );
    }
    assert!(!slugs.iter().any(|s| s.contains("nomic")));

    for slug in &slugs {
        // Routing/validation accepts every advertised slug.
        assert!(
            target_status(&state, slug).await.is_ok(),
            "{slug} rejected by validation"
        );
        // Generation is mocked only for the OpenAI-compatible providers; the
        // Ollama backend would use the process environment, so it is covered at
        // the resolution level above rather than by a live POST.
        if slug.starts_with("ollama:") {
            continue;
        }
        let (post_status, body) = sync_post(&state, Some(slug)).await;
        assert_eq!(post_status, StatusCode::OK, "sync POST {slug}: {body}");
        assert_eq!(
            stream_post(&state, Some(slug)).await,
            StatusCode::OK,
            "stream POST {slug}"
        );
    }
}

// ---------------------------------------------------------------------------
// F6: GET and POST agree on identity and metadata for the same selection
// ---------------------------------------------------------------------------

fn identity(info: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "model": info["model"],
        "kind": info["kind"],
        "context_window": info["context_window"],
        "context_window_source": info["context_window_source"],
        "estimated_available_context": info["estimated_available_context"],
    })
}

#[tokio::test]
async fn get_and_post_report_the_same_model_info_for_a_non_default_provider_model() {
    let (state, openai_model) = matrix_state().await;
    let slug = format!("openai:{openai_model}");

    let (_, listed) = list(&state).await;
    let get_info = entry(&listed, &slug).clone();
    assert_eq!(get_info["context_window"], 272_000);
    assert_eq!(get_info["context_window_source"], "provider");

    let (status, posted) = sync_post(&state, Some(&slug)).await;
    assert_eq!(status, StatusCode::OK, "{posted}");
    let post_info = &posted["model_info"];
    assert_eq!(post_info["model"], slug, "qualified identity preserved");
    assert_eq!(identity(post_info), identity(&get_info));
}

#[tokio::test]
async fn get_and_post_agree_for_default_provider_model_and_unknown_model() {
    let (state, _) = matrix_state().await;
    let (_, listed) = list(&state).await;

    // Default model: bare slug on both, same provider metadata.
    let (status, posted) = sync_post(&state, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        identity(&posted["model_info"]),
        identity(entry(&listed, "proxy-model"))
    );
    assert_eq!(posted["model_info"]["context_window"], 131_072);

    // A selected non-default model the provider does not list: both fall back
    // to the same default tier under the same qualified identity.
    let (status, posted) = sync_post(&state, Some("openai:unlisted-model")).await;
    assert_eq!(status, StatusCode::OK, "{posted}");
    assert_eq!(posted["model_info"]["model"], "openai:unlisted-model");
    assert_eq!(posted["model_info"]["context_window_source"], "default");
    assert!(posted["model_info"]["context_window"].as_u64().unwrap() > 0);
}
