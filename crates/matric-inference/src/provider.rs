//! Inference provider registry with provider-qualified slug routing.
//!
//! Extends the per-operation model slug override (ADR-072 Phase 1) with
//! multi-provider support. Slugs can be provider-qualified:
//!
//! ```text
//! "qwen3:8b"                      → default provider (Ollama)
//! "ollama:qwen3:8b"               → explicit Ollama
//! "openai:gpt-4o"                 → OpenAI
//! "openrouter:anthropic/claude-sonnet-4-20250514" → OpenRouter
//! ```
//!
//! The default provider (Ollama) is always available. External providers
//! require feature flags (`openai`) and API key configuration.

pub mod chat;

use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use matric_core::{EmbeddingBackend, EmbeddingContract, Error, Result};

fn string_lens<S: AsRef<str>>(values: &[S]) -> Vec<usize> {
    values
        .iter()
        .map(|value| value.as_ref().chars().count())
        .collect()
}

fn embedding_dimension_from_env(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(default)
}

// ---------------------------------------------------------------------------
// Provider capability enum
// ---------------------------------------------------------------------------

/// Capabilities a provider can offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCapability {
    Generation,
    Embedding,
    Vision,
    Transcription,
}

impl std::fmt::Display for ProviderCapability {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Generation => write!(f, "generation"),
            Self::Embedding => write!(f, "embedding"),
            Self::Vision => write!(f, "vision"),
            Self::Transcription => write!(f, "transcription"),
        }
    }
}

// ---------------------------------------------------------------------------
// Provider health status
// ---------------------------------------------------------------------------

/// Health status for a registered provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderHealth {
    /// Provider is healthy and accepting requests.
    Healthy,
    /// Provider is configured but has not been checked yet.
    Unknown,
    /// Last health check failed.
    Unhealthy,
}

// ---------------------------------------------------------------------------
// Provider configuration
// ---------------------------------------------------------------------------

/// Configuration for a registered inference provider.
#[derive(Clone)]
pub struct ProviderConfig {
    /// Provider identifier (e.g., "ollama", "openai", "openrouter").
    pub id: String,
    /// Base URL for the provider's API.
    pub base_url: String,
    /// API key (None for local providers like Ollama).
    pub api_key: Option<String>,
    /// Which capabilities this provider supports.
    pub capabilities: Vec<ProviderCapability>,
    /// Default timeout for requests.
    pub timeout: Duration,
    /// Whether this is the default provider (exactly one must be default).
    pub is_default: bool,
    /// Current health status.
    pub health: ProviderHealth,
    /// OpenRouter-specific: HTTP-Referer header for rankings.
    pub http_referer: Option<String>,
    /// OpenRouter-specific: X-Title header for app name.
    pub x_title: Option<String>,
}

impl fmt::Debug for ProviderConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderConfig")
            .field("id_len", &self.id.chars().count())
            .field("base_url_len", &self.base_url.chars().count())
            .field("api_key_present", &self.api_key.is_some())
            .field(
                "api_key_len",
                &self.api_key.as_ref().map(|value| value.chars().count()),
            )
            .field("capabilities", &self.capabilities)
            .field("timeout", &self.timeout)
            .field("is_default", &self.is_default)
            .field("health", &self.health)
            .field(
                "http_referer_len",
                &self
                    .http_referer
                    .as_ref()
                    .map(|value| value.chars().count()),
            )
            .field(
                "x_title_len",
                &self.x_title.as_ref().map(|value| value.chars().count()),
            )
            .finish()
    }
}

/// Registry-selected backend paired with its canonical embedding-space identity.
pub struct ResolvedEmbeddingBackend {
    pub backend: Box<dyn EmbeddingBackend>,
    pub contract: EmbeddingContract,
}

impl fmt::Debug for ResolvedEmbeddingBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedEmbeddingBackend")
            .field("contract", &self.contract)
            .field("backend_dimension", &self.backend.dimension())
            .finish()
    }
}

// ---------------------------------------------------------------------------
// Parsed slug result
// ---------------------------------------------------------------------------

/// Result of parsing a provider-qualified model slug.
#[derive(Clone, PartialEq, Eq)]
pub struct ParsedSlug {
    /// Provider identifier.
    pub provider_id: String,
    /// Model slug (everything after the provider prefix).
    pub model: String,
}

impl fmt::Debug for ParsedSlug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ParsedSlug")
            .field("provider_id_len", &self.provider_id.chars().count())
            .field("model_len", &self.model.chars().count())
            .finish()
    }
}

// ---------------------------------------------------------------------------
// Provider registry
// ---------------------------------------------------------------------------

/// Registry of configured inference providers.
///
/// Manages provider configuration and resolves provider-qualified model slugs
/// to concrete backend instances.
pub struct ProviderRegistry {
    providers: HashMap<String, ProviderConfig>,
    default_provider: String,
    /// Independent embedding-route override. When set, embedding calls
    /// route through this provider instead of `default_provider`. Set via
    /// `MATRIC_EMBEDDING_PROVIDER` env var or runtime
    /// `POST /api/v1/inference/config { "embedding_backend": "<id>" }`.
    /// `None` means "use the default provider for embeddings too".
    embedding_provider: Option<String>,
}

impl ProviderRegistry {
    /// Create a new empty provider registry.
    pub fn new(default_provider: String) -> Self {
        Self {
            providers: HashMap::new(),
            default_provider,
            embedding_provider: None,
        }
    }

    /// Register a provider.
    pub fn register(&mut self, config: ProviderConfig) {
        info!(
            provider_len = config.id.chars().count(),
            base_url_len = config.base_url.chars().count(),
            capabilities = ?config.capabilities,
            api_key_configured = config.api_key.is_some(),
            is_default = config.is_default,
            "Registering inference provider"
        );
        if config.is_default {
            self.default_provider = config.id.clone();
        }
        self.providers.insert(config.id.clone(), config);
    }

    /// Get the default provider ID.
    pub fn default_provider(&self) -> &str {
        &self.default_provider
    }

    /// Get the embedding provider ID. Falls back to the default provider
    /// when no independent embedding override is configured.
    pub fn embedding_provider(&self) -> &str {
        self.embedding_provider
            .as_deref()
            .unwrap_or(&self.default_provider)
    }

    /// Get the explicit embedding-provider override, if any.
    /// Returns `None` when embeddings should route through the default.
    pub fn embedding_provider_override(&self) -> Option<&str> {
        self.embedding_provider.as_deref()
    }

    /// Set or clear the independent embedding-route override.
    /// Pass `None` to revert to "use default for embeddings too".
    pub fn set_embedding_provider(&mut self, provider: Option<String>) {
        self.embedding_provider = provider;
    }

    fn select_default_provider(&mut self, requested: &str) -> bool {
        let Some(provider) = self.providers.get(requested) else {
            return false;
        };
        if !provider
            .capabilities
            .contains(&ProviderCapability::Generation)
        {
            return false;
        }

        self.default_provider = requested.to_string();
        for (id, config) in &mut self.providers {
            config.is_default = id == requested;
        }
        true
    }

    /// Validate that the embedding provider (if configured) supports
    /// embeddings. Returns a descriptive error otherwise. Used by the
    /// runtime config handler to reject misconfigurations early.
    pub fn validate_embedding_routing(&self) -> std::result::Result<(), String> {
        if let Some(id) = &self.embedding_provider {
            match self.providers.get(id) {
                Some(cfg) => {
                    if !cfg.capabilities.contains(&ProviderCapability::Embedding) {
                        return Err(format!(
                            "embedding_backend '{}' does not support embeddings; \
                             pick a provider with the Embedding capability",
                            id
                        ));
                    }
                    Ok(())
                }
                None => Err(format!(
                    "embedding_backend '{}' is not registered; \
                     configure it via env or POST /api/v1/inference/config first",
                    id
                )),
            }
        } else {
            Ok(())
        }
    }

