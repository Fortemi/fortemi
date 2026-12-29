//! Synchronous chat handler — calls the configured generation backend directly,
//! bypassing the job queue.
//!
//! After model resolution and validation, generation tries to acquire a GPU
//! permit from the `tokio::Semaphore` in AppState. If all permits are taken,
//! the endpoint returns 503 without queuing.

use std::convert::Infallible;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tracing::{debug, info, warn};

use matric_api::services::chat_stream_store::{ResumeCursor, StoredFrame};
use matric_api::services::ChatStreamStore;
use matric_core::GenerationBackend;

use crate::{ApiError, AppState, ProblemDetails};
use matric_inference::chat_catalog::{policy_fetcher, CatalogKey};
use matric_inference::chat_context::{
    is_embedding_only, ContextWindowConfig, ModelRole, ProviderContextReport,
};
use matric_inference::chat_ollama_cache::{DiscoveryFetcher, DiscoverySnapshot};
use matric_inference::destination_policy::{DestinationPolicyError, DestinationSource};
use matric_inference::discovery::{DiscoveredModel, ModelDiscovery, DISCOVERY_TIMEOUT};
use matric_inference::profiles::ModelRegistry;
use matric_inference::provider::{chat::ollama_model_key, ProviderConfig};
use matric_inference::ProviderRegistry;
use uuid::Uuid;

/// Bounded capacity of the SSE event channel for a streaming chat response.
/// Large enough that a reasonably-paced client never sees drops, small enough
/// to bound memory if a client stalls.
const CHAT_STREAM_CHANNEL_CAPACITY: usize = 256;
const CHAT_GENERATION_FAILURE_MESSAGE: &str =
    "Chat generation failed. Check server logs for diagnostics.";
const CHAT_MODEL_DISCOVERY_FAILURE_DETAIL: &str =
    "Chat model discovery failed. Check server logs for diagnostics.";
const CHAT_MODEL_UNAVAILABLE_MESSAGE: &str = "Requested chat model is not available.";
const CHAT_MODEL_UNSUPPORTED_MESSAGE: &str = "Requested model cannot be used for chat.";
/// Deadline for Ollama model discovery on the chat list, so an unused or hung
/// Ollama endpoint cannot hold back the other providers' entries.
const OLLAMA_LIST_TIMEOUT: Duration = Duration::from_secs(3);

// =============================================================================
// REQUEST / RESPONSE TYPES
// =============================================================================

/// Chat request matching the HotM UI contract.
#[derive(Deserialize, utoipa::ToSchema)]
pub struct ChatRequest {
    /// The user's message text.
    pub input: String,
    /// Optional model slug override. If omitted, uses the server's default generation model.
    /// Send a `model` from `GET /api/v1/chat/models` unchanged. A registered
    /// provider prefix followed by `:` or `/` selects that provider, otherwise
    /// the default provider handles the name. For Ollama, `ollama/local` and
    /// `ollama:local:latest` select the same installed model. Explicit tags
    /// must match exactly. Embedding-only models cannot be used for chat.
    #[serde(default)]
    pub model: Option<String>,
    /// Optional context for RAG-style grounding.
    #[serde(default)]
    pub context: Option<ChatContext>,
}

impl std::fmt::Debug for ChatRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatRequest")
            .field("input_len", &chat_text_len(&self.input))
            .field("model_len", &chat_optional_text_len(&self.model))
            .field("context_present", &self.context.is_some())
            .finish()
    }
}

/// Contextual information for grounding the chat response.
///
/// Fields like `note_id`, `collection_id`, `search_query` are part of the HotM
/// contract and deserialized for future RAG integration.
#[derive(Deserialize, utoipa::ToSchema)]
#[allow(dead_code)]
pub struct ChatContext {
    /// Note ID to ground the response in.
    #[serde(default)]
    pub note_id: Option<String>,
    /// Collection ID to scope context.
    #[serde(default)]
    pub collection_id: Option<String>,
    /// Search query to fetch relevant notes.
    #[serde(default)]
    pub search_query: Option<String>,
    /// Full conversation history for multi-turn.
    #[serde(default)]
    pub conversation_history: Option<Vec<ChatMessage>>,
}

impl std::fmt::Debug for ChatContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatContext")
            .field("note_id_len", &chat_optional_text_len(&self.note_id))
            .field(
                "collection_id_len",
                &chat_optional_text_len(&self.collection_id),
            )
            .field(
                "search_query_len",
                &chat_optional_text_len(&self.search_query),
            )
            .field(
                "conversation_history_count",
                &self.conversation_history.as_ref().map(Vec::len),
            )
            .finish()
    }
}

/// A single message in the conversation.
#[derive(Deserialize, Serialize, Clone, utoipa::ToSchema)]
pub struct ChatMessage {
    /// Role: "system", "user", or "assistant".
    pub role: String,
    /// Message content.
    pub content: String,
    /// Optional timestamp (ISO 8601) — passed through but not used server-side.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub timestamp: Option<String>,
}

impl std::fmt::Debug for ChatMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatMessage")
            .field("role_len", &chat_text_len(&self.role))
            .field("content_len", &chat_text_len(&self.content))
            .field("timestamp_len", &chat_optional_text_len(&self.timestamp))
            .finish()
    }
}

/// Chat response matching the HotM UI contract.
#[derive(Serialize)]
pub struct ChatResponse {
    /// Response messages (typically one assistant message).
    pub messages: Vec<ChatMessage>,
    /// Actions the UI should perform (empty for now — future: search_notes, create_note, etc.).
    pub actions: Vec<ChatAction>,
    /// Information about the model that produced this response.
    pub model_info: ChatModelInfo,
}

impl std::fmt::Debug for ChatResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatResponse")
            .field("message_count", &self.messages.len())
            .field("action_count", &self.actions.len())
            .field("model_info", &self.model_info)
            .finish()
    }
}

/// Placeholder for future UI-driven actions.
#[derive(Serialize)]
pub struct ChatAction {
    #[serde(rename = "type")]
    pub action_type: String,
    pub payload: serde_json::Value,
}

impl std::fmt::Debug for ChatAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatAction")
            .field("action_type_len", &chat_text_len(&self.action_type))
            .field("payload_class", &chat_json_class(&self.payload))
            .field("payload_len", &chat_text_len(&self.payload.to_string()))
            .finish()
    }
}

/// Whether a listed model is a chat (generation) model or an embedding model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChatModelKind {
    /// Text-generation model usable with the chat endpoints.
    Chat,
    /// Embedding-only model.
    Embedding,
}

/// Model metadata included in every chat response so clients can display
/// context budget, thinking capability, and speed expectations.
#[derive(Serialize, utoipa::ToSchema)]
pub struct ChatModelInfo {
    /// Canonical model slug for chat requests. Only unambiguous names on
    /// the default provider are bare. Other names include a provider prefix
    /// (e.g. `llamacpp:ollama:local` for the llama.cpp model `ollama:local`).
    pub model: String,
    /// Model kind. Clients should use this, not `context_window == 0`, to tell
    /// embedding models from chat models.
    pub kind: ChatModelKind,
    /// Context window in tokens. Always greater than 0 for `kind: "chat"`;
    /// 0 only for embedding models with no known window. Resolved in order:
    /// operator config, provider-reported runtime context, static registry,
    /// provider-reported training maximum (an estimate), default. Check
    /// `context_window_source` and `context_window_stale` before budgeting.
    pub context_window: usize,
    /// Where `context_window` came from: `config` (operator override),
    /// `provider` (runtime context reported by the provider), `registry`
    /// (static profile), `provider_training_estimate` (derived from a
    /// training-only maximum such as llama.cpp `n_ctx_train`; the runtime
    /// context may be smaller, set `MATRIC_CHAT_CONTEXT_WINDOWS` for exact
    /// budgeting), `default` (heuristic fallback, see
    /// `MATRIC_CHAT_DEFAULT_CONTEXT_WINDOW`) or `unknown`.
    pub context_window_source: String,
    /// True when the selected provider limit or estimate is past its cache TTL.
    pub context_window_stale: bool,
    /// Estimated available context after system prompt overhead (tokens).
    pub estimated_available_context: usize,
    /// Maximum output tokens the model can generate (0 if unknown).
    pub max_output_tokens: usize,
    /// Whether this model has thinking/reasoning capability.
    pub supports_thinking: bool,
    /// Thinking type label (e.g., "explicit_tags", "verbose_reasoning", "none").
    pub thinking_type: String,
    /// Output speed in tokens/sec (0.0 if unknown).
    pub speed_tok_s: f32,
    /// Model parameter size (e.g., "8.2B") if known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameter_size: Option<String>,
    /// Model family (e.g., "qwen3", "llama") if known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
}

impl std::fmt::Debug for ChatModelInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatModelInfo")
            .field("model_len", &chat_text_len(&self.model))
            .field("kind", &self.kind)
            .field("context_window", &self.context_window)
            .field(
                "context_window_source_len",
                &chat_text_len(&self.context_window_source),
            )
            .field(
                "estimated_available_context",
                &self.estimated_available_context,
            )
            .field("max_output_tokens", &self.max_output_tokens)
            .field("supports_thinking", &self.supports_thinking)
            .field("thinking_type_len", &chat_text_len(&self.thinking_type))
            .field("speed_tok_s", &self.speed_tok_s)
            .field(
                "parameter_size_len",
                &chat_optional_text_len(&self.parameter_size),
            )
            .field("family_len", &chat_optional_text_len(&self.family))
            .finish()
    }
}

fn chat_text_len(value: &str) -> usize {
    value.chars().count()
}

fn chat_optional_text_len(value: &Option<String>) -> Option<usize> {
    value.as_deref().map(chat_text_len)
}

fn chat_json_class(value: &serde_json::Value) -> &'static str {
    match value {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "bool",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "string",
        serde_json::Value::Array(_) => "array",
        serde_json::Value::Object(_) => "object",
    }
}

// =============================================================================
// SYSTEM PROMPT
// =============================================================================

const SYSTEM_PROMPT: &str = "\
You are a knowledgeable assistant integrated into a personal knowledge base. \
Your role is to help the user understand, explore, and build on their stored knowledge.

Guidelines:
- Be concise and direct. Avoid filler phrases.
- When context from notes is provided, ground your answers in that context.
- If you don't know something, say so rather than guessing.
- Use markdown formatting when helpful (lists, code blocks, headers).
- Respect the conversational tone — this is an interactive chat, not a document.";

/// Overhead tokens consumed by the system prompt (rough estimate: ~4 chars/token).
const SYSTEM_PROMPT_OVERHEAD_TOKENS: usize = 200;

// =============================================================================
// HANDLER
// =============================================================================

/// POST /api/v1/chat — synchronous LLM chat.
///
/// Acquires a GPU semaphore permit (non-blocking), generates with the configured
/// generation backend (or the selected provider's model), and returns the
/// response. Returns 503 if no permits available.
/// Supports optional model selection via the `model` field: any configured
/// provider's model, bare or provider-qualified (an Ollama model must be
/// installed and not embedding-only). The response `model_info` carries the same
/// identity and resolved metadata as the matching `GET /api/v1/chat/models`
/// entry (context window and its source, thinking support, speed).
#[utoipa::path(
    post,
    path = "/api/v1/chat",
    tag = "Chat",
    request_body = ChatRequest,
    responses(
        (status = 200, description = "Chat response"),
        (status = 400, description = "Invalid request"),
        (status = 503, description = "Chat unavailable or busy"),
    )
)]
pub async fn chat_handler(
    State(state): State<AppState>,
    Json(req): Json<ChatRequest>,
) -> impl IntoResponse {
    // 1. Validate input
    let input = req.input.trim();
    if input.is_empty() {
        return ApiError::BadRequest("input must not be empty".to_string()).into_response();
    }

    // Capture the registry, default backend and its readiness together.
    let runtime = ChatRuntimeSnapshot::capture(&state);

    let Some(semaphore) = &state.chat_semaphore else {
        return chat_service_unavailable("Chat generation backend is not available", 30);
    };

    // 3. Resolve and validate the model before reserving generation capacity.
    let target = match resolve_chat_target(&state, &runtime, req.model.as_deref()).await {
        Ok(target) => target,
        Err(err_response) => return err_response,
    };
    let chat_backend = target.backend.clone();
    let model_name = chat_backend.model_name();

    // 4. Build conversation messages
    let mut prompt = String::new();
    if let Some(ref ctx) = req.context {
        if let Some(ref history) = ctx.conversation_history {
            for msg in history {
                prompt.push_str(&msg.role);
                prompt.push_str(": ");
                prompt.push_str(&msg.content);
                prompt.push('\n');
            }
        }
    }
    prompt.push_str("user: ");
    prompt.push_str(input);

    // 5. Only generation needs the GPU permit.
    let Ok(permit) = semaphore.try_acquire() else {
        return chat_service_unavailable("Chat service is currently at capacity", 5);
    };

    debug!(
        model = model_name,
        prompt_len = prompt.len(),
        "Starting chat request"
    );

    let generated = chat_backend
        .generate_with_system(SYSTEM_PROMPT, &prompt)
        .await;
    // The generation permit covers generation only. Response metadata below may
    // do (bounded) I/O, which must never occupy a scarce GPU slot (W44-1).
    drop(permit);

    match generated {
        Ok(content) => {
            info!(
                model = model_name,
                response_len = content.len(),
                "Chat response generated"
            );

            // A no-model request describes the default Ollama model from the
            // shared discovery cache only: cached or stale metadata is used,
            // and a cold cache falls back to the registry/default description
            // while a background refresh fills it. It never awaits discovery.
            let mut target = target;
            if req.model.is_none() {
                enrich_default_target_from_cache(&state, &runtime.registry, &mut target);
            }

            // Same canonical identity and shared resolved metadata as
            // GET /chat/models for this selection (F6), computed from the
            // provider configuration captured with the target, never from
            // mutable state read after generation (R2).
            let model_info = resolved_model_info(
                &state,
                &ContextWindowConfig::from_env(),
                &target.selection(),
            )
            .await;

            let response = ChatResponse {
                messages: vec![ChatMessage {
                    role: "assistant".to_string(),
                    content,
                    timestamp: Some(chrono::Utc::now().to_rfc3339()),
                }],
                actions: vec![],
                model_info,
            };

            (
                StatusCode::OK,
                Json(serde_json::to_value(response).unwrap()),
            )
                .into_response()
        }
        Err(e) => {
            let diagnostic = e.to_string();
            warn!(
                error_len = diagnostic.chars().count(),
                model_len = model_name.chars().count(),
                detail = CHAT_GENERATION_FAILURE_MESSAGE,
                "Chat generation failed"
            );
            ApiError::ProviderFailure {
                capability: "Chat generation",
                detail: CHAT_GENERATION_FAILURE_MESSAGE.to_string(),
            }
            .into_response()
        }
    }
}

