//! Context-window resolution for chat (generation) models (#1347).
//!
//! The static [`crate::profiles::ModelRegistry`] only knows a fixed set of
//! exact model names. A configured chat model that is absent from it (a
//! self-hosted GGUF alias, an OpenAI-compatible proxy model) used to be
//! reported with `context_window: 0`, which clients read as "embedding model".
//!
//! This module resolves a positive window for every generation model, in
//! strict precedence order:
//!
//! 1. explicit operator override ([`ENV_CHAT_CONTEXT_WINDOWS`]);
//! 2. provider-reported **runtime** context from the OpenAI-compatible
//!    `GET {base}/models` response (`context_length`, `context_window`,
//!    `max_model_len`, `meta.n_ctx`) or Ollama `/api/tags` details
//!    (`context_length`, `context_window`);
//! 3. the static registry (`ModelProfile::native_context`);
//! 4. a provider-reported **training** maximum (`meta.n_ctx_train`), used only
//!    as an *estimate* (see below);
//! 5. a conservative default ([`DEFAULT_CHAT_CONTEXT_WINDOW`], overridable with
//!    [`ENV_CHAT_DEFAULT_CONTEXT_WINDOW`]).
//!
//! A training maximum is the largest context the weights were trained for, not
//! the context a server was launched with (`llama-server -c`), which is often
//! far smaller. It is therefore never reported as confirmed capacity: the
//! estimate is capped at the configured default window and carries the
//! distinct source `provider_training_estimate`. Exact budgeting requires a
//! runtime value from the provider or an operator override.
//!
//! Embedding models never receive the generation default; they stay at `0`
//! unless an explicit source supplies a value.

use std::collections::HashMap;
use std::time::Duration;

use crate::provider::chat::ollama_model_key;
use serde::Serialize;
use tracing::warn;

/// Per-model context-window overrides: comma-separated `model=tokens` pairs.
///
/// Keys may be provider-qualified (`llamacpp:gpt-6.1-sol=200000`) or bare
/// (`gpt-6.1-sol=200000`). A provider-qualified key wins over a bare key.
pub const ENV_CHAT_CONTEXT_WINDOWS: &str = "MATRIC_CHAT_CONTEXT_WINDOWS";

/// Fallback context window (tokens) for generation models that no other source
/// describes. Must parse to a positive integer, otherwise it is ignored.
pub const ENV_CHAT_DEFAULT_CONTEXT_WINDOW: &str = "MATRIC_CHAT_DEFAULT_CONTEXT_WINDOW";

/// Conservative default context window for generation models with no explicit,
/// provider-reported or registry value.
///
/// 8192 tokens is the smallest window shipped by any model in the static
/// registry and is typical of small current chat models. It is a heuristic,
/// not a guarantee: a server launched with a smaller context than this can
/// still overrun it, so operators who know the real value should set
/// [`ENV_CHAT_CONTEXT_WINDOWS`]. It is deliberately an under-estimate for
/// most models: a wrong-small value only trims history, a wrong-large one
/// causes provider errors.
pub const DEFAULT_CHAT_CONTEXT_WINDOW: usize = 8192;

/// Timeout for the provider `/models` metadata call.
pub const PROVIDER_MODELS_TIMEOUT: Duration = Duration::from_secs(5);

/// Upper bound on the decoded `/models` response body (bytes).
pub const MAX_MODELS_BODY_BYTES: usize = 4 * 1024 * 1024;

/// Upper bound on the number of entries in a `/models` response.
pub const MAX_MODELS_ENTRIES: usize = 4096;

/// Upper bound on the length (bytes) of one model id in a `/models` response.
pub const MAX_MODEL_ID_BYTES: usize = 512;

/// Resource limits applied to one provider `/models` response.
///
/// The request deadline bounds I/O time only; these bound memory and parse
/// work. A violation is a metadata failure and callers fall back to the
/// resolver tiers below the provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelListLimits {
    /// Maximum decoded body size in bytes, enforced while streaming.
    pub max_body_bytes: usize,
    /// Maximum number of entries in `data`.
    pub max_entries: usize,
    /// Maximum byte length of one entry id.
    pub max_id_bytes: usize,
}

impl Default for ModelListLimits {
    fn default() -> Self {
        Self {
            max_body_bytes: MAX_MODELS_BODY_BYTES,
            max_entries: MAX_MODELS_ENTRIES,
            max_id_bytes: MAX_MODEL_ID_BYTES,
        }
    }
}