    /// Get all registered provider IDs.
    pub fn provider_ids(&self) -> Vec<&str> {
        self.providers.keys().map(|s| s.as_str()).collect()
    }

    /// Get a provider config by ID.
    pub fn get_provider(&self, id: &str) -> Option<&ProviderConfig> {
        self.providers.get(id)
    }

    /// Get a mutable provider config by ID.
    pub fn get_provider_mut(&mut self, id: &str) -> Option<&mut ProviderConfig> {
        self.providers.get_mut(id)
    }

    /// Check if a provider is registered.
    pub fn has_provider(&self, id: &str) -> bool {
        self.providers.contains_key(id)
    }

    /// Get all healthy providers.
    pub fn healthy_providers(&self) -> Vec<&ProviderConfig> {
        self.providers
            .values()
            .filter(|p| p.health != ProviderHealth::Unhealthy)
            .collect()
    }

    /// Get providers supporting a given capability.
    pub fn providers_with_capability(&self, cap: ProviderCapability) -> Vec<&ProviderConfig> {
        self.providers
            .values()
            .filter(|p| p.capabilities.contains(&cap) && p.health != ProviderHealth::Unhealthy)
            .collect()
    }

    // -----------------------------------------------------------------------
    // Slug parsing
    // -----------------------------------------------------------------------

    /// Parse a provider-qualified model slug.
    ///
    /// Returns a [`ParsedSlug`] with the provider ID and model slug. If no
    /// provider prefix is found, uses the default provider.
    ///
    /// # Parsing Strategy
    ///
    /// Ollama model slugs already contain colons (e.g., `qwen3:8b`). The parser
    /// matches against **known provider IDs** first, then treats the remainder
    /// as the model slug. Unknown prefixes are part of the model slug.
    ///
    /// | Input | Provider | Model |
    /// |-------|----------|-------|
    /// | `qwen3:8b` | default | `qwen3:8b` |
    /// | `ollama:qwen3:8b` | ollama | `qwen3:8b` |
    /// | `openai:gpt-4o` | openai | `gpt-4o` |
    /// | `openrouter:anthropic/claude-sonnet-4-20250514` | openrouter | `anthropic/claude-sonnet-4-20250514` |
    pub fn parse_slug(&self, slug: &str) -> ParsedSlug {
        // Try each known provider prefix
        for provider_id in self.providers.keys() {
            let prefix = format!("{}:", provider_id);
            if let Some(model) = slug.strip_prefix(&prefix) {
                if !model.is_empty() {
                    debug!(
                        slug_len = slug.chars().count(),
                        provider_id_len = provider_id.chars().count(),
                        model_len = model.chars().count(),
                        "Parsed provider-qualified slug"
                    );
                    return ParsedSlug {
                        provider_id: provider_id.clone(),
                        model: model.to_string(),
                    };
                }
            }
        }

        // No known provider prefix — use default
        debug!(
            slug_len = slug.chars().count(),
            default_provider_len = self.default_provider.chars().count(),
            "Using default provider for bare slug"
        );
        ParsedSlug {
            provider_id: self.default_provider.clone(),
            model: slug.to_string(),
        }
    }

    // -----------------------------------------------------------------------
    // Backend resolution
    // -----------------------------------------------------------------------

    /// Resolve a provider-qualified slug to an [`crate::OllamaBackend`] generation backend.
    ///
    /// Returns `Ok(Some(backend))` if the slug targets the Ollama provider,
    /// or `Ok(None)` if no override is needed (bare slug matching default model).
    ///
    /// For non-Ollama providers, use [`Self::resolve_generation_boxed`].
    #[cfg(feature = "ollama")]
    pub fn resolve_ollama_gen_override(
        &self,
        model_override: Option<&str>,
    ) -> Option<crate::OllamaBackend> {
        let slug = model_override?;
        let parsed = self.parse_slug(slug);

        if parsed.provider_id == "ollama" || parsed.provider_id == self.default_provider {
            // Ollama provider — create fresh backend with model swapped
            let mut backend = crate::OllamaBackend::from_env();
            backend.set_gen_model(parsed.model);
            Some(backend)
        } else {
            // Non-Ollama provider — caller must use resolve_generation_boxed
            None
        }
    }

    /// Resolve a provider-qualified slug to a boxed [`matric_core::GenerationBackend`].
    ///
    /// This creates a new backend instance for the resolved provider with
    /// the specified model. The backend lives on the caller's stack/heap
    /// for the duration of the operation — no shared mutable state.
    ///
    /// For operator-controlled destinations only. OpenAI, OpenRouter and
    /// llama.cpp use ordinary DNS here. Request-provided destinations must
    /// use `resolve_generation_inline_approved` with a policy-approved client.
    pub fn resolve_generation_boxed(
        &self,
        slug: &str,
    ) -> Result<Box<dyn matric_core::GenerationBackend>> {
        self.resolve_generation_parsed(&self.parse_slug(slug))
    }

    /// Resolve an already parsed selection without reinterpreting its model prefix.
    pub fn resolve_generation_parsed(
        &self,
        parsed: &ParsedSlug,
    ) -> Result<Box<dyn matric_core::GenerationBackend>> {
        let config = self
            .providers
            .get(&parsed.provider_id)
            .ok_or_else(|| Error::Config(format!("Unknown provider: {}", parsed.provider_id)))?;

        if !config
            .capabilities
            .contains(&ProviderCapability::Generation)
        {
            return Err(Error::Config(format!(
                "Provider '{}' does not support generation",
                parsed.provider_id
            )));
        }

        if config.health == ProviderHealth::Unhealthy {
            warn!(
                provider_id_len = parsed.provider_id.chars().count(),
                "Resolving backend for unhealthy provider"
            );
        }

        match parsed.provider_id.as_str() {
            #[cfg(feature = "ollama")]
            "ollama" => {
                let mut backend = crate::OllamaBackend::from_env();
                backend.set_base_url(config.base_url.clone());
                backend.set_gen_model(parsed.model.clone());
                Ok(Box::new(backend))
            }
            #[cfg(feature = "openai")]
            "openai" | "openrouter" | "llamacpp" => {
                let oai_config = crate::OpenAIConfig {
                    base_url: config.base_url.clone(),
                    api_key: config.api_key.clone(),
                    gen_model: parsed.model.clone(),
                    http_referer: config.http_referer.clone(),
                    x_title: config.x_title.clone(),
                    timeout_seconds: config.timeout.as_secs(),
                    ..Default::default()
                };
                Ok(Box::new(crate::OpenAIBackend::new(oai_config)?))
            }
            _ => Err(Error::Config(format!(
                "Provider '{}' not compiled in (check feature flags)",
                parsed.provider_id
            ))),
        }
    }

    /// Resolve the configured default provider using its environment model.
    pub fn resolve_default_generation_boxed(
        &self,
    ) -> Result<Box<dyn matric_core::GenerationBackend>> {
        let model = match self.default_provider.as_str() {
            "openai" => {
                std::env::var("OPENAI_GEN_MODEL").unwrap_or_else(|_| "gpt-4o-mini".to_string())
            }
            "openrouter" => std::env::var("OPENROUTER_GEN_MODEL")
                .unwrap_or_else(|_| "anthropic/claude-sonnet-4".to_string()),
            "llamacpp" => {
                std::env::var("LLAMACPP_GEN_MODEL").unwrap_or_else(|_| "default".to_string())
            }
            _ => std::env::var("OLLAMA_GEN_MODEL")
                .unwrap_or_else(|_| matric_core::defaults::GEN_MODEL.to_string()),
        };
        self.resolve_generation_boxed(&format!("{}:{model}", self.default_provider))
    }

    /// Resolve the configured embedding provider using its environment model.
    pub fn resolve_default_embedding_boxed(
        &self,
    ) -> Result<Box<dyn matric_core::EmbeddingBackend>> {
        self.resolve_default_embedding_contract_boxed(None)
            .map(|resolved| resolved.backend)
    }