// =============================================================================
// MODEL VALIDATION
// =============================================================================

/// One immutable view of the inference runtime for a single chat operation.
///
/// Holds the provider registry (which fixes the default provider) and the
/// default backend, captured together under one lock acquisition. Everything an
/// operation resolves (target, canonical slug, provider endpoint/key for
/// metadata) comes from this snapshot, so a hot-swap mid-request cannot make the
/// response describe a different configuration than the one that served it.
pub(super) struct ChatRuntimeSnapshot {
    default_available: bool,
    pub(super) backend: Option<Arc<dyn GenerationBackend>>,
    pub(super) registry: Arc<ProviderRegistry>,
}

impl ChatRuntimeSnapshot {
    pub(super) fn capture(state: &AppState) -> Self {
        let runtime = state.inference_runtime.read().unwrap();
        Self {
            default_available: runtime.default_available.unwrap_or(false),
            backend: runtime.generation_backend.clone(),
            registry: runtime.provider_registry.clone(),
        }
    }

    /// Both model lists prefer explicit capabilities, then the configured
    /// generation alias. Only an unspecified role falls back to name matching.
    pub(super) fn ollama_role(&self, model: &DiscoveredModel) -> ModelRole {
        effective_ollama_role(model.role(), configured_role(self, "ollama", &model.name))
    }

    #[allow(clippy::result_large_err)]
    fn ready_default_backend(&self) -> Result<Arc<dyn GenerationBackend>, Response> {
        let backend = self.backend.as_ref().ok_or_else(|| {
            chat_service_unavailable("Chat generation backend is not available", 30)
        })?;
        if !self.default_available {
            return Err(chat_provider_unreachable());
        }
        Ok(backend.clone())
    }

    fn default_provider(&self) -> &str {
        self.registry.default_provider()
    }
}

/// A resolved chat request target.
struct ChatTarget {
    /// Backend that will serve the request.
    backend: Arc<dyn GenerationBackend>,
    /// Provider the (possibly qualified) slug routes to.
    provider_id: String,
    /// Bare model name as the provider knows it (the parsed slug's model).
    model: String,
    /// Effective role used to classify `kind` in `model_info`.
    role: ModelRole,
    /// Registry captured at resolution, including provider configuration and prefixes.
    registry: Arc<ProviderRegistry>,
    /// The model's Ollama discovery entry, when discovery ran.
    discovered: Option<DiscoveredModel>,
    discovery_stale: bool,
}

impl ChatTarget {
    fn selection(&self) -> ModelSelection<'_> {
        ModelSelection {
            provider_id: &self.provider_id,
            registry: &self.registry,
            model: self.discovered.as_ref().map_or(&self.model, |m| &m.name),
            role: self.role,
            discovered: self.discovered.as_ref(),
            discovery_stale: self.discovery_stale,
        }
    }
}

/// Everything needed to describe one model as [`ChatModelInfo`], captured from a
/// single runtime snapshot.
struct ModelSelection<'a> {
    provider_id: &'a str,
    registry: &'a ProviderRegistry,
    model: &'a str,
    role: ModelRole,
    /// Ollama discovery entry used to enrich unknown models.
    discovered: Option<&'a DiscoveredModel>,
    discovery_stale: bool,
}

/// Role known from configuration alone: the default backend's model and a
/// provider's configured generation model are generation models, whatever their
/// names look like.
fn configured_role(runtime: &ChatRuntimeSnapshot, provider_id: &str, model: &str) -> ModelRole {
    let is_default_backend = provider_id == runtime.default_provider()
        && runtime.backend.as_ref().is_some_and(|b| {
            if provider_id == "ollama" {
                ollama_model_key(b.model_name()) == ollama_model_key(model)
            } else {
                b.model_name() == model
            }
        });
    if is_default_backend || configured_generation_model(provider_id).as_deref() == Some(model) {
        ModelRole::Generation
    } else {
        ModelRole::Unspecified
    }
}

/// Effective role of an Ollama model for filtering and validation: an explicit
/// embedding capability always wins; otherwise a known generation capability or
/// configured-generation knowledge for the matching alias decides before the
/// name heuristic is consulted.
fn effective_ollama_role(discovered_role: ModelRole, configured: ModelRole) -> ModelRole {
    match discovered_role {
        ModelRole::Embedding => ModelRole::Embedding,
        ModelRole::Generation => ModelRole::Generation,
        ModelRole::Unspecified => configured,
    }
}

/// Resolve the chat model for both POST endpoints from one runtime snapshot.
///
/// The slug is parsed with the snapshot registry's provider-aware parser.
/// Validation runs against the chosen provider's catalog using the *parsed*
/// bare model name (so `ollama:qwen3:8b` matches Ollama's `qwen3:8b`). The
/// same parsed selection routes the backend. Only Ollama has an
/// authoritative installed-model catalog; other providers' models are checked
/// by the provider on use.
#[allow(clippy::result_large_err)]
async fn resolve_chat_target(
    state: &AppState,
    runtime: &ChatRuntimeSnapshot,
    requested: Option<&str>,
) -> Result<ChatTarget, Response> {
    let registry = &runtime.registry;
    let Some(slug) = requested else {
        let default_backend = runtime.ready_default_backend()?;
        let provider_id = registry.default_provider().to_owned();
        let model = default_backend.model_name().to_string();
        // Operator-configured generation exception (docs/content/api.md).
        // No discovery here: the default model is never validated, and any
        // optional Ollama enrichment is applied by the synchronous handler from
        // the shared cache (see `enrich_default_target_from_cache`), never on the
        // generation path.
        return Ok(ChatTarget {
            backend: default_backend,
            registry: registry.clone(),
            provider_id,
            model,
            role: ModelRole::Generation,
            discovered: None,
            discovery_stale: false,
        });
    };

    let parsed = registry.parse_chat_slug(slug);
    let is_default = parsed.provider_id == registry.default_provider();
    if is_default {
        // Bare names and qualified selections of the default share its probe.
        runtime.ready_default_backend()?;
    }
    let provider = registry.get_provider(&parsed.provider_id);
    if !is_default
        && provider.is_some_and(|p| p.health == matric_inference::ProviderHealth::Unhealthy)
    {
        return Err(chat_provider_unreachable());
    }
    let mut role = configured_role(runtime, &parsed.provider_id, &parsed.model);
    let mut discovered = None;
    let provider = provider
        .filter(|p| {
            p.capabilities
                .contains(&matric_inference::ProviderCapability::Generation)
        })
        .ok_or_else(chat_model_unavailable)?;
    let backend: Arc<dyn GenerationBackend> = if parsed.provider_id == "ollama" || !is_default {
        let backend = approved_chat_backend(state, registry, provider, &parsed.model)
            .await
            .map_err(|response| *response)?;
        Arc::from(backend)
    } else {
        // Operator-configured generation exception (docs/content/api.md):
        // the slug selects a registered provider and model, never the URL.
        Arc::from(
            registry
                .resolve_generation_parsed(&parsed)
                .map_err(|_| chat_model_unavailable())?,
        )
    };
    if parsed.provider_id == "ollama" {
        (role, discovered) = validate_chat_model(&parsed.model, state, registry, role).await?;
    }
    // Successful live Ollama discovery already proved /api/tags reachable.
    // Otherwise probe the selected alternative before starting generation or SSE.
    if !is_default && discovered.is_none() && !backend.health_check().await.unwrap_or(false) {
        return Err(chat_provider_unreachable());
    }
    Ok(ChatTarget {
        backend,
        registry: registry.clone(),
        provider_id: parsed.provider_id,
        model: parsed.model,
        role,
        discovered,
        discovery_stale: false,
    })
}

fn chat_model_unavailable() -> Response {
    ApiError::BadRequest(CHAT_MODEL_UNAVAILABLE_MESSAGE.to_string()).into_response()
}

fn chat_provider_unreachable() -> Response {
    chat_service_unavailable("Chat provider is not reachable", 30)
}

async fn approved_chat_backend(
    state: &AppState,
    registry: &ProviderRegistry,
    provider: &ProviderConfig,
    model: &str,
) -> Result<Box<dyn GenerationBackend>, Box<Response>> {
    let approved = tokio::time::timeout(
        DISCOVERY_TIMEOUT,
        state.inference_destination_policy.authorize(
            &provider.id,
            &provider.base_url,
            DestinationSource::OperatorConfiguration,
        ),
    )
    .await
    .map_err(|_| chat_provider_unreachable())?
    .map_err(|err| match err {
        DestinationPolicyError::ResolutionFailed => chat_provider_unreachable(),
        _ => chat_model_unavailable(),
    })?;
    let client = approved
        .build_client(provider.timeout, false)
        .map_err(|_| chat_provider_unreachable())?;
    registry
        .resolve_generation_inline_approved(&provider.id, None, approved.base_url(), model, client)
        .map_err(|_| Box::new(chat_model_unavailable()))
}

/// Validate that `model` (the parsed bare name, never the qualified slug) is
/// installed on Ollama and is not embedding-only. Returns the model's effective
/// role (see [`effective_ollama_role`]) and its discovery entry; when discovery
/// is unavailable the request is allowed through with the `configured` role.
#[allow(clippy::result_large_err)]
async fn validate_chat_model(
    model: &str,
    state: &AppState,
    registry: &ProviderRegistry,
    configured: ModelRole,
) -> Result<(ModelRole, Option<DiscoveredModel>), axum::response::Response> {
    // If discovery fails, allow the request through — Ollama will reject if invalid
    let Some(models) = ollama_catalog(state, registry, DISCOVERY_TIMEOUT).await else {
        return Ok((configured, None));
    };

    // Check model is installed
    let key = ollama_model_key(model);
    let Some(found) = models
        .models
        .into_iter()
        .find(|m| ollama_model_key(&m.name) == key)
    else {
        return Err(
            ApiError::BadRequest(CHAT_MODEL_UNAVAILABLE_MESSAGE.to_string()).into_response(),
        );
    };

    // Check it's not an embedding-only model
    let role = effective_ollama_role(found.role(), configured);
    if is_embedding_only(role, &found.name) {
        return Err(
            ApiError::BadRequest(CHAT_MODEL_UNSUPPORTED_MESSAGE.to_string()).into_response(),
        );
    }

    Ok((role, Some(found)))
}

/// Build ChatModelInfo for `model_name` served by `provider_id`.
///
/// The context window follows `ContextWindowConfig::resolve` precedence:
/// operator override, provider-reported runtime context, static registry, a
/// provider-reported training maximum (an estimate), then the default for chat
/// models (never 0 for `kind: chat`).
/// `slug` is the identifier clients send back as the chat `model`.
fn build_model_info(
    provider_id: &str,
    slug: &str,
    model_name: &str,
    registry: &ModelRegistry,
    config: &ContextWindowConfig,
    provider_reported: ProviderContextReport,
    role: ModelRole,
) -> ChatModelInfo {
    let kind = if is_embedding_only(role, model_name) {
        ChatModelKind::Embedding
    } else {
        ChatModelKind::Chat
    };
    let profile = registry.get(model_name);
    let ctx = config.resolve(
        provider_id,
        model_name,
        provider_reported,
        profile.map(|p| p.native_context),
        kind == ChatModelKind::Chat,
    );
    let (max_output_tokens, supports_thinking, thinking_type, speed_tok_s, size, family) =
        match profile {
            Some(p) => (
                p.max_output,
                p.is_thinking_model(),
                serde_json::to_value(p.thinking_type)
                    .ok()
                    .and_then(|v| v.as_str().map(String::from))
                    .unwrap_or_else(|| "unknown".to_string()),
                p.speed_tok_s,
                Some(p.size.clone()),
                Some(p.family.clone()),
            ),
            None => (0, false, "unknown".to_string(), 0.0, None, None),
        };
    ChatModelInfo {
        model: slug.to_string(),
        kind,
        context_window: ctx.tokens,
        context_window_source: ctx.source.as_str().to_string(),
        context_window_stale: false,
        estimated_available_context: ctx.tokens.saturating_sub(SYSTEM_PROMPT_OVERHEAD_TOKENS),
        max_output_tokens,
        supports_thinking,
        thinking_type,
        speed_tok_s,
        parameter_size: size,
        family,
    }
}

/// The generation model configured for a non-Ollama provider.
/// Mirrors the env defaults used by provider resolution and `/api/v1/models`.
fn configured_generation_model(provider_id: &str) -> Option<String> {
    match provider_id {
        "openai" => {
            Some(std::env::var("OPENAI_GEN_MODEL").unwrap_or_else(|_| "gpt-4o-mini".to_string()))
        }
        "openrouter" => Some(
            std::env::var("OPENROUTER_GEN_MODEL")
                .unwrap_or_else(|_| "anthropic/claude-sonnet-4".to_string()),
        ),
        "llamacpp" => {
            Some(std::env::var("LLAMACPP_GEN_MODEL").unwrap_or_else(|_| "default".to_string()))
        }
        _ => None,
    }
}

// =============================================================================
// STREAMING CHAT (Issue #812, #814)
// =============================================================================

/// Counters for the streaming chat endpoint, exposed on `/health/streaming`
/// (#814). All counters are monotonic and process-lifetime.
#[derive(Debug, Default)]
pub struct ChatStreamMetrics {
    /// Total streaming chat requests that began streaming (permit acquired).
    pub streams_started: AtomicU64,
    /// Streams that ran to natural completion (`done` event emitted).
    pub streams_completed: AtomicU64,
    /// Streams that ended with a generation/transport error.
    pub streams_errored: AtomicU64,
    /// Streams cut short because the client disconnected or stalled.
    pub client_disconnects: AtomicU64,
    /// Total content chunks ("tokens") successfully delivered to clients.
    pub tokens_streamed_total: AtomicU64,
    /// Total content chunks generated but NOT delivered — dropped because the
    /// client disconnected or could not drain the buffer within the send
    /// window. This is the `chat_stream_dropped_tokens_total` metric (#814).
    pub dropped_tokens_total: AtomicU64,
}