/// Where a resolved context window came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextWindowSource {
    /// Explicit operator configuration.
    Config,
    /// Runtime context reported by the provider's model-list response.
    Provider,
    /// Static model profile registry.
    Registry,
    /// Estimate derived from a provider-reported training maximum only
    /// (`meta.n_ctx_train`); the runtime context may be smaller.
    ProviderTrainingEstimate,
    /// Documented conservative default.
    Default,
    /// No source applied (embedding models only).
    Unknown,
}

impl ContextWindowSource {
    /// Stable wire label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Config => "config",
            Self::Provider => "provider",
            Self::Registry => "registry",
            Self::ProviderTrainingEstimate => "provider_training_estimate",
            Self::Default => "default",
            Self::Unknown => "unknown",
        }
    }
}

/// A resolved context window and its provenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedContextWindow {
    /// Tokens. Always `> 0` for generation models.
    pub tokens: usize,
    /// Which precedence tier supplied the value.
    pub source: ContextWindowSource,
}

/// Operator-supplied context-window configuration.
#[derive(Debug, Clone, Default)]
pub struct ContextWindowConfig {
    overrides: HashMap<String, usize>,
    default_window: Option<usize>,
}

impl ContextWindowConfig {
    /// Read [`ENV_CHAT_CONTEXT_WINDOWS`] and [`ENV_CHAT_DEFAULT_CONTEXT_WINDOW`].
    pub fn from_env() -> Self {
        Self::parse(
            std::env::var(ENV_CHAT_CONTEXT_WINDOWS).ok().as_deref(),
            std::env::var(ENV_CHAT_DEFAULT_CONTEXT_WINDOW)
                .ok()
                .as_deref(),
        )
    }

    /// Parse the override list and default. Malformed entries are skipped and
    /// counted in a warning (values are never logged).
    pub fn parse(overrides: Option<&str>, default_window: Option<&str>) -> Self {
        let mut map = HashMap::new();
        let mut skipped = 0usize;
        for entry in overrides.unwrap_or("").split(',') {
            let entry = entry.trim();
            if entry.is_empty() {
                continue;
            }
            match entry.rsplit_once('=') {
                Some((key, value)) => {
                    let key = key.trim();
                    match value.trim().parse::<usize>() {
                        Ok(tokens) if tokens > 0 && !key.is_empty() => {
                            map.insert(key.to_string(), tokens);
                        }
                        _ => skipped += 1,
                    }
                }
                None => skipped += 1,
            }
        }
        if skipped > 0 {
            warn!(
                skipped_entries = skipped,
                "Ignoring malformed chat context-window override entries"
            );
        }

        let default_window = match default_window.map(str::trim).filter(|v| !v.is_empty()) {
            Some(raw) => match raw.parse::<usize>() {
                Ok(tokens) if tokens > 0 => Some(tokens),
                _ => {
                    warn!("Ignoring invalid chat default context-window value");
                    None
                }
            },
            None => None,
        };

        Self {
            overrides: map,
            default_window,
        }
    }

    /// Look up an explicit override for `model` on `provider`.
    pub fn override_for(&self, provider: &str, model: &str) -> Option<usize> {
        if self.overrides.is_empty() {
            return None;
        }
        let qualified = |name: &str| self.overrides.get(&format!("{provider}:{name}"));
        if let Some(&tokens) = qualified(model) {
            return Some(tokens);
        }

        let tagged;
        let alias = if provider == "ollama" {
            let base = ollama_model_key(model);
            if base != model {
                Some(base)
            } else {
                tagged = format!("{model}:latest");
                (ollama_model_key(&tagged) == model).then_some(tagged.as_str())
            }
        } else {
            None
        };

        alias
            .and_then(qualified)
            .or_else(|| self.overrides.get(model))
            .or_else(|| alias.and_then(|name| self.overrides.get(name)))
            .copied()
    }

    /// The fallback window for generation models.
    pub fn default_window(&self) -> usize {
        self.default_window.unwrap_or(DEFAULT_CHAT_CONTEXT_WINDOW)
    }