    /// Resolve the default embedding backend and its canonical contract.
    pub fn resolve_default_embedding_contract_boxed(
        &self,
        embedding_set_id: Option<uuid::Uuid>,
    ) -> Result<ResolvedEmbeddingBackend> {
        let provider_id = self.embedding_provider();
        let (model, dimension) = match provider_id {
            "openai" => (
                std::env::var("OPENAI_EMBED_MODEL")
                    .unwrap_or_else(|_| "text-embedding-3-small".to_string()),
                embedding_dimension_from_env("OPENAI_EMBED_DIM", 1536),
            ),
            "openrouter" => (
                std::env::var("OPENROUTER_EMBED_MODEL")
                    .unwrap_or_else(|_| "text-embedding-3-small".to_string()),
                embedding_dimension_from_env("OPENROUTER_EMBED_DIM", 1536),
            ),
            "llamacpp" => (
                std::env::var("LLAMACPP_EMBED_MODEL").unwrap_or_else(|_| "default".to_string()),
                embedding_dimension_from_env("LLAMACPP_EMBED_DIM", 1536),
            ),
            _ => (
                std::env::var("OLLAMA_EMBED_MODEL")
                    .unwrap_or_else(|_| matric_core::defaults::EMBED_MODEL.to_string()),
                embedding_dimension_from_env(
                    "OLLAMA_EMBED_DIM",
                    matric_core::defaults::EMBED_DIMENSION,
                ),
            ),
        };

        self.resolve_embedding_contract_boxed(provider_id, &model, dimension, embedding_set_id)
    }

    /// Resolve an embedding backend for an explicit provider/model/dimension contract.
    ///
    /// The provider registry remains the authority for endpoints and credentials.
    /// Archive or embedding-set configuration may select the model and expected
    /// dimension without injecting a credential-bearing URL into the request path.
    pub fn resolve_embedding_boxed(
        &self,
        provider_id: &str,
        model: &str,
        dimension: usize,
    ) -> Result<Box<dyn matric_core::EmbeddingBackend>> {
        self.resolve_embedding_contract_boxed(provider_id, model, dimension, None)
            .map(|resolved| resolved.backend)
    }

    /// Resolve a transient embedding backend with a policy-approved HTTP client.
    ///
    /// The caller must authorize and pin `base_url` before calling this method.
    /// Credentials are copied only into the short-lived backend configuration and
    /// are zeroized when the backend is dropped.
    pub fn resolve_embedding_inline_approved(
        &self,
        provider_id: &str,
        api_key: Option<&str>,
        base_url: &str,
        model: &str,
        dimension: usize,
        client: reqwest::Client,
    ) -> Result<Box<dyn EmbeddingBackend>> {
        if model.trim().is_empty() {
            return Err(Error::Config(
                "Embedding model must not be empty".to_string(),
            ));
        }
        if dimension == 0 {
            return Err(Error::Config(
                "Embedding dimension must be greater than zero".to_string(),
            ));
        }
        let profile = crate::provider_profiles::lookup(provider_id)
            .ok_or_else(|| Error::Config(format!("Unknown provider: {provider_id}")))?;
        if !profile.supports(ProviderCapability::Embedding) {
            return Err(Error::Config(format!(
                "Provider '{provider_id}' does not support embeddings"
            )));
        }
        #[cfg(not(feature = "openai"))]
        let _ = api_key;
        #[cfg(feature = "openai")]
        let registered = self.providers.get(provider_id);

        match provider_id {
            #[cfg(feature = "ollama")]
            "ollama" => {
                let generation_model = std::env::var("OLLAMA_GEN_MODEL")
                    .unwrap_or_else(|_| matric_core::defaults::GEN_MODEL.to_string());
                let mut backend = crate::OllamaBackend::with_config(
                    base_url.to_string(),
                    model.to_string(),
                    generation_model,
                    dimension,
                );
                backend.set_http_client(client);
                Ok(Box::new(backend))
            }
            #[cfg(feature = "openai")]
            "openai" | "openrouter" | "llamacpp" => {
                let config = crate::OpenAIConfig {
                    base_url: base_url.to_string(),
                    api_key: api_key.map(str::to_string),
                    embed_model: model.to_string(),
                    embed_dimension: dimension,
                    timeout_seconds: registered
                        .map(|provider| provider.timeout.as_secs())
                        .unwrap_or(profile.default_timeout_secs),
                    http_referer: registered.and_then(|provider| provider.http_referer.clone()),
                    x_title: registered.and_then(|provider| provider.x_title.clone()),
                    ..Default::default()
                };
                Ok(Box::new(crate::OpenAIBackend::new_with_client(
                    config, client,
                )?))
            }
            _ => Err(Error::Config(format!(
                "Provider '{provider_id}' not compiled in (check feature flags)"
            ))),
        }
    }

    /// Resolve an explicit embedding contract through registry-owned credentials.
    pub fn resolve_embedding_contract_boxed(
        &self,
        provider_id: &str,
        model: &str,
        dimension: usize,
        embedding_set_id: Option<uuid::Uuid>,
    ) -> Result<ResolvedEmbeddingBackend> {
        if model.trim().is_empty() {
            return Err(Error::Config(
                "Embedding model must not be empty".to_string(),
            ));
        }
        if dimension == 0 {
            return Err(Error::Config(
                "Embedding dimension must be greater than zero".to_string(),
            ));
        }

        let config = self
            .providers
            .get(provider_id)
            .ok_or_else(|| Error::Config(format!("Unknown provider: {}", provider_id)))?;

        if !config.capabilities.contains(&ProviderCapability::Embedding) {
            return Err(Error::Config(format!(
                "Provider '{}' does not support embeddings",
                provider_id
            )));
        }

        let backend: Box<dyn EmbeddingBackend> = match provider_id {
            #[cfg(feature = "ollama")]
            "ollama" => {
                let generation_model = std::env::var("OLLAMA_GEN_MODEL")
                    .unwrap_or_else(|_| matric_core::defaults::GEN_MODEL.to_string());
                Box::new(crate::OllamaBackend::with_config(
                    config.base_url.clone(),
                    model.to_string(),
                    generation_model,
                    dimension,
                ))
            }
            #[cfg(feature = "openai")]
            "openai" | "openrouter" | "llamacpp" => {
                let oai_config = crate::OpenAIConfig {
                    base_url: config.base_url.clone(),
                    api_key: config.api_key.clone(),
                    embed_model: model.to_string(),
                    embed_dimension: dimension,
                    http_referer: config.http_referer.clone(),
                    x_title: config.x_title.clone(),
                    timeout_seconds: config.timeout.as_secs(),
                    ..Default::default()
                };
                Box::new(crate::OpenAIBackend::new(oai_config)?)
            }
            _ => {
                return Err(Error::Config(format!(
                    "Provider '{}' not compiled in (check feature flags)",
                    provider_id
                )))
            }
        };
        let contract = EmbeddingContract::new(provider_id, model, dimension, embedding_set_id)
            .map_err(Error::Config)?;
        if backend.dimension() != contract.dimension() {
            return Err(Error::Config(
                "Resolved embedding backend dimension does not match its contract".to_string(),
            ));
        }
        Ok(ResolvedEmbeddingBackend { backend, contract })
    }

    /// Resolve an optional model override to a boxed generation backend.
    ///
    /// - `None` → `Ok(None)` — caller should use its default backend
    /// - `Some("qwen3:32b")` → Ollama override → `Ok(Some(Box<OllamaBackend>))`
    /// - `Some("openai:gpt-4o")` → external → `Ok(Some(Box<OpenAIBackend>))`
    ///
    /// This is the primary entry point for job handlers that support
    /// per-operation model override with multi-provider routing.
    pub fn resolve_gen_override(
        &self,
        model_override: Option<&str>,
    ) -> Result<Option<Box<dyn matric_core::GenerationBackend>>> {
        match model_override {
            None => Ok(None),
            Some(slug) => Ok(Some(self.resolve_generation_boxed(slug)?)),
        }
    }

