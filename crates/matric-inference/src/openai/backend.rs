//! OpenAI-compatible inference backend implementation.

use async_trait::async_trait;
use reqwest::Client;
use std::{fmt, time::Duration};
use tracing::{debug, info, warn};
use zeroize::Zeroize;

use crate::diagnostics::{backend_parse_error, backend_request_error, backend_status_error};
use matric_core::{EmbeddingBackend, Error, GenerationBackend, InferenceBackend, Result, Vector};

use super::streaming::{parse_sse_stream, StreamingGeneration, TokenStream};
use super::types::*;

/// Default OpenAI API endpoint.
pub const DEFAULT_OPENAI_URL: &str = "https://api.openai.com/v1";

/// Default embedding model.
pub const DEFAULT_EMBED_MODEL: &str = "text-embedding-3-small";

/// Default generation model.
pub const DEFAULT_GEN_MODEL: &str = "gpt-4o-mini";

/// Default embedding dimension for text-embedding-3-small.
pub const DEFAULT_DIMENSION: usize = 1536;

/// Default timeout in seconds.
pub const DEFAULT_TIMEOUT_SECS: u64 = 300;

/// Configuration for OpenAI-compatible backend.
#[derive(Clone)]
pub struct OpenAIConfig {
    /// Base URL for the API endpoint.
    pub base_url: String,
    /// API key for authentication (optional for local endpoints).
    pub api_key: Option<String>,
    /// Model to use for embeddings.
    pub embed_model: String,
    /// Model to use for generation.
    pub gen_model: String,
    /// Expected embedding dimension.
    pub embed_dimension: usize,
    /// Request timeout in seconds.
    pub timeout_seconds: u64,
    /// Skip TLS verification (for self-signed certs in local environments).
    pub skip_tls_verify: bool,
    /// HTTP-Referer header for OpenRouter.ai rankings (optional).
    pub http_referer: Option<String>,
    /// X-Title header for app name on OpenRouter.ai (optional).
    pub x_title: Option<String>,
}

impl fmt::Debug for OpenAIConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAIConfig")
            .field("base_url_len", &self.base_url.len())
            .field("api_key_present", &self.api_key.is_some())
            .field("embed_model_len", &self.embed_model.len())
            .field("gen_model_len", &self.gen_model.len())
            .field("embed_dimension", &self.embed_dimension)
            .field("timeout_seconds", &self.timeout_seconds)
            .field("skip_tls_verify", &self.skip_tls_verify)
            .field(
                "http_referer_len",
                &self.http_referer.as_ref().map(String::len),
            )
            .field("x_title_len", &self.x_title.as_ref().map(String::len))
            .finish()
    }
}

impl Default for OpenAIConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_OPENAI_URL.to_string(),
            api_key: None,
            embed_model: DEFAULT_EMBED_MODEL.to_string(),
            gen_model: DEFAULT_GEN_MODEL.to_string(),
            embed_dimension: DEFAULT_DIMENSION,
            timeout_seconds: DEFAULT_TIMEOUT_SECS,
            skip_tls_verify: false,
            http_referer: None,
            x_title: None,
        }
    }
}

/// OpenAI-compatible inference backend.
pub struct OpenAIBackend {
    client: Client,
    config: OpenAIConfig,
}

impl Drop for OpenAIBackend {
    fn drop(&mut self) {
        if let Some(api_key) = &mut self.config.api_key {
            api_key.zeroize();
        }
    }
}

impl OpenAIBackend {
    /// Create a new OpenAI backend with the given configuration.
    /// The operator-configured generation exception allows ordinary DNS.
    /// Disabling proxies and redirects does not pin addresses. Use
    /// `new_with_client` for destinations requiring policy approval.
    pub fn new(config: OpenAIConfig) -> Result<Self> {
        let mut client_builder = Client::builder()
            .timeout(Duration::from_secs(config.timeout_seconds))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy();

        if config.skip_tls_verify {
            client_builder = client_builder.danger_accept_invalid_certs(true);
        }

        let client = client_builder
            .build()
            .map_err(|e| Error::Inference(format!("Failed to create HTTP client: {}", e)))?;

        Self::new_with_client(config, client)
    }