    /// Resolve the window for one model.
    ///
    /// `provider_reported` and `registry_native` are the values already
    /// obtained by the caller (either may be absent or `0`, which counts as
    /// absent). `generation` selects whether the default applies.
    pub fn resolve(
        &self,
        provider: &str,
        model: &str,
        provider_reported: ProviderContextReport,
        registry_native: Option<usize>,
        generation: bool,
    ) -> ResolvedContextWindow {
        let positive = |v: Option<usize>| v.filter(|t| *t > 0);
        if let Some(tokens) = self.override_for(provider, model) {
            return ResolvedContextWindow {
                tokens,
                source: ContextWindowSource::Config,
            };
        }
        if let Some(tokens) = positive(provider_reported.runtime) {
            return ResolvedContextWindow {
                tokens,
                source: ContextWindowSource::Provider,
            };
        }
        if let Some(tokens) = positive(registry_native) {
            return ResolvedContextWindow {
                tokens,
                source: ContextWindowSource::Registry,
            };
        }
        if generation {
            if let Some(training) = positive(provider_reported.training) {
                return ResolvedContextWindow {
                    tokens: training.min(self.default_window()),
                    source: ContextWindowSource::ProviderTrainingEstimate,
                };
            }
            ResolvedContextWindow {
                tokens: self.default_window(),
                source: ContextWindowSource::Default,
            }
        } else {
            ResolvedContextWindow {
                tokens: 0,
                source: ContextWindowSource::Unknown,
            }
        }
    }
}

/// Context information a provider reported for one model.
///
/// The two fields are deliberately distinct: `runtime` is the context the
/// serving process accepts; `training` is only the maximum the weights were
/// trained for and may exceed what the server was launched with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProviderContextReport {
    /// Positive runtime context in tokens, if reported.
    pub runtime: Option<usize>,
    /// Positive training-time maximum in tokens, if reported.
    pub training: Option<usize>,
}

impl ProviderContextReport {
    /// A report carrying only a runtime value.
    pub const fn runtime(tokens: usize) -> Self {
        Self {
            runtime: Some(tokens),
            training: None,
        }
    }

    /// A report carrying only a training maximum.
    pub const fn training(tokens: usize) -> Self {
        Self {
            runtime: None,
            training: Some(tokens),
        }
    }
}

/// One entry of an OpenAI-compatible `/models` response.
#[derive(Clone, PartialEq, Eq)]
pub struct ProviderModelEntry {
    /// Model id as the provider names it.
    pub id: String,
    /// Context the provider reported, if any.
    pub context: ProviderContextReport,
}

impl std::fmt::Debug for ProviderModelEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderModelEntry")
            .field("id_len", &self.id.chars().count())
            .field("context", &self.context)
            .finish()
    }
}

pub(crate) fn positive_usize(value: &serde_json::Value) -> Option<usize> {
    value
        .as_u64()
        .filter(|v| *v > 0)
        .and_then(|v| usize::try_from(v).ok())
}

/// Extract the reported context from one `/models` entry.
///
/// Runtime fields (the first positive valid value wins):
/// - OpenRouter / LiteLLM-style proxies: `context_length`, `context_window`
/// - vLLM: `max_model_len`
/// - llama.cpp `llama-server`: `meta.n_ctx` where exposed
///
/// Training field: llama.cpp `meta.n_ctx_train`, an upper bound on the runtime
/// `-c` value and not a capacity claim.
fn entry_context(entry: &serde_json::Value) -> ProviderContextReport {
    let mut report = ProviderContextReport::default();
    for key in ["context_length", "context_window", "max_model_len"] {
        if let Some(tokens) = entry.get(key).and_then(positive_usize) {
            report.runtime = Some(tokens);
            break;
        }
    }
    if let Some(meta) = entry.get("meta") {
        if report.runtime.is_none() {
            report.runtime = meta.get("n_ctx").and_then(positive_usize);
        }
        report.training = meta.get("n_ctx_train").and_then(positive_usize);
    }
    report
}

/// Parse an OpenAI-compatible `GET /models` body (`{"data":[{"id":...}]}`)
/// under `limits`.
///
/// Returns `None` when the entry count or an id length exceeds the limits;
/// a missing or non-array `data` yields an empty list.
pub fn parse_openai_models_bounded(
    body: &serde_json::Value,
    limits: &ModelListLimits,
) -> Option<Vec<ProviderModelEntry>> {
    let Some(items) = body.get("data").and_then(|d| d.as_array()) else {
        return Some(Vec::new());
    };
    if items.len() > limits.max_entries {
        return None;
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        if id.len() > limits.max_id_bytes {
            return None;
        }
        out.push(ProviderModelEntry {
            context: entry_context(item),
            id: id.to_string(),
        });
    }
    Some(out)
}

/// Parse an OpenAI-compatible `GET /models` body with the default limits.
/// A limit violation yields an empty list.
pub fn parse_openai_models(body: &serde_json::Value) -> Vec<ProviderModelEntry> {
    parse_openai_models_bounded(body, &ModelListLimits::default()).unwrap_or_default()
}