    /// Resolve a generation backend from transient credentials.
    ///
    /// Unlike [`Self::resolve_generation_boxed`] which reads from the registered
    /// provider config, this constructs a fresh backend from caller-supplied
    /// `api_key` + `base_url`. The registry is not mutated and no state is
    /// cached between calls — each request gets an independent backend.
    ///
    /// Missing credentials fall back to the registered provider's config
    /// when the provider is registered, then to env vars, then error.
    ///
    /// Used by `POST /api/v1/inference/complete` and `/stream` for BYOK
    /// (bring-your-own-key) flows where the API key comes from a browser's
    /// localStorage or a per-request header rather than server-side env.
    ///
    /// See Fortemi#628.
    pub fn resolve_generation_inline(
        &self,
        provider_id: &str,
        #[cfg_attr(not(feature = "openai"), allow(unused_variables))] api_key: Option<&str>,
        base_url: Option<&str>,
        model: &str,
    ) -> Result<Box<dyn matric_core::GenerationBackend>> {
        self.resolve_generation_inline_with_client(provider_id, api_key, base_url, model, None)
    }

    /// Resolve the effective base URL without constructing a backend.
    pub fn resolve_generation_destination(
        &self,
        provider_id: &str,
        base_url: Option<&str>,
    ) -> Result<String> {
        let registered = self.providers.get(provider_id);
        let resolved = match provider_id {
            "ollama" => base_url
                .map(str::to_string)
                .or_else(|| registered.map(|config| config.base_url.clone()))
                .or_else(|| std::env::var("OLLAMA_BASE").ok())
                .or_else(|| std::env::var("OLLAMA_URL").ok())
                .or_else(|| std::env::var("OLLAMA_HOST").ok())
                .unwrap_or_else(|| matric_core::defaults::OLLAMA_URL.to_string()),
            "openai" => base_url
                .map(str::to_string)
                .or_else(|| registered.map(|config| config.base_url.clone()))
                .or_else(|| std::env::var("OPENAI_BASE_URL").ok())
                .unwrap_or_else(|| "https://api.openai.com/v1".to_string()),
            "openrouter" => base_url
                .map(str::to_string)
                .or_else(|| registered.map(|config| config.base_url.clone()))
                .or_else(|| std::env::var("OPENROUTER_BASE_URL").ok())
                .unwrap_or_else(|| "https://openrouter.ai/api/v1".to_string()),
            "llamacpp" => base_url
                .map(str::to_string)
                .or_else(|| registered.map(|config| config.base_url.clone()))
                .or_else(|| std::env::var("LLAMACPP_BASE_URL").ok())
                .ok_or_else(|| {
                    Error::Config(
                        "llamacpp: no base_url in request, registry, or LLAMACPP_BASE_URL env"
                            .to_string(),
                    )
                })?,
            _ => {
                return Err(Error::Config(format!(
                    "Provider '{}' not supported (known: ollama, openai, openrouter, llamacpp)",
                    provider_id
                )))
            }
        };
        Ok(resolved.trim_end_matches('/').to_string())
    }

    /// Resolve an inline backend with a policy-approved HTTP client.
    pub fn resolve_generation_inline_approved(
        &self,
        provider_id: &str,
        api_key: Option<&str>,
        base_url: &str,
        model: &str,
        client: reqwest::Client,
    ) -> Result<Box<dyn matric_core::GenerationBackend>> {
        self.resolve_generation_inline_with_client(
            provider_id,
            api_key,
            Some(base_url),
            model,
            Some(client),
        )
    }

    fn resolve_generation_inline_with_client(
        &self,
        provider_id: &str,
        #[cfg_attr(not(feature = "openai"), allow(unused_variables))] api_key: Option<&str>,
        base_url: Option<&str>,
        model: &str,
        client: Option<reqwest::Client>,
    ) -> Result<Box<dyn matric_core::GenerationBackend>> {
        // Pick a config to inherit defaults from if the provider is
        // registered. If it's not registered, we fall back to per-type
        // env-var defaults below. This lets `POST /complete` work for
        // providers that weren't opt-in via env (e.g. user brings an
        // OpenAI key via browser without OPENAI_API_KEY set).
        let registered = self.providers.get(provider_id);

        match provider_id {
            #[cfg(feature = "ollama")]
            "ollama" => {
                // Start from env-derived backend (picks up OLLAMA_EMBED_MODEL
                // etc.) then override base_url + gen_model.
                let mut backend = crate::OllamaBackend::from_env();
                if let Some(url) = base_url
                    .map(|s| s.trim_end_matches('/').to_string())
                    .or_else(|| registered.map(|c| c.base_url.clone()))
                {
                    backend.set_base_url(url);
                }
                backend.set_gen_model(model.to_string());
                if let Some(client) = client {
                    backend.set_http_client(client);
                }
                Ok(Box::new(backend))
            }
            #[cfg(feature = "openai")]
            "openai" => {
                let resolved_key = api_key
                    .map(|s| s.to_string())
                    .or_else(|| registered.and_then(|c| c.api_key.clone()))
                    .or_else(|| std::env::var("OPENAI_API_KEY").ok())
                    .ok_or_else(|| {
                        Error::Config(
                            "openai: no api_key in request, registry, or OPENAI_API_KEY env"
                                .to_string(),
                        )
                    })?;
                let resolved_base = base_url
                    .map(|s| s.to_string())
                    .or_else(|| registered.map(|c| c.base_url.clone()))
                    .or_else(|| std::env::var("OPENAI_BASE_URL").ok())
                    .unwrap_or_else(|| "https://api.openai.com/v1".to_string());
                let timeout = registered.map(|c| c.timeout.as_secs()).unwrap_or(300);
                let oai_config = crate::OpenAIConfig {
                    base_url: resolved_base,
                    api_key: Some(resolved_key),
                    gen_model: model.to_string(),
                    http_referer: None,
                    x_title: None,
                    timeout_seconds: timeout,
                    ..Default::default()
                };
                Ok(Box::new(match client {
                    Some(client) => crate::OpenAIBackend::new_with_client(oai_config, client)?,
                    None => crate::OpenAIBackend::new(oai_config)?,
                }))
            }
            #[cfg(feature = "openai")]
            "openrouter" => {
                let resolved_key = api_key
                    .map(|s| s.to_string())
                    .or_else(|| registered.and_then(|c| c.api_key.clone()))
                    .or_else(|| std::env::var("OPENROUTER_API_KEY").ok())
                    .ok_or_else(|| {
                        Error::Config(
                            "openrouter: no api_key in request, registry, or OPENROUTER_API_KEY env"
                                .to_string(),
                        )
                    })?;
                let resolved_base = base_url
                    .map(|s| s.to_string())
                    .or_else(|| registered.map(|c| c.base_url.clone()))
                    .or_else(|| std::env::var("OPENROUTER_BASE_URL").ok())
                    .unwrap_or_else(|| "https://openrouter.ai/api/v1".to_string());
                let timeout = registered.map(|c| c.timeout.as_secs()).unwrap_or(300);
                let oai_config = crate::OpenAIConfig {
                    base_url: resolved_base,
                    api_key: Some(resolved_key),
                    gen_model: model.to_string(),
                    http_referer: registered
                        .and_then(|c| c.http_referer.clone())
                        .or_else(|| std::env::var("OPENROUTER_HTTP_REFERER").ok()),
                    x_title: registered
                        .and_then(|c| c.x_title.clone())
                        .or_else(|| std::env::var("OPENROUTER_X_TITLE").ok()),
                    timeout_seconds: timeout,
                    ..Default::default()
                };
                Ok(Box::new(match client {
                    Some(client) => crate::OpenAIBackend::new_with_client(oai_config, client)?,
                    None => crate::OpenAIBackend::new(oai_config)?,
                }))
            }
            #[cfg(feature = "openai")]
            "llamacpp" => {
                // llama.cpp: base_url required, api_key optional
                let resolved_base = base_url
                    .map(|s| s.to_string())
                    .or_else(|| registered.map(|c| c.base_url.clone()))
                    .or_else(|| std::env::var("LLAMACPP_BASE_URL").ok())
                    .ok_or_else(|| {
                        Error::Config(
                            "llamacpp: no base_url in request, registry, or LLAMACPP_BASE_URL env"
                                .to_string(),
                        )
                    })?;
                let resolved_key = api_key
                    .map(|s| s.to_string())
                    .or_else(|| registered.and_then(|c| c.api_key.clone()))
                    .or_else(|| std::env::var("LLAMACPP_API_KEY").ok());
                let timeout = registered.map(|c| c.timeout.as_secs()).unwrap_or(300);
                let oai_config = crate::OpenAIConfig {
                    base_url: resolved_base,
                    api_key: resolved_key,
                    gen_model: model.to_string(),
                    http_referer: None,
                    x_title: None,
                    timeout_seconds: timeout,
                    ..Default::default()
                };
                Ok(Box::new(match client {
                    Some(client) => crate::OpenAIBackend::new_with_client(oai_config, client)?,
                    None => crate::OpenAIBackend::new(oai_config)?,
                }))
            }
            _ => Err(Error::Config(format!(
                "Provider '{}' not supported (known: ollama, openai, openrouter, llamacpp)",
                provider_id
            ))),
        }
    }