    /// Create a backend with a pre-authorized HTTP client.
    pub fn new_with_client(config: OpenAIConfig, client: Client) -> Result<Self> {
        info!(
            base_url_len = config.base_url.len(),
            embed_model_len = config.embed_model.len(),
            gen_model_len = config.gen_model.len(),
            api_key_present = config.api_key.is_some(),
            http_referer_present = config.http_referer.is_some(),
            x_title_present = config.x_title.is_some(),
            "Initializing OpenAI backend"
        );

        Ok(Self { client, config })
    }

    /// Create with default configuration.
    pub fn with_defaults() -> Result<Self> {
        Self::new(OpenAIConfig::default())
    }

    /// Create from environment variables.
    pub fn from_env() -> Result<Self> {
        let config = OpenAIConfig {
            base_url: std::env::var("OPENAI_BASE_URL")
                .unwrap_or_else(|_| DEFAULT_OPENAI_URL.to_string()),
            api_key: std::env::var("OPENAI_API_KEY").ok(),
            embed_model: std::env::var("OPENAI_EMBED_MODEL")
                .unwrap_or_else(|_| DEFAULT_EMBED_MODEL.to_string()),
            gen_model: std::env::var("OPENAI_GEN_MODEL")
                .unwrap_or_else(|_| DEFAULT_GEN_MODEL.to_string()),
            embed_dimension: std::env::var("OPENAI_EMBED_DIM")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(DEFAULT_DIMENSION),
            timeout_seconds: std::env::var("OPENAI_TIMEOUT")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(DEFAULT_TIMEOUT_SECS),
            skip_tls_verify: std::env::var("OPENAI_SKIP_TLS_VERIFY")
                .map(|v| v == "1" || v.to_lowercase() == "true")
                .unwrap_or(false),
            http_referer: std::env::var("OPENAI_HTTP_REFERER").ok(),
            x_title: std::env::var("OPENAI_X_TITLE").ok(),
        };

        Self::new(config)
    }

    /// Get the current configuration.
    pub fn config(&self) -> &OpenAIConfig {
        &self.config
    }

    /// Build a request with authentication if configured.
    fn build_request(&self, endpoint: &str) -> reqwest::RequestBuilder {
        let url = format!("{}{}", self.config.base_url.trim_end_matches('/'), endpoint);
        let mut req = self
            .client
            .post(&url)
            .headers(matric_core::telemetry::trace_header_map());

        if let Some(ref api_key) = self.config.api_key {
            req = req.header("Authorization", format!("Bearer {}", api_key));
        }

        // Add OpenRouter-specific headers if configured
        if let Some(ref referer) = self.config.http_referer {
            req = req.header("HTTP-Referer", referer);
        }

        if let Some(ref title) = self.config.x_title {
            req = req.header("X-Title", title);
        }

        req.header("Content-Type", "application/json")
    }

    /// Build a GET request with authentication.
    fn build_get_request(&self, endpoint: &str) -> reqwest::RequestBuilder {
        let url = format!("{}{}", self.config.base_url.trim_end_matches('/'), endpoint);
        let mut req = self
            .client
            .get(&url)
            .headers(matric_core::telemetry::trace_header_map());

        if let Some(ref api_key) = self.config.api_key {
            req = req.header("Authorization", format!("Bearer {}", api_key));
        }

        req
    }
}

fn ordered_embedding_vectors(
    result: EmbeddingResponse,
    requested_count: usize,
    requested_model: &str,
) -> Result<Vec<Vector>> {
    if result.model != requested_model {
        return Err(Error::Embedding(format!(
            "OpenAI embedding response model mismatch: requested_model_len={}, returned_model_len={}",
            requested_model.chars().count(),
            result.model.chars().count()
        )));
    }
    if result.data.len() != requested_count {
        return Err(Error::Embedding(format!(
            "OpenAI embedding response count mismatch: requested_count={}, returned_count={}",
            requested_count,
            result.data.len()
        )));
    }

    let mut seen = vec![false; requested_count];
    for item in &result.data {
        if item.index >= requested_count {
            return Err(Error::Embedding(format!(
                "OpenAI embedding response index out of range: requested_count={}, returned_count={}, index={}",
                requested_count,
                result.data.len(),
                item.index
            )));
        }
        if std::mem::replace(&mut seen[item.index], true) {
            return Err(Error::Embedding(format!(
                "OpenAI embedding response duplicate index: requested_count={}, returned_count={}, index={}",
                requested_count,
                result.data.len(),
                item.index
            )));
        }
    }
    if let Some(index) = seen.iter().position(|present| !present) {
        return Err(Error::Embedding(format!(
            "OpenAI embedding response missing index: requested_count={}, returned_count={}, index={}",
            requested_count,
            result.data.len(),
            index
        )));
    }

    let mut data = result.data;
    data.sort_by_key(|item| item.index);
    Ok(data
        .into_iter()
        .map(|item| Vector::from(item.embedding))
        .collect())
}

