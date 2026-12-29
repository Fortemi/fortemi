//! Prepare live Ollama configuration and publish the runtime after persistence.

use super::{
    err, probe_failure_reason, telemetry_text_len, validate_ollama, EnvOllama, PartialOllamaConfig,
};
use crate::{ApiError, AppState};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use matric_core::defaults::{EMBED_DIMENSION, GEN_TIMEOUT_SECS};
use matric_core::GenerationBackend;
use matric_inference::destination_policy::DestinationSource;
use matric_inference::{OllamaBackend, ProviderRegistry};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tracing::{info, warn};

/// Persist only supplied fields, resolving omitted fields from the existing
/// override and then the environment for the live client.
pub(in crate::handlers) async fn prepare_ollama_update(
    state: &AppState,
    merged: &mut Value,
    partial: &PartialOllamaConfig,
    validate: bool,
) -> Result<OllamaBackend, Box<Response>> {
    let entry = merged
        .as_object_mut()
        .expect("json object")
        .entry("ollama")
        .or_insert_with(|| serde_json::json!({}));
    let env = EnvOllama::read();
    let mut resolve = |key: &str, supplied: &Option<String>, fallback: String| {
        if let Some(value) = supplied {
            entry[key] = Value::String(value.clone());
            value.clone()
        } else {
            entry
                .get(key)
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
                .map(String::from)
                .unwrap_or(fallback)
        }
    };
    let base_url = resolve("base_url", &partial.base_url, env.base_url);
    let generation_model = resolve(
        "generation_model",
        &partial.generation_model,
        env.generation_model,
    );
    let embedding_model = resolve(
        "embedding_model",
        &partial.embedding_model,
        env.embedding_model,
    );
    validate_ollama(&base_url, &generation_model, &embedding_model).map_err(|e| {
        err(
            StatusCode::BAD_REQUEST,
            format!("Ollama config invalid: {e}"),
        )
    })?;

    let approved = state
        .inference_destination_policy
        .authorize(
            "ollama",
            &base_url,
            DestinationSource::OperatorConfiguration,
        )
        .await
        .map_err(|error| {
            warn!(
                provider = "ollama",
                reason_code = error.reason_code(),
                "Ollama hot-swap destination denied"
            );
            err(
                StatusCode::BAD_REQUEST,
                "Inference destination is not permitted by deployment policy",
            )
        })?;
    let client = approved
        .build_client(Duration::from_secs(GEN_TIMEOUT_SECS), false)
        .map_err(|error| {
            warn!(
                provider = "ollama",
                reason_code = error.reason_code(),
                "Ollama hot-swap client construction failed"
            );
            err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Inference HTTP client could not be initialized",
            )
        })?;
    let mut backend = OllamaBackend::with_config(
        approved.base_url().trim_end_matches('/').to_string(),
        embedding_model,
        generation_model,
        EMBED_DIMENSION,
    );
    backend.set_http_client(client);

    if validate {
        let detail = match backend.health_check().await {
            Ok(true) => return Ok(backend),
            Ok(false) => "Ollama health check returned unhealthy",
            Err(error) => {
                let diagnostic = error.to_string();
                warn!(
                    provider = "ollama",
                    reason_code = probe_failure_reason(&diagnostic),
                    error_len = telemetry_text_len(&diagnostic),
                    "Ollama inference configuration probe failed"
                );
                "Ollama health check request failed"
            }
        };
        return Err(ApiError::ProviderFailure {
            capability: "Ollama inference configuration",
            detail: detail.to_string(),
        }
        .into_response()
        .into());
    }
    Ok(backend)
}

/// Publish both parts of the runtime under the same write lock.
pub(in crate::handlers) fn install_update(
    state: &AppState,
    mut registry: ProviderRegistry,
    ollama: Option<OllamaBackend>,
) {
    // from_env always registers Ollama. Keep its capabilities, timeout and
    // default flag, but route explicit selections and discovery to the same
    // approved URL as the live backend.
    let provider = registry
        .get_provider_mut("ollama")
        .expect("environment registry includes Ollama");
    match ollama {
        Some(backend) if provider.is_default => {
            provider.base_url = backend.base_url().to_owned();
            state.replace_generation_backend(Some(Arc::new(backend)), Arc::new(registry));
            info!("Ollama backend hot-swapped from POST /api/v1/inference/config");
        }
        update => {
            let mut rt = state.inference_runtime.write().unwrap();
            if let Some(backend) = update {
                provider.base_url = backend.base_url().to_owned();
            } else if let Some(current) = rt.provider_registry.get_provider("ollama") {
                // An unrelated POST also rebuilds the registry. Keep the live override.
                provider.base_url.clone_from(&current.base_url);
            }
            rt.provider_registry = Arc::new(registry);
        }
    }
    info!("Provider registry rebuilt from POST /api/v1/inference/config");
}
