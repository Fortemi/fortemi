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

/// Ollama mock answering `/api/tags` with `names` and `/api/chat` (sync and
/// streaming) with fixed content.
async fn ollama_mock(names: Vec<&'static str>) -> (SocketAddr, MockLog) {
    ollama_mock_with_tags_delay(names, Duration::ZERO).await
}

/// [`ollama_mock`] whose `/api/tags` answers only after `tags_delay` (a hung
/// discovery endpoint when large) while generation stays responsive.
async fn ollama_mock_with_tags_delay(
    names: Vec<&'static str>,
    tags_delay: Duration,
) -> (SocketAddr, MockLog) {
    let log = MockLog::default();
    let tags_log = log.clone();
    let chat_log = log.clone();
    let body = serde_json::json!({
        "models": names
            .iter()
            .map(|n| {
                serde_json::json!({
                    "name": n,
                    "size": 1,
                    "details": {"family": "testfam", "parameter_size": "7B"}
                })
            })
            .collect::<Vec<_>>()
    });
    let router = Router::new()
        .route(
            "/api/tags",
            get(move || {
                let log = tags_log.clone();
                let body = body.clone();
                async move {
                    log.tags_hits.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(tags_delay).await;
                    Json(body)
                }
            }),
        )
        .route(
            "/api/chat",
            post(move |Json(req): Json<serde_json::Value>| {
                let log = chat_log.clone();
                async move {
                    log.chat_hits.fetch_add(1, Ordering::SeqCst);
                    if req["stream"] == true {
                        let lines = "{\"message\":{\"role\":\"assistant\",\"content\":\"ok\"},\"done\":false}\n{\"done\":true}\n";
                        ([(header::CONTENT_TYPE, "application/x-ndjson")], lines).into_response()
                    } else {
                        Json(serde_json::json!({
                            "message": {"role": "assistant", "content": "ok"},
                            "done": true
                        }))
                        .into_response()
                    }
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
        backend_generation: 0,
        default_available: Some(true),
        generation_backend: Some(Arc::from(backend)),
        provider_registry: Arc::new(registry),
    }));
    state.chat_semaphore = Some(Arc::new(tokio::sync::Semaphore::new(4)));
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
async fn list_and_post_mark_expired_provider_context_stale() {
    use matric_inference::chat_catalog::{CatalogConfig, ProviderModelCatalog};
    let (addr, _) = openai_mock(vec![("proxy-model", 8192)]).await;
    let mut state = state_with(
        vec![
            closed_ollama(),
            provider("llamacpp", format!("http://{addr}/v1"), None, true),
        ],
        "llamacpp",
        "proxy-model",
    )
    .await;
    state.chat_model_catalog = Arc::new(ProviderModelCatalog::new(CatalogConfig {
        fresh_ttl: Duration::ZERO,
        ..Default::default()
    }));
    let (_, body) = list(&state).await;
    let info = entry(&body, "proxy-model");
    assert_eq!(info["context_window"], 8192);
    assert_eq!(info["context_window_stale"], true);
    let (_, posted) = sync_post(&state, None).await;
    assert_eq!(posted["model_info"]["context_window_stale"], true);
}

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
    assert_eq!(info["context_window_stale"], false);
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
    assert_eq!(reported, (ProviderContextReport::default(), false));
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
    let (ollama, _) = ollama_mock(vec![
        "nomic-embed-text",
        "Nomic-Embed-Large",
        "qwen3:8b",
        "economic-chat",
    ])
    .await;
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
    assert!(models.contains(&"ollama:economic-chat"), "{models:?}");
    assert!(!models
        .iter()
        .any(|m| m.to_lowercase().starts_with("ollama:nomic-")));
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
    let runtime = ChatRuntimeSnapshot::capture(state);
    match resolve_chat_target(state, &runtime, Some(slug)).await {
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
async fn sync_and_stream_use_healthy_alternative_when_default_is_unavailable() {
    let (ollama, log) = ollama_mock(vec!["qwen3:8b"]).await;
    let state = state_with(
        vec![
            provider("ollama", format!("http://{ollama}"), None, false),
            provider("llamacpp", "http://127.0.0.1:1/v1".into(), None, true),
        ],
        "llamacpp",
        "proxy-model",
    )
    .await;
    let probe = state.inference_runtime.read().unwrap().probe();
    assert_eq!(probe.check(&state.inference_runtime).await, Some(false));

    for model in [None, Some("proxy-model"), Some("llamacpp:proxy-model")] {
        assert_eq!(
            sync_post(&state, model).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            stream_post(&state, model).await,
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    let slug = "ollama:qwen3:8b";
    let (status, body) = sync_post(&state, Some(slug)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["model_info"]["model"], slug);
    assert_eq!(body["messages"][0]["content"], "ok");
    let done = stream_done_frame(&state, Some(slug)).await;
    assert_eq!(done["model"], slug);
    assert_eq!(done["finish_reason"], "stop");
    assert_eq!(log.chat_hits.load(Ordering::SeqCst), 2);
    assert_eq!(
        sync_post(&state, None).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test]
async fn sync_and_stream_can_select_openai_without_a_default_backend() {
    let (openai, _) = openai_mock(vec![("other", 8192)]).await;
    let state = state_with(
        vec![
            closed_ollama(),
            provider("openai", format!("http://{openai}/v1"), Some("k"), false),
        ],
        "ollama",
        "default",
    )
    .await;
    state.replace_generation_backend(None, state.provider_registry());
    let slug = "openai:other";
    let (status, body) = sync_post(&state, Some(slug)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["model_info"]["model"], slug);
    assert_eq!(stream_post(&state, Some(slug)).await, StatusCode::OK);
    assert_eq!(
        stream_post(&state, None).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test]
async fn sync_and_stream_reject_unreachable_alternatives_with_healthy_default() {
    let (llama, log) = openai_mock(vec![("proxy-model", 8192)]).await;
    let state = state_with(
        vec![
            closed_ollama(),
            provider("llamacpp", format!("http://{llama}/v1"), None, true),
            provider("openai", "http://127.0.0.1:1/v1".into(), Some("k"), false),
        ],
        "llamacpp",
        "proxy-model",
    )
    .await;
    for slug in ["ollama:qwen3:8b", "openai:other"] {
        assert_eq!(
            sync_post(&state, Some(slug)).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            stream_post(&state, Some(slug)).await,
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
    assert_eq!(log.chat_hits.load(Ordering::SeqCst), 0);
    assert_eq!(sync_post(&state, None).await.0, StatusCode::OK);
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

/// The complete serialized `model_info` POST would return for `slug` on a
/// stable configuration, built the same way the POST handlers build it.
async fn post_model_info_for(state: &AppState, slug: &str) -> serde_json::Value {
    let runtime = ChatRuntimeSnapshot::capture(state);
    let target = resolve_chat_target(state, &runtime, Some(slug))
        .await
        .unwrap_or_else(|r| panic!("{slug} rejected: {}", r.status()));
    let info =
        resolved_model_info(state, &ContextWindowConfig::from_env(), &target.selection()).await;
    serde_json::to_value(info).unwrap()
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
    // Every serialized field, not a subset (R3).
    assert_eq!(post_info, &get_info);
}

#[tokio::test]
async fn get_and_post_agree_for_default_provider_model_and_unknown_model() {
    let (state, _) = matrix_state().await;
    let (_, listed) = list(&state).await;

    // Default model: bare slug on both, same provider metadata.
    let (status, posted) = sync_post(&state, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&posted["model_info"], entry(&listed, "proxy-model"));
    assert_eq!(posted["model_info"]["context_window"], 131_072);
    // Unknown non-Ollama model: the provider id family enrichment is shared.
    assert_eq!(posted["model_info"]["family"], "llamacpp");

    // A selected non-default model the provider does not list: both fall back
    // to the same default tier under the same qualified identity.
    let (status, posted) = sync_post(&state, Some("openai:unlisted-model")).await;
    assert_eq!(status, StatusCode::OK, "{posted}");
    assert_eq!(posted["model_info"]["model"], "openai:unlisted-model");
    assert_eq!(posted["model_info"]["context_window_source"], "default");
    assert!(posted["model_info"]["context_window"].as_u64().unwrap() > 0);
}

#[tokio::test]
async fn get_and_post_serialize_identical_model_info_for_discovered_ollama_models() {
    let (state, _) = matrix_state().await;
    let (_, listed) = list(&state).await;
    let get_info = entry(&listed, "ollama:qwen3:8b");
    // POST builds it through the same path, including discovery enrichment.
    assert_eq!(
        &post_model_info_for(&state, "ollama:qwen3:8b").await,
        get_info
    );

    // An Ollama model absent from the profile registry takes family and
    // parameter size from discovery on both sides.
    let (ollama, _) = ollama_mock(vec!["custom-local:1b"]).await;
    let (llama, _) = openai_mock(vec![]).await;
    let state = state_with(
        vec![
            provider("ollama", format!("http://{ollama}"), None, false),
            provider("llamacpp", format!("http://{llama}/v1"), None, true),
        ],
        "llamacpp",
        "m",
    )
    .await;
    let (_, listed) = list(&state).await;
    let get_info = entry(&listed, "ollama:custom-local:1b");
    assert_eq!(get_info["family"], "testfam");
    assert_eq!(get_info["parameter_size"], "7B");
    assert_eq!(
        &post_model_info_for(&state, "ollama:custom-local:1b").await,
        get_info
    );
}

#[tokio::test]
async fn default_ollama_post_without_a_model_matches_its_get_entry_when_the_cache_is_warm() {
    let (ollama, log) = ollama_mock(vec!["custom-local:1b"]).await;
    let state = state_with(
        vec![provider("ollama", format!("http://{ollama}"), None, true)],
        "ollama",
        "custom-local:1b",
    )
    .await;
    // GET warms the shared discovery cache.
    let (_, listed) = list(&state).await;
    let get_info = entry(&listed, "custom-local:1b");
    assert_eq!(get_info["family"], "testfam");
    assert_eq!(log.tags_hits.load(Ordering::SeqCst), 1);

    // Resolution alone never discovers.
    let runtime = ChatRuntimeSnapshot::capture(&state);
    let mut target = resolve_chat_target(&state, &runtime, None)
        .await
        .unwrap_or_else(|r| panic!("default rejected: {}", r.status()));
    assert!(target.discovered.is_none());
    enrich_default_target_from_cache(&state, &runtime.registry, &mut target);
    let info = resolved_model_info(
        &state,
        &ContextWindowConfig::from_env(),
        &target.selection(),
    )
    .await;
    assert_eq!(&serde_json::to_value(info).unwrap(), get_info);

    // And the real sync POST handler agrees field for field, from the cache.
    let (status, posted) = sync_post(&state, None).await;
    assert_eq!(status, StatusCode::OK, "{posted}");
    assert_eq!(&posted["model_info"], get_info);
    assert_eq!(
        log.tags_hits.load(Ordering::SeqCst),
        1,
        "warm cache: no further discovery"
    );
}

// ---------------------------------------------------------------------------
// W44-1: optional Ollama discovery never delays generation or holds a permit
// ---------------------------------------------------------------------------

/// Default Ollama backend whose `/api/tags` hangs far longer than any chat
/// request should wait, with a single generation permit.
async fn hung_tags_default_ollama() -> (AppState, MockLog) {
    let (ollama, log) =
        ollama_mock_with_tags_delay(vec!["custom-local:1b"], Duration::from_secs(30)).await;
    let mut state = state_with(
        vec![provider("ollama", format!("http://{ollama}"), None, true)],
        "ollama",
        "custom-local:1b",
    )
    .await;
    state.chat_semaphore = Some(Arc::new(tokio::sync::Semaphore::new(1)));
    (state, log)
}

async fn wait_for_hits(counter: &AtomicUsize, at_least: usize) {
    for _ in 0..100 {
        if counter.load(Ordering::SeqCst) >= at_least {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn assert_ready_chat_during_selected_model_discovery(streaming: bool) {
    let (state, log) = hung_tags_default_ollama().await;
    let first_state = state.clone();
    let stalled = tokio::spawn(async move {
        let model = Some("custom-local:1b");
        if streaming {
            stream_post(&first_state, model).await
        } else {
            sync_post(&first_state, model).await.0
        }
    });

    // The selected model needs /api/tags. The default can generate immediately.
    wait_for_hits(&log.tags_hits, 1).await;
    assert_eq!(log.tags_hits.load(Ordering::SeqCst), 1);
    assert_eq!(log.chat_hits.load(Ordering::SeqCst), 0);
    let (status, body) = tokio::time::timeout(Duration::from_secs(2), sync_post(&state, None))
        .await
        .expect("ready chat must not wait for discovery");
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["messages"][0]["content"], "ok");
    assert_eq!(log.chat_hits.load(Ordering::SeqCst), 1);
    assert!(!stalled.is_finished(), "discovery must still be pending");
    stalled.abort();
}

#[tokio::test]
async fn sync_model_discovery_leaves_the_only_generation_permit_available() {
    assert_ready_chat_during_selected_model_discovery(false).await;
}

#[tokio::test]
async fn stream_model_discovery_leaves_the_only_generation_permit_available() {
    assert_ready_chat_during_selected_model_discovery(true).await;
}

#[tokio::test]
async fn no_model_sync_post_does_not_wait_on_a_hung_ollama_discovery() {
    let (state, log) = hung_tags_default_ollama().await;
    let permits = state.chat_semaphore.clone().unwrap();

    let started = std::time::Instant::now();
    let (status, posted) = sync_post(&state, None).await;
    let elapsed = started.elapsed();
    assert_eq!(status, StatusCode::OK, "{posted}");
    assert!(
        elapsed < Duration::from_secs(2),
        "generation must not wait on the 5s discovery bound, took {elapsed:?}"
    );
    assert_eq!(log.chat_hits.load(Ordering::SeqCst), 1);
    // Cold cache: the fallback description, not discovery enrichment.
    assert_eq!(posted["model_info"]["model"], "custom-local:1b");
    assert_ne!(posted["model_info"]["family"], "testfam");

    // A background refresh was triggered, is still hung, and holds no permit.
    wait_for_hits(&log.tags_hits, 1).await;
    assert_eq!(log.tags_hits.load(Ordering::SeqCst), 1);
    assert_eq!(permits.available_permits(), 1, "discovery holds no permit");

    // The single permit is immediately reusable, and the hung refresh is
    // shared (single flight) rather than repeated per request.
    let started = std::time::Instant::now();
    let (status, _) = sync_post(&state, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(log.tags_hits.load(Ordering::SeqCst), 1, "single flight");
}

#[tokio::test]
async fn no_model_stream_post_does_not_wait_on_a_hung_ollama_discovery() {
    let (state, log) = hung_tags_default_ollama().await;
    let permits = state.chat_semaphore.clone().unwrap();

    let done = tokio::time::timeout(Duration::from_secs(2), stream_done_frame(&state, None))
        .await
        .expect("stream must finish without waiting for discovery");
    assert_eq!(done["model"], "custom-local:1b");
    assert_eq!(log.chat_hits.load(Ordering::SeqCst), 1);
    wait_for_hits(&log.tags_hits, 1).await;
    assert_eq!(
        log.tags_hits.load(Ordering::SeqCst),
        1,
        "background refresh"
    );

    // The stream task finishes and returns the permit.
    for _ in 0..100 {
        if permits.available_permits() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(permits.available_permits(), 1);
}

#[tokio::test]
async fn no_model_sync_post_uses_cached_metadata_when_warm_and_never_awaits_a_refresh() {
    let (state, log) = hung_tags_default_ollama().await;
    let runtime = ChatRuntimeSnapshot::capture(&state);
    // Warm the shared cache out of band with the mock's real answer by briefly
    // seeding from a responsive endpoint under the same key.
    let (key, _) = ollama_cache_handle(&state, &runtime.registry);
    let (good, _) = ollama_mock(vec!["custom-local:1b"]).await;
    let good_url = format!("http://{good}");
    let policy = state.inference_destination_policy.clone();
    let seed: matric_inference::chat_ollama_cache::DiscoveryFetcher = Arc::new(move || {
        let policy = policy.clone();
        let url = good_url.clone();
        Box::pin(async move { discover_ollama_via_policy(&policy, &url).await.ok() })
    });
    assert!(state
        .ollama_discovery_cache
        .lookup(&key, seed, Duration::from_secs(5))
        .await
        .is_some());

    let started = std::time::Instant::now();
    let (status, posted) = sync_post(&state, None).await;
    assert_eq!(status, StatusCode::OK, "{posted}");
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(posted["model_info"]["family"], "testfam");
    assert_eq!(posted["model_info"]["parameter_size"], "7B");
    assert_eq!(
        log.tags_hits.load(Ordering::SeqCst),
        0,
        "warm: the hung endpoint is never consulted"
    );
}

// ---------------------------------------------------------------------------
// W46-1: the generation permit is released before response metadata I/O
// ---------------------------------------------------------------------------

/// OpenAI-compatible mock whose `/v1/models` answers only once `gate` is given
/// a permit (a paused cold metadata fetch) while generation stays responsive.
async fn openai_mock_with_gated_models(gate: Arc<tokio::sync::Semaphore>) -> (SocketAddr, MockLog) {
    let log = MockLog::default();
    let models_log = log.clone();
    let chat_log = log.clone();
    let router = Router::new()
        .route(
            "/v1/models",
            get(move || {
                let log = models_log.clone();
                let gate = gate.clone();
                async move {
                    log.models_hits.fetch_add(1, Ordering::SeqCst);
                    gate.acquire().await.unwrap().forget();
                    Json(serde_json::json!({
                        "data": [{"id": "gated-model", "context_length": 4096}]
                    }))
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

#[tokio::test]
async fn slow_failing_probe_cannot_disable_healthy_replacement() {
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let old = serve(Router::new().route(
        "/v1/models",
        get({
            let started = started.clone();
            let release = release.clone();
            move || async move {
                started.notify_one();
                release.notified().await;
                StatusCode::SERVICE_UNAVAILABLE
            }
        }),
    ))
    .await;
    let state = state_with(
        vec![provider("llamacpp", format!("http://{old}/v1"), None, true)],
        "llamacpp",
        "old-model",
    )
    .await;
    let runtime = state.inference_runtime.clone();
    let probe = runtime.read().unwrap().probe();
    let slow = tokio::spawn(async move { probe.check(&runtime).await });
    tokio::time::timeout(Duration::from_secs(2), started.notified())
        .await
        .expect("previous probe started");

    // No periodic task is running. Publication itself must start a new probe,
    // with the previous generation's positive result unavailable in the meantime.
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let (new, log) = openai_mock_with_gated_models(gate.clone()).await;
    let mut registry = ProviderRegistry::new("llamacpp".into());
    registry.register(provider("llamacpp", format!("http://{new}/v1"), None, true));
    let backend = registry
        .resolve_generation_boxed("llamacpp:gated-model")
        .unwrap();
    state.replace_generation_backend(Some(Arc::from(backend)), Arc::new(registry));
    wait_for_hits(&log.models_hits, 1).await;
    assert_eq!(log.models_hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        sync_post(&state, None).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(log.chat_hits.load(Ordering::SeqCst), 0);

    gate.add_permits(2); // health check and response metadata
    tokio::time::timeout(Duration::from_secs(2), async {
        while !ChatRuntimeSnapshot::capture(&state).default_available {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("replacement became ready");
    assert!(!slow.is_finished());
    release.notify_one();
    assert_eq!(
        slow.await.unwrap(),
        None,
        "stale result must not emit a transition"
    );
    assert!(ChatRuntimeSnapshot::capture(&state).default_available);
    let (status, body) = sync_post(&state, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["model_info"]["model"], "gated-model");
    assert_eq!(log.chat_hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn sync_post_releases_the_generation_permit_before_awaiting_response_metadata() {
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let (addr, log) = openai_mock_with_gated_models(gate.clone()).await;
    let mut state = state_with(
        vec![provider(
            "llamacpp",
            format!("http://{addr}/v1"),
            None,
            true,
        )],
        "llamacpp",
        "gated-model",
    )
    .await;
    state.chat_semaphore = Some(Arc::new(tokio::sync::Semaphore::new(1)));
    let permits = state.chat_semaphore.clone().unwrap();

    // First request: generation completes, then its response metadata blocks
    // on the paused cold `/models` fetch (bounded by the catalog cold wait).
    let first_state = state.clone();
    let first = tokio::spawn(async move { sync_post(&first_state, None).await });
    wait_for_hits(&log.models_hits, 1).await;
    assert_eq!(log.models_hits.load(Ordering::SeqCst), 1);
    assert_eq!(log.chat_hits.load(Ordering::SeqCst), 1);
    assert!(
        !first.is_finished(),
        "first handler must still be awaiting metadata"
    );
    assert_eq!(
        permits.available_permits(),
        1,
        "the permit must be released before response metadata I/O"
    );

    // Second request: generation starts (no capacity 503) while the first is
    // still pending on metadata.
    let second_state = state.clone();
    let second = tokio::spawn(async move { sync_post(&second_state, None).await });
    wait_for_hits(&log.chat_hits, 2).await;
    assert_eq!(
        log.chat_hits.load(Ordering::SeqCst),
        2,
        "second request must begin generation, not be shed with 503"
    );
    assert!(!first.is_finished(), "first is still paused on metadata");

    // Release the metadata gate and finish both responses.
    gate.add_permits(16);
    let (status, body) = tokio::time::timeout(Duration::from_secs(5), first)
        .await
        .expect("first completes")
        .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = tokio::time::timeout(Duration::from_secs(5), second)
        .await
        .expect("second completes")
        .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(permits.available_permits(), 1);
}

// ---------------------------------------------------------------------------
// R1: configured Ollama generation alias named like an embedder
// ---------------------------------------------------------------------------

#[tokio::test]
async fn default_ollama_alias_named_like_an_embedder_is_listed_and_accepted() {
    let (ollama, _) =
        ollama_mock(vec!["team-embed-assistant", "nomic-embed-text", "qwen3:8b"]).await;
    let state = state_with(
        vec![provider("ollama", format!("http://{ollama}"), None, true)],
        "ollama",
        "team-embed-assistant",
    )
    .await;

    let (status, body) = list(&state).await;
    assert_eq!(status, StatusCode::OK);
    // GET includes it, as the default (bare slug), classified as chat.
    assert_eq!(body["default_model"], "team-embed-assistant");
    let alias = entry(&body, "team-embed-assistant");
    assert_eq!(alias["kind"], "chat");
    assert!(alias["context_window"].as_u64().unwrap() > 0);
    assert_eq!(alias["model"], body["default_model"]);
    // A real embedder that is not the configured generation model stays out.
    assert!(!body["models"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["model"].as_str().unwrap().contains("nomic")));
    entry(&body, "qwen3:8b");

    // Both POST handlers resolve through `resolve_chat_target`: the bare and
    // the qualified slug of the configured alias are accepted, an unconfigured
    // embedder is still rejected.
    for slug in ["team-embed-assistant", "ollama:team-embed-assistant"] {
        assert_eq!(
            target_status(&state, slug).await,
            Ok(("ollama".to_string(), "team-embed-assistant".to_string())),
            "{slug}"
        );
    }
    assert_eq!(
        target_status(&state, "nomic-embed-text").await,
        Err(StatusCode::BAD_REQUEST)
    );
}

#[test]
fn explicit_embedding_capability_beats_configured_generation_knowledge() {
    assert_eq!(
        effective_ollama_role(ModelRole::Embedding, ModelRole::Generation),
        ModelRole::Embedding
    );
    assert_eq!(
        effective_ollama_role(ModelRole::Generation, ModelRole::Unspecified),
        ModelRole::Generation
    );
    assert_eq!(
        effective_ollama_role(ModelRole::Unspecified, ModelRole::Generation),
        ModelRole::Generation
    );
    assert_eq!(
        effective_ollama_role(ModelRole::Unspecified, ModelRole::Unspecified),
        ModelRole::Unspecified
    );
}

// ---------------------------------------------------------------------------
// R2: one immutable runtime snapshot per operation
// ---------------------------------------------------------------------------

/// OpenAI-compatible mock whose chat completion blocks until released.
async fn gated_openai_mock(
    model: &'static str,
    ctx: usize,
) -> (
    SocketAddr,
    MockLog,
    Arc<tokio::sync::Notify>,
    Arc<tokio::sync::Notify>,
) {
    let log = MockLog::default();
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let models_log = log.clone();
    let chat_log = log.clone();
    let (chat_started, chat_release) = (started.clone(), release.clone());
    let router = Router::new()
        .route(
            "/v1/models",
            get(move |headers: HeaderMap| {
                let log = models_log.clone();
                async move {
                    log.models_hits.fetch_add(1, Ordering::SeqCst);
                    if let Some(auth) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
                        log.auth_headers.lock().unwrap().push(auth.to_string());
                    }
                    Json(serde_json::json!({"data": [{"id": model, "context_length": ctx}]}))
                }
            }),
        )
        .route(
            "/v1/chat/completions",
            post(move || {
                let log = chat_log.clone();
                let started = chat_started.clone();
                let release = chat_release.clone();
                async move {
                    log.chat_hits.fetch_add(1, Ordering::SeqCst);
                    started.notify_one();
                    release.notified().await;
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
    (serve(router).await, log, started, release)
}

/// Replace the live runtime with a registry where `openai` is the default
/// provider at `openai_url` with `key`.
fn hot_swap_to_openai_default(state: &AppState, openai_url: String, key: &str, model: &str) {
    let mut registry = ProviderRegistry::new("openai".to_string());
    registry.register(closed_ollama());
    registry.register(provider("openai", openai_url, Some(key), true));
    let backend = registry
        .resolve_generation_boxed(&format!("openai:{model}"))
        .expect("swapped default backend");
    *state.inference_runtime.write().unwrap() = InferenceRuntime {
        backend_generation: 0,
        default_available: Some(true),
        generation_backend: Some(Arc::from(backend)),
        provider_registry: Arc::new(registry),
    };
}

#[tokio::test]
async fn post_response_describes_the_configuration_captured_before_a_mid_generation_hot_swap() {
    let (a_addr, a_log, started, release) = gated_openai_mock("swap-model", 272_000).await;
    let (b_addr, b_log) = openai_mock(vec![("swap-model", 1_000_000)]).await;
    let (c_addr, _) = openai_mock(vec![("proxy-model", 8_192)]).await;
    let state = state_with(
        vec![
            closed_ollama(),
            provider("llamacpp", format!("http://{c_addr}/v1"), None, true),
            provider(
                "openai",
                format!("http://{a_addr}/v1"),
                Some("key-a"),
                false,
            ),
        ],
        "llamacpp",
        "proxy-model",
    )
    .await;

    let post_state = state.clone();
    let post = tokio::spawn(async move {
        let response = chat_handler(
            State(post_state),
            Json(chat_request(Some("openai:swap-model"))),
        )
        .await
        .into_response();
        body_json(response).await
    });

    // Generation is now paused inside provider A. Hot-swap everything: the
    // provider's URL and key change and it becomes the default provider.
    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .expect("generation started");
    hot_swap_to_openai_default(&state, format!("http://{b_addr}/v1"), "key-b", "swap-model");
    release.notify_one();

    let (status, posted) = post.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{posted}");
    let info = &posted["model_info"];
    // Captured target: qualified under the captured default (llamacpp), with
    // provider A's metadata fetched using A's key; B was never consulted.
    assert_eq!(info["model"], "openai:swap-model");
    assert_eq!(info["context_window"], 272_000);
    assert_eq!(info["context_window_source"], "provider");
    // Both the readiness check and response metadata use A.
    assert_eq!(a_log.models_hits.load(Ordering::SeqCst), 2);
    assert_eq!(
        a_log.auth_headers.lock().unwrap().as_slice(),
        ["Bearer key-a", "Bearer key-a"]
    );
    assert_eq!(b_log.models_hits.load(Ordering::SeqCst), 0);
    assert!(b_log.auth_headers.lock().unwrap().is_empty());

    // A later, independent GET legitimately reflects the new configuration.
    let (status, listed) = list(&state).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["default_model"], "swap-model");
    let now = entry(&listed, "swap-model");
    assert_eq!(now["context_window"], 1_000_000);
}

#[tokio::test]
async fn list_describes_its_captured_snapshot_even_if_the_runtime_changes_mid_operation() {
    let configured = configured_generation_model("openai").unwrap();
    let leaked: &'static str = Box::leak(configured.clone().into_boxed_str());
    let (a_addr, _) = openai_mock(vec![(leaked, 272_000)]).await;
    let (b_addr, b_log) = openai_mock(vec![(leaked, 1_000_000)]).await;
    let (c_addr, _) = openai_mock(vec![("proxy-model", 8_192)]).await;
    let state = state_with(
        vec![
            closed_ollama(),
            provider("llamacpp", format!("http://{c_addr}/v1"), None, true),
            provider(
                "openai",
                format!("http://{a_addr}/v1"),
                Some("key-a"),
                false,
            ),
        ],
        "llamacpp",
        "proxy-model",
    )
    .await;
    let runtime = ChatRuntimeSnapshot::capture(&state);
    hot_swap_to_openai_default(&state, format!("http://{b_addr}/v1"), "key-b", leaked);

    let (status, body) = body_json(build_chat_model_list(&state, &runtime).await).await;
    assert_eq!(status, StatusCode::OK);
    // Captured default and captured openai endpoint, not the swapped ones.
    assert_eq!(body["default_model"], "proxy-model");
    let openai = entry(&body, &format!("openai:{configured}"));
    assert_eq!(openai["context_window"], 272_000);
    assert_eq!(b_log.models_hits.load(Ordering::SeqCst), 0);
}

// ---------------------------------------------------------------------------
// M1: Ollama discovery goes through the destination policy
// ---------------------------------------------------------------------------

#[tokio::test]
async fn list_does_not_follow_an_ollama_redirect() {
    let (internal, internal_log) = ollama_mock(vec!["internal-only"]).await;
    let target = format!("http://{internal}/api/tags");
    let redirector = Router::new().route(
        "/api/tags",
        get(move || {
            let target = target.clone();
            async move { axum::response::Redirect::temporary(&target) }
        }),
    );
    let ollama = serve(redirector).await;
    let (llama, _) = openai_mock(vec![]).await;
    let state = state_with(
        vec![
            provider("ollama", format!("http://{ollama}"), None, false),
            provider("llamacpp", format!("http://{llama}/v1"), None, true),
        ],
        "llamacpp",
        "m",
    )
    .await;
    let (status, body) = list(&state).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!body["models"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["model"].as_str().unwrap().contains("internal-only")));
    assert_eq!(
        internal_log.tags_hits.load(Ordering::SeqCst),
        0,
        "the redirect target must never be contacted"
    );
}

#[tokio::test]
async fn list_and_validation_refuse_an_ollama_destination_the_policy_denies() {
    // Link-local/metadata address: never contacted, so both calls are fast
    // (an unpoliced client would sit on its connect timeout instead).
    let (llama, _) = openai_mock(vec![]).await;
    let state = state_with(
        vec![
            provider(
                "ollama",
                "http://169.254.169.254:11434".to_string(),
                None,
                false,
            ),
            provider("llamacpp", format!("http://{llama}/v1"), None, true),
        ],
        "llamacpp",
        "m",
    )
    .await;
    let started = std::time::Instant::now();
    let (status, body) = list(&state).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!body["models"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["model"].as_str().unwrap().starts_with("ollama:")));
    let runtime = ChatRuntimeSnapshot::capture(&state);
    assert!(ollama_catalog(&state, &runtime.registry, DISCOVERY_TIMEOUT)
        .await
        .is_none());
    assert_eq!(
        target_status(&state, "ollama:some-model").await,
        Err(StatusCode::BAD_REQUEST)
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "denied before any connection, took {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn list_drops_an_oversized_ollama_catalog_and_keeps_other_providers() {
    let huge = "x".repeat(5 * 1024 * 1024);
    let ollama = serve(Router::new().route(
        "/api/tags",
        get(move || {
            let huge = huge.clone();
            async move { huge }
        }),
    ))
    .await;
    let (llama, _) = openai_mock(vec![("proxy-model", 32_000)]).await;
    let state = state_with(
        vec![
            provider("ollama", format!("http://{ollama}"), None, false),
            provider("llamacpp", format!("http://{llama}/v1"), None, true),
        ],
        "llamacpp",
        "proxy-model",
    )
    .await;
    let (status, body) = list(&state).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["models"].as_array().unwrap().len(), 1);
    assert_eq!(entry(&body, "proxy-model")["context_window"], 32_000);
}

#[tokio::test]
async fn community_localhost_ollama_still_works_under_the_policy() {
    let (ollama, log) = ollama_mock(vec!["qwen3:8b"]).await;
    let (llama, _) = openai_mock(vec![]).await;
    let state = state_with(
        vec![
            provider("ollama", format!("http://{ollama}"), None, false),
            provider("llamacpp", format!("http://{llama}/v1"), None, true),
        ],
        "llamacpp",
        "m",
    )
    .await;
    let (_, body) = list(&state).await;
    entry(&body, "ollama:qwen3:8b");
    assert_eq!(log.tags_hits.load(Ordering::SeqCst), 1);
}

// ---------------------------------------------------------------------------
// L1: the stream `done` frame carries the canonical slug
// ---------------------------------------------------------------------------

/// OpenAI-compatible mock that streams `content` as SSE.
async fn sse_openai_mock(content: &'static str) -> SocketAddr {
    let body = format!(
        "data: {{\"id\":\"c\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"{content}\"}},\"finish_reason\":null}}]}}\n\ndata: [DONE]\n\n"
    );
    serve(
        Router::new()
            .route("/v1/models", get(|| async { StatusCode::OK }))
            .route(
                "/v1/chat/completions",
                post(move || {
                    let body = body.clone();
                    async move { ([(header::CONTENT_TYPE, "text/event-stream")], body) }
                }),
            ),
    )
    .await
}

/// Run a stream POST to completion and return the `done` frame's JSON.
async fn stream_done_frame(state: &AppState, model: Option<&str>) -> serde_json::Value {
    let response = chat_stream_handler(
        State(state.clone()),
        HeaderMap::new(),
        Json(chat_request(model)),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = tokio::time::timeout(
        Duration::from_secs(10),
        axum::body::to_bytes(response.into_body(), usize::MAX),
    )
    .await
    .expect("stream ends")
    .unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if line.trim() == "event: done" {
            for data in lines.by_ref() {
                if let Some(json) = data.strip_prefix("data:") {
                    return serde_json::from_str(json.trim()).unwrap();
                }
            }
        }
    }
    panic!("no done frame in {text}");
}

#[tokio::test]
async fn selected_ollama_chat_uses_the_registered_endpoint_after_runtime_swap() {
    let (first_addr, first_log) = ollama_mock(vec!["custom-local:1b"]).await;
    let (second_addr, second_log) = ollama_mock(vec!["custom-local:1b"]).await;
    let state = state_with(
        vec![provider(
            "ollama",
            format!("http://{first_addr}"),
            None,
            true,
        )],
        "ollama",
        "custom-local:1b",
    )
    .await;
    let (status, body) = sync_post(&state, Some("ollama:custom-local:1b")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["messages"][0]["content"], "ok");

    let mut registry = ProviderRegistry::new("ollama".to_string());
    registry.register(provider(
        "ollama",
        format!("http://{second_addr}"),
        None,
        true,
    ));
    let backend = registry
        .resolve_generation_boxed("ollama:custom-local:1b")
        .expect("swapped backend");
    *state.inference_runtime.write().unwrap() = InferenceRuntime {
        backend_generation: 0,
        default_available: Some(true),
        generation_backend: Some(Arc::from(backend)),
        provider_registry: Arc::new(registry),
    };

    let done = stream_done_frame(&state, Some("ollama:custom-local:1b")).await;
    assert_eq!(done["model"], "custom-local:1b");
    assert_eq!(done["finish_reason"], "stop");
    assert_eq!(first_log.chat_hits.load(Ordering::SeqCst), 1);
    assert_eq!(second_log.chat_hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn stream_done_frame_reports_the_canonical_slug_for_a_non_default_provider() {
    let default = sse_openai_mock("hi").await;
    let other = sse_openai_mock("yo").await;
    let state = state_with(
        vec![
            closed_ollama(),
            provider("llamacpp", format!("http://{default}/v1"), None, true),
            provider("openai", format!("http://{other}/v1"), Some("k"), false),
        ],
        "llamacpp",
        "proxy-model",
    )
    .await;

    // Non-default provider: the qualified slug a client can send back.
    let done = stream_done_frame(&state, Some("openai:gpt-4o-mini")).await;
    assert_eq!(done["model"], "openai:gpt-4o-mini");
    assert_eq!(done["finish_reason"], "stop");
    // Default provider: the bare slug, as GET advertises it.
    let done = stream_done_frame(&state, None).await;
    assert_eq!(done["model"], "proxy-model");
}

/// A URL-only config POST must move all three paths, including a warm catalog (#1378).
#[tokio::test]
async fn live_ollama_endpoint_update_moves_default_explicit_and_discovery() {
    use crate::handlers::inference_config::{runtime, PartialOllamaConfig};

    let (old, old_log) = ollama_mock(vec!["old-only:1b"]).await;
    let (new, new_log) = ollama_mock(vec!["default:1b", "new-only:2b"]).await;
    let original = provider("ollama", format!("http://{old}"), None, true);
    let state = state_with(vec![original.clone()], "ollama", "default:1b").await;
    let (_, before) = list(&state).await;
    entry(&before, "old-only:1b");

    // Use the POST handler's merge, policy approval and live install. Seed the
    // registry rebuild with the old environment endpoint, independent of host env.
    let mut merged = serde_json::json!({
        "ollama": {"base_url": original.base_url, "generation_model": "default:1b"}
    });
    let patch = PartialOllamaConfig {
        base_url: Some(format!("http://{new}/")),
        generation_model: None,
        embedding_model: None,
    };
    let backend = runtime::prepare_ollama_update(&state, &mut merged, &patch, false)
        .await
        .unwrap();
    assert_eq!(merged["ollama"]["base_url"], format!("http://{new}/"));
    assert!(merged["ollama"].get("embedding_model").is_none());
    let mut registry = ProviderRegistry::new("ollama".to_string());
    registry.register(original);
    runtime::install_update(&state, registry, Some(backend));
    tokio::time::timeout(Duration::from_secs(2), async {
        while !ChatRuntimeSnapshot::capture(&state).default_available {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("replacement became ready");

    let (status, listed) = list(&state).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["default_model"], "default:1b");
    entry(&listed, "new-only:2b");
    assert_eq!(new_log.tags_hits.load(Ordering::SeqCst), 2);

    let (status, body) = sync_post(&state, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(new_log.chat_hits.load(Ordering::SeqCst), 1);
    let (status, body) = sync_post(&state, Some("ollama:new-only:2b")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(new_log.chat_hits.load(Ordering::SeqCst), 2);
    assert_eq!(old_log.chat_hits.load(Ordering::SeqCst), 0);
    assert_eq!(old_log.tags_hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn live_ollama_override_survives_registry_rebuild_and_preserves_other_default() {
    use crate::handlers::inference_config::{runtime, PartialOllamaConfig};

    let (llama, llama_log) = openai_mock(vec![("proxy-model", 8192)]).await;
    let default = provider("llamacpp", format!("http://{llama}/v1"), None, true);
    let state = state_with(
        vec![default.clone(), closed_ollama()],
        "llamacpp",
        "proxy-model",
    )
    .await;
    let rebuild = || {
        let mut registry = ProviderRegistry::new("llamacpp".to_string());
        registry.register(default.clone());
        registry.register(closed_ollama());
        registry
    };
    let (new, log) = ollama_mock(vec!["local:1b"]).await;
    let mut merged = serde_json::json!({"ollama": {"base_url": format!("http://{new}")}});
    let patch = PartialOllamaConfig {
        base_url: None,
        generation_model: Some("local:1b".to_string()),
        embedding_model: None,
    };
    let backend = runtime::prepare_ollama_update(&state, &mut merged, &patch, true)
        .await
        .unwrap();
    runtime::install_update(&state, rebuild(), Some(backend));
    runtime::install_update(&state, rebuild(), None);

    let (status, body) = sync_post(&state, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(llama_log.chat_hits.load(Ordering::SeqCst), 1);
    let (status, body) = sync_post(&state, Some("ollama:local:1b")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(log.chat_hits.load(Ordering::SeqCst), 1);
}

#[path = "chat_discovery_tests.rs"]
mod discovery;