#[async_trait]
impl EmbeddingBackend for OpenAIBackend {
    async fn embed_texts(&self, texts: &[String]) -> Result<Vec<Vector>> {
        let telemetry_start = std::time::Instant::now();
        let telemetry_operation: &'static str = "embed";
        let result: Result<Vec<Vector>> = async {
            if texts.is_empty() {
                return Ok(vec![]);
            }

            debug!(
                text_count = texts.len(),
                embed_model_len = self.config.embed_model.len(),
                "Embedding texts with OpenAI-compatible backend"
            );

            let request = EmbeddingRequest {
                model: self.config.embed_model.clone(),
                input: texts.to_vec(),
                encoding_format: Some("float".to_string()),
            };

            let response = self
                .build_request("/embeddings")
                .json(&request)
                .send()
                .await
                .map_err(|e| {
                    Error::Embedding(backend_request_error("OpenAI embedding request failed", &e))
                })?;

            if !response.status().is_success() {
                let status = response.status();
                let body = response.text().await.unwrap_or_default();
                return Err(Error::Embedding(backend_status_error(
                    "OpenAI embeddings",
                    status,
                    &body,
                )));
            }

            let result: EmbeddingResponse = response.json().await.map_err(|e| {
                Error::Embedding(backend_parse_error(
                    "OpenAI embedding response parse failed",
                    e,
                ))
            })?;

            let vectors = ordered_embedding_vectors(result, texts.len(), &self.config.embed_model)?;

            debug!("Generated {} embeddings", vectors.len());
            Ok(vectors)
        }
        .await;
        matric_core::telemetry::record_inference(
            telemetry_operation,
            "openai_compatible",
            matric_core::telemetry::outcome_label(&result),
            telemetry_start.elapsed(),
        );
        result
    }

    fn dimension(&self) -> usize {
        self.config.embed_dimension
    }

    fn model_name(&self) -> &str {
        &self.config.embed_model
    }
}

#[async_trait]
impl GenerationBackend for OpenAIBackend {
    async fn health_check(&self) -> Result<bool> {
        let response = self
            .build_get_request("/models")
            .timeout(Duration::from_secs(5))
            .send()
            .await;

        match response {
            Ok(resp) => {
                if resp.status().is_success() {
                    info!("OpenAI health check passed");
                    Ok(true)
                } else {
                    warn!("OpenAI health check failed: {}", resp.status());
                    Ok(false)
                }
            }
            Err(e) => {
                warn!(error_len = e.to_string().len(), "OpenAI health check error");
                Ok(false)
            }
        }
    }

    async fn generate(&self, prompt: &str) -> Result<String> {
        self.generate_with_system("", prompt).await
    }

    async fn stream_generate(&self, prompt: &str) -> Result<matric_core::GenerationStream> {
        StreamingGeneration::generate_stream(self, prompt).await
    }

    async fn stream_generate_with_system(
        &self,
        system: &str,
        prompt: &str,
    ) -> Result<matric_core::GenerationStream> {
        StreamingGeneration::generate_with_system_stream(self, system, prompt).await
    }

