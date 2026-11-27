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
//! 2. provider-reported metadata from the OpenAI-compatible `GET {base}/models`
//!    response ([`parse_openai_models`]);
//! 3. the static registry (`ModelProfile::native_context`);
//! 4. a conservative default ([`DEFAULT_CHAT_CONTEXT_WINDOW`], overridable with
//!    [`ENV_CHAT_DEFAULT_CONTEXT_WINDOW`]).
//!
//! Embedding models never receive the generation default; they stay at `0`
//! unless an explicit source supplies a value.

use std::collections::HashMap;
use std::time::Duration;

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
/// registry and by common current open-weight chat models, so a client that
/// budgets against it never overruns a real model. It is deliberately an
/// under-estimate: a wrong-small value only trims history, a wrong-large one
/// causes provider errors.
pub const DEFAULT_CHAT_CONTEXT_WINDOW: usize = 8192;

/// Timeout for the provider `/models` metadata call.
pub const PROVIDER_MODELS_TIMEOUT: Duration = Duration::from_secs(5);

/// Where a resolved context window came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextWindowSource {
    /// Explicit operator configuration.
    Config,
    /// Reported by the provider's model-list response.
    Provider,
    /// Static model profile registry.
    Registry,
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
        self.overrides
            .get(&format!("{provider}:{model}"))
            .or_else(|| self.overrides.get(model))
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
        provider_reported: Option<usize>,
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
        if let Some(tokens) = positive(provider_reported) {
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

/// One entry of an OpenAI-compatible `/models` response.
#[derive(Clone, PartialEq, Eq)]
pub struct ProviderModelEntry {
    /// Model id as the provider names it.
    pub id: String,
    /// Context window the provider reported, if any.
    pub context_window: Option<usize>,
}

impl std::fmt::Debug for ProviderModelEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderModelEntry")
            .field("id_len", &self.id.chars().count())
            .field("context_window", &self.context_window)
            .finish()
    }
}

fn positive_usize(value: &serde_json::Value) -> Option<usize> {
    value
        .as_u64()
        .filter(|v| *v > 0)
        .and_then(|v| usize::try_from(v).ok())
}

/// Extract a context window from one `/models` entry.
///
/// Field names by server (the first match wins):
/// - OpenRouter / LiteLLM-style proxies: `context_length`, `context_window`
/// - vLLM: `max_model_len`
/// - llama.cpp `llama-server`: `meta.n_ctx_train` (training context, an upper
///   bound on the runtime `-c` value)
fn entry_context_window(entry: &serde_json::Value) -> Option<usize> {
    for key in ["context_length", "context_window", "max_model_len"] {
        if let Some(tokens) = entry.get(key).and_then(positive_usize) {
            return Some(tokens);
        }
    }
    let meta = entry.get("meta")?;
    for key in ["n_ctx", "n_ctx_train"] {
        if let Some(tokens) = meta.get(key).and_then(positive_usize) {
            return Some(tokens);
        }
    }
    None
}

/// Parse an OpenAI-compatible `GET /models` body (`{"data":[{"id":...}]}`).
pub fn parse_openai_models(body: &serde_json::Value) -> Vec<ProviderModelEntry> {
    body.get("data")
        .and_then(|d| d.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let id = item.get("id")?.as_str()?.to_string();
                    Some(ProviderModelEntry {
                        context_window: entry_context_window(item),
                        id,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Call `GET {base_url}/models` on an OpenAI-compatible provider.
///
/// `base_url` is the provider base URL exactly as registered (the same value
/// the generation backend prefixes onto `/chat/completions` and `/models`).
/// Returns `None` on any transport, status or parse failure; metadata is
/// best-effort and must never fail the caller. The API key is only sent as a
/// bearer header and never logged.
pub async fn fetch_openai_compatible_models(
    client: &reqwest::Client,
    base_url: &str,
    api_key: Option<&str>,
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
    match resp.json::<serde_json::Value>().await {
        Ok(body) => Some(parse_openai_models(&body)),
        Err(_) => {
            warn!("Provider model-list response was not valid JSON");
            None
        }
    }
}

/// Whether a model name indicates an embedding-only model.
///
/// Single source of truth shared by `DiscoveredModel::is_likely_embedding` and
/// the chat model listing, so the `kind` field and the list filter agree.
pub fn is_likely_embedding_name(name: &str) -> bool {
    name.contains("embed")
        || name.contains("nomic")
        || name.contains("mxbai")
        || name.contains("bge")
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
        let r = cfg.resolve("llamacpp", "m", Some(222), Some(333), true);
        assert_eq!((r.tokens, r.source), (111, ContextWindowSource::Config));

        let cfg = ContextWindowConfig::default();
        let r = cfg.resolve("llamacpp", "m", Some(222), Some(333), true);
        assert_eq!((r.tokens, r.source), (222, ContextWindowSource::Provider));

        let r = cfg.resolve("llamacpp", "m", None, Some(333), true);
        assert_eq!((r.tokens, r.source), (333, ContextWindowSource::Registry));

        let r = cfg.resolve("llamacpp", "m", Some(0), Some(0), true);
        assert_eq!(
            (r.tokens, r.source),
            (DEFAULT_CHAT_CONTEXT_WINDOW, ContextWindowSource::Default)
        );
    }

    #[test]
    fn resolve_never_zero_for_generation_but_zero_for_embedding() {
        let cfg = ContextWindowConfig::default();
        assert!(cfg.resolve("p", "m", None, None, true).tokens > 0);
        let r = cfg.resolve("p", "m", None, None, false);
        assert_eq!((r.tokens, r.source), (0, ContextWindowSource::Unknown));
    }

    #[test]
    fn parse_models_reads_each_server_dialect() {
        let body = json!({"data": [
            {"id": "or", "context_length": 200000},
            {"id": "vllm", "max_model_len": 32768},
            {"id": "llama", "meta": {"n_ctx_train": 131072, "n_vocab": 1}},
            {"id": "proxy", "context_window": 400000},
            {"id": "bare"},
            {"id": "neg", "context_length": 0},
            {"no_id": true}
        ]});
        let got = parse_openai_models(&body);
        let map: HashMap<_, _> = got
            .iter()
            .map(|e| (e.id.as_str(), e.context_window))
            .collect();
        assert_eq!(map["or"], Some(200000));
        assert_eq!(map["vllm"], Some(32768));
        assert_eq!(map["llama"], Some(131072));
        assert_eq!(map["proxy"], Some(400000));
        assert_eq!(map["bare"], None);
        assert_eq!(map["neg"], None);
        assert_eq!(got.len(), 6);
        assert!(parse_openai_models(&json!({"nope": 1})).is_empty());
    }

    #[test]
    fn embedding_name_heuristic_matches_discovery() {
        assert!(is_likely_embedding_name("nomic-embed-text"));
        assert!(is_likely_embedding_name("text-embedding-3-small"));
        assert!(!is_likely_embedding_name("gpt-6.1-sol"));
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
        assert_eq!(got[0].context_window, Some(272000));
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
}