/// Call `GET {base_url}/models` on an OpenAI-compatible provider with the
/// default [`ModelListLimits`].
///
/// See [`fetch_openai_compatible_models_with_limits`].
pub async fn fetch_openai_compatible_models(
    client: &reqwest::Client,
    base_url: &str,
    api_key: Option<&str>,
) -> Option<Vec<ProviderModelEntry>> {
    fetch_openai_compatible_models_with_limits(
        client,
        base_url,
        api_key,
        &ModelListLimits::default(),
    )
    .await
}

/// Why a capped body read stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyReadError {
    /// The body exceeded the byte cap.
    TooLarge,
    /// The transport failed while reading the body.
    Unreadable,
}

/// Read a response body, streaming, and stop as soon as it would exceed
/// `max_bytes`. Enforced per chunk so a missing or false `Content-Length`
/// cannot defeat the cap; shared by the `/models` and Ollama discovery paths.
pub(crate) async fn read_capped_body(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, BodyReadError> {
    let mut body: Vec<u8> = Vec::new();
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                if body.len().saturating_add(chunk.len()) > max_bytes {
                    return Err(BodyReadError::TooLarge);
                }
                body.extend_from_slice(&chunk);
            }
            Ok(None) => return Ok(body),
            Err(_) => return Err(BodyReadError::Unreadable),
        }
    }
}

/// Call `GET {base_url}/models` on an OpenAI-compatible provider.
///
/// `base_url` is the provider base URL exactly as registered (the same value
/// the generation backend prefixes onto `/chat/completions` and `/models`).
/// The caller supplies the HTTP client; production callers pass a client built
/// from an [`crate::destination_policy::ApprovedDestination`].
///
/// Returns `None` on any transport, status, size or parse failure; metadata is
/// best-effort and must never fail the caller. An oversized `Content-Length`
/// is rejected before the body is read, and the byte cap is enforced while
/// streaming so a missing or false length header cannot defeat it. The API key
/// is only sent as a bearer header and never logged.
pub async fn fetch_openai_compatible_models_with_limits(
    client: &reqwest::Client,
    base_url: &str,
    api_key: Option<&str>,
    limits: &ModelListLimits,
) -> Option<Vec<ProviderModelEntry>> {
    let url = format!("{}/models", base_url.trim_end_matches('/'));
    let mut req = client.get(&url).timeout(PROVIDER_MODELS_TIMEOUT);
    if let Some(key) = api_key {
        req = req.header("Authorization", format!("Bearer {key}"));
    }
    let resp = match req.send().await {
        Ok(resp) => resp,
        Err(e) => {
            warn!(
                error_len = e.to_string().chars().count(),
                "Provider model-list request failed"
            );
            return None;
        }
    };
    if !resp.status().is_success() {
        warn!(
            status = resp.status().as_u16(),
            "Provider model-list request returned a non-success status"
        );
        return None;
    }
    if resp
        .content_length()
        .is_some_and(|len| len > limits.max_body_bytes as u64)
    {
        warn!("Provider model-list response exceeds the size limit");
        return None;
    }
    let body = match read_capped_body(resp, limits.max_body_bytes).await {
        Ok(body) => body,
        Err(BodyReadError::TooLarge) => {
            warn!("Provider model-list response exceeded the size limit while streaming");
            return None;
        }
        Err(BodyReadError::Unreadable) => {
            warn!("Provider model-list response body could not be read");
            return None;
        }
    };
    let value = match serde_json::from_slice::<serde_json::Value>(&body) {
        Ok(value) => value,
        Err(_) => {
            warn!("Provider model-list response was not valid JSON");
            return None;
        }
    };
    let parsed = parse_openai_models_bounded(&value, limits);
    if parsed.is_none() {
        warn!("Provider model-list response exceeded the entry limits");
    }
    parsed
}

/// Whether a model name indicates an embedding-only model.
///
/// This is a *fallback heuristic* for models with no explicit capability or
/// configuration role (see [`ModelRole`]). The match is case-insensitive and
/// token-based: the name is split on anything that is not alphanumeric, and a
/// token matches when it contains `embed` or starts with `nomic`, `mxbai` or
/// `bge`. Substrings inside a larger word (`cabbage`) do not match.
///
/// Single source of truth shared by `DiscoveredModel::is_likely_embedding` and
/// the chat model listing, so the `kind` field and the list filter agree.
pub fn is_likely_embedding_name(name: &str) -> bool {
    name.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|token| {
            token.contains("embed")
                || token.starts_with("nomic")
                || token.starts_with("mxbai")
                || token.starts_with("bge")
        })
}