    /// Check if a slug targets a non-default (external) provider.
    ///
    /// Returns `true` if the slug has a provider prefix pointing to a
    /// non-default provider. Used by handlers to decide whether to use
    /// the Ollama fast-path or the boxed trait object path.
    pub fn is_external_provider(&self, slug: &str) -> bool {
        let parsed = self.parse_slug(slug);
        parsed.provider_id != self.default_provider
            && parsed.provider_id != "ollama"
            && self.providers.contains_key(&parsed.provider_id)
    }

    // -----------------------------------------------------------------------
    // Construction from environment
    // -----------------------------------------------------------------------

    /// Build a provider registry from environment variables.
    ///
    /// Always registers Ollama. Optionally registers other providers when
    /// configured, then applies `MATRIC_INFERENCE_DEFAULT` when it names a
    /// registered generation provider.
    pub fn from_env() -> Self {
        let mut registry = Self::new("ollama".to_string());
        let requested_default = std::env::var("MATRIC_INFERENCE_DEFAULT")
            .unwrap_or_else(|_| "ollama".to_string())
            .trim()
            .to_ascii_lowercase();

        // Ollama — always available
        // Resolution order: OLLAMA_BASE → OLLAMA_URL → OLLAMA_HOST → default.
        // OLLAMA_HOST is Ollama's native env var, supported as fallback.
        let ollama_base = std::env::var("OLLAMA_BASE")
            .or_else(|_| std::env::var("OLLAMA_URL"))
            .or_else(|_| std::env::var("OLLAMA_HOST"))
            .unwrap_or_else(|_| matric_core::defaults::OLLAMA_URL.to_string())
            .trim_end_matches('/')
            .to_string();

        registry.register(ProviderConfig {
            id: "ollama".to_string(),
            base_url: ollama_base,
            api_key: None,
            capabilities: vec![
                ProviderCapability::Generation,
                ProviderCapability::Embedding,
                ProviderCapability::Vision,
            ],
            timeout: Duration::from_secs(matric_core::defaults::GEN_TIMEOUT_SECS),
            is_default: true,
            health: ProviderHealth::Unknown,
            http_referer: None,
            x_title: None,
        });

        // OpenAI — opt-in via OPENAI_API_KEY
        if let Ok(api_key) = std::env::var("OPENAI_API_KEY") {
            if !api_key.is_empty() {
                let base_url = std::env::var("OPENAI_BASE_URL")
                    .unwrap_or_else(|_| "https://api.openai.com/v1".to_string());
                let timeout = std::env::var("OPENAI_TIMEOUT")
                    .ok()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(300);

                registry.register(ProviderConfig {
                    id: "openai".to_string(),
                    base_url,
                    api_key: Some(api_key),
                    capabilities: vec![
                        ProviderCapability::Generation,
                        ProviderCapability::Embedding,
                    ],
                    timeout: Duration::from_secs(timeout),
                    is_default: false,
                    health: ProviderHealth::Unknown,
                    http_referer: None,
                    x_title: None,
                });
            }
        }

        // OpenRouter — opt-in via OPENROUTER_API_KEY
        if let Ok(api_key) = std::env::var("OPENROUTER_API_KEY") {
            if !api_key.is_empty() {
                let base_url = std::env::var("OPENROUTER_BASE_URL")
                    .unwrap_or_else(|_| "https://openrouter.ai/api/v1".to_string());
                let timeout = std::env::var("OPENROUTER_TIMEOUT")
                    .ok()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(300);
                let http_referer = std::env::var("OPENROUTER_HTTP_REFERER").ok();
                let x_title = std::env::var("OPENROUTER_X_TITLE").ok();

                registry.register(ProviderConfig {
                    id: "openrouter".to_string(),
                    base_url,
                    api_key: Some(api_key),
                    capabilities: vec![ProviderCapability::Generation],
                    timeout: Duration::from_secs(timeout),
                    is_default: false,
                    health: ProviderHealth::Unknown,
                    http_referer,
                    x_title,
                });
            }
        }

        // llama.cpp — opt-in via LLAMACPP_BASE_URL
        // Uses the OpenAI-compatible API protocol (/v1/chat/completions, /v1/embeddings).
        if let Ok(base_url) = std::env::var("LLAMACPP_BASE_URL") {
            if !base_url.is_empty() {
                let api_key = std::env::var("LLAMACPP_API_KEY")
                    .ok()
                    .filter(|k| !k.is_empty());
                let timeout = std::env::var("LLAMACPP_TIMEOUT")
                    .ok()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(300);

                registry.register(ProviderConfig {
                    id: "llamacpp".to_string(),
                    base_url,
                    api_key,
                    capabilities: vec![
                        ProviderCapability::Generation,
                        ProviderCapability::Embedding,
                    ],
                    timeout: Duration::from_secs(timeout),
                    is_default: false,
                    health: ProviderHealth::Unknown,
                    http_referer: None,
                    x_title: None,
                });
            }
        }

        if !registry.select_default_provider(&requested_default) {
            warn!(
                requested_provider_len = requested_default.chars().count(),
                "MATRIC_INFERENCE_DEFAULT points at an unregistered or non-generation \
                 provider; falling back to Ollama"
            );
            registry.select_default_provider("ollama");
        }

        // Independent embedding-route override. Honored when it points at a
        // registered provider with the Embedding capability; logged + ignored
        // otherwise. The runtime config handler enforces the same check
        // before applying a hot-swap, so this only fires for env-only
        // misconfigurations seen at boot.
        if let Ok(embed_id) = std::env::var("MATRIC_EMBEDDING_PROVIDER") {
            let trimmed = embed_id.trim().to_string();
            if !trimmed.is_empty() {
                if let Some(cfg) = registry.providers.get(&trimmed) {
                    if cfg.capabilities.contains(&ProviderCapability::Embedding) {
                        info!(
                            embedding_provider_len = trimmed.chars().count(),
                            "Independent embedding routing enabled"
                        );
                        registry.embedding_provider = Some(trimmed);
                    } else {
                        warn!(
                            embedding_provider_len = trimmed.chars().count(),
                            "MATRIC_EMBEDDING_PROVIDER points at a provider that doesn't \
                             support embeddings; falling back to default"
                        );
                    }
                } else {
                    warn!(
                        embedding_provider_len = trimmed.chars().count(),
                        "MATRIC_EMBEDDING_PROVIDER points at an unregistered provider; \
                         configure it first or fall back to default"
                    );
                }
            }
        }

        info!(
            provider_count = registry.provider_ids().len(),
            provider_id_lens = ?string_lens(&registry.provider_ids()),
            default_provider_len = registry.default_provider.chars().count(),
            embedding_provider_len = registry.embedding_provider().chars().count(),
            "Provider registry initialized from environment"
        );

        registry
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_debug_excludes(debug: &str, secrets: &[&str]) {
        for secret in secrets {
            assert!(
                !debug.contains(secret),
                "debug output leaked secret `{secret}`: {debug}"
            );
        }
    }

    pub(super) fn test_registry() -> ProviderRegistry {
        let mut registry = ProviderRegistry::new("ollama".to_string());

        registry.register(ProviderConfig {
            id: "ollama".to_string(),
            base_url: "http://localhost:11434".to_string(),
            api_key: None,
            capabilities: vec![
                ProviderCapability::Generation,
                ProviderCapability::Embedding,
                ProviderCapability::Vision,
            ],
            timeout: Duration::from_secs(300),
            is_default: true,
            health: ProviderHealth::Healthy,
            http_referer: None,
            x_title: None,
        });

        registry.register(ProviderConfig {
            id: "openai".to_string(),
            base_url: "https://api.openai.com/v1".to_string(),
            api_key: Some("sk-test-key".to_string()),
            capabilities: vec![
                ProviderCapability::Generation,
                ProviderCapability::Embedding,
            ],
            timeout: Duration::from_secs(300),
            is_default: false,
            health: ProviderHealth::Healthy,
            http_referer: None,
            x_title: None,
        });

        registry.register(ProviderConfig {
            id: "openrouter".to_string(),
            base_url: "https://openrouter.ai/api/v1".to_string(),
            api_key: Some("sk-or-test-key".to_string()),
            capabilities: vec![ProviderCapability::Generation],
            timeout: Duration::from_secs(300),
            is_default: false,
            health: ProviderHealth::Healthy,
            http_referer: Some("https://fortemi.com".to_string()),
            x_title: Some("Fortemi".to_string()),
        });

        registry
    }

    // -----------------------------------------------------------------------
    // Slug parsing tests
    // -----------------------------------------------------------------------

    #[test]
    fn provider_config_and_parsed_slug_debug_redact_credentials_and_model_values() {
        let config = ProviderConfig {
            id: "openrouter-secret@example.internal".to_string(),
            base_url: "https://user:pass@llm.internal/v1?token=sk-secret-url".to_string(),
            api_key: Some("sk-secret-provider-key".to_string()),
            capabilities: vec![
                ProviderCapability::Generation,
                ProviderCapability::Embedding,
            ],
            timeout: Duration::from_secs(45),
            is_default: false,
            health: ProviderHealth::Unhealthy,
            http_referer: Some("https://tenant.example.internal/private?token=secret".to_string()),
            x_title: Some("Fortemi tenant owner@example.internal".to_string()),
        };
        let parsed = ParsedSlug {
            provider_id: "provider-secret@example.internal".to_string(),
            model: "tenant-private/model-sk-secret".to_string(),
        };

        let config_debug = format!("{config:?}");
        assert!(config_debug.contains("ProviderConfig"));
        assert!(config_debug.contains("base_url_len"));
        assert!(config_debug.contains("api_key_present"));
        assert_debug_excludes(
            &config_debug,
            &[
                "openrouter-secret@example.internal",
                "https://user:pass@llm.internal/v1?token=sk-secret-url",
                "sk-secret-provider-key",
                "https://tenant.example.internal/private?token=secret",
                "owner@example.internal",
            ],
        );

        let parsed_debug = format!("{parsed:?}");
        assert!(parsed_debug.contains("ParsedSlug"));
        assert!(parsed_debug.contains("provider_id_len"));
        assert!(parsed_debug.contains("model_len"));
        assert_debug_excludes(
            &parsed_debug,
            &[
                "provider-secret@example.internal",
                "tenant-private/model-sk-secret",
            ],
        );
    }

    #[test]
    fn provider_diagnostic_lengths_do_not_include_raw_provider_ids() {
        let providers = vec![
            "tenant/provider@example.internal".to_string(),
            "openrouter-token=secret".to_string(),
        ];

        let lens = string_lens(&providers);

        assert_eq!(
            lens,
            providers
                .iter()
                .map(|provider| provider.chars().count())
                .collect::<Vec<_>>()
        );
        let diagnostic = format!("{lens:?}");
        assert_debug_excludes(
            &diagnostic,
            &[
                "tenant/provider@example.internal",
                "openrouter-token=secret",
            ],
        );
    }

    #[cfg(feature = "openai")]
    #[tokio::test]
    async fn explicit_embedding_contract_routes_openai_model_and_dimension() {
        use mockito::Matcher;

        let mut server = mockito::Server::new_async().await;
        let request = server
            .mock("POST", "/embeddings")
            .match_header("authorization", "Bearer test-key")
            .match_body(Matcher::Regex(
                r#""model"\s*:\s*"archive-embedding-model""#.to_string(),
            ))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                r#"{
                    "object": "list",
                    "data": [{"object": "embedding", "index": 0, "embedding": [0.1, 0.2, 0.3]}],
                    "model": "archive-embedding-model",
                    "usage": {"prompt_tokens": 1, "total_tokens": 1}
                }"#,
            )
            .create_async()
            .await;