impl ChatStreamMetrics {
    /// Snapshot all counters as a JSON object for `/health/streaming`.
    pub fn snapshot(&self) -> serde_json::Value {
        serde_json::json!({
            "chat_stream_started_total": {
                "type": "counter",
                "value": self.streams_started.load(Ordering::Relaxed)
            },
            "chat_stream_completed_total": {
                "type": "counter",
                "value": self.streams_completed.load(Ordering::Relaxed)
            },
            "chat_stream_errored_total": {
                "type": "counter",
                "value": self.streams_errored.load(Ordering::Relaxed)
            },
            "chat_stream_client_disconnect_total": {
                "type": "counter",
                "value": self.client_disconnects.load(Ordering::Relaxed)
            },
            "chat_stream_tokens_total": {
                "type": "counter",
                "value": self.tokens_streamed_total.load(Ordering::Relaxed)
            },
            "chat_stream_dropped_tokens_total": {
                "type": "counter",
                "value": self.dropped_tokens_total.load(Ordering::Relaxed)
            },
        })
    }
}

/// Per-chunk send window. If a content chunk cannot be handed to the SSE
/// channel within this window (client not draining), remaining tokens are
/// shed rather than holding the GPU permit indefinitely. Override with
/// `CHAT_STREAM_SEND_TIMEOUT_SECS`.
fn chat_stream_send_timeout() -> Duration {
    let secs = std::env::var("CHAT_STREAM_SEND_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|&v| v > 0)
        .unwrap_or(30);
    Duration::from_secs(secs)
}

fn chat_service_unavailable(msg: &str, retry_after: u64) -> Response {
    let mut response = ApiError::ServiceUnavailable(msg.to_string()).into_response();
    if let Ok(value) = retry_after.to_string().parse() {
        response.headers_mut().insert(header::RETRY_AFTER, value);
    }
    response
}

/// One Server-Sent Event frame produced by the streaming chat pump.
///
/// Kept as a plain struct rather than axum's opaque `Event` so the pump's
/// framing (`delta`/`tool_call`/`tool_result`/`status`/`raw`/`done`/`error`)
/// and JSON payloads are assertable in unit tests (#816, #1025). The handler
/// maps each frame to an SSE [`Event`] at the channel boundary.
#[derive(Clone, PartialEq, Eq)]
pub struct ChatStreamFrame {
    /// SSE event name from the chat-stream bridge vocabulary.
    pub event: &'static str,
    /// JSON-encoded event payload.
    pub data: String,
    /// SSE event id of the form `{session}-{seq}`, set by the pump (or the
    /// resumption replay path). Carried as the SSE `id:` field so a reconnecting
    /// `EventSource` echoes it back via `Last-Event-ID` (#815). `None` on a bare
    /// frame before the pump assigns a sequence.
    pub id: Option<String>,
}

impl std::fmt::Debug for ChatStreamFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatStreamFrame")
            .field("event", &self.event)
            .field("data_len", &chat_text_len(&self.data))
            .field("data_class", &chat_json_text_class(&self.data))
            .field("id_len", &self.id.as_ref().map(|id| chat_text_len(id)))
            .finish()
    }
}

impl ChatStreamFrame {
    pub fn delta(content: &str) -> Self {
        Self {
            event: "delta",
            data: serde_json::json!({
                "content": content,
                "role": "assistant",
                "kind": "message"
            })
            .to_string(),
            id: None,
        }
    }

    pub fn done(model_name: &str) -> Self {
        Self::done_with_metadata(model_name, None, None, None)
    }

    pub fn done_with_metadata(
        model_name: &str,
        usage: Option<serde_json::Value>,
        total_cost_usd: Option<f64>,
        content: Option<&str>,
    ) -> Self {
        let mut data = serde_json::json!({
            "finish_reason": "stop",
            "model": model_name
        });
        if let Some(usage) = usage {
            data["usage"] = usage;
        }
        if let Some(total_cost_usd) = total_cost_usd {
            data["total_cost_usd"] = serde_json::json!(total_cost_usd);
        }
        if let Some(content) = content {
            data["content"] = serde_json::json!(content);
        }
        Self {
            event: "done",
            data: data.to_string(),
            id: None,
        }
    }

    #[allow(dead_code)]
    pub fn tool_call(name: &str, tool_id: &str, input: serde_json::Value) -> Self {
        Self {
            event: "tool_call",
            data: serde_json::json!({
                "role": "assistant",
                "kind": "tool_call",
                "name": name,
                "tool_id": tool_id,
                "input": input
            })
            .to_string(),
            id: None,
        }
    }

    #[allow(dead_code)]
    pub fn tool_result(tool_id: &str, status: &str, content: &str) -> Self {
        Self {
            event: "tool_result",
            data: serde_json::json!({
                "role": "tool",
                "kind": "tool_result",
                "tool_id": tool_id,
                "status": status,
                "content": content
            })
            .to_string(),
            id: None,
        }
    }

    #[allow(dead_code)]
    pub fn status(status: &str, content: &str) -> Self {
        Self {
            event: "status",
            data: serde_json::json!({
                "role": "system",
                "kind": "message",
                "status": status,
                "content": content
            })
            .to_string(),
            id: None,
        }
    }

    #[allow(dead_code)]
    pub fn raw(content: &str) -> Self {
        Self {
            event: "raw",
            data: serde_json::json!({
                "role": "system",
                "kind": "raw",
                "content": content
            })
            .to_string(),
            id: None,
        }
    }

    fn error(message: String) -> Self {
        Self {
            event: "error",
            data: serde_json::json!({
                "type": "https://fortemi.com/problems/provider-failure",
                "title": "Provider Failure",
                "status": 502,
                "detail": message,
            })
            .to_string(),
            id: None,
        }
    }

    fn generation_failed() -> Self {
        Self::error(CHAT_GENERATION_FAILURE_MESSAGE.to_string())
    }

    /// An `error` frame signalling that a resumed stream's buffer ended before a
    /// terminal frame — the original generation was interrupted (e.g. the client
    /// disconnected mid-generation) and cannot be continued. The client should
    /// resend the request to regenerate (#815).
    fn interrupted() -> Self {
        Self {
            event: "error",
            data: serde_json::json!({
                "error": "stream interrupted before completion; resend the request to regenerate",
                "code": "STREAM_INTERRUPTED"
            })
            .to_string(),
            id: None,
        }
    }

    /// Attach the SSE event id (`{session}-{seq}`).
    fn with_id(mut self, id: String) -> Self {
        self.id = Some(id);
        self
    }

    fn into_event(self) -> Event {
        let mut ev = Event::default().event(self.event).data(self.data);
        if let Some(id) = self.id {
            ev = ev.id(id);
        }
        ev
    }

    /// Project to a [`StoredFrame`] for Redis buffering (#815).
    fn to_stored(&self, seq: u64) -> StoredFrame {
        StoredFrame {
            seq,
            event: self.event.to_string(),
            data: self.data.clone(),
        }
    }

    /// Reconstruct an emittable frame from a buffered [`StoredFrame`] during
    /// resumption replay, re-attaching the `{session}-{seq}` id (#815).
    fn from_stored(sf: &StoredFrame, session: &str) -> Self {
        let event: &'static str = match sf.event.as_str() {
            "delta" => "delta",
            "tool_call" => "tool_call",
            "tool_result" => "tool_result",
            "status" => "status",
            "raw" => "raw",
            "done" => "done",
            "error" => "error",
            _ => "delta",
        };
        Self {
            event,
            data: sf.data.clone(),
            id: Some(format!("{}-{}", session, sf.seq)),
        }
    }
}

fn chat_json_text_class(value: &str) -> &'static str {
    match serde_json::from_str::<serde_json::Value>(value) {
        Ok(value) => chat_json_class(&value),
        Err(_) => "invalid",
    }
}

/// Resume an interrupted chat stream by replaying buffered frames after the
/// client's `Last-Event-ID` cursor — no GPU permit and no new generation (#815).
///
/// Replays every buffered frame with `seq > cursor.after_seq`, preserving event
/// ids so the client can resume again if needed. If the buffer has no terminal
/// frame (the original generation was interrupted, or the session has expired /
/// is unknown), emits a terminal `STREAM_INTERRUPTED` error so the client knows
/// to resend the request rather than wait forever.
async fn resume_chat_stream(store: ChatStreamStore, cursor: ResumeCursor) -> Response {
    let frames = store.read_after(&cursor.session, cursor.after_seq).await;
    let replay = build_resume_frames(&frames, &cursor.session);

    let (tx, rx) = mpsc::channel::<ChatStreamFrame>(CHAT_STREAM_CHANNEL_CAPACITY);
    tokio::spawn(async move {
        for frame in replay {
            if tx.send(frame).await.is_err() {
                return; // client disconnected again
            }
        }
    });

    let event_stream =
        ReceiverStream::new(rx).map(|frame| Ok::<Event, Infallible>(frame.into_event()));
    Sse::new(event_stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response()
}

/// Build the replay frame sequence for a resumed stream: every buffered frame
/// after the cursor (with its `{session}-{seq}` id re-attached), plus a terminal
/// `STREAM_INTERRUPTED` error when the buffer did not already end with a terminal
/// frame — so a client resuming an interrupted generation gets a clear signal
/// rather than an open stream that never closes (#815).
fn build_resume_frames(frames: &[StoredFrame], session: &str) -> Vec<ChatStreamFrame> {
    let mut out: Vec<ChatStreamFrame> = frames
        .iter()
        .map(|sf| ChatStreamFrame::from_stored(sf, session))
        .collect();
    let had_terminal = frames.last().map(StoredFrame::is_terminal).unwrap_or(false);
    if !had_terminal {
        out.push(ChatStreamFrame::interrupted());
    }
    out
}

/// Pump a backend content stream into the SSE frame channel, emitting one
/// `delta` frame per content chunk, a terminal `done` frame on completion, or
/// an `error` frame on failure. The same frame contract also supports richer
/// agent-chat bridge events (`tool_call`, `tool_result`, `status`, `raw`) for
/// upstreams that can project full agent conversations (#1025).
///
/// Extracted from the handler so the SSE framing, terminator, error path, and
/// backpressure/dropped-token accounting are unit-testable without a live
/// model (#816).
#[allow(clippy::too_many_arguments)]
async fn pump_chat_stream<S>(
    mut chunks: S,
    tx: mpsc::Sender<ChatStreamFrame>,
    metrics: Arc<ChatStreamMetrics>,
    done_model: String,
    send_timeout: Duration,
    session: String,
    store: ChatStreamStore,
) where
    S: futures::Stream<Item = matric_core::Result<String>> + Unpin,
{
    let mut delivered: u64 = 0;
    let mut dropped: u64 = 0;
    // Monotonic per-session sequence; every persisted/emitted frame gets one so
    // the SSE event id is `{session}-{seq}` and replay can be cursor-based (#815).
    let mut seq: u64 = 0;

    while let Some(item) = chunks.next().await {
        match item {
            Ok(content) => {
                if content.is_empty() {
                    continue;
                }
                seq += 1;
                let frame = ChatStreamFrame::delta(&content);
                // Persist BEFORE the send attempt so a frame shed by backpressure
                // is still replayable on reconnect within the TTL window (#815).
                store.append(&session, &frame.to_stored(seq)).await;
                let frame = frame.with_id(format!("{session}-{seq}"));
                match tokio::time::timeout(send_timeout, tx.send(frame)).await {
                    Ok(Ok(())) => {
                        delivered += 1;
                    }
                    Ok(Err(_closed)) => {
                        // Receiver dropped — client disconnected mid-stream. The
                        // frame is buffered; a reconnect within the TTL window
                        // replays from here. Generation stops (GPU released) per
                        // the #814 backpressure decision.
                        dropped += 1;
                        record_disconnect(&metrics, delivered, dropped);
                        return;
                    }
                    Err(_elapsed) => {
                        // Client is not draining the SSE buffer within the send
                        // window — shed the remaining token rather than hold the
                        // GPU permit indefinitely (#814 backpressure).
                        dropped += 1;
                        record_disconnect(&metrics, delivered, dropped);
                        return;
                    }
                }
            }
            Err(e) => {
                let diagnostic = e.to_string();
                warn!(
                    error_len = diagnostic.chars().count(),
                    detail = CHAT_GENERATION_FAILURE_MESSAGE,
                    "Streaming chat generation failed"
                );
                seq += 1;
                let frame = ChatStreamFrame::generation_failed();
                store.append(&session, &frame.to_stored(seq)).await;
                let _ = tx.send(frame.with_id(format!("{session}-{seq}"))).await;
                metrics.streams_errored.fetch_add(1, Ordering::Relaxed);
                metrics
                    .tokens_streamed_total
                    .fetch_add(delivered, Ordering::Relaxed);
                return;
            }
        }
    }

    // Stream exhausted normally — emit the terminal `done` frame.
    seq += 1;
    let frame = ChatStreamFrame::done(&done_model);
    store.append(&session, &frame.to_stored(seq)).await;
    let _ = tx.send(frame.with_id(format!("{session}-{seq}"))).await;
    metrics.streams_completed.fetch_add(1, Ordering::Relaxed);
    metrics
        .tokens_streamed_total
        .fetch_add(delivered, Ordering::Relaxed);
}

/// Record the metrics for a stream that ended early because the client
/// disconnected or stalled.
fn record_disconnect(metrics: &ChatStreamMetrics, delivered: u64, dropped: u64) {
    metrics.client_disconnects.fetch_add(1, Ordering::Relaxed);
    metrics
        .tokens_streamed_total
        .fetch_add(delivered, Ordering::Relaxed);
    metrics
        .dropped_tokens_total
        .fetch_add(dropped, Ordering::Relaxed);
}

/// POST /api/v1/chat/stream — streaming LLM chat over Server-Sent Events.
///
/// Identical request contract to [`chat_handler`] (input, optional model,
/// optional context with conversation history), but streams the assistant
/// response progressively. Acquires an owned GPU semaphore permit held for the
/// full stream lifetime; returns 503 immediately if no permits are available.
///
/// SSE event shape:
/// - `delta` — `{"content":"<chunk>","role":"assistant","kind":"message"}`
/// - `tool_call` — assistant tool invocation metadata
/// - `tool_result` — tool response metadata
/// - `status` — system status message
/// - `raw` — unparsed source line preserved for provenance/debugging
/// - `done`  — `{"finish_reason":"stop","model":"<slug>"}` plus optional metadata
/// - `error` — RFC 9457-style `{"type","title","status","detail"}` on failure
#[utoipa::path(
    post,
    path = "/api/v1/chat/stream",
    tag = "Chat",
    request_body = ChatRequest,
    responses(
        (status = 200, description = "SSE stream of assistant tokens (delta/done/error events)"),
        (status = 400, description = "Invalid request"),
        (status = 503, description = "Chat unavailable or busy"),
    )
)]
pub async fn chat_stream_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ChatRequest>,
) -> Response {
    // 0. Resumption: a `Last-Event-ID` header means the client is reconnecting to
    //    an existing stream. Replay the buffered tail after the cursor instead of
    //    starting a fresh generation — no GPU permit required (#815). The request
    //    body is re-sent by the client but ignored on this path.
    if let Some(cursor) = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(ResumeCursor::parse)
    {
        return resume_chat_stream(state.chat_stream_store.clone(), cursor).await;
    }

    // 1. Validate input
    let input = req.input.trim();
    if input.is_empty() {
        return ApiError::BadRequest("input must not be empty".to_string()).into_response();
    }

    // Capture the registry, default backend and its readiness together.
    let runtime = ChatRuntimeSnapshot::capture(&state);

    let Some(semaphore) = &state.chat_semaphore else {
        return chat_service_unavailable("Chat generation backend is not available", 30);
    };

    // 3. Resolve and validate the model before reserving generation capacity.
    let mut target = match resolve_chat_target(&state, &runtime, req.model.as_deref()).await {
        Ok(target) => target,
        Err(err_response) => return err_response,
    };
    if req.model.is_none() {
        enrich_default_target_from_cache(&state, &runtime.registry, &mut target);
    }
    // The `done` frame reports the canonical slug clients send back (L1).
    let done_model = target
        .registry
        .chat_slug(&target.provider_id, target.selection().model);
    let chat_backend = target.backend;
    let model_name = chat_backend.model_name().to_string();

    // 4. Build conversation messages (same shape as chat_handler).
    let mut prompt = String::new();
    if let Some(ref ctx) = req.context {
        if let Some(ref history) = ctx.conversation_history {
            for msg in history {
                prompt.push_str(&msg.role);
                prompt.push_str(": ");
                prompt.push_str(&msg.content);
                prompt.push('\n');
            }
        }
    }
    prompt.push_str("user: ");
    prompt.push_str(input);

    // 5. The stream task owns the permit for its full lifetime.
    let Ok(permit) = semaphore.clone().try_acquire_owned() else {
        return chat_service_unavailable("Chat service is currently at capacity", 5);
    };

    debug!(
        model_len = chat_text_len(&model_name),
        prompt_len = prompt.len(),
        "Starting streaming chat request"
    );

    // 5. Begin streaming. Each stream gets a session id; emitted frames carry an
    //    `id` of `{session}-{seq}` and are buffered in Redis for 60s so a
    //    reconnecting client can resume after its `Last-Event-ID` (#815).
    let metrics = state.chat_stream_metrics.clone();
    metrics.streams_started.fetch_add(1, Ordering::Relaxed);

    let session = Uuid::new_v4().to_string();
    let store = state.chat_stream_store.clone();
    let (tx, rx) = mpsc::channel::<ChatStreamFrame>(CHAT_STREAM_CHANNEL_CAPACITY);
    let send_timeout = chat_stream_send_timeout();

    tokio::spawn(async move {
        // The owned permit lives until this task ends, releasing the GPU slot
        // only when the stream completes, errors, or the client disconnects.
        let _permit = permit;

        match chat_backend
            .stream_generate_with_system(SYSTEM_PROMPT, &prompt)
            .await
        {
            Ok(chunks) => {
                pump_chat_stream(
                    chunks,
                    tx,
                    metrics,
                    done_model,
                    send_timeout,
                    session,
                    store,
                )
                .await;
            }
            Err(e) => {
                let diagnostic = e.to_string();
                warn!(
                    error_len = diagnostic.chars().count(),
                    model_len = model_name.chars().count(),
                    detail = CHAT_GENERATION_FAILURE_MESSAGE,
                    "Streaming chat failed to start"
                );
                let frame = ChatStreamFrame::generation_failed();
                store.append(&session, &frame.to_stored(1)).await;
                let _ = tx.send(frame.with_id(format!("{session}-1"))).await;
                metrics.streams_errored.fetch_add(1, Ordering::Relaxed);
            }
        }
    });

    let event_stream =
        ReceiverStream::new(rx).map(|frame| Ok::<Event, Infallible>(frame.into_event()));
    Sse::new(event_stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response()
}

// =============================================================================
// LIST CHAT MODELS
// =============================================================================

/// Response from GET /api/v1/chat/models.
#[derive(Serialize, utoipa::ToSchema)]
pub struct ListChatModelsResponse {
    /// Configured chat models: installed Ollama models plus the generation model
    /// configured for each non-Ollama provider (llama.cpp, OpenAI, OpenRouter).
    /// Embedding-only models are excluded for every provider, so every entry has
    /// `kind: "chat"` and a positive `context_window`. This is a configuration
    /// and catalog view with best-effort metadata, not a health signal: an
    /// entry does not mean its provider is currently reachable.
    pub models: Vec<ChatModelInfo>,
    /// The server's default chat model slug.
    pub default_model: String,
}

impl std::fmt::Debug for ListChatModelsResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListChatModelsResponse")
            .field("model_count", &self.models.len())
            .field("default_model_len", &chat_text_len(&self.default_model))
            .finish()
    }
}