    async fn generate_with_system(&self, system: &str, prompt: &str) -> Result<String> {
        let telemetry_start = std::time::Instant::now();
        let telemetry_operation: &'static str = "generate";
        let result: Result<String> = async {
            debug!(
                gen_model_len = self.config.gen_model.len(),
                prompt_len = prompt.len(),
                system_len = system.len(),
                "Generating with OpenAI-compatible backend"
            );

            let mut messages = Vec::new();

            if !system.is_empty() {
                messages.push(ChatMessage {
                    role: "system".to_string(),
                    content: system.to_string(),
                });
            }

            messages.push(ChatMessage {
                role: "user".to_string(),
                content: prompt.to_string(),
            });

            let request = ChatCompletionRequest {
                model: self.config.gen_model.clone(),
                messages,
                temperature: None,
                max_tokens: None,
                response_format: None,
                stream: false,
            };

            let response = self
                .build_request("/chat/completions")
                .json(&request)
                .send()
                .await
                .map_err(|e| {
                    Error::Inference(backend_request_error("OpenAI chat request failed", &e))
                })?;

            if !response.status().is_success() {
                let status = response.status();
                let body = response.text().await.unwrap_or_default();
                return Err(Error::Inference(backend_status_error(
                    "OpenAI chat",
                    status,
                    &body,
                )));
            }

            let result: ChatCompletionResponse = response.json().await.map_err(|e| {
                Error::Inference(backend_parse_error("OpenAI chat response parse failed", e))
            })?;

            let content = result
                .choices
                .first()
                .map(|c| c.message.content.clone())
                .unwrap_or_default();

            debug!("Generation complete, response length: {}", content.len());
            Ok(content)
        }
        .await;
        matric_core::telemetry::record_inference(
            telemetry_operation,
            "openai_compatible",
            matric_core::telemetry::outcome_label(&result),
            telemetry_start.elapsed(),
        );
        result
    }

    async fn generate_json(&self, prompt: &str) -> Result<String> {
        self.generate_json_with_system("", prompt).await
    }

    async fn generate_json_with_system(&self, system: &str, prompt: &str) -> Result<String> {
        let telemetry_start = std::time::Instant::now();
        let telemetry_operation: &'static str = "generate_json";
        let result: Result<String> = async {
            debug!(
                gen_model_len = self.config.gen_model.len(),
                prompt_len = prompt.len(),
                system_len = system.len(),
                "Generating JSON with OpenAI-compatible backend"
            );

            let mut messages = Vec::new();
            if !system.is_empty() {
                messages.push(ChatMessage {
                    role: "system".to_string(),
                    content: system.to_string(),
                });
            }
            messages.push(ChatMessage {
                role: "user".to_string(),
                content: prompt.to_string(),
            });

            let request = ChatCompletionRequest {
                model: self.config.gen_model.clone(),
                messages,
                temperature: None,
                max_tokens: None,
                response_format: Some(ResponseFormat {
                    format_type: "json_object".to_string(),
                }),
                stream: false,
            };

            let response = self
                .build_request("/chat/completions")
                .json(&request)
                .send()
                .await
                .map_err(|e| {
                    Error::Inference(backend_request_error("OpenAI JSON request failed", &e))
                })?;

            if !response.status().is_success() {
                let status = response.status();
                let body = response.text().await.unwrap_or_default();
                return Err(Error::Inference(backend_status_error(
                    "OpenAI JSON",
                    status,
                    &body,
                )));
            }

            let result: ChatCompletionResponse = response.json().await.map_err(|e| {
                Error::Inference(backend_parse_error("OpenAI JSON response parse failed", e))
            })?;

            let content = result
                .choices
                .first()
                .map(|c| c.message.content.clone())
                .unwrap_or_default();

            debug!(
                "JSON generation complete, response length: {}",
                content.len()
            );
            Ok(content)
        }
        .await;
        matric_core::telemetry::record_inference(
            telemetry_operation,
            "openai_compatible",
            matric_core::telemetry::outcome_label(&result),
            telemetry_start.elapsed(),
        );
        result
    }

    fn model_name(&self) -> &str {
        &self.config.gen_model
    }
}

#[async_trait]
impl InferenceBackend for OpenAIBackend {}

#[async_trait]
impl StreamingGeneration for OpenAIBackend {
    async fn generate_stream(&self, prompt: &str) -> Result<TokenStream> {
        self.generate_with_system_stream("", prompt).await
    }

