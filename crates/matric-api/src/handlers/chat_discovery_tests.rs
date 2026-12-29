//! Verify catalog availability and model identity across chat requests.

use super::*;
use tower::ServiceExt;

async fn get_catalog(state: AppState) -> Response {
    Router::new()
        .route("/api/v1/chat/models", get(list_chat_models))
        .with_state(state)
        .oneshot(
            axum::http::Request::get("/api/v1/chat/models")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn unavailable_catalog_returns_503_problem_over_http() {
    let state = state_with(vec![closed_ollama()], "ollama", "local").await;
    let response = get_catalog(state).await;
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/problem+json"
    );
    let (status, problem) = body_json(response).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(problem["status"], 503);
    assert_eq!(
        problem["type"],
        "https://fortemi.com/problems/service-unavailable"
    );
    assert_eq!(problem["title"], "Service Unavailable");
    assert_eq!(problem["detail"], CHAT_MODEL_DISCOVERY_FAILURE_DETAIL);
    assert!(problem.get("error").is_none());
}

#[tokio::test]
async fn colliding_default_and_ollama_models_round_trip_to_distinct_providers() {
    for default in ["ollama:local", "ollama/local", "local"] {
        let (ollama, ollama_log) = ollama_mock(vec!["local", "local"]).await;
        let (llama, llama_log) = openai_mock(vec![(default, 16384)]).await;
        let state = state_with(
            vec![
                provider("ollama", format!("http://{ollama}"), None, false),
                provider("llamacpp", format!("http://{llama}/v1"), None, true),
            ],
            "llamacpp",
            default,
        )
        .await;
        let (status, catalog) = list(&state).await;
        assert_eq!(status, StatusCode::OK);
        let slug = match default {
            "local" => default.to_string(),
            _ => format!("llamacpp:{default}"),
        };
        assert_eq!(catalog["default_model"], slug);
        assert_eq!(catalog["models"].as_array().unwrap().len(), 2);
        for (model, expected, id, name) in [
            (None, slug.as_str(), "llamacpp", default),
            (Some(slug.as_str()), slug.as_str(), "llamacpp", default),
            (Some("ollama:local"), "ollama:local", "ollama", "local"),
        ] {
            assert_eq!(
                target_status(&state, expected).await,
                Ok((id.into(), name.into()))
            );
            let (status, posted) = sync_post(&state, model).await;
            assert_eq!(status, StatusCode::OK, "{posted}");
            assert_eq!(&posted["model_info"], entry(&catalog, expected));
        }
        assert_eq!(llama_log.chat_hits.load(Ordering::SeqCst), 2);
        assert_eq!(ollama_log.chat_hits.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn provider_prefixed_ollama_default_round_trips_through_stream() {
    let (ollama, _) = ollama_mock(vec!["openai:gpt", "openai/gpt"]).await;
    let (openai, other) = openai_mock(vec![]).await;
    let state = state_with(
        vec![
            provider("ollama", format!("http://{ollama}"), None, true),
            provider("openai", format!("http://{openai}/v1"), Some("k"), false),
        ],
        "ollama",
        "openai:gpt",
    )
    .await;
    let (_, catalog) = list(&state).await;
    assert_eq!(catalog["default_model"], "ollama:openai:gpt");
    assert_eq!(
        stream_done_frame(&state, None).await["model"],
        catalog["default_model"]
    );
    for slug in ["ollama:openai:gpt", "ollama:openai/gpt"] {
        entry(&catalog, slug);
        assert_eq!(stream_done_frame(&state, Some(slug)).await["model"], slug);
    }
    assert_eq!(other.chat_hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn ollama_latest_aliases_match_discovery_and_keep_explicit_tags_exact() {
    let (ollama, log) = ollama_mock(vec!["local:latest", "local:8b", "other:8b"]).await;
    let state = state_with(
        vec![provider("ollama", format!("http://{ollama}"), None, true)],
        "ollama",
        "local",
    )
    .await;
    let (_, catalog) = list(&state).await;
    let latest = entry(&catalog, "local:latest");
    assert_eq!(catalog["default_model"], "local:latest");
    assert_eq!(&sync_post(&state, None).await.1["model_info"], latest);
    assert_eq!(
        stream_done_frame(&state, None).await["model"],
        "local:latest"
    );
    for slug in [
        "local",
        "local:latest",
        "ollama/local",
        "ollama/local:latest",
        "ollama:local",
        "ollama:local:latest",
    ] {
        let (status, body) = sync_post(&state, Some(slug)).await;
        assert_eq!(status, StatusCode::OK, "{slug}: {body}");
        assert_eq!(&body["model_info"], latest);
        assert_eq!(
            stream_done_frame(&state, Some(slug)).await["model"],
            "local:latest"
        );
    }
    for slug in ["local:8b", "ollama/local:8b"] {
        assert_eq!(
            stream_done_frame(&state, Some(slug)).await["model"],
            "local:8b"
        );
    }
    let before = log.chat_hits.load(Ordering::SeqCst);
    for slug in [
        "other",
        "ollama/other:latest",
        "local:7b",
        "ollama:local:7b",
    ] {
        assert_eq!(
            sync_post(&state, Some(slug)).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(log.chat_hits.load(Ordering::SeqCst), before);
}

#[tokio::test]
async fn slash_qualified_latest_uses_ollama_with_another_default() {
    let (ollama, log) = ollama_mock(vec!["local:latest"]).await;
    let (llama, _) = openai_mock(vec![]).await;
    let state = state_with(
        vec![
            provider("ollama", format!("http://{ollama}"), None, false),
            provider("llamacpp", format!("http://{llama}/v1"), None, true),
        ],
        "llamacpp",
        "proxy",
    )
    .await;
    for slug in ["ollama/local", "ollama/local:latest"] {
        let (status, body) = sync_post(&state, Some(slug)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["model_info"]["model"], "ollama:local:latest");
    }
    assert_eq!(log.chat_hits.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn unknown_generation_models_keep_a_positive_window_over_http() {
    for (id, name, other) in [
        ("llamacpp", "fortemi-chat", "openai"),
        ("openai", "gpt-6.1-sol", "llamacpp"),
    ] {
        assert!(ModelRegistry::new().get(name).is_none());
        let (addr, _) = openai_mock(vec![(name, 0)]).await;
        let url = format!("http://{addr}/v1");
        let mut embedder = provider(other, url.clone(), Some("k"), false);
        embedder.capabilities = vec![ProviderCapability::Embedding];
        let state = state_with(
            vec![
                closed_ollama(),
                provider(id, url, Some("k"), true),
                embedder,
            ],
            id,
            name,
        )
        .await;

        let (status, catalog) = body_json(get_catalog(state).await).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(catalog["default_model"], name);
        assert_eq!(catalog["models"].as_array().unwrap().len(), 1);
        let info = entry(&catalog, name);
        assert_eq!(info["kind"], "chat");
        assert_eq!(info["context_window_source"], "default");
        assert_eq!(
            info["context_window"],
            matric_inference::DEFAULT_CHAT_CONTEXT_WINDOW
        );
    }
}

async fn ollama_with_tag_windows() -> SocketAddr {
    let tags = serde_json::json!({"models": [
        {"name": "local", "size": 1, "details": {"context_length": 16384}},
        {"name": "other", "size": 1, "details": {"context_length": 0, "context_window": 4096}},
        {"name": "unknown", "size": 1, "details": {"context_length": "invalid"}},
        {"name": "nomic-embed-text", "size": 1, "details": {"context_length": 2048}}
    ]});
    let chat = serde_json::json!({
        "message": {"role": "assistant", "content": "ok"},
        "done": true
    });
    let router = Router::new()
        .route("/api/tags", get(move || async move { Json(tags) }))
        .route("/api/chat", post(move || async move { Json(chat) }));
    serve(router).await
}

#[tokio::test]
async fn ollama_tag_windows_follow_cache_freshness_and_model_role() {
    use matric_inference::chat_catalog::CatalogConfig;
    use matric_inference::chat_ollama_cache::OllamaDiscoveryCache;

    let addr = ollama_with_tag_windows().await;
    let mut state = state_with(
        vec![provider("ollama", format!("http://{addr}"), None, true)],
        "ollama",
        "local",
    )
    .await;
    state.ollama_discovery_cache = Arc::new(OllamaDiscoveryCache::new(CatalogConfig {
        fresh_ttl: Duration::ZERO,
        ..Default::default()
    }));

    let (status, catalog) = body_json(get_catalog(state.clone()).await).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(catalog["models"].as_array().unwrap().len(), 3);
    let local = entry(&catalog, "local");
    assert_eq!(local["kind"], "chat");
    assert_eq!(local["context_window"], 16384);
    assert_eq!(local["context_window_source"], "provider");
    assert_eq!(local["context_window_stale"], true);
    assert_eq!(entry(&catalog, "other")["context_window"], 4096);
    assert_eq!(
        entry(&catalog, "unknown")["context_window_source"],
        "default"
    );
    assert_eq!(entry(&catalog, "unknown")["context_window_stale"], false);
    assert_eq!(&sync_post(&state, None).await.1["model_info"], local);
    let fresh = post_model_info_for(&state, "local").await;
    assert_eq!(fresh["context_window"], 16384);
    assert_eq!(fresh["context_window_stale"], false);
}