/// GET /api/v1/chat/models — list models available for chat.
///
/// Returns every installed Ollama model that supports text generation (i.e., not
/// embedding-only) plus the configured generation model of each non-Ollama
/// provider. This is a configuration/catalog view; it is not a health check, and
/// a 200 does not mean any provider is reachable (use `/health`).
///
/// `context_window` is resolved from operator config
/// (`MATRIC_CHAT_CONTEXT_WINDOWS`), then provider-reported runtime context from the
/// provider's `/models` response or Ollama `/api/tags` details (fetched through the outbound
/// destination policy and cached), then the model profile registry, then an
/// estimate from a provider-reported training maximum, then a heuristic default
/// (`MATRIC_CHAT_DEFAULT_CONTEXT_WINDOW`, 8192). It is never 0 for a chat model;
/// `context_window_source` identifies the tier. On refresh failure a cached
/// provider limit carries `context_window_stale: true` until the maximum
/// cache age, after which resolution falls back to lower tiers.
#[utoipa::path(
    get,
    path = "/api/v1/chat/models",
    tag = "Chat",
    responses(
        (status = 200, description = "Configured chat models with best-effort metadata; not a provider health signal", body = ListChatModelsResponse),
        (status = 503, description = "Ollama discovery failed and no other chat models are available. Problem type https://fortemi.com/problems/service-unavailable", body = ProblemDetails, content_type = "application/problem+json"),
    )
)]
pub async fn list_chat_models(State(state): State<AppState>) -> impl IntoResponse {
    let runtime = ChatRuntimeSnapshot::capture(&state);
    build_chat_model_list(&state, &runtime).await
}

/// Build the chat model list entirely from `runtime`, one snapshot: the
/// enumeration, the default model/provider and every provider's metadata
/// request all describe the same configuration.
async fn build_chat_model_list(state: &AppState, runtime: &ChatRuntimeSnapshot) -> Response {
    let config = ContextWindowConfig::from_env();
    let provider_registry = &runtime.registry;
    let default_provider = runtime.default_provider();

    // Default model: from the snapshot's backend if configured, else from env
    let default_model = runtime
        .backend
        .as_ref()
        .map(|b| b.model_name().to_string())
        .unwrap_or_else(|| {
            std::env::var("OLLAMA_GEN_MODEL")
                .unwrap_or_else(|_| matric_core::defaults::GEN_MODEL.to_string())
        });

    // Configured generation models of non-Ollama providers.
    let mut provider_models: Vec<(&ProviderConfig, String)> = Vec::new();
    for id in provider_registry.provider_ids() {
        if id == "ollama" {
            continue;
        }
        let Some(provider) = provider_registry.get_provider(id) else {
            continue;
        };
        if !provider
            .capabilities
            .contains(&matric_inference::ProviderCapability::Generation)
        {
            continue;
        }
        let model = if provider.id == default_provider {
            default_model.clone()
        } else {
            match configured_generation_model(&provider.id) {
                Some(m) => m,
                None => continue,
            }
        };
        provider_models.push((provider, model));
    }

    // Ollama discovery and every provider's metadata lookup run concurrently and
    // each is bounded, so a hung Ollama endpoint cannot hold back the other
    // providers' entries beyond its own deadline, and cached metadata makes the
    // provider side effectively free on warm calls.
    let discovery = ollama_catalog_cached(state, provider_registry, OLLAMA_LIST_TIMEOUT);
    let provider_infos =
        futures::future::join_all(provider_models.iter().map(|(provider, model)| async {
            resolved_model_info(
                state,
                &config,
                &ModelSelection {
                    provider_id: &provider.id,
                    registry: provider_registry,
                    model,
                    role: ModelRole::Generation,
                    discovered: None,
                    discovery_stale: false,
                },
            )
            .await
        }));
    let (discovered, provider_infos) = tokio::join!(discovery, provider_infos);

    let mut models = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut default_slug = provider_registry.chat_slug(default_provider, &default_model);

    if let Some(discovered) = discovered.as_ref() {
        for m in &discovered.result.models {
            // Use the same role for filtering and metadata.
            let role = runtime.ollama_role(m);
            let key = ollama_model_key(&m.name);
            if is_embedding_only(role, &m.name) || !seen.insert(("ollama", key)) {
                continue;
            }
            let info = resolved_model_info(
                state,
                &config,
                &ModelSelection {
                    provider_id: "ollama",
                    registry: provider_registry,
                    model: &m.name,
                    role,
                    discovered: Some(m),
                    discovery_stale: discovered.stale,
                },
            )
            .await;
            if default_provider == "ollama" && key == ollama_model_key(&default_model) {
                default_slug.clone_from(&info.model);
            }
            models.push(info);
        }
    }

    for ((provider, model), info) in provider_models.iter().zip(provider_infos) {
        if info.kind != ChatModelKind::Embedding && seen.insert((&provider.id, model)) {
            models.push(info);
        }
    }

    if discovered.is_none() && models.is_empty() {
        return ApiError::ServiceUnavailable(CHAT_MODEL_DISCOVERY_FAILURE_DETAIL.to_owned())
            .into_response();
    }

    let response = ListChatModelsResponse {
        models,
        default_model: default_slug,
    };

    (
        StatusCode::OK,
        Json(serde_json::to_value(response).unwrap()),
    )
        .into_response()
}

/// Base URL of the registered Ollama provider, falling back to the environment
/// chain used when the registry was built.
fn ollama_base_url(registry: &ProviderRegistry) -> String {
    registry
        .get_provider("ollama")
        .map(|p| p.base_url.clone())
        .unwrap_or_else(|| {
            std::env::var("OLLAMA_BASE")
                .or_else(|_| std::env::var("OLLAMA_URL"))
                .unwrap_or_else(|_| matric_core::defaults::OLLAMA_URL.to_string())
        })
}

/// One policy-authorized discovery of the registered Ollama endpoint.
///
/// The registered Ollama URL is authorized now with `policy` and the request
/// uses the approved client: DNS pinned to the approved answers, no redirects,
/// no proxies, denied address classes refused, and the response body streamed
/// under the same byte cap as provider `/models`. The client keeps its own 5 s
/// limit.
async fn discover_ollama_via_policy(
    policy: &matric_inference::destination_policy::OutboundDestinationPolicy,
    base_url: &str,
) -> Result<matric_inference::discovery::DiscoveryResult, matric_inference::discovery::DiscoveryError>
{
    ModelDiscovery::via_policy(policy, base_url, DISCOVERY_TIMEOUT)
        .await?
        .discover_models()
        .await
}

/// Discover installed Ollama models within `deadline`, directly (uncached).
///
/// Used where freshness is authoritative (selected-model validation). The
/// deadline covers authorization (DNS) and the request. A policy denial,
/// failure or timeout is `None`.
async fn ollama_catalog(
    state: &AppState,
    registry: &ProviderRegistry,
    deadline: Duration,
) -> Option<matric_inference::discovery::DiscoveryResult> {
    let base_url = ollama_base_url(registry);
    let attempt = discover_ollama_via_policy(&state.inference_destination_policy, &base_url);
    match tokio::time::timeout(deadline, attempt).await {
        Ok(Ok(result)) => Some(result),
        Ok(Err(e)) => {
            let diagnostic = e.to_string();
            warn!(
                error_len = diagnostic.chars().count(),
                "Failed to discover Ollama models for chat"
            );
            None
        }
        Err(_) => {
            warn!("Ollama model discovery for chat timed out");
            None
        }
    }
}

/// Cache key and refresh closure for the registered Ollama endpoint. Every
/// refresh re-authorizes the destination through the shared policy and keeps
/// the byte cap and request deadlines of [`discover_ollama_via_policy`].
fn ollama_cache_handle(
    state: &AppState,
    registry: &ProviderRegistry,
) -> (CatalogKey, DiscoveryFetcher) {
    let base_url = ollama_base_url(registry);
    let key = CatalogKey::new("ollama", &base_url, None);
    let policy = state.inference_destination_policy.clone();
    let fetcher: DiscoveryFetcher = Arc::new(move || {
        let policy = policy.clone();
        let base_url = base_url.clone();
        Box::pin(async move {
            match discover_ollama_via_policy(&policy, &base_url).await {
                Ok(result) => Some(result),
                Err(e) => {
                    let diagnostic = e.to_string();
                    warn!(
                        error_len = diagnostic.chars().count(),
                        "Failed to discover Ollama models for chat"
                    );
                    None
                }
            }
        })
    });
    (key, fetcher)
}

/// Ollama discovery through the shared single-flight cache, waiting at most
/// `wait` when nothing is cached (the refresh keeps running in the background).
async fn ollama_catalog_cached(
    state: &AppState,
    registry: &ProviderRegistry,
    wait: Duration,
) -> Option<DiscoverySnapshot> {
    let (key, fetcher) = ollama_cache_handle(state, registry);
    state
        .ollama_discovery_cache
        .lookup(&key, fetcher, wait)
        .await
}

/// Fill the default Ollama target's discovery entry from the shared cache.
///
/// Never awaits: cached (fresh or stale) metadata is used, otherwise the target
/// keeps its fallback description and a background refresh is triggered.
fn enrich_default_target_from_cache(
    state: &AppState,
    registry: &ProviderRegistry,
    target: &mut ChatTarget,
) {
    if target.provider_id != "ollama" || target.discovered.is_some() {
        return;
    }
    let (key, fetcher) = ollama_cache_handle(state, registry);
    if let Some(snapshot) = state.ollama_discovery_cache.peek(&key, fetcher) {
        target.discovered = snapshot
            .result
            .models
            .iter()
            .find(|m| ollama_model_key(&m.name) == ollama_model_key(&target.model))
            .cloned();
        target.discovery_stale = snapshot.stale;
    }
}