    async fn generate_with_system_stream(&self, system: &str, prompt: &str) -> Result<TokenStream> {
        debug!(
            gen_model_len = self.config.gen_model.len(),
            prompt_len = prompt.len(),
            system_len = system.len(),
            "Streaming generation with OpenAI-compatible backend"
        );

        let mut messages = Vec::new();

        if !system.is_empty() {
            messages.push(ChatMessage {
                role: "system".to_string(),
                content: system.to_string(),
            });
        }

        messages.push(ChatMessage {
            role: "user".to_string(),
            content: prompt.to_string(),
        });

        let request = ChatCompletionRequest {
            model: self.config.gen_model.clone(),
            messages,
            temperature: None,
            max_tokens: None,
            response_format: None,
            stream: true,
        };

        let response = self
            .build_request("/chat/completions")
            .json(&request)
            .send()
            .await
            .map_err(|e| {
                Error::Inference(backend_request_error("OpenAI streaming request failed", &e))
            })?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(Error::Inference(backend_status_error(
                "OpenAI streaming",
                status,
                &body,
            )));
        }

        Ok(parse_sse_stream(response.bytes_stream()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn embedding_response(model: &str, indexes: &[usize]) -> EmbeddingResponse {
        EmbeddingResponse {
            data: indexes
                .iter()
                .map(|index| EmbeddingData {
                    embedding: vec![*index as f32, 1.0],
                    index: *index,
                })
                .collect(),
            model: model.to_string(),
            usage: EmbeddingUsage {
                prompt_tokens: 1,
                total_tokens: 1,
            },
        }
    }

    #[test]
    fn embedding_response_indexes_are_complete_unique_and_ordered() {
        let vectors =
            ordered_embedding_vectors(embedding_response("model", &[1, 0]), 2, "model").unwrap();
        assert_eq!(vectors[0].as_slice()[0], 0.0);
        assert_eq!(vectors[1].as_slice()[0], 1.0);

        for (response, requested_count, expected) in [
            (embedding_response("model", &[0]), 2, "count mismatch"),
            (embedding_response("model", &[0, 1, 2]), 2, "count mismatch"),
            (embedding_response("model", &[0, 0]), 2, "duplicate index"),
            (
                embedding_response("model", &[0, 2]),
                2,
                "index out of range",
            ),
        ] {
            let error = ordered_embedding_vectors(response, requested_count, "model").unwrap_err();
            match error {
                Error::Embedding(message) => assert!(message.contains(expected)),
                other => panic!("expected embedding error, got {other:?}"),
            }
        }
    }

    #[test]
    fn embedding_response_model_mismatch_is_redacted() {
        let error = ordered_embedding_vectors(
            embedding_response("returned-private-model", &[0]),
            1,
            "requested-private-model",
        )
        .unwrap_err();
        match error {
            Error::Embedding(message) => {
                assert!(message.contains("model mismatch"));
                assert!(!message.contains("returned-private-model"));
                assert!(!message.contains("requested-private-model"));
            }
            other => panic!("expected embedding error, got {other:?}"),
        }
    }

    #[test]
    fn test_default_config() {
        let config = OpenAIConfig::default();
        assert_eq!(config.base_url, DEFAULT_OPENAI_URL);
        assert_eq!(config.embed_model, DEFAULT_EMBED_MODEL);
        assert_eq!(config.gen_model, DEFAULT_GEN_MODEL);
        assert_eq!(config.embed_dimension, DEFAULT_DIMENSION);
        assert_eq!(config.timeout_seconds, DEFAULT_TIMEOUT_SECS);
        assert!(!config.skip_tls_verify);
        assert!(config.api_key.is_none());
        assert!(config.http_referer.is_none());
        assert!(config.x_title.is_none());
    }

    #[test]
    fn test_custom_config() {
        let config = OpenAIConfig {
            base_url: "http://localhost:8080/v1".to_string(),
            api_key: Some("test-key".to_string()),
            embed_model: "custom-embed".to_string(),
            gen_model: "custom-gen".to_string(),
            embed_dimension: 768,
            timeout_seconds: 60,
            skip_tls_verify: true,
            http_referer: None,
            x_title: None,
        };

        assert_eq!(config.base_url, "http://localhost:8080/v1");
        assert_eq!(config.api_key, Some("test-key".to_string()));
        assert_eq!(config.embed_model, "custom-embed");
        assert_eq!(config.embed_dimension, 768);
        assert!(config.skip_tls_verify);
    }

    #[test]
    fn test_backend_creation() {
        let backend = OpenAIBackend::with_defaults();
        assert!(backend.is_ok());

        let backend = backend.unwrap();
        assert_eq!(backend.config().base_url, DEFAULT_OPENAI_URL);
    }

    #[test]
    fn test_dimension_accessor() {
        let config = OpenAIConfig {
            embed_dimension: 512,
            ..Default::default()
        };
        let backend = OpenAIBackend::new(config).unwrap();
        assert_eq!(backend.dimension(), 512);
    }

    #[test]
    fn test_model_name_accessor() {
        let config = OpenAIConfig {
            embed_model: "test-embed".to_string(),
            gen_model: "test-gen".to_string(),
            ..Default::default()
        };
        let backend = OpenAIBackend::new(config).unwrap();
        assert_eq!(EmbeddingBackend::model_name(&backend), "test-embed");
        assert_eq!(GenerationBackend::model_name(&backend), "test-gen");
    }

    #[test]
    fn test_config_clone() {
        let config = OpenAIConfig {
            base_url: "test".to_string(),
            api_key: Some("key".to_string()),
            ..Default::default()
        };
        let cloned = config.clone();
        assert_eq!(config.base_url, cloned.base_url);
        assert_eq!(config.api_key, cloned.api_key);
    }

    #[test]
    fn test_openai_config_debug_redacts_urls_keys_models_and_headers() {
        let config = OpenAIConfig {
            base_url: "https://tenant.example.com/v1?token=secret".to_string(),
            api_key: Some("sk-private-api-key".to_string()),
            embed_model: "tenant/private-embedding-model".to_string(),
            gen_model: "tenant/private-generation-model".to_string(),
            embed_dimension: 768,
            timeout_seconds: 60,
            skip_tls_verify: true,
            http_referer: Some("https://app.example.com/user@example.com".to_string()),
            x_title: Some("Private Workspace".to_string()),
        };

        let debug = format!("{config:?}");

        assert!(debug.contains("OpenAIConfig"));
        assert!(debug.contains("base_url_len"));
        assert!(debug.contains("api_key_present"));
        assert!(!debug.contains("api_key_len"));
        assert!(debug.contains("embed_model_len"));
        assert!(debug.contains("gen_model_len"));
        assert!(debug.contains("http_referer_len"));
        assert!(debug.contains("x_title_len"));
        assert!(!debug.contains("tenant.example.com"));
        assert!(!debug.contains("token=secret"));
        assert!(!debug.contains("sk-private-api-key"));
        assert!(!debug.contains("private-embedding-model"));
        assert!(!debug.contains("private-generation-model"));
        assert!(!debug.contains("app.example.com"));
        assert!(!debug.contains("user@example.com"));
        assert!(!debug.contains("Private Workspace"));
    }

    #[test]
    fn test_openrouter_headers_in_config() {
        let config = OpenAIConfig {
            base_url: "https://openrouter.ai/api/v1".to_string(),
            api_key: Some("test-key".to_string()),
            embed_model: "custom-embed".to_string(),
            gen_model: "custom-gen".to_string(),
            embed_dimension: 768,
            timeout_seconds: 60,
            skip_tls_verify: false,
            http_referer: Some("https://myapp.com".to_string()),
            x_title: Some("My App".to_string()),
        };

        assert_eq!(config.http_referer, Some("https://myapp.com".to_string()));
        assert_eq!(config.x_title, Some("My App".to_string()));
    }

    #[test]
    fn test_config_with_only_http_referer() {
        let config = OpenAIConfig {
            http_referer: Some("https://myapp.com".to_string()),
            x_title: None,
            ..Default::default()
        };

        assert_eq!(config.http_referer, Some("https://myapp.com".to_string()));
        assert!(config.x_title.is_none());
    }

    #[test]
    fn test_config_with_only_x_title() {
        let config = OpenAIConfig {
            http_referer: None,
            x_title: Some("My App".to_string()),
            ..Default::default()
        };

        assert!(config.http_referer.is_none());
        assert_eq!(config.x_title, Some("My App".to_string()));
    }
}