/// Explicit knowledge about what a model is for.
///
/// Names are a weak signal: `team-embed-assistant` can be a chat model and a
/// model called `my-model` can be an embedder. When the operator configured a
/// model as a provider's *generation* model, or the provider/catalog states a
/// capability, that is authoritative and the name heuristic is not consulted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelRole {
    /// Known to be a generation (chat) model: configured as a provider's
    /// generation model, or a catalog capability says so.
    Generation,
    /// Known to be embedding-only (explicit capability).
    Embedding,
    /// Nothing explicit; fall back to [`is_likely_embedding_name`].
    Unspecified,
}

/// Whether a model is embedding-only, preferring the explicit `role`.
pub fn is_embedding_only(role: ModelRole, name: &str) -> bool {
    match role {
        ModelRole::Generation => false,
        ModelRole::Embedding => true,
        ModelRole::Unspecified => is_likely_embedding_name(name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn config_parse_accepts_pairs_and_skips_malformed() {
        let cfg = ContextWindowConfig::parse(
            Some("a=1000, llamacpp:b:latest=2000 ,bad,c=0,d=x,=5"),
            None,
        );
        assert_eq!(cfg.override_for("openai", "a"), Some(1000));
        assert_eq!(cfg.override_for("llamacpp", "b:latest"), Some(2000));
        assert_eq!(cfg.override_for("openai", "b:latest"), None);
        assert_eq!(cfg.override_for("openai", "c"), None);
        assert_eq!(cfg.override_for("openai", "d"), None);
    }

    #[test]
    fn ollama_overrides_cover_both_latest_spellings_only() {
        for key in [
            "ollama:local",
            "ollama:local:latest",
            "local",
            "local:latest",
        ] {
            let cfg = ContextWindowConfig::parse(Some(&format!("{key}=4096")), None);
            assert_eq!(cfg.override_for("ollama", "local"), Some(4096));
            assert_eq!(cfg.override_for("ollama", "local:latest"), Some(4096));
            assert_eq!(cfg.override_for("ollama", "local:8b"), None);
        }
        let cfg = ContextWindowConfig::parse(Some("local=4096,ollama:local:8b=8192"), None);
        assert_eq!(cfg.override_for("openai", "local:latest"), None);
        assert_eq!(cfg.override_for("ollama", "local:8b"), Some(8192));
        assert_eq!(cfg.override_for("ollama", "local:8b:latest"), None);
    }

    #[test]
    fn ollama_exact_overrides_beat_latest_aliases() {
        let cfg =
            ContextWindowConfig::parse(Some("ollama:local=4096,ollama:local:latest=8192"), None);
        assert_eq!(cfg.override_for("ollama", "local"), Some(4096));
        assert_eq!(cfg.override_for("ollama", "local:latest"), Some(8192));
    }

    #[test]
    fn ollama_qualified_alias_beats_bare_exact_model() {
        let cfg = ContextWindowConfig::parse(Some("ollama:local=4096,local:latest=8192"), None);
        assert_eq!(cfg.override_for("ollama", "local:latest"), Some(4096));

        let cfg = ContextWindowConfig::parse(Some("ollama:local:latest=4096,local=8192"), None);
        assert_eq!(cfg.override_for("ollama", "local"), Some(4096));
    }

    #[test]
    fn qualified_override_beats_bare() {
        let cfg = ContextWindowConfig::parse(Some("m=100,llamacpp:m=200"), None);
        assert_eq!(cfg.override_for("llamacpp", "m"), Some(200));
        assert_eq!(cfg.override_for("openai", "m"), Some(100));
    }

    #[test]
    fn default_window_is_documented_default_unless_configured() {
        assert_eq!(
            ContextWindowConfig::default().default_window(),
            DEFAULT_CHAT_CONTEXT_WINDOW
        );
        assert_eq!(
            ContextWindowConfig::parse(None, Some("16384")).default_window(),
            16384
        );
        assert_eq!(
            ContextWindowConfig::parse(None, Some("0")).default_window(),
            DEFAULT_CHAT_CONTEXT_WINDOW
        );
        assert_eq!(
            ContextWindowConfig::parse(None, Some("nope")).default_window(),
            DEFAULT_CHAT_CONTEXT_WINDOW
        );
    }

    #[test]
    fn resolve_precedence_config_provider_registry_default() {
        let cfg = ContextWindowConfig::parse(Some("m=111"), None);
        let r = cfg.resolve(
            "llamacpp",
            "m",
            ProviderContextReport::runtime(222),
            Some(333),
            true,
        );
        assert_eq!((r.tokens, r.source), (111, ContextWindowSource::Config));

        let cfg = ContextWindowConfig::default();
        let r = cfg.resolve(
            "llamacpp",
            "m",
            ProviderContextReport::runtime(222),
            Some(333),
            true,
        );
        assert_eq!((r.tokens, r.source), (222, ContextWindowSource::Provider));

        let r = cfg.resolve(
            "llamacpp",
            "m",
            ProviderContextReport::default(),
            Some(333),
            true,
        );
        assert_eq!((r.tokens, r.source), (333, ContextWindowSource::Registry));

        let r = cfg.resolve(
            "llamacpp",
            "m",
            ProviderContextReport::runtime(0),
            Some(0),
            true,
        );
        assert_eq!(
            (r.tokens, r.source),
            (DEFAULT_CHAT_CONTEXT_WINDOW, ContextWindowSource::Default)
        );
    }

    #[test]
    fn resolve_never_zero_for_generation_but_zero_for_embedding() {
        let cfg = ContextWindowConfig::default();
        let none = ProviderContextReport::default();
        assert!(cfg.resolve("p", "m", none, None, true).tokens > 0);
        let r = cfg.resolve("p", "m", none, None, false);
        assert_eq!((r.tokens, r.source), (0, ContextWindowSource::Unknown));
    }

    #[test]
    fn parse_models_reads_each_server_dialect() {
        let body = json!({"data": [
            {"id": "or", "context_length": 200000},
            {"id": "vllm", "max_model_len": 32768},
            {"id": "llama", "meta": {"n_ctx_train": 131072, "n_vocab": 1}},
            {"id": "llama-rt", "meta": {"n_ctx": 4096, "n_ctx_train": 131072}},
            {"id": "proxy", "context_window": 400000},
            {"id": "bare"},
            {"id": "zero", "context_length": 0},
            {"id": "neg", "context_length": -5},
            {"id": "frac", "context_length": 1024.5},
            {"id": "str", "context_length": "4096"},
            {"id": "overflow", "context_length":
                serde_json::from_str::<serde_json::Value>("18446744073709551616").unwrap()},
            {"id": "fallthrough", "context_length": -1, "max_model_len": 2048},
            {"no_id": true}
        ]});
        let got = parse_openai_models(&body);
        let map: HashMap<_, _> = got.iter().map(|e| (e.id.as_str(), e.context)).collect();
        assert_eq!(map["or"], ProviderContextReport::runtime(200000));
        assert_eq!(map["vllm"], ProviderContextReport::runtime(32768));
        // llama.cpp exposing only the training maximum is NOT a runtime value.
        assert_eq!(map["llama"], ProviderContextReport::training(131072));
        // Runtime n_ctx is kept distinct from n_ctx_train.
        assert_eq!(
            map["llama-rt"],
            ProviderContextReport {
                runtime: Some(4096),
                training: Some(131072)
            }
        );
        assert_eq!(map["proxy"], ProviderContextReport::runtime(400000));
        for none in ["bare", "zero", "neg", "frac", "str", "overflow"] {
            assert_eq!(map[none], ProviderContextReport::default(), "{none}");
        }
        assert_eq!(map["fallthrough"], ProviderContextReport::runtime(2048));
        assert_eq!(got.len(), 12);
        assert!(parse_openai_models(&json!({"nope": 1})).is_empty());
    }

    #[test]
    fn runtime_context_below_training_max_wins_over_training() {
        // n_ctx (4096) < n_ctx_train (131072): the server's actual window is
        // what clients must budget against.
        let cfg = ContextWindowConfig::default();
        let report = ProviderContextReport {
            runtime: Some(4096),
            training: Some(131072),
        };
        let r = cfg.resolve("llamacpp", "m", report, None, true);
        assert_eq!((r.tokens, r.source), (4096, ContextWindowSource::Provider));
    }

    #[test]
    fn training_only_metadata_is_a_capped_estimate_with_distinct_source() {
        let cfg = ContextWindowConfig::default();
        let r = cfg.resolve(
            "llamacpp",
            "m",
            ProviderContextReport::training(131072),
            None,
            true,
        );
        assert_eq!(r.source, ContextWindowSource::ProviderTrainingEstimate);
        assert_eq!(r.source.as_str(), "provider_training_estimate");
        assert_eq!(
            r.tokens, DEFAULT_CHAT_CONTEXT_WINDOW,
            "never exceeds the estimate cap"
        );

        // A small training maximum is still an upper bound, so it can lower it.
        let r = cfg.resolve(
            "llamacpp",
            "m",
            ProviderContextReport::training(2048),
            None,
            true,
        );
        assert_eq!(
            (r.tokens, r.source),
            (2048, ContextWindowSource::ProviderTrainingEstimate)
        );

        // The operator-raised default raises the cap, up to the training max.
        let cfg = ContextWindowConfig::parse(None, Some("65536"));
        let r = cfg.resolve(
            "llamacpp",
            "m",
            ProviderContextReport::training(131072),
            None,
            true,
        );
        assert_eq!(
            (r.tokens, r.source),
            (65536, ContextWindowSource::ProviderTrainingEstimate)
        );

        // An explicit override and a registry value both outrank the estimate.
        let cfg = ContextWindowConfig::parse(Some("m=32000"), None);
        let r = cfg.resolve(
            "llamacpp",
            "m",
            ProviderContextReport::training(131072),
            None,
            true,
        );
        assert_eq!((r.tokens, r.source), (32000, ContextWindowSource::Config));
        let cfg = ContextWindowConfig::default();
        let r = cfg.resolve(
            "llamacpp",
            "m",
            ProviderContextReport::training(131072),
            Some(16384),
            true,
        );
        assert_eq!((r.tokens, r.source), (16384, ContextWindowSource::Registry));

        // Embedding models never receive an estimate.
        let r = cfg.resolve(
            "llamacpp",
            "m",
            ProviderContextReport::training(131072),
            None,
            false,
        );
        assert_eq!((r.tokens, r.source), (0, ContextWindowSource::Unknown));
    }

    #[test]
    fn embedding_name_heuristic_matches_discovery() {
        assert!(is_likely_embedding_name("nomic-embed-text"));
        assert!(is_likely_embedding_name("text-embedding-3-small"));
        assert!(!is_likely_embedding_name("gpt-6.1-sol"));
    }

    #[test]
    fn embedding_name_heuristic_is_case_insensitive() {
        for name in [
            "Nomic-Embed-Text",
            "TEXT-EMBEDDING-3-SMALL",
            "BAAI/BGE-M3",
            "MxBai-Embed-Large",
            "snowflake-arctic-Embed:335m",
            "textembedding-gecko",
        ] {
            assert!(is_likely_embedding_name(name), "{name}");
        }
    }

    #[test]
    fn embedding_name_heuristic_avoids_in_word_false_positives() {
        for name in ["cabbage-chat", "gpt-6.1-sol", "qwen3:8b", "claude-sonnet-4"] {
            assert!(!is_likely_embedding_name(name), "{name}");
        }
    }

    #[test]
    fn explicit_role_overrides_the_name_heuristic() {
        // Alias false positive: a configured generation model named like an embedder.
        assert!(is_likely_embedding_name("team-embed-assistant"));
        assert!(!is_embedding_only(
            ModelRole::Generation,
            "team-embed-assistant"
        ));
        // Explicit embedding capability on a neutral name.
        assert!(is_embedding_only(ModelRole::Embedding, "plain-name"));
        // No explicit role: heuristic applies.
        assert!(is_embedding_only(ModelRole::Unspecified, "BGE-small"));
        assert!(!is_embedding_only(ModelRole::Unspecified, "plain-name"));
    }

    #[tokio::test]
    async fn fetch_models_sends_bearer_and_parses() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .and(header("authorization", "Bearer test-key"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(
                    json!({"data": [{"id": "gpt-6.1-sol", "context_length": 272000}]}),
                ),
            )
            .mount(&server)
            .await;
        let client = reqwest::Client::new();
        let base = format!("{}/v1/", server.uri());
        let got = fetch_openai_compatible_models(&client, &base, Some("test-key"))
            .await
            .expect("models");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].context, ProviderContextReport::runtime(272000));
    }

    #[tokio::test]
    async fn fetch_models_failure_is_none() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/models"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&server)
            .await;
        let client = reqwest::Client::new();
        assert!(fetch_openai_compatible_models(&client, &server.uri(), None)
            .await
            .is_none());
    }

    // ---- F3: bounded /models responses -------------------------------------

    /// Serve one raw HTTP response (bytes written verbatim), then close.
    async fn raw_server(response: Vec<u8>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf).await;
            // Ignore write errors: the client may hang up after the cap trips.
            let _ = stream.write_all(&response).await;
            let _ = stream.shutdown().await;
        });
        format!("http://{addr}")
    }

    fn chunked(body: &[u8], chunk: usize) -> Vec<u8> {
        let mut out = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec();
        for part in body.chunks(chunk) {
            out.extend_from_slice(format!("{:x}\r\n", part.len()).as_bytes());
            out.extend_from_slice(part);
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(b"0\r\n\r\n");
        out
    }

    fn small_limits() -> ModelListLimits {
        ModelListLimits {
            max_body_bytes: 1024,
            max_entries: 4,
            max_id_bytes: 16,
        }
    }

    #[tokio::test]
    async fn fetch_rejects_oversized_chunked_body_without_content_length() {
        let mut body = br#"{"data":[{"id":"m","pad":""#.to_vec();
        body.extend(std::iter::repeat_n(b'a', 4096));
        body.extend_from_slice(br#""}]}"#);
        let base = raw_server(chunked(&body, 256)).await;
        let got = fetch_openai_compatible_models_with_limits(
            &reqwest::Client::new(),
            &base,
            None,
            &small_limits(),
        )
        .await;
        assert!(got.is_none(), "oversized chunked body must fall back");
    }

    #[tokio::test]
    async fn fetch_rejects_oversized_content_length_early() {
        // Advertise a huge length but send nothing: only the header check can
        // reject this without waiting on (or buffering) the body.
        let response =
            b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 999999999\r\nConnection: close\r\n\r\n{"
                .to_vec();
        let base = raw_server(response).await;
        let started = std::time::Instant::now();
        let got = fetch_openai_compatible_models_with_limits(
            &reqwest::Client::new(),
            &base,
            None,
            &small_limits(),
        )
        .await;
        assert!(got.is_none());
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn fetch_enforces_cap_when_content_length_understates_body() {
        let mut body = br#"{"data":[{"id":"m","pad":""#.to_vec();
        body.extend(std::iter::repeat_n(b'a', 4096));
        body.extend_from_slice(br#""}]}"#);
        let mut response = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 10\r\nConnection: close\r\n\r\n".to_vec();
        response.extend_from_slice(&body);
        let base = raw_server(response).await;
        // hyper bounds the body by the declared length, so the declared 10
        // bytes are not valid JSON: still a metadata failure, never a panic
        // or an unbounded read.
        let got = fetch_openai_compatible_models_with_limits(
            &reqwest::Client::new(),
            &base,
            None,
            &small_limits(),
        )
        .await;
        assert!(got.is_none());
    }

    #[tokio::test]
    async fn fetch_rejects_too_many_entries_and_long_ids() {
        let many: Vec<_> = (0..5).map(|i| json!({"id": format!("m{i}")})).collect();
        let body = serde_json::to_vec(&json!({"data": many})).unwrap();
        let base = raw_server(chunked(&body, 64)).await;
        assert!(fetch_openai_compatible_models_with_limits(
            &reqwest::Client::new(),
            &base,
            None,
            &small_limits(),
        )
        .await
        .is_none());

        let long = serde_json::to_vec(&json!({"data": [{"id": "x".repeat(17)}]})).unwrap();
        let base = raw_server(chunked(&long, 64)).await;
        assert!(fetch_openai_compatible_models_with_limits(
            &reqwest::Client::new(),
            &base,
            None,
            &small_limits(),
        )
        .await
        .is_none());
    }

    #[tokio::test]
    async fn fetch_accepts_body_within_limits_when_chunked() {
        let body = serde_json::to_vec(&json!({"data": [
            {"id": "a", "context_length": 5000}, {"id": "b"}
        ]}))
        .unwrap();
        let base = raw_server(chunked(&body, 7)).await;
        let got = fetch_openai_compatible_models_with_limits(
            &reqwest::Client::new(),
            &base,
            None,
            &small_limits(),
        )
        .await
        .expect("within limits");
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].context, ProviderContextReport::runtime(5000));
    }

    #[test]
    fn bounded_parse_limits_apply_to_values() {
        let limits = small_limits();
        let ok = json!({"data": [{"id": "ok"}]});
        assert_eq!(parse_openai_models_bounded(&ok, &limits).unwrap().len(), 1);
        let long = json!({"data": [{"id": "y".repeat(17)}]});
        assert!(parse_openai_models_bounded(&long, &limits).is_none());
        let wide = json!({"data": [{"id":"1"},{"id":"2"},{"id":"3"},{"id":"4"},{"id":"5"}]});
        assert!(parse_openai_models_bounded(&wide, &limits).is_none());
        assert_eq!(
            parse_openai_models_bounded(&json!({"nope": 1}), &limits),
            Some(Vec::new())
        );
    }
}