/// Provider-reported context for `model`, via the shared catalog.
///
/// Skipped (default report) when an operator override already decides the
/// window. Each catalog refresh re-authorizes the captured provider's
/// registered destination through `state.inference_destination_policy` and uses
/// a policy-approved client. The flag marks stale reports retained during
/// refresh or failure. Without usable metadata the resolver uses lower tiers.
async fn provider_reported_context(
    state: &AppState,
    config: &ContextWindowConfig,
    provider: &ProviderConfig,
    model: &str,
) -> (ProviderContextReport, bool) {
    if config.override_for(&provider.id, model).is_some() {
        return (ProviderContextReport::default(), false);
    }
    let key = CatalogKey::new(
        &provider.id,
        &provider.base_url,
        provider.api_key.as_deref(),
    );
    let fetcher = policy_fetcher(
        state.inference_destination_policy.clone(),
        provider.id.clone(),
        provider.base_url.clone(),
        provider.api_key.clone(),
    );
    state
        .chat_model_catalog
        .lookup(&key, fetcher)
        .await
        .and_then(|snapshot| snapshot.context_for(model))
        .unwrap_or_default()
}

/// Canonical [`ChatModelInfo`] for one selection.
///
/// The single construction path shared by `GET /chat/models` and the chat POST
/// response, so both report the same identity (`model_slug`), the same resolved
/// metadata and the same enrichment (Ollama discovery's family and parameter
/// size, the provider id as family for unknown non-Ollama models) for the same
/// selection. It reads only `selection`, which was captured from one runtime
/// snapshot; it never consults mutable runtime state.
async fn resolved_model_info(
    state: &AppState,
    config: &ContextWindowConfig,
    selection: &ModelSelection<'_>,
) -> ChatModelInfo {
    let slug = selection
        .registry
        .chat_slug(selection.provider_id, selection.model);
    let (reported, stale) = if selection.provider_id == "ollama" {
        let reported = selection
            .discovered
            .and_then(|m| m.context_window)
            .map(ProviderContextReport::runtime)
            .unwrap_or_default();
        (reported, selection.discovery_stale)
    } else {
        match selection.registry.get_provider(selection.provider_id) {
            Some(provider) => {
                provider_reported_context(state, config, provider, selection.model).await
            }
            None => (ProviderContextReport::default(), false),
        }
    };
    let mut info = build_model_info(
        selection.provider_id,
        &slug,
        selection.model,
        &ModelRegistry::new(),
        config,
        reported,
        selection.role,
    );
    info.context_window_stale = stale
        && matches!(
            info.context_window_source.as_str(),
            "provider" | "provider_training_estimate"
        );
    if selection.provider_id == "ollama" {
        // For models not in the profile registry, fill in what we can from Ollama discovery
        if let Some(found) = selection.discovered {
            if info.parameter_size.is_none() {
                info.parameter_size = found.parameter_size.clone();
            }
            if info.family.is_none() {
                info.family = found.family.clone();
            }
        }
    } else if info.family.is_none() {
        info.family = Some(selection.provider_id.to_string());
    }
    info
}