        let mut registry = ProviderRegistry::new("openai".to_string());
        registry.register(ProviderConfig {
            id: "openai".to_string(),
            base_url: server.url(),
            api_key: Some("test-key".to_string()),
            capabilities: vec![ProviderCapability::Embedding],
            timeout: Duration::from_secs(10),
            is_default: true,
            health: ProviderHealth::Healthy,
            http_referer: None,
            x_title: None,
        });

        let backend = registry
            .resolve_embedding_boxed("openai", "archive-embedding-model", 3)
            .unwrap();
        assert_eq!(backend.model_name(), "archive-embedding-model");
        assert_eq!(backend.dimension(), 3);

        let vectors = backend.embed_texts(&["query".to_string()]).await.unwrap();
        assert_eq!(vectors.len(), 1);
        assert_eq!(vectors[0].as_slice().len(), 3);
        request.assert_async().await;
    }

    #[test]
    fn parse_bare_ollama_slug() {
        let reg = test_registry();
        let parsed = reg.parse_slug("qwen3:8b");
        assert_eq!(parsed.provider_id, "ollama");
        assert_eq!(parsed.model, "qwen3:8b");
    }

    #[test]
    fn parse_bare_embed_slug() {
        let reg = test_registry();
        let parsed = reg.parse_slug("nomic-embed-text");
        assert_eq!(parsed.provider_id, "ollama");
        assert_eq!(parsed.model, "nomic-embed-text");
    }

    #[test]
    fn parse_explicit_ollama_slug() {
        let reg = test_registry();
        let parsed = reg.parse_slug("ollama:qwen3:8b");
        assert_eq!(parsed.provider_id, "ollama");
        assert_eq!(parsed.model, "qwen3:8b");
    }

    #[test]
    fn parse_openai_slug() {
        let reg = test_registry();
        let parsed = reg.parse_slug("openai:gpt-4o");
        assert_eq!(parsed.provider_id, "openai");
        assert_eq!(parsed.model, "gpt-4o");
    }

    #[test]
    fn parse_openai_mini_slug() {
        let reg = test_registry();
        let parsed = reg.parse_slug("openai:gpt-4.1-mini");
        assert_eq!(parsed.provider_id, "openai");
        assert_eq!(parsed.model, "gpt-4.1-mini");
    }

    #[test]
    fn parse_openrouter_slug() {
        let reg = test_registry();
        let parsed = reg.parse_slug("openrouter:anthropic/claude-sonnet-4-20250514");
        assert_eq!(parsed.provider_id, "openrouter");
        assert_eq!(parsed.model, "anthropic/claude-sonnet-4-20250514");
    }

    #[test]
    fn parse_unknown_prefix_as_default_model() {
        let reg = test_registry();
        // "llava" is not a registered provider — treat as Ollama model
        let parsed = reg.parse_slug("llava:34b");
        assert_eq!(parsed.provider_id, "ollama");
        assert_eq!(parsed.model, "llava:34b");
    }

    #[test]
    fn parse_empty_model_after_prefix_uses_default() {
        let reg = test_registry();
        // "openai:" with empty model — should not match (treated as default)
        let parsed = reg.parse_slug("openai:");
        // This is an edge case — the model would be empty if we stripped,
        // so we fall through to default provider with the full string.
        assert_eq!(parsed.provider_id, "ollama");
        assert_eq!(parsed.model, "openai:");
    }

    #[test]
    fn parse_model_with_slashes() {
        let reg = test_registry();
        let parsed = reg.parse_slug("openrouter:meta-llama/llama-3-70b-instruct");
        assert_eq!(parsed.provider_id, "openrouter");
        assert_eq!(parsed.model, "meta-llama/llama-3-70b-instruct");
    }

    #[test]
    fn parse_model_no_colon() {
        let reg = test_registry();
        let parsed = reg.parse_slug("mistral");
        assert_eq!(parsed.provider_id, "ollama");
        assert_eq!(parsed.model, "mistral");
    }

    // -----------------------------------------------------------------------
    // Registry management tests
    // -----------------------------------------------------------------------

    #[test]
    fn default_provider_is_ollama() {
        let reg = test_registry();
        assert_eq!(reg.default_provider(), "ollama");
    }

    #[test]
    fn selected_default_provider_updates_registry_and_provider_flags() {
        let mut reg = test_registry();

        assert!(reg.select_default_provider("openai"));
        assert_eq!(reg.default_provider(), "openai");
        assert!(reg.get_provider("openai").unwrap().is_default);
        assert!(!reg.get_provider("ollama").unwrap().is_default);
    }

    #[test]
    fn unavailable_default_provider_preserves_current_default() {
        let mut reg = test_registry();

        assert!(!reg.select_default_provider("missing"));
        assert_eq!(reg.default_provider(), "ollama");
    }

    #[test]
    fn provider_ids_returns_all() {
        let reg = test_registry();
        let ids = reg.provider_ids();
        assert!(ids.contains(&"ollama"));
        assert!(ids.contains(&"openai"));
        assert!(ids.contains(&"openrouter"));
        assert_eq!(ids.len(), 3);
    }

    #[test]
    fn has_provider_checks_registration() {
        let reg = test_registry();
        assert!(reg.has_provider("ollama"));
        assert!(reg.has_provider("openai"));
        assert!(!reg.has_provider("azure"));
    }

    #[test]
    fn providers_with_generation_capability() {
        let reg = test_registry();
        let gen_providers = reg.providers_with_capability(ProviderCapability::Generation);
        assert_eq!(gen_providers.len(), 3); // ollama, openai, openrouter
    }

    #[test]
    fn providers_with_embedding_capability() {
        let reg = test_registry();
        let embed_providers = reg.providers_with_capability(ProviderCapability::Embedding);
        assert_eq!(embed_providers.len(), 2); // ollama, openai
    }

    #[test]
    fn providers_with_vision_capability() {
        let reg = test_registry();
        let vision_providers = reg.providers_with_capability(ProviderCapability::Vision);
        assert_eq!(vision_providers.len(), 1); // ollama only
    }

    #[test]
    fn unhealthy_providers_excluded_from_capability_query() {
        let mut reg = test_registry();
        reg.get_provider_mut("openai").unwrap().health = ProviderHealth::Unhealthy;

        let gen_providers = reg.providers_with_capability(ProviderCapability::Generation);
        assert_eq!(gen_providers.len(), 2); // ollama + openrouter (openai excluded)
    }

    #[test]
    fn is_external_provider_detects_non_default() {
        let reg = test_registry();
        assert!(!reg.is_external_provider("qwen3:8b"));
        assert!(!reg.is_external_provider("ollama:qwen3:8b"));
        assert!(reg.is_external_provider("openai:gpt-4o"));
        assert!(reg.is_external_provider("openrouter:anthropic/claude-sonnet-4-20250514"));
    }

    #[test]
    fn is_external_provider_false_for_unknown_prefix() {
        let reg = test_registry();
        // "llava:34b" — llava is not a provider, so not external
        assert!(!reg.is_external_provider("llava:34b"));
    }

    // -----------------------------------------------------------------------
    // Provider config tests
    // -----------------------------------------------------------------------

    #[test]
    fn provider_capability_display() {
        assert_eq!(ProviderCapability::Generation.to_string(), "generation");
        assert_eq!(ProviderCapability::Embedding.to_string(), "embedding");
        assert_eq!(ProviderCapability::Vision.to_string(), "vision");
        assert_eq!(
            ProviderCapability::Transcription.to_string(),
            "transcription"
        );
    }

    #[test]
    fn provider_capability_serialization() {
        let cap = ProviderCapability::Generation;
        let json = serde_json::to_string(&cap).unwrap();
        assert_eq!(json, "\"generation\"");

        let deserialized: ProviderCapability = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized, ProviderCapability::Generation);
    }

    #[test]
    fn provider_health_serialization() {
        let health = ProviderHealth::Healthy;
        let json = serde_json::to_string(&health).unwrap();
        assert_eq!(json, "\"healthy\"");
    }

    #[test]
    fn parsed_slug_equality() {
        let a = ParsedSlug {
            provider_id: "openai".to_string(),
            model: "gpt-4o".to_string(),
        };
        let b = ParsedSlug {
            provider_id: "openai".to_string(),
            model: "gpt-4o".to_string(),
        };
        assert_eq!(a, b);
    }

    // -----------------------------------------------------------------------
    // Resolution tests (compile-gated)
    // -----------------------------------------------------------------------

    #[cfg(feature = "ollama")]
    #[test]
    fn resolve_ollama_gen_override_with_bare_slug() {
        let reg = test_registry();
        let backend = reg.resolve_ollama_gen_override(Some("qwen3:32b"));
        assert!(backend.is_some());
    }

    #[cfg(feature = "ollama")]
    #[test]
    fn resolve_ollama_gen_override_with_explicit_prefix() {
        let reg = test_registry();
        let backend = reg.resolve_ollama_gen_override(Some("ollama:qwen3:32b"));
        assert!(backend.is_some());
    }

    #[cfg(feature = "ollama")]
    #[test]
    fn resolve_ollama_gen_override_none_for_external() {
        let reg = test_registry();
        // openai: prefix → returns None (caller must use boxed path)
        let backend = reg.resolve_ollama_gen_override(Some("openai:gpt-4o"));
        assert!(backend.is_none());
    }

    #[cfg(feature = "ollama")]
    #[test]
    fn resolve_ollama_gen_override_none_when_no_override() {
        let reg = test_registry();
        let backend = reg.resolve_ollama_gen_override(None);
        assert!(backend.is_none());
    }

    #[test]
    fn resolve_generation_boxed_unknown_prefix_routes_to_default() {
        let reg = test_registry();
        // "azure:gpt-4" — "azure" is not a registered provider, so the entire
        // string "azure:gpt-4" is treated as an Ollama model name.
        let parsed = reg.parse_slug("azure:gpt-4");
        assert_eq!(parsed.provider_id, "ollama");
        assert_eq!(parsed.model, "azure:gpt-4");
    }

    #[test]
    fn resolve_generation_boxed_no_gen_capability_errors() {
        let mut reg = test_registry();
        // Register a provider with only transcription
        reg.register(ProviderConfig {
            id: "whisper".to_string(),
            base_url: "http://localhost:8000".to_string(),
            api_key: None,
            capabilities: vec![ProviderCapability::Transcription],
            timeout: Duration::from_secs(60),
            is_default: false,
            health: ProviderHealth::Healthy,
            http_referer: None,
            x_title: None,
        });

        let result = reg.resolve_generation_boxed("whisper:large-v3");
        match result {
            // Error Display is redacted; assert on the typed variant's inner message.
            Err(Error::Config(msg)) => assert!(
                msg.contains("does not support generation"),
                "Expected 'does not support generation', got: {msg}"
            ),
            Err(other) => panic!("Expected Config error, got: {other:?}"),
            Ok(_) => panic!("Expected error for provider without generation capability"),
        }
    }

    // -----------------------------------------------------------------------
    // resolve_generation_inline tests (#628 BYOK path)
    //
    // These verify the new inline-credentials factory behaves correctly
    // against the registered provider config AND without touching it:
    //
    //   1. Ollama with an explicit base_url override wins over registered
    //   2. OpenAI accepts a transient api_key even if the registered config
    //      has a different one (request wins)
    //   3. Calling resolve_generation_inline doesn't mutate the registry —
    //      subsequent lookups see the original values
    //   4. Unknown provider_id errors rather than silently succeeding
    //   5. OpenAI without any key (request, registered, env) errors clearly
    // -----------------------------------------------------------------------

    #[cfg(feature = "ollama")]
    #[test]
    fn resolve_inline_ollama_with_base_url_override() {
        let reg = test_registry();
        let result = reg.resolve_generation_inline(
            "ollama",
            None,
            Some("http://custom-ollama:9999"),
            "llama3:8b",
        );
        match result {
            Ok(backend) => assert_eq!(backend.model_name(), "llama3:8b"),
            Err(e) => panic!("ollama inline resolve must succeed: {}", e),
        }
        // Verify the registered ollama config was NOT changed.
        let registered = reg.get_provider("ollama").expect("ollama registered");
        assert_eq!(registered.base_url, "http://localhost:11434");
    }

    #[cfg(feature = "ollama")]
    #[test]
    fn resolve_inline_ollama_does_not_mutate_registry() {
        let reg = test_registry();
        // Snapshot registered config for later comparison
        let original_base = reg.get_provider("ollama").unwrap().base_url.clone();
        let original_api_key = reg.get_provider("ollama").unwrap().api_key.clone();

        // Call resolve_generation_inline several times with different args
        let _ = reg.resolve_generation_inline("ollama", None, Some("http://one:1"), "a:1");
        let _ = reg.resolve_generation_inline("ollama", None, Some("http://two:2"), "b:2");
        let _ = reg.resolve_generation_inline("ollama", None, None, "c:3");

        // Registry state must be identical
        assert_eq!(reg.get_provider("ollama").unwrap().base_url, original_base);
        assert_eq!(
            reg.get_provider("ollama").unwrap().api_key,
            original_api_key
        );
    }

    #[cfg(feature = "openai")]
    #[test]
    fn resolve_inline_openai_request_key_wins_over_registered() {
        let reg = test_registry(); // registered openai has api_key = "sk-test-key"
        let result =
            reg.resolve_generation_inline("openai", Some("sk-request-key"), None, "gpt-4o");
        match result {
            Ok(backend) => {
                assert_eq!(backend.model_name(), "gpt-4o");
            }
            Err(e) => panic!("openai inline resolve must succeed: {}", e),
        }
        // Registered key stays intact
        assert_eq!(
            reg.get_provider("openai").unwrap().api_key,
            Some("sk-test-key".to_string())
        );
    }

    #[cfg(feature = "openai")]
    #[test]
    fn resolve_approved_inline_embedding_enforces_profile_capability_and_contract() {
        let registry = test_registry();
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .unwrap();
        let backend = registry
            .resolve_embedding_inline_approved(
                "openai",
                Some("sk-transient-test-key"),
                "https://api.openai.com/v1",
                "text-embedding-3-small",
                1536,
                client.clone(),
            )
            .unwrap();
        assert_eq!(backend.model_name(), "text-embedding-3-small");
        assert_eq!(backend.dimension(), 1536);

        let rejected = registry.resolve_embedding_inline_approved(
            "openrouter",
            Some("sk-transient-test-key"),
            "https://openrouter.ai/api/v1",
            "caller-model",
            1536,
            client,
        );
        assert!(matches!(rejected, Err(Error::Config(_))));
    }

    #[test]
    fn resolve_inline_unknown_provider_errors() {
        let reg = test_registry();
        let result = reg.resolve_generation_inline("nonexistent", None, None, "any:1");
        match result {
            // Error Display is redacted; assert on the typed variant's inner message.
            Err(Error::Config(msg)) => {
                assert!(
                    msg.contains("not supported") || msg.contains("Provider"),
                    "expected helpful error, got: {msg}"
                );
            }
            Err(other) => panic!("expected Config error, got: {other:?}"),
            Ok(_) => panic!("unknown provider must error"),
        }
    }

    #[cfg(feature = "openai")]
    #[test]
    fn resolve_inline_openai_no_key_anywhere_errors() {
        // Empty registry — no registered openai, and we don't provide a
        // request key either. Must error when the process has no fallback
        // OPENAI_API_KEY configured.
        if std::env::var("OPENAI_API_KEY").is_ok() {
            return;
        }
        let reg = ProviderRegistry::new("ollama".to_string());
        let result = reg.resolve_generation_inline("openai", None, None, "gpt-4o");
        match result {
            Err(_) => { /* ok — no key anywhere */ }
            Ok(_) => panic!("missing key must error"),
        }
    }

    // -----------------------------------------------------------------------
    // Independent embedding-route override tests
    // -----------------------------------------------------------------------

    #[test]
    fn embedding_provider_falls_back_to_default_when_unset() {
        let reg = test_registry();
        assert_eq!(reg.embedding_provider(), "ollama");
        assert!(reg.embedding_provider_override().is_none());
    }

    #[test]
    fn embedding_provider_set_to_openai() {
        let mut reg = test_registry();
        reg.set_embedding_provider(Some("openai".to_string()));
        assert_eq!(reg.embedding_provider(), "openai");
        assert_eq!(reg.embedding_provider_override(), Some("openai"));
    }

    #[test]
    fn embedding_provider_clear_reverts_to_default() {
        let mut reg = test_registry();
        reg.set_embedding_provider(Some("openai".to_string()));
        reg.set_embedding_provider(None);
        assert_eq!(reg.embedding_provider(), "ollama");
        assert!(reg.embedding_provider_override().is_none());
    }

    #[test]
    fn validate_embedding_routing_passes_when_unset() {
        let reg = test_registry();
        assert!(reg.validate_embedding_routing().is_ok());
    }

    #[test]
    fn validate_embedding_routing_passes_for_capable_provider() {
        let mut reg = test_registry();
        reg.set_embedding_provider(Some("openai".to_string()));
        assert!(reg.validate_embedding_routing().is_ok());
    }

    #[test]
    fn validate_embedding_routing_rejects_openrouter() {
        // OpenRouter is registered without the Embedding capability —
        // embedding_backend pointing at it must be rejected.
        let mut reg = test_registry();
        reg.set_embedding_provider(Some("openrouter".to_string()));
        let err = reg.validate_embedding_routing().unwrap_err();
        assert!(
            err.contains("does not support embeddings"),
            "expected capability error, got: {err}"
        );
        assert!(err.contains("openrouter"));
    }

    #[test]
    fn validate_embedding_routing_rejects_unregistered() {
        let mut reg = test_registry();
        reg.set_embedding_provider(Some("vllm".to_string()));
        let err = reg.validate_embedding_routing().unwrap_err();
        assert!(
            err.contains("not registered"),
            "expected registration error, got: {err}"
        );
        assert!(err.contains("vllm"));
    }
}