// =============================================================================
// TESTS
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_system_prompt_not_empty() {
        assert!(!SYSTEM_PROMPT.is_empty());
    }

    #[test]
    fn chat_telemetry_lengths_redact_private_values() {
        let value = "tenant/private-model user@example.com token=sk-secret";

        assert_eq!(chat_text_len(value), value.chars().count());
        assert_eq!(chat_text_len(value), 53);
    }

    #[test]
    fn test_build_model_info_known_model() {
        let registry = ModelRegistry::new();
        let info = build_model_info(
            "ollama",
            "qwen3:8b",
            "qwen3:8b",
            &registry,
            &ContextWindowConfig::default(),
            ProviderContextReport::default(),
            ModelRole::Unspecified,
        );
        assert_eq!(info.model, "qwen3:8b");
        assert!(info.context_window > 0);
        assert!(info.estimated_available_context > 0);
        assert!(info.estimated_available_context < info.context_window);
        assert!(info.max_output_tokens > 0);
        assert!(info.speed_tok_s > 0.0);
        assert!(info.family.is_some());
        assert!(info.parameter_size.is_some());
    }

    #[test]
    fn test_build_model_info_unknown_model_gets_default_window() {
        // #1347: a model absent from the static registry must not report 0.
        let registry = ModelRegistry::new();
        let info = build_model_info(
            "llamacpp",
            "llamacpp:gpt-6.1-sol",
            "gpt-6.1-sol",
            &registry,
            &ContextWindowConfig::default(),
            ProviderContextReport::default(),
            ModelRole::Unspecified,
        );
        assert_eq!(info.model, "llamacpp:gpt-6.1-sol");
        assert_eq!(info.kind, ChatModelKind::Chat);
        assert_eq!(
            info.context_window,
            matric_inference::DEFAULT_CHAT_CONTEXT_WINDOW
        );
        assert!(info.context_window > 0);
        assert_eq!(info.context_window_source, "default");
        assert!(info.estimated_available_context < info.context_window);
        assert!(!info.supports_thinking);
        assert_eq!(info.thinking_type, "unknown");
    }

    #[test]
    fn test_build_model_info_openai_unknown_model_uses_provider_metadata() {
        let registry = ModelRegistry::new();
        let info = build_model_info(
            "openai",
            "openai:proxy-model",
            "proxy-model",
            &registry,
            &ContextWindowConfig::default(),
            ProviderContextReport::runtime(272_000),
            ModelRole::Unspecified,
        );
        assert_eq!(info.kind, ChatModelKind::Chat);
        assert_eq!(info.context_window, 272_000);
        assert_eq!(info.context_window_source, "provider");
    }

    #[test]
    fn test_build_model_info_training_only_metadata_is_an_estimate() {
        // F5: llama.cpp exposing only meta.n_ctx_train must not be reported as
        // the effective runtime window.
        let registry = ModelRegistry::new();
        let info = build_model_info(
            "llamacpp",
            "gpt-6.1-sol",
            "gpt-6.1-sol",
            &registry,
            &ContextWindowConfig::default(),
            ProviderContextReport::training(131_072),
            ModelRole::Unspecified,
        );
        assert_eq!(info.context_window_source, "provider_training_estimate");
        assert_eq!(info.context_window, 8192);
        assert!(info.context_window < 131_072);
    }

    #[test]
    fn test_build_model_info_runtime_n_ctx_below_training_max_wins() {
        let registry = ModelRegistry::new();
        let info = build_model_info(
            "llamacpp",
            "gpt-6.1-sol",
            "gpt-6.1-sol",
            &registry,
            &ContextWindowConfig::default(),
            ProviderContextReport {
                runtime: Some(4096),
                training: Some(131_072),
            },
            ModelRole::Unspecified,
        );
        assert_eq!(info.context_window, 4096);
        assert_eq!(info.context_window_source, "provider");
    }

    #[test]
    fn test_build_model_info_config_override_wins_over_provider_and_registry() {
        let registry = ModelRegistry::new();
        let config =
            ContextWindowConfig::parse(Some("llamacpp:gpt-6.1-sol=400000,qwen3:8b=12345"), None);
        let info = build_model_info(
            "llamacpp",
            "llamacpp:gpt-6.1-sol",
            "gpt-6.1-sol",
            &registry,
            &config,
            ProviderContextReport::runtime(272_000),
            ModelRole::Unspecified,
        );
        assert_eq!(info.context_window, 400_000);
        assert_eq!(info.context_window_source, "config");

        let info = build_model_info(
            "ollama",
            "qwen3:8b",
            "qwen3:8b",
            &registry,
            &config,
            ProviderContextReport::default(),
            ModelRole::Unspecified,
        );
        assert_eq!(info.context_window, 12_345);
        assert_eq!(info.context_window_source, "config");
    }

    #[test]
    fn test_build_model_info_registry_beats_default() {
        let registry = ModelRegistry::new();
        let info = build_model_info(
            "ollama",
            "qwen3:8b",
            "qwen3:8b",
            &registry,
            &ContextWindowConfig::default(),
            ProviderContextReport::default(),
            ModelRole::Unspecified,
        );
        assert_eq!(info.context_window_source, "registry");
    }

    #[test]
    fn test_build_model_info_embedding_is_marked_and_not_defaulted() {
        let registry = ModelRegistry::new();
        let info = build_model_info(
            "llamacpp",
            "llamacpp:my-embed-model",
            "my-embed-model",
            &registry,
            &ContextWindowConfig::default(),
            ProviderContextReport::default(),
            ModelRole::Unspecified,
        );
        assert_eq!(info.kind, ChatModelKind::Embedding);
        assert_eq!(info.context_window, 0);
        assert_eq!(info.context_window_source, "unknown");
        let json = serde_json::to_value(&info).unwrap();
        assert_eq!(json["kind"], "embedding");
    }

    #[test]
    fn test_build_model_info_explicit_generation_role_beats_alias_heuristic() {
        // F7: a configured generation alias that merely contains "embed" is a
        // chat model and must get a positive window, not 0.
        let registry = ModelRegistry::new();
        let info = build_model_info(
            "openai",
            "openai:team-embed-assistant",
            "team-embed-assistant",
            &registry,
            &ContextWindowConfig::default(),
            ProviderContextReport::default(),
            ModelRole::Generation,
        );
        assert_eq!(info.kind, ChatModelKind::Chat);
        assert!(info.context_window > 0);
        assert_eq!(info.context_window_source, "default");
    }

    #[test]
    fn test_build_model_info_name_heuristic_is_case_insensitive_fallback() {
        let registry = ModelRegistry::new();
        for name in ["My-EMBED-Model", "BGE-M3", "Nomic-Embed-Text"] {
            let info = build_model_info(
                "llamacpp",
                name,
                name,
                &registry,
                &ContextWindowConfig::default(),
                ProviderContextReport::default(),
                ModelRole::Unspecified,
            );
            assert_eq!(info.kind, ChatModelKind::Embedding, "{name}");
        }
        // Embedding with an explicit positive window is still kind=embedding
        // (and therefore excluded from the chat list).
        let info = build_model_info(
            "llamacpp",
            "my-embed-model",
            "my-embed-model",
            &registry,
            &ContextWindowConfig::parse(Some("my-embed-model=2048"), None),
            ProviderContextReport::default(),
            ModelRole::Unspecified,
        );
        assert_eq!(info.kind, ChatModelKind::Embedding);
        assert_eq!(info.context_window, 2048);
    }

    #[test]
    fn test_chat_model_info_serializes_kind_and_legacy_fields() {
        let registry = ModelRegistry::new();
        let info = build_model_info(
            "llamacpp",
            "gpt-6.1-sol",
            "gpt-6.1-sol",
            &registry,
            &ContextWindowConfig::default(),
            ProviderContextReport::default(),
            ModelRole::Unspecified,
        );
        let json = serde_json::to_value(&info).unwrap();
        assert_eq!(json["kind"], "chat");
        assert!(json["context_window"].as_u64().unwrap() > 0);
        assert_eq!(json["context_window_source"], "default");
        for legacy in [
            "model",
            "estimated_available_context",
            "max_output_tokens",
            "supports_thinking",
            "thinking_type",
            "speed_tok_s",
        ] {
            assert!(json.get(legacy).is_some(), "legacy field {legacy} missing");
        }
    }

    #[test]
    fn test_model_slug_is_bare_only_for_default_provider() {
        let registry = ProviderRegistry::new("llamacpp".into());
        assert_eq!(registry.chat_slug("llamacpp", "m"), "m");
        assert_eq!(registry.chat_slug("openai", "m"), "openai:m");
        assert_eq!(registry.chat_slug("ollama", "qwen3:8b"), "ollama:qwen3:8b");
    }

    #[tokio::test]
    async fn chat_service_unavailable_returns_problem_without_legacy_error_shape() {
        let response = chat_service_unavailable("Chat provider is not reachable", 30);

        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            response
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok()),
            Some("30")
        );
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("application/problem+json")
        );

        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();

        assert_eq!(
            problem["type"],
            "https://fortemi.com/problems/service-unavailable"
        );
        assert_eq!(problem["detail"], "Chat provider is not reachable");
        assert!(problem.get("error").is_none());
        assert!(problem.get("error_description").is_none());
        assert!(problem.get("retry_after").is_none());
    }

    #[tokio::test]
    async fn chat_model_validation_problems_do_not_echo_model_slug() {
        let private_model_slug = "tenant-alpha/private-router/token-secret-model:latest";
        for detail in [
            CHAT_MODEL_UNAVAILABLE_MESSAGE,
            CHAT_MODEL_UNSUPPORTED_MESSAGE,
        ] {
            let response = ApiError::BadRequest(detail.to_string()).into_response();

            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            assert_eq!(
                response
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok()),
                Some("application/problem+json")
            );

            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();

            assert_eq!(
                problem["type"],
                "https://fortemi.com/problems/validation-error"
            );
            assert_eq!(problem["detail"], detail);

            let serialized = problem.to_string();
            assert!(!serialized.contains(private_model_slug));
            assert!(!serialized.contains("tenant-alpha"));
            assert!(!serialized.contains("token-secret"));
            assert!(problem.get("error").is_none());
            assert!(problem.get("error_description").is_none());
        }
    }

    #[test]
    fn chat_model_discovery_failure_detail_is_fixed_and_redacted() {
        let raw_diagnostics = [
            "http://provider.local:11434/api/tags?api_key=secret",
            "postgres://fortemi:secret@db.internal/fortemi",
            "Bearer chat-token-secret",
            "/srv/fortemi/provider/cache.json",
        ];

        assert_eq!(
            CHAT_MODEL_DISCOVERY_FAILURE_DETAIL,
            "Chat model discovery failed. Check server logs for diagnostics."
        );

        for raw in raw_diagnostics {
            assert!(!CHAT_MODEL_DISCOVERY_FAILURE_DETAIL.contains(raw));
        }
        assert!(!CHAT_MODEL_DISCOVERY_FAILURE_DETAIL.contains("http://"));
        assert!(!CHAT_MODEL_DISCOVERY_FAILURE_DETAIL.contains("postgres://"));
        assert!(!CHAT_MODEL_DISCOVERY_FAILURE_DETAIL.contains("Bearer "));
        assert!(!CHAT_MODEL_DISCOVERY_FAILURE_DETAIL.contains("/srv/"));
        assert!(!CHAT_MODEL_DISCOVERY_FAILURE_DETAIL.contains("api_key="));
    }

    #[test]
    fn chat_generation_failure_detail_is_fixed_and_redacted() {
        let raw_diagnostics = [
            "http://provider.local:11434/api/chat?api_key=secret",
            "postgres://fortemi:secret@db.internal/fortemi",
            "Bearer chat-generation-token",
            "/srv/fortemi/provider/prompt-cache.json",
            "tenant-alpha/private-model:latest",
        ];

        assert_eq!(
            CHAT_GENERATION_FAILURE_MESSAGE,
            "Chat generation failed. Check server logs for diagnostics."
        );

        for raw in raw_diagnostics {
            assert!(!CHAT_GENERATION_FAILURE_MESSAGE.contains(raw));
        }
        assert!(!CHAT_GENERATION_FAILURE_MESSAGE.contains("http://"));
        assert!(!CHAT_GENERATION_FAILURE_MESSAGE.contains("postgres://"));
        assert!(!CHAT_GENERATION_FAILURE_MESSAGE.contains("Bearer "));
        assert!(!CHAT_GENERATION_FAILURE_MESSAGE.contains("/srv/"));
        assert!(!CHAT_GENERATION_FAILURE_MESSAGE.contains("api_key="));
        assert!(!CHAT_GENERATION_FAILURE_MESSAGE.contains("tenant-alpha"));
        assert!(!CHAT_GENERATION_FAILURE_MESSAGE.contains("private-model"));
    }

    #[test]
    fn test_build_model_info_thinking_model() {
        let registry = ModelRegistry::new();
        let info = build_model_info(
            "ollama",
            "deepseek-r1:14b",
            "deepseek-r1:14b",
            &registry,
            &ContextWindowConfig::default(),
            ProviderContextReport::default(),
            ModelRole::Unspecified,
        );
        assert!(info.supports_thinking);
        assert_ne!(info.thinking_type, "none");
        assert_ne!(info.thinking_type, "unknown");
    }

    #[test]
    fn test_chat_request_deserialize_minimal() {
        let json = r#"{"input": "Hello"}"#;
        let req: ChatRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.input, "Hello");
        assert!(req.model.is_none());
        assert!(req.context.is_none());
    }

    #[test]
    fn test_chat_request_deserialize_with_model() {
        let json = r#"{"input": "Hello", "model": "qwen3:8b"}"#;
        let req: ChatRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.model.as_deref(), Some("qwen3:8b"));
    }

    #[test]
    fn test_chat_request_deserialize_full() {
        let json = r#"{
            "input": "What is this about?",
            "model": "gpt-oss:20b",
            "context": {
                "note_id": "abc-123",
                "conversation_history": [
                    {"role": "user", "content": "Hi"},
                    {"role": "assistant", "content": "Hello!"}
                ]
            }
        }"#;
        let req: ChatRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.input, "What is this about?");
        assert_eq!(req.model.as_deref(), Some("gpt-oss:20b"));
        let ctx = req.context.unwrap();
        assert_eq!(ctx.note_id.as_deref(), Some("abc-123"));
        let history = ctx.conversation_history.unwrap();
        assert_eq!(history.len(), 2);
    }

    #[test]
    fn test_chat_response_serialize() {
        let response = ChatResponse {
            messages: vec![ChatMessage {
                role: "assistant".to_string(),
                content: "Hello!".to_string(),
                timestamp: Some("2026-02-27T00:00:00Z".to_string()),
            }],
            actions: vec![],
            model_info: ChatModelInfo {
                model: "qwen3:8b".to_string(),
                kind: ChatModelKind::Chat,
                context_window_source: "registry".to_string(),
                context_window_stale: false,
                context_window: 40960,
                estimated_available_context: 40760,
                max_output_tokens: 4096,
                supports_thinking: false,
                thinking_type: "not_tested".to_string(),
                speed_tok_s: 144.3,
                parameter_size: Some("8.2B".to_string()),
                family: Some("qwen3".to_string()),
            },
        };
        let json = serde_json::to_string(&response).unwrap();
        assert!(json.contains("Hello!"));
        assert!(json.contains("context_window"));
        assert!(json.contains("40960"));
        assert!(json.contains("qwen3:8b"));
    }

    #[test]
    fn chat_debug_redacts_prompt_response_and_model_content() {
        let request = ChatRequest {
            input: "prompt with sk-chat-request-secret and patient Alice".to_string(),
            model: Some("tenant/private-chat-model-secret".to_string()),
            context: Some(ChatContext {
                note_id: Some("note-secret-id".to_string()),
                collection_id: Some("collection-secret-id".to_string()),
                search_query: Some("search query with token=secret".to_string()),
                conversation_history: Some(vec![
                    ChatMessage {
                        role: "user".to_string(),
                        content: "history contains bearer-secret-token".to_string(),
                        timestamp: Some("2026-06-26T10:00:00Z".to_string()),
                    },
                    ChatMessage {
                        role: "assistant".to_string(),
                        content: "assistant history with private diagnosis".to_string(),
                        timestamp: None,
                    },
                ]),
            }),
        };
        let response = ChatResponse {
            messages: vec![ChatMessage {
                role: "assistant".to_string(),
                content: "generated answer with sk-chat-response-secret".to_string(),
                timestamp: Some("2026-06-26T10:01:00Z".to_string()),
            }],
            actions: vec![ChatAction {
                action_type: "open_secret_note".to_string(),
                payload: serde_json::json!({
                    "note_id": "note-action-secret",
                    "url": "https://tenant.example/app?token=secret"
                }),
            }],
            model_info: ChatModelInfo {
                model: "tenant/private-chat-model-secret".to_string(),
                kind: ChatModelKind::Chat,
                context_window_source: "registry".to_string(),
                context_window_stale: false,
                context_window: 40960,
                estimated_available_context: 40760,
                max_output_tokens: 4096,
                supports_thinking: true,
                thinking_type: "private-thinking-profile".to_string(),
                speed_tok_s: 144.3,
                parameter_size: Some("secret-parameter-size".to_string()),
                family: Some("secret-model-family".to_string()),
            },
        };

        let rendered = format!(
            "{request:?}{:?}{response:?}{:?}",
            request.context.as_ref(),
            response.actions.first()
        );

        assert!(rendered.contains("input_len"));
        assert!(rendered.contains("context_present: true"));
        assert!(rendered.contains("conversation_history_count"));
        assert!(rendered.contains("message_count: 1"));
        assert!(rendered.contains("action_count: 1"));
        assert!(rendered.contains("payload_class"));
        for forbidden in [
            "sk-chat-request-secret",
            "patient Alice",
            "tenant/private-chat-model-secret",
            "note-secret-id",
            "collection-secret-id",
            "token=secret",
            "bearer-secret-token",
            "private diagnosis",
            "sk-chat-response-secret",
            "open_secret_note",
            "note-action-secret",
            "tenant.example",
            "private-thinking-profile",
            "secret-parameter-size",
            "secret-model-family",
        ] {
            assert!(
                !rendered.contains(forbidden),
                "chat Debug leaked {forbidden}: {rendered}"
            );
        }
    }

    #[test]
    fn chat_model_list_debug_redacts_model_identifiers() {
        let response = ListChatModelsResponse {
            models: vec![
                ChatModelInfo {
                    model: "tenant/private-chat-model-secret".to_string(),
                    kind: ChatModelKind::Chat,
                    context_window_source: "registry".to_string(),
                    context_window_stale: false,
                    context_window: 40960,
                    estimated_available_context: 40760,
                    max_output_tokens: 4096,
                    supports_thinking: true,
                    thinking_type: "private-thinking-profile".to_string(),
                    speed_tok_s: 144.3,
                    parameter_size: Some("secret-parameter-size".to_string()),
                    family: Some("secret-model-family".to_string()),
                },
                ChatModelInfo {
                    model: "tenant/secondary-secret-model".to_string(),
                    kind: ChatModelKind::Chat,
                    context_window_source: "registry".to_string(),
                    context_window_stale: false,
                    context_window: 8192,
                    estimated_available_context: 7992,
                    max_output_tokens: 2048,
                    supports_thinking: false,
                    thinking_type: "private-secondary-profile".to_string(),
                    speed_tok_s: 55.0,
                    parameter_size: None,
                    family: None,
                },
            ],
            default_model: "tenant/private-chat-model-secret".to_string(),
        };

        let rendered = format!("{response:?}{:?}", response.models.first());

        assert!(rendered.contains("model_count: 2"));
        assert!(rendered.contains("default_model_len"));
        assert!(rendered.contains("model_len"));
        for forbidden in [
            "tenant/private-chat-model-secret",
            "tenant/secondary-secret-model",
            "private-thinking-profile",
            "secret-parameter-size",
            "secret-model-family",
            "private-secondary-profile",
        ] {
            assert!(
                !rendered.contains(forbidden),
                "chat model list Debug leaked {forbidden}: {rendered}"
            );
        }
    }

    #[test]
    fn test_chat_message_serialize_without_timestamp() {
        let msg = ChatMessage {
            role: "user".to_string(),
            content: "test".to_string(),
            timestamp: None,
        };
        let json = serde_json::to_string(&msg).unwrap();
        assert!(!json.contains("timestamp"));
    }

    // =========================================================================
    // HotM Consumer Contract Tests (Issue #549)
    // =========================================================================

    // --- Request Deserialization Edge Cases ---

    /// Issue #549 test case #6: Empty context object — all fields undefined.
    #[test]
    fn test_chat_request_empty_context_object() {
        let json = r#"{"input": "hello", "context": {}}"#;
        let req: ChatRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.input, "hello");
        let ctx = req.context.unwrap();
        assert!(ctx.note_id.is_none());
        assert!(ctx.collection_id.is_none());
        assert!(ctx.search_query.is_none());
        assert!(ctx.conversation_history.is_none());
    }

    /// Issue #549 test case #7: Partial context — only note_id set.
    #[test]
    fn test_chat_request_partial_context_only_note_id() {
        let json = r#"{"input": "hello", "context": {"note_id": "abc-123"}}"#;
        let req: ChatRequest = serde_json::from_str(json).unwrap();
        let ctx = req.context.unwrap();
        assert_eq!(ctx.note_id.as_deref(), Some("abc-123"));
        assert!(ctx.collection_id.is_none());
        assert!(ctx.search_query.is_none());
        assert!(ctx.conversation_history.is_none());
    }

    /// Issue #549 test case #8: Long conversation history (20+ messages).
    #[test]
    fn test_chat_request_long_conversation_history() {
        let mut messages = Vec::new();
        for i in 0..25 {
            let role = if i % 2 == 0 { "user" } else { "assistant" };
            messages.push(serde_json::json!({
                "role": role,
                "content": format!("Message {}", i)
            }));
        }
        let json = serde_json::json!({
            "input": "latest message",
            "context": {
                "conversation_history": messages
            }
        });
        let req: ChatRequest = serde_json::from_str(&json.to_string()).unwrap();
        let history = req.context.unwrap().conversation_history.unwrap();
        assert_eq!(history.len(), 25);
    }

    /// Issue #549 test case #9: Empty input string deserializes (handler rejects).
    #[test]
    fn test_chat_request_empty_input_deserializes() {
        let json = r#"{"input": ""}"#;
        let req: ChatRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.input, "");
        // Handler should reject this with 400 — tested at handler level.
    }

    /// Issue #549 test case #9 variant: Whitespace-only input deserializes.
    #[test]
    fn test_chat_request_whitespace_only_input_deserializes() {
        let json = r#"{"input": "   \t\n  "}"#;
        let req: ChatRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.input.trim(), "");
        // Handler trims and rejects — tested at handler level.
    }

    /// Issue #549 test case #10: Large input (5000+ characters).
    #[test]
    fn test_chat_request_large_input() {
        let large_input = "x".repeat(6000);
        let json = serde_json::json!({"input": large_input});
        let req: ChatRequest = serde_json::from_str(&json.to_string()).unwrap();
        assert_eq!(req.input.len(), 6000);
    }

    /// Issue #549 test case #17: Missing `input` field — deserialization fails.
    #[test]
    fn test_chat_request_missing_input_field() {
        let json = r#"{"context": {"note_id": "abc"}}"#;
        let result = serde_json::from_str::<ChatRequest>(json);
        assert!(
            result.is_err(),
            "Missing `input` should fail deserialization"
        );
    }

    /// Issue #549 test case #16: Invalid JSON body — deserialization fails.
    #[test]
    fn test_chat_request_invalid_json() {
        let json = r#"{not valid json"#;
        let result = serde_json::from_str::<ChatRequest>(json);
        assert!(result.is_err());
    }

    /// Context fields explicitly set to null should deserialize as None.
    #[test]
    fn test_chat_request_context_with_explicit_nulls() {
        let json = r#"{
            "input": "hi",
            "context": {
                "note_id": null,
                "collection_id": null,
                "search_query": null,
                "conversation_history": null
            }
        }"#;
        let req: ChatRequest = serde_json::from_str(json).unwrap();
        let ctx = req.context.unwrap();
        assert!(ctx.note_id.is_none());
        assert!(ctx.collection_id.is_none());
        assert!(ctx.search_query.is_none());
        assert!(ctx.conversation_history.is_none());
    }

    /// HotM sends full context with all fields populated.
    #[test]
    fn test_chat_request_full_hotm_payload() {
        let json = r#"{
            "input": "find notes about quantum computing",
            "context": {
                "note_id": "uuid-of-active-note",
                "collection_id": "uuid-of-active-collection",
                "search_query": "last search the user ran",
                "conversation_history": [
                    {"role": "user", "content": "previous message"},
                    {"role": "assistant", "content": "previous reply"},
                    {"role": "user", "content": "find notes about quantum computing"}
                ]
            }
        }"#;
        let req: ChatRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.input, "find notes about quantum computing");
        let ctx = req.context.unwrap();
        assert_eq!(ctx.note_id.as_deref(), Some("uuid-of-active-note"));
        assert_eq!(
            ctx.collection_id.as_deref(),
            Some("uuid-of-active-collection")
        );
        assert_eq!(
            ctx.search_query.as_deref(),
            Some("last search the user ran")
        );
        let history = ctx.conversation_history.unwrap();
        assert_eq!(history.len(), 3);
        assert_eq!(history[0].role, "user");
        assert_eq!(history[2].content, "find notes about quantum computing");
    }

    /// ChatMessage with optional timestamp field populated.
    #[test]
    fn test_chat_message_with_timestamp() {
        let json = r#"{"role": "user", "content": "hello", "timestamp": "2026-02-27T14:00:00Z"}"#;
        let msg: ChatMessage = serde_json::from_str(json).unwrap();
        assert_eq!(msg.role, "user");
        assert_eq!(msg.content, "hello");
        assert_eq!(msg.timestamp.as_deref(), Some("2026-02-27T14:00:00Z"));
    }

    /// ChatMessage without timestamp deserializes fine.
    #[test]
    fn test_chat_message_without_timestamp_deserializes() {
        let json = r#"{"role": "assistant", "content": "response"}"#;
        let msg: ChatMessage = serde_json::from_str(json).unwrap();
        assert!(msg.timestamp.is_none());
    }

    // --- Response Contract Validation ---

    /// Issue #549: Verify response JSON field names exactly match HotM contract.
    /// HotM expects: `messages`, `actions`, `model_info`.
    #[test]
    fn test_chat_response_contract_field_names() {
        let response = ChatResponse {
            messages: vec![ChatMessage {
                role: "assistant".to_string(),
                content: "test".to_string(),
                timestamp: Some("2026-02-27T00:00:00Z".to_string()),
            }],
            actions: vec![],
            model_info: ChatModelInfo {
                model: "test:latest".to_string(),
                kind: ChatModelKind::Chat,
                context_window_source: "registry".to_string(),
                context_window_stale: false,
                context_window: 4096,
                estimated_available_context: 3896,
                max_output_tokens: 2048,
                supports_thinking: false,
                thinking_type: "none".to_string(),
                speed_tok_s: 50.0,
                parameter_size: None,
                family: None,
            },
        };
        let val: serde_json::Value = serde_json::to_value(&response).unwrap();
        let obj = val.as_object().unwrap();

        // Top-level fields HotM expects
        assert!(obj.contains_key("messages"), "missing 'messages' field");
        assert!(obj.contains_key("actions"), "missing 'actions' field");
        assert!(obj.contains_key("model_info"), "missing 'model_info' field");

        // Message fields
        let msg = &obj["messages"][0];
        assert!(msg.get("role").is_some(), "message missing 'role'");
        assert!(msg.get("content").is_some(), "message missing 'content'");
        assert!(
            msg.get("timestamp").is_some(),
            "message missing 'timestamp'"
        );

        // model_info fields
        let mi = obj["model_info"].as_object().unwrap();
        assert!(mi.contains_key("model"));
        assert!(mi.contains_key("context_window"));
        assert!(mi.contains_key("estimated_available_context"));
        assert!(mi.contains_key("max_output_tokens"));
        assert!(mi.contains_key("supports_thinking"));
        assert!(mi.contains_key("thinking_type"));
        assert!(mi.contains_key("speed_tok_s"));
    }

    /// Issue #549: Response with actions populated.
    #[test]
    fn test_chat_response_with_actions() {
        let response = ChatResponse {
            messages: vec![ChatMessage {
                role: "assistant".to_string(),
                content: "Found notes".to_string(),
                timestamp: None,
            }],
            actions: vec![ChatAction {
                action_type: "search_notes".to_string(),
                payload: serde_json::json!({
                    "query": "quantum computing",
                    "results": [
                        {"note_id": "abc-123", "title": "Quantum Basics", "score": 0.92}
                    ]
                }),
            }],
            model_info: ChatModelInfo {
                model: "test:latest".to_string(),
                kind: ChatModelKind::Chat,
                context_window_source: "registry".to_string(),
                context_window_stale: false,
                context_window: 0,
                estimated_available_context: 0,
                max_output_tokens: 0,
                supports_thinking: false,
                thinking_type: "none".to_string(),
                speed_tok_s: 0.0,
                parameter_size: None,
                family: None,
            },
        };
        let val: serde_json::Value = serde_json::to_value(&response).unwrap();
        let actions = val["actions"].as_array().unwrap();
        assert_eq!(actions.len(), 1);
        // ChatAction serializes `action_type` as `type` via #[serde(rename)]
        assert_eq!(actions[0]["type"], "search_notes");
        assert!(actions[0]["payload"]["results"].is_array());
    }

    /// Issue #549 test case #11: Empty messages and actions arrays.
    #[test]
    fn test_chat_response_empty_messages_and_actions() {
        let response = ChatResponse {
            messages: vec![],
            actions: vec![],
            model_info: ChatModelInfo {
                model: "test:latest".to_string(),
                kind: ChatModelKind::Chat,
                context_window_source: "registry".to_string(),
                context_window_stale: false,
                context_window: 0,
                estimated_available_context: 0,
                max_output_tokens: 0,
                supports_thinking: false,
                thinking_type: "none".to_string(),
                speed_tok_s: 0.0,
                parameter_size: None,
                family: None,
            },
        };
        let val: serde_json::Value = serde_json::to_value(&response).unwrap();
        assert_eq!(val["messages"].as_array().unwrap().len(), 0);
        assert_eq!(val["actions"].as_array().unwrap().len(), 0);
    }

    /// Issue #549 test case #15: Message without timestamp — timestamp field absent.
    #[test]
    fn test_chat_response_message_without_timestamp_omits_field() {
        let response = ChatResponse {
            messages: vec![ChatMessage {
                role: "assistant".to_string(),
                content: "response text".to_string(),
                timestamp: None,
            }],
            actions: vec![],
            model_info: ChatModelInfo {
                model: "test:latest".to_string(),
                kind: ChatModelKind::Chat,
                context_window_source: "registry".to_string(),
                context_window_stale: false,
                context_window: 0,
                estimated_available_context: 0,
                max_output_tokens: 0,
                supports_thinking: false,
                thinking_type: "none".to_string(),
                speed_tok_s: 0.0,
                parameter_size: None,
                family: None,
            },
        };
        let val: serde_json::Value = serde_json::to_value(&response).unwrap();
        let msg = &val["messages"][0];
        // timestamp should be absent (skip_serializing_if = None)
        assert!(
            msg.get("timestamp").is_none(),
            "None timestamp should be omitted"
        );
        // But role and content must still be present
        assert_eq!(msg["role"], "assistant");
        assert_eq!(msg["content"], "response text");
    }

    /// model_info optional fields (`parameter_size`, `family`) are omitted when None.
    #[test]
    fn test_chat_model_info_optional_fields_omitted() {
        let info = ChatModelInfo {
            model: "unknown:latest".to_string(),
            kind: ChatModelKind::Chat,
            context_window_source: "registry".to_string(),
            context_window_stale: false,
            context_window: 0,
            estimated_available_context: 0,
            max_output_tokens: 0,
            supports_thinking: false,
            thinking_type: "unknown".to_string(),
            speed_tok_s: 0.0,
            parameter_size: None,
            family: None,
        };
        let val: serde_json::Value = serde_json::to_value(&info).unwrap();
        let obj = val.as_object().unwrap();
        assert!(
            !obj.contains_key("parameter_size"),
            "None parameter_size should be omitted"
        );
        assert!(!obj.contains_key("family"), "None family should be omitted");
    }

    /// model_info optional fields present when Some.
    #[test]
    fn test_chat_model_info_optional_fields_present() {
        let info = ChatModelInfo {
            model: "qwen3:8b".to_string(),
            kind: ChatModelKind::Chat,
            context_window_source: "registry".to_string(),
            context_window_stale: false,
            context_window: 40960,
            estimated_available_context: 40760,
            max_output_tokens: 4096,
            supports_thinking: false,
            thinking_type: "not_tested".to_string(),
            speed_tok_s: 144.3,
            parameter_size: Some("8.2B".to_string()),
            family: Some("qwen3".to_string()),
        };
        let val: serde_json::Value = serde_json::to_value(&info).unwrap();
        assert_eq!(val["parameter_size"], "8.2B");
        assert_eq!(val["family"], "qwen3");
    }

    // =========================================================================
    // Streaming Chat Contract Tests (Issue #812, #814, #816)
    // =========================================================================

    use matric_core::Error as CoreError;

    /// Collect all frames a stream produces by running the pump to completion
    /// (the bounded channel must be wide enough to never block), then draining.
    async fn run_pump_to_completion(
        chunks: Vec<matric_core::Result<String>>,
        capacity: usize,
        metrics: Arc<ChatStreamMetrics>,
    ) -> Vec<ChatStreamFrame> {
        let (tx, mut rx) = mpsc::channel::<ChatStreamFrame>(capacity);
        let source = futures::stream::iter(chunks);
        pump_chat_stream(
            source,
            tx,
            metrics,
            "test-model:latest".to_string(),
            Duration::from_secs(5),
            "test-session".to_string(),
            ChatStreamStore::disabled(),
        )
        .await;
        let mut frames = Vec::new();
        while let Some(f) = rx.recv().await {
            frames.push(f);
        }
        frames
    }

    /// #814: the metrics snapshot exposes every chat-stream counter, including
    /// the headline `chat_stream_dropped_tokens_total`.
    #[test]
    fn chat_stream_metrics_snapshot_has_all_counters() {
        let metrics = ChatStreamMetrics::default();
        let snap = metrics.snapshot();
        let obj = snap.as_object().unwrap();
        for key in [
            "chat_stream_started_total",
            "chat_stream_completed_total",
            "chat_stream_errored_total",
            "chat_stream_client_disconnect_total",
            "chat_stream_tokens_total",
            "chat_stream_dropped_tokens_total",
        ] {
            assert!(obj.contains_key(key), "snapshot missing {key}");
            assert_eq!(obj[key]["type"], "counter", "{key} should be a counter");
            assert_eq!(obj[key]["value"], 0, "{key} should start at 0");
        }
    }

    /// #814: counters surface their live values in the snapshot.
    #[test]
    fn chat_stream_metrics_snapshot_reflects_increments() {
        let metrics = ChatStreamMetrics::default();
        metrics.streams_started.fetch_add(3, Ordering::Relaxed);
        metrics.dropped_tokens_total.fetch_add(7, Ordering::Relaxed);
        metrics
            .tokens_streamed_total
            .fetch_add(42, Ordering::Relaxed);
        let snap = metrics.snapshot();
        assert_eq!(snap["chat_stream_started_total"]["value"], 3);
        assert_eq!(snap["chat_stream_dropped_tokens_total"]["value"], 7);
        assert_eq!(snap["chat_stream_tokens_total"]["value"], 42);
    }

    /// #816: frame constructors produce the documented SSE shapes.
    #[test]
    fn chat_stream_frame_shapes() {
        let delta = ChatStreamFrame::delta("hello");
        assert_eq!(delta.event, "delta");
        let v: serde_json::Value = serde_json::from_str(&delta.data).unwrap();
        assert_eq!(v["content"], "hello");
        assert_eq!(v["role"], "assistant");
        assert_eq!(v["kind"], "message");

        let done = ChatStreamFrame::done("qwen3:8b");
        assert_eq!(done.event, "done");
        let v: serde_json::Value = serde_json::from_str(&done.data).unwrap();
        assert_eq!(v["finish_reason"], "stop");
        assert_eq!(v["model"], "qwen3:8b");

        let done_with_metadata = ChatStreamFrame::done_with_metadata(
            "qwen3:8b",
            Some(serde_json::json!({"input_tokens": 10, "output_tokens": 4})),
            Some(0.0123),
            Some("final answer"),
        );
        assert_eq!(done_with_metadata.event, "done");
        let v: serde_json::Value = serde_json::from_str(&done_with_metadata.data).unwrap();
        assert_eq!(v["finish_reason"], "stop");
        assert_eq!(v["model"], "qwen3:8b");
        assert_eq!(v["usage"]["input_tokens"], 10);
        assert_eq!(v["usage"]["output_tokens"], 4);
        assert_eq!(v["total_cost_usd"], 0.0123);
        assert_eq!(v["content"], "final answer");

        let err = ChatStreamFrame::error("boom".to_string());
        assert_eq!(err.event, "error");
        let v: serde_json::Value = serde_json::from_str(&err.data).unwrap();
        assert_eq!(v["type"], "https://fortemi.com/problems/provider-failure");
        assert_eq!(v["title"], "Provider Failure");
        assert_eq!(v["status"], 502);
        assert_eq!(v["detail"], "boom");
        assert!(v.get("error").is_none());
        assert!(v.get("code").is_none());

        let generic_err = ChatStreamFrame::generation_failed();
        assert_eq!(generic_err.event, "error");
        let v: serde_json::Value = serde_json::from_str(&generic_err.data).unwrap();
        assert_eq!(v["detail"], CHAT_GENERATION_FAILURE_MESSAGE);
        assert!(v.get("error").is_none());
        assert!(v.get("code").is_none());
    }

    /// #1025: the chat-stream frame contract is an additive agent-chat bridge
    /// schema, not only a linear assistant-token stream.
    #[test]
    fn chat_stream_agent_bridge_frame_shapes() {
        let tool_call = ChatStreamFrame::tool_call(
            "search_notes",
            "call_123",
            serde_json::json!({"query": "bridge schema"}),
        );
        assert_eq!(tool_call.event, "tool_call");
        let v: serde_json::Value = serde_json::from_str(&tool_call.data).unwrap();
        assert_eq!(v["role"], "assistant");
        assert_eq!(v["kind"], "tool_call");
        assert_eq!(v["name"], "search_notes");
        assert_eq!(v["tool_id"], "call_123");
        assert_eq!(v["input"]["query"], "bridge schema");

        let tool_result = ChatStreamFrame::tool_result("call_123", "ok", "2 matches");
        assert_eq!(tool_result.event, "tool_result");
        let v: serde_json::Value = serde_json::from_str(&tool_result.data).unwrap();
        assert_eq!(v["role"], "tool");
        assert_eq!(v["kind"], "tool_result");
        assert_eq!(v["tool_id"], "call_123");
        assert_eq!(v["status"], "ok");
        assert_eq!(v["content"], "2 matches");

        let status = ChatStreamFrame::status("running", "Searching notes");
        assert_eq!(status.event, "status");
        let v: serde_json::Value = serde_json::from_str(&status.data).unwrap();
        assert_eq!(v["role"], "system");
        assert_eq!(v["kind"], "message");
        assert_eq!(v["status"], "running");
        assert_eq!(v["content"], "Searching notes");

        let raw = ChatStreamFrame::raw(r#"{"type":"unparsed"}"#);
        assert_eq!(raw.event, "raw");
        let v: serde_json::Value = serde_json::from_str(&raw.data).unwrap();
        assert_eq!(v["role"], "system");
        assert_eq!(v["kind"], "raw");
        assert_eq!(v["content"], r#"{"type":"unparsed"}"#);
    }

    #[test]
    fn chat_stream_debug_redacts_frame_and_replay_content() {
        let frame =
            ChatStreamFrame::delta("generated delta with sk-stream-secret and patient transcript")
                .with_id("tenant-secret-session-42".to_string());
        let stored = StoredFrame {
            seq: 42,
            event: "delta-secret-event".to_string(),
            data: serde_json::json!({
                "content": "stored replay content with sk-stored-secret",
                "url": "https://provider.example/replay?token=secret"
            })
            .to_string(),
        };

        let rendered = format!("{frame:?}{stored:?}");

        assert!(rendered.contains("data_len"));
        assert!(rendered.contains("data_class"));
        assert!(rendered.contains("id_len"));
        assert!(rendered.contains("event_len"));
        for forbidden in [
            "generated delta",
            "sk-stream-secret",
            "patient transcript",
            "tenant-secret-session",
            "delta-secret-event",
            "stored replay content",
            "sk-stored-secret",
            "provider.example",
            "token=secret",
        ] {
            assert!(
                !rendered.contains(forbidden),
                "chat stream Debug leaked {forbidden}: {rendered}"
            );
        }
    }

    /// #816: a clean stream emits one `delta` per non-empty chunk followed by a
    /// terminal `done`, and accounts every delivered token.
    #[tokio::test]
    async fn pump_emits_deltas_then_done() {
        let metrics = Arc::new(ChatStreamMetrics::default());
        let frames = run_pump_to_completion(
            vec![
                Ok("Hel".to_string()),
                Ok("lo".to_string()),
                Ok("!".to_string()),
            ],
            16,
            metrics.clone(),
        )
        .await;

        assert_eq!(frames.len(), 4, "3 deltas + 1 done");
        assert_eq!(frames[0].event, "delta");
        assert_eq!(frames[1].event, "delta");
        assert_eq!(frames[2].event, "delta");
        assert_eq!(frames[3].event, "done", "last frame must be the terminator");

        let reassembled: String = frames
            .iter()
            .filter(|f| f.event == "delta")
            .map(|f| {
                serde_json::from_str::<serde_json::Value>(&f.data).unwrap()["content"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect();
        assert_eq!(reassembled, "Hello!");

        assert_eq!(metrics.streams_completed.load(Ordering::Relaxed), 1);
        assert_eq!(metrics.streams_errored.load(Ordering::Relaxed), 0);
        assert_eq!(metrics.tokens_streamed_total.load(Ordering::Relaxed), 3);
        assert_eq!(metrics.dropped_tokens_total.load(Ordering::Relaxed), 0);
    }

    /// #816: empty content chunks (e.g. keep-alive lines) are not emitted.
    #[tokio::test]
    async fn pump_skips_empty_chunks() {
        let metrics = Arc::new(ChatStreamMetrics::default());
        let frames = run_pump_to_completion(
            vec![Ok("a".to_string()), Ok(String::new()), Ok("b".to_string())],
            16,
            metrics.clone(),
        )
        .await;

        let deltas = frames.iter().filter(|f| f.event == "delta").count();
        assert_eq!(deltas, 2, "empty chunk must be skipped");
        assert_eq!(metrics.tokens_streamed_total.load(Ordering::Relaxed), 2);
    }

    /// #816: a mid-stream generation error emits an `error` frame, terminates
    /// the stream, and increments the error counter.
    #[tokio::test]
    async fn pump_emits_error_frame_on_chunk_error() {
        let metrics = Arc::new(ChatStreamMetrics::default());
        let frames = run_pump_to_completion(
            vec![
                Ok("partial".to_string()),
                Err(CoreError::Inference("upstream exploded".to_string())),
                // Anything after the error must never be emitted.
                Ok("never".to_string()),
            ],
            16,
            metrics.clone(),
        )
        .await;

        assert_eq!(frames.len(), 2, "1 delta + 1 error, nothing after");
        assert_eq!(frames[0].event, "delta");
        assert_eq!(frames[1].event, "error");
        let v: serde_json::Value = serde_json::from_str(&frames[1].data).unwrap();
        assert_eq!(v["type"], "https://fortemi.com/problems/provider-failure");
        assert_eq!(v["status"], 502);
        assert_eq!(v["detail"], CHAT_GENERATION_FAILURE_MESSAGE);
        assert!(v.get("error").is_none());
        assert!(v.get("code").is_none());
        assert!(!frames[1].data.contains("upstream exploded"));

        assert_eq!(metrics.streams_errored.load(Ordering::Relaxed), 1);
        assert_eq!(metrics.streams_completed.load(Ordering::Relaxed), 0);
        assert_eq!(metrics.tokens_streamed_total.load(Ordering::Relaxed), 1);
    }

    /// #814/#816: when the client disconnects mid-stream (receiver dropped),
    /// undelivered tokens are counted as dropped and the disconnect is recorded.
    #[tokio::test]
    async fn pump_counts_dropped_tokens_on_client_disconnect() {
        let metrics = Arc::new(ChatStreamMetrics::default());
        let (tx, rx) = mpsc::channel::<ChatStreamFrame>(16);
        drop(rx); // client gone before any token is delivered

        let source = futures::stream::iter(vec![
            Ok("a".to_string()),
            Ok("b".to_string()),
            Ok("c".to_string()),
        ]);
        pump_chat_stream(
            source,
            tx,
            metrics.clone(),
            "test-model:latest".to_string(),
            Duration::from_secs(5),
            "test-session".to_string(),
            ChatStreamStore::disabled(),
        )
        .await;

        assert_eq!(metrics.client_disconnects.load(Ordering::Relaxed), 1);
        assert_eq!(metrics.dropped_tokens_total.load(Ordering::Relaxed), 1);
        assert_eq!(metrics.tokens_streamed_total.load(Ordering::Relaxed), 0);
        assert_eq!(metrics.streams_completed.load(Ordering::Relaxed), 0);
    }

    /// #814/#816: when a client stops draining the SSE buffer, the pump sheds
    /// the stalled token after the send window rather than blocking forever.
    #[tokio::test]
    async fn pump_counts_dropped_tokens_on_backpressure() {
        let metrics = Arc::new(ChatStreamMetrics::default());
        // Capacity 1, never drained: the first token buffers, the second stalls
        // and is shed after the (tiny) send window elapses.
        let (tx, _rx) = mpsc::channel::<ChatStreamFrame>(1);
        let source = futures::stream::iter(vec![
            Ok("first".to_string()),
            Ok("second".to_string()),
            Ok("third".to_string()),
        ]);
        pump_chat_stream(
            source,
            tx,
            metrics.clone(),
            "test-model:latest".to_string(),
            Duration::from_millis(50),
            "test-session".to_string(),
            ChatStreamStore::disabled(),
        )
        .await;

        assert_eq!(metrics.tokens_streamed_total.load(Ordering::Relaxed), 1);
        assert_eq!(metrics.dropped_tokens_total.load(Ordering::Relaxed), 1);
        assert_eq!(metrics.client_disconnects.load(Ordering::Relaxed), 1);
        assert_eq!(metrics.streams_completed.load(Ordering::Relaxed), 0);
        // _rx kept alive to scope end so the channel stays "full" rather than closed.
        drop(_rx);
    }

    /// #815: every emitted frame carries a sequential `{session}-{seq}` SSE id so
    /// a reconnecting client's `Last-Event-ID` resolves to a cursor.
    #[tokio::test]
    async fn pump_assigns_sequential_event_ids() {
        let metrics = Arc::new(ChatStreamMetrics::default());
        let frames =
            run_pump_to_completion(vec![Ok("a".to_string()), Ok("b".to_string())], 16, metrics)
                .await;
        // 2 deltas + done, ids 1..=3 under the helper's "test-session".
        let ids: Vec<Option<String>> = frames.iter().map(|f| f.id.clone()).collect();
        assert_eq!(
            ids,
            vec![
                Some("test-session-1".to_string()),
                Some("test-session-2".to_string()),
                Some("test-session-3".to_string()),
            ]
        );
    }

    /// #815: a buffered frame replays with its original event/data and a re-built
    /// `{session}-{seq}` id.
    #[test]
    fn from_stored_reattaches_event_id() {
        let sf = StoredFrame {
            seq: 5,
            event: "delta".to_string(),
            data: r#"{"content":"hi"}"#.to_string(),
        };
        let frame = ChatStreamFrame::from_stored(&sf, "sess-uuid");
        assert_eq!(frame.event, "delta");
        assert_eq!(frame.data, r#"{"content":"hi"}"#);
        assert_eq!(frame.id.as_deref(), Some("sess-uuid-5"));

        for event in ["tool_call", "tool_result", "status", "raw", "done", "error"] {
            let sf = StoredFrame {
                seq: 6,
                event: event.to_string(),
                data: "{}".to_string(),
            };
            assert_eq!(
                ChatStreamFrame::from_stored(&sf, "sess-uuid").event,
                event,
                "stored {event} frames should replay with their original event name"
            );
        }

        // Unknown stored event names degrade to "delta" rather than panicking.
        let weird = StoredFrame {
            seq: 1,
            event: "bogus".to_string(),
            data: "{}".to_string(),
        };
        assert_eq!(ChatStreamFrame::from_stored(&weird, "s").event, "delta");
    }

    /// #815: replaying a buffer that ends with a terminal frame yields exactly the
    /// post-cursor frames — no synthetic interruption appended.
    #[test]
    fn build_resume_frames_completed_buffer_replays_verbatim() {
        let frames = vec![
            StoredFrame {
                seq: 3,
                event: "delta".into(),
                data: r#"{"content":"lo"}"#.into(),
            },
            StoredFrame {
                seq: 4,
                event: "done".into(),
                data: r#"{"finish_reason":"stop","model":"m"}"#.into(),
            },
        ];
        let out = build_resume_frames(&frames, "S");
        assert_eq!(
            out.len(),
            2,
            "no interruption appended for a complete buffer"
        );
        assert_eq!(out[0].id.as_deref(), Some("S-3"));
        assert_eq!(out[1].event, "done");
        assert_eq!(out[1].id.as_deref(), Some("S-4"));
    }

    /// #815: replaying a buffer with no terminal frame (generation was interrupted
    /// or the session expired) appends a terminal STREAM_INTERRUPTED error so the
    /// client stops waiting and resends.
    #[test]
    fn build_resume_frames_interrupted_buffer_appends_terminator() {
        let frames = vec![StoredFrame {
            seq: 2,
            event: "delta".into(),
            data: r#"{"content":"par"}"#.into(),
        }];
        let out = build_resume_frames(&frames, "S");
        assert_eq!(out.len(), 2, "delta replay + synthetic interruption");
        assert_eq!(out[0].event, "delta");
        assert_eq!(out[1].event, "error");
        let v: serde_json::Value = serde_json::from_str(&out[1].data).unwrap();
        assert_eq!(v["code"], "STREAM_INTERRUPTED");
        assert!(
            out[1].id.is_none(),
            "synthetic terminator has no buffered id"
        );

        // An empty buffer (unknown / expired session) is purely the terminator.
        let empty = build_resume_frames(&[], "S");
        assert_eq!(empty.len(), 1);
        assert_eq!(empty[0].event, "error");
        let v: serde_json::Value = serde_json::from_str(&empty[0].data).unwrap();
        assert_eq!(v["code"], "STREAM_INTERRUPTED");
    }

    // =========================================================================
    // Async resource discipline: leak / dangling-reference guards
    //
    // The streaming path holds an owned GPU permit, an `Arc<ChatStreamMetrics>`,
    // and an `mpsc` sender across a spawned task. A clone the pump forgets to
    // drop is a metrics/permit leak; a sender the pump forgets to drop holds the
    // SSE channel open forever (the client hangs, the connection fd leaks). These
    // tests pin the release discipline at the pump boundary.
    // =========================================================================

    /// The pump must consume the `Arc<ChatStreamMetrics>` it is handed and drop
    /// it on return — it must not stash a clone in a lingering task or closure.
    /// `strong_count` returning to its pre-call value proves no leaked reference.
    #[tokio::test]
    async fn pump_does_not_leak_metrics_arc() {
        let metrics = Arc::new(ChatStreamMetrics::default());
        let before = Arc::strong_count(&metrics);
        // The clone is moved into the pump; a correct pump drops it on return.
        let _frames = run_pump_to_completion(
            vec![Ok("a".to_string()), Ok("b".to_string())],
            16,
            metrics.clone(),
        )
        .await;
        assert_eq!(
            Arc::strong_count(&metrics),
            before,
            "pump leaked a metrics Arc clone — async resource not released"
        );
    }

    /// On completion the pump must drop its `mpsc::Sender` so the SSE channel
    /// closes and the client's stream ends. A dangling sender would keep the
    /// channel open and hang the receiver; the bounded `timeout` converts any
    /// such regression into a fast failure instead of a hung test.
    #[tokio::test]
    async fn pump_closes_channel_on_completion_no_dangling_sender() {
        let metrics = Arc::new(ChatStreamMetrics::default());
        let (tx, mut rx) = mpsc::channel::<ChatStreamFrame>(16);
        let source = futures::stream::iter(vec![Ok("x".to_string())]);
        // `tx` is moved into the pump; on return it must be dropped.
        pump_chat_stream(
            source,
            tx,
            metrics,
            "test-model:latest".to_string(),
            Duration::from_secs(5),
            "test-session".to_string(),
            ChatStreamStore::disabled(),
        )
        .await;

        let drain = async {
            let mut saw_done = false;
            while let Some(frame) = rx.recv().await {
                if frame.event == "done" {
                    saw_done = true;
                }
            }
            (saw_done, rx)
        };
        let (saw_done, mut rx) = tokio::time::timeout(Duration::from_secs(2), drain)
            .await
            .expect("draining hung — the pump left a dangling sender (resource leak)");

        assert!(saw_done, "stream should have emitted a terminal done frame");
        assert!(
            rx.recv().await.is_none(),
            "channel must be closed once the pump returns"
        );
    }

    /// Stream DTOs own their data (`String` / `&'static str`) with no `Rc`/`Arc`,
    /// so reference cycles are impossible by construction. A `to_stored` →
    /// `from_stored` round-trip preserves the wire content and yields a frame
    /// whose data is independent of the sources: dropping the originals leaves
    /// the restored frame fully valid (no shared or dangling ownership).
    #[test]
    fn stored_frame_roundtrip_is_value_independent() {
        let original = ChatStreamFrame::delta("payload");
        let stored = original.to_stored(7);
        let restored = ChatStreamFrame::from_stored(&stored, "sess");

        assert_eq!(restored.event, "delta");
        assert_eq!(restored.data, original.data);
        assert_eq!(restored.id.as_deref(), Some("sess-7"));

        // Drop both sources; the restored frame must remain wholly intact.
        drop(original);
        drop(stored);
        let v: serde_json::Value = serde_json::from_str(&restored.data).unwrap();
        assert_eq!(v["content"], "payload");
        assert_eq!(v["role"], "assistant");
        assert_eq!(v["kind"], "message");
        assert_eq!(restored.event, "delta");
    }
}

#[cfg(test)]
#[path = "chat_endpoint_tests.rs"]
mod chat_endpoint_tests;
