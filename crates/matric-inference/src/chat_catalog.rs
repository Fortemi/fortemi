//! Shared, policy-aware catalog of provider model metadata (#1347).
//!
//! The chat model list and the chat POST responses both need per-model
//! metadata (context window) from each configured OpenAI-compatible provider's
//! `GET {base}/models`. Fetching it per request is slow, repeats outbound
//! traffic for any authenticated reader, and lets one hung provider stall every
//! other entry. [`ProviderModelCatalog`] is the single owner of that data:
//!
//! - **TTL cache** keyed by provider id, normalized base URL and a non-secret
//!   credential fingerprint, so a hot-swapped URL or key never reuses another
//!   configuration's data. Only the parsed metadata is stored, never keys or
//!   raw response bodies.
//! - **Single-flight refresh**: concurrent callers share one in-flight fetch
//!   per key.
//! - **Stale-while-revalidate**: an expired value is served immediately while
//!   one background refresh runs.
//! - **Stale-while-error**: if refreshes fail (including an empty or dataless
//!   success while a non-empty list is cached), the last good value is kept for
//!   [`CatalogConfig::max_stale`], then dropped so callers fall back to the
//!   registry/default tiers. Failures back off for
//!   [`CatalogConfig::negative_ttl`] so a broken provider is not hammered.
//! - **Bounded cold start**: with nothing cached a caller waits at most
//!   [`CatalogConfig::cold_wait`] for the first fetch; the fetch itself keeps
//!   running (bounded by [`CatalogConfig::refresh_deadline`]) and fills the
//!   cache for the next caller.
//!
//! Every refresh re-authorizes the destination through the shared
//! [`OutboundDestinationPolicy`] and builds its client from the resulting
//! [`ApprovedDestination`] (DNS pinned to the approved answers, no redirects,
//! no proxies, denied address classes), see [`fetch_models_via_policy`]. The
//! client is rebuilt on every refresh on purpose: refreshes are minutes apart,
//! so connection reuse is irrelevant while re-validating DNS each time is what
//! keeps a public-then-private DNS change from being trusted.

use std::collections::{hash_map::DefaultHasher, HashMap};
use std::future::Future;
use std::hash::{Hash, Hasher};
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::FutureExt;
use tokio::sync::watch;
use tokio::time::Instant;
use tracing::warn;

use crate::chat_context::{
    fetch_openai_compatible_models_with_limits, ModelListLimits, ProviderModelEntry,
    PROVIDER_MODELS_TIMEOUT,
};
use crate::destination_policy::{DestinationSource, OutboundDestinationPolicy};

/// Boxed future produced by a [`ModelFetcher`].
pub type ModelFetchFuture =
    Pin<Box<dyn Future<Output = Option<Vec<ProviderModelEntry>>> + Send + 'static>>;

/// Performs one provider metadata fetch. Called at most once per refresh.
pub type ModelFetcher = Arc<dyn Fn() -> ModelFetchFuture + Send + Sync>;

/// Cache timing and capacity.
#[derive(Debug, Clone, Copy)]
pub struct CatalogConfig {
    /// A successful value younger than this is served without refreshing.
    pub fresh_ttl: Duration,
    /// After a failed refresh, do not retry for this long.
    pub negative_ttl: Duration,
    /// Serve an expired value (while refreshing or failing) no longer than this.
    pub max_stale: Duration,
    /// Longest a cold-cache caller waits for the first fetch.
    pub cold_wait: Duration,
    /// Hard deadline for one refresh; a hung fetch cannot pin the slot.
    pub refresh_deadline: Duration,
    /// Maximum number of cached keys.
    pub max_slots: usize,
}

impl Default for CatalogConfig {
    fn default() -> Self {
        Self {
            fresh_ttl: Duration::from_secs(300),
            negative_ttl: Duration::from_secs(30),
            max_stale: Duration::from_secs(3600),
            cold_wait: Duration::from_millis(1500),
            refresh_deadline: PROVIDER_MODELS_TIMEOUT + Duration::from_secs(5),
            max_slots: 64,
        }
    }
}

/// Cache key: provider, normalized base URL and a credential fingerprint.
///
/// The fingerprint is a one-way 64-bit hash used only to separate entries;
/// it is never logged or serialized, and the key itself is never stored.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct CatalogKey {
    provider_id: String,
    base_url: String,
    credential_rev: u64,
}

impl CatalogKey {
    /// Build a key. `base_url` is normalized (trailing slashes removed).
    pub fn new(provider_id: &str, base_url: &str, api_key: Option<&str>) -> Self {
        let mut hasher = DefaultHasher::new();
        api_key.hash(&mut hasher);
        Self {
            provider_id: provider_id.to_ascii_lowercase(),
            base_url: base_url.trim_end_matches('/').to_string(),
            credential_rev: hasher.finish(),
        }
    }
}

impl std::fmt::Debug for CatalogKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CatalogKey")
            .field("provider_id_len", &self.provider_id.len())
            .field("base_url_len", &self.base_url.len())
            .finish()
    }
}

/// A cached provider model list.
#[derive(Clone)]
pub struct CatalogSnapshot {
    /// Parsed model entries (bounded by [`ModelListLimits`]).
    pub models: Arc<Vec<ProviderModelEntry>>,
    /// True when the value is past its fresh TTL (served while revalidating or
    /// after a failed refresh).
    pub stale: bool,
}

impl CatalogSnapshot {
    /// Keep the context report paired with its freshness at lookup time.
    pub fn context_for(
        &self,
        model: &str,
    ) -> Option<(crate::chat_context::ProviderContextReport, bool)> {
        self.models
            .iter()
            .find(|entry| entry.id == model)
            .map(|entry| (entry.context, self.stale))
    }
}

impl std::fmt::Debug for CatalogSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CatalogSnapshot")
            .field("model_count", &self.models.len())
            .field("stale", &self.stale)
            .finish()
    }
}

struct CachedValue {
    models: Arc<Vec<ProviderModelEntry>>,
    fetched_at: Instant,
}

#[derive(Default)]
struct Slot {
    value: Option<CachedValue>,
    last_failure: Option<Instant>,
    inflight: Option<watch::Receiver<bool>>,
}

/// Shared provider model catalog. Cheap to clone; clones share one cache.
#[derive(Clone)]
pub struct ProviderModelCatalog {
    slots: Arc<Mutex<HashMap<CatalogKey, Slot>>>,
    config: CatalogConfig,
}

impl std::fmt::Debug for ProviderModelCatalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderModelCatalog")
            .field("slots", &self.len())
            .finish()
    }
}

impl Default for ProviderModelCatalog {
    fn default() -> Self {
        Self::new(CatalogConfig::default())
    }
}

impl ProviderModelCatalog {
    /// Create an empty catalog.
    pub fn new(config: CatalogConfig) -> Self {
        Self {
            slots: Arc::new(Mutex::new(HashMap::new())),
            config,
        }
    }

    /// Number of cached keys.
    pub fn len(&self) -> usize {
        self.slots.lock().map(|s| s.len()).unwrap_or(0)
    }

    /// Whether no key is cached.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Look up the model list for `key`, refreshing through `fetcher` when the
    /// cached value is missing or expired. Never fails: `None` means no usable
    /// metadata, and the caller falls back to the registry/default tiers.
    pub async fn lookup(&self, key: &CatalogKey, fetcher: ModelFetcher) -> Option<CatalogSnapshot> {
        enum Plan {
            Ready(Option<CatalogSnapshot>),
            Wait(watch::Receiver<bool>),
        }

        let now = Instant::now();
        let mut spawn: Option<watch::Sender<bool>> = None;
        let plan = {
            let mut slots = self.slots.lock().ok()?;
            if !slots.contains_key(key) && slots.len() >= self.config.max_slots {
                evict_expired(&mut slots, now, &self.config);
                if slots.len() >= self.config.max_slots {
                    return None;
                }
            }
            let slot = slots.entry(key.clone()).or_default();

            let value_age = slot
                .value
                .as_ref()
                .map(|v| now.duration_since(v.fetched_at));
            if let (Some(value), Some(age)) = (slot.value.as_ref(), value_age) {
                if age < self.config.fresh_ttl {
                    return Some(CatalogSnapshot {
                        models: value.models.clone(),
                        stale: false,
                    });
                }
            }
            let backing_off = slot
                .last_failure
                .is_some_and(|t| now.duration_since(t) < self.config.negative_ttl);
            if slot.inflight.is_none() && !backing_off {
                let (tx, rx) = watch::channel(false);
                slot.inflight = Some(rx);
                spawn = Some(tx);
            }
            let usable_stale = match (slot.value.as_ref(), value_age) {
                (Some(value), Some(age)) if age < self.config.max_stale => Some(CatalogSnapshot {
                    models: value.models.clone(),
                    stale: true,
                }),
                _ => None,
            };
            match (usable_stale, slot.inflight.clone()) {
                (Some(snapshot), _) => Plan::Ready(Some(snapshot)),
                (None, Some(rx)) => Plan::Wait(rx),
                (None, None) => Plan::Ready(None),
            }
        };

        if let Some(done) = spawn {
            self.spawn_refresh(key.clone(), fetcher, done);
        }

        match plan {
            Plan::Ready(snapshot) => snapshot,
            Plan::Wait(mut rx) => {
                let _ =
                    tokio::time::timeout(self.config.cold_wait, rx.wait_for(|done| *done)).await;
                let slots = self.slots.lock().ok()?;
                let slot = slots.get(key)?;
                let value = slot.value.as_ref()?;
                let age = value.fetched_at.elapsed();
                (age < self.config.max_stale).then(|| CatalogSnapshot {
                    models: value.models.clone(),
                    stale: age >= self.config.fresh_ttl,
                })
            }
        }
    }

    fn spawn_refresh(&self, key: CatalogKey, fetcher: ModelFetcher, done: watch::Sender<bool>) {
        let slots = self.slots.clone();
        let deadline = self.config.refresh_deadline;
        tokio::spawn(async move {
            // A panicking or hung fetcher must never leave the slot in-flight.
            // The closure is invoked inside the caught future, so a panic while
            // *constructing* the fetch future is contained like one while polling it.
            let fetch = async move { fetcher().await };
            let outcome =
                tokio::time::timeout(deadline, std::panic::AssertUnwindSafe(fetch).catch_unwind())
                    .await;
            let models = match outcome {
                Ok(Ok(models)) => models,
                Ok(Err(_)) => {
                    warn!("Provider model catalog fetch panicked");
                    None
                }
                Err(_) => {
                    warn!("Provider model catalog fetch exceeded its deadline");
                    None
                }
            };
            if let Ok(mut slots) = slots.lock() {
                if let Some(slot) = slots.get_mut(&key) {
                    slot.inflight = None;
                    // An empty (or dataless) success must not replace a good
                    // non-empty snapshot: treat it as a failed refresh so the
                    // stale value keeps being served until `max_stale`.
                    let cached_non_empty =
                        slot.value.as_ref().is_some_and(|v| !v.models.is_empty());
                    let models = match models {
                        Some(models) if models.is_empty() && cached_non_empty => {
                            warn!("Provider model catalog refresh returned no models; keeping the cached list");
                            None
                        }
                        other => other,
                    };
                    match models {
                        Some(models) => {
                            slot.value = Some(CachedValue {
                                models: Arc::new(models),
                                fetched_at: Instant::now(),
                            });
                            slot.last_failure = None;
                        }
                        None => slot.last_failure = Some(Instant::now()),
                    }
                }
            }
            let _ = done.send(true);
        });
    }
}

fn evict_expired(slots: &mut HashMap<CatalogKey, Slot>, now: Instant, config: &CatalogConfig) {
    slots.retain(|_, slot| {
        slot.inflight.is_some()
            || slot
                .value
                .as_ref()
                .is_some_and(|v| now.duration_since(v.fetched_at) < config.max_stale)
    });
}

/// Fetch a provider's `/models` through the outbound destination policy.
///
/// The registered `raw_base_url` is authorized now (not at configuration
/// time) with [`DestinationSource::OperatorConfiguration`], and the client is
/// built from the [`ApprovedDestination`](crate::destination_policy::ApprovedDestination)
/// so DNS is pinned to the approved answers, redirects and proxies are
/// disabled and denied address classes are refused. Any policy failure is a
/// metadata failure (`None`); no request is made and no credential is sent.
pub async fn fetch_models_via_policy(
    policy: &OutboundDestinationPolicy,
    provider_id: &str,
    raw_base_url: &str,
    api_key: Option<&str>,
    limits: &ModelListLimits,
) -> Option<Vec<ProviderModelEntry>> {
    fetch_models_via_policy_with_resolver(
        policy,
        provider_id,
        raw_base_url,
        api_key,
        limits,
        |host, port| async move {
            tokio::net::lookup_host((host.as_str(), port))
                .await
                .map(|answers| answers.collect::<Vec<_>>())
        },
    )
    .await
}

/// [`fetch_models_via_policy`] with an injectable DNS resolver, so tests can
/// change DNS answers between calls without real DNS.
pub async fn fetch_models_via_policy_with_resolver<R, Fut>(
    policy: &OutboundDestinationPolicy,
    provider_id: &str,
    raw_base_url: &str,
    api_key: Option<&str>,
    limits: &ModelListLimits,
    resolver: R,
) -> Option<Vec<ProviderModelEntry>>
where
    R: FnOnce(String, u16) -> Fut,
    Fut: Future<Output = std::io::Result<Vec<SocketAddr>>>,
{
    let approved = match policy
        .authorize_with_resolver(
            provider_id,
            raw_base_url.trim_end_matches('/'),
            DestinationSource::OperatorConfiguration,
            resolver,
        )
        .await
    {
        Ok(approved) => approved,
        Err(error) => {
            warn!(
                reason_code = error.reason_code(),
                "Provider model metadata destination denied by policy"
            );
            return None;
        }
    };
    let client = match approved.build_client(PROVIDER_MODELS_TIMEOUT, false) {
        Ok(client) => client,
        Err(error) => {
            warn!(
                reason_code = error.reason_code(),
                "Provider model metadata client could not be built"
            );
            return None;
        }
    };
    fetch_openai_compatible_models_with_limits(&client, approved.base_url(), api_key, limits).await
}

/// Build a [`ModelFetcher`] that refreshes through the destination policy.
pub fn policy_fetcher(
    policy: Arc<OutboundDestinationPolicy>,
    provider_id: String,
    raw_base_url: String,
    api_key: Option<String>,
) -> ModelFetcher {
    Arc::new(move || {
        let policy = policy.clone();
        let provider_id = provider_id.clone();
        let raw_base_url = raw_base_url.clone();
        let api_key = api_key.clone();
        Box::pin(async move {
            fetch_models_via_policy(
                &policy,
                &provider_id,
                &raw_base_url,
                api_key.as_deref(),
                &ModelListLimits::default(),
            )
            .await
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat_context::ProviderContextReport;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn cfg() -> CatalogConfig {
        CatalogConfig {
            fresh_ttl: Duration::from_millis(80),
            negative_ttl: Duration::from_millis(80),
            max_stale: Duration::from_millis(400),
            cold_wait: Duration::from_millis(300),
            refresh_deadline: Duration::from_millis(500),
            max_slots: 4,
        }
    }

    fn entry(id: &str, ctx: usize) -> ProviderModelEntry {
        ProviderModelEntry {
            id: id.to_string(),
            context: ProviderContextReport::runtime(ctx),
        }
    }

    /// A fetcher backed by a script of results; counts calls.
    fn scripted(
        calls: Arc<AtomicUsize>,
        delay: Duration,
        script: Vec<Option<Vec<ProviderModelEntry>>>,
    ) -> ModelFetcher {
        let script = Arc::new(script);
        Arc::new(move || {
            let calls = calls.clone();
            let script = script.clone();
            Box::pin(async move {
                let n = calls.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(delay).await;
                script
                    .get(n)
                    .cloned()
                    .unwrap_or_else(|| script.last().cloned().flatten())
            })
        })
    }

    fn key() -> CatalogKey {
        CatalogKey::new("openai", "http://x.test/v1/", Some("k"))
    }

    #[test]
    fn key_normalizes_url_and_separates_credentials() {
        assert_eq!(
            CatalogKey::new("OpenAI", "http://x/v1/", Some("a")),
            CatalogKey::new("openai", "http://x/v1", Some("a"))
        );
        assert_ne!(
            CatalogKey::new("openai", "http://x/v1", Some("a")),
            CatalogKey::new("openai", "http://x/v1", Some("b"))
        );
        assert_ne!(
            CatalogKey::new("openai", "http://x/v1", None),
            CatalogKey::new("openai", "http://y/v1", None)
        );
        let shown = format!(
            "{:?}",
            CatalogKey::new("openai", "http://x/v1", Some("sk-secret"))
        );
        assert!(!shown.contains("sk-secret") && !shown.contains("x/v1"));
    }

    #[tokio::test(start_paused = true)]
    async fn context_limit_recovers_after_failed_refresh() {
        let cache = ProviderModelCatalog::new(cfg());
        let f = scripted(
            Arc::new(AtomicUsize::new(0)),
            Duration::ZERO,
            vec![
                Some(vec![entry("a", 8192)]),
                None,
                Some(vec![entry("a", 4096)]),
            ],
        );
        let k = key();
        let read = || async {
            cache
                .lookup(&k, f.clone())
                .await
                .unwrap()
                .context_for("a")
                .unwrap()
        };
        assert_eq!(read().await, (ProviderContextReport::runtime(8192), false));
        tokio::time::advance(cfg().fresh_ttl).await;
        assert!(read().await.1);
        tokio::time::sleep(Duration::from_millis(5)).await;
        assert_eq!(read().await, (ProviderContextReport::runtime(8192), true));
        tokio::time::advance(cfg().negative_ttl).await;
        assert!(read().await.1);
        tokio::time::sleep(Duration::from_millis(5)).await;
        assert_eq!(read().await, (ProviderContextReport::runtime(4096), false));
    }

    #[tokio::test(start_paused = true)]
    async fn delayed_waiter_reports_stale_at_fresh_ttl() {
        let cache = ProviderModelCatalog::new(cfg());
        let k = key();
        let waiter = cache.lookup(
            &k,
            Arc::new(|| Box::pin(async { Some(vec![entry("a", 10)]) })),
        );
        tokio::pin!(waiter);
        assert!(futures::poll!(&mut waiter).is_pending());
        // Run the refresh, but withhold the next poll of the notified waiter.
        tokio::task::yield_now().await;
        assert!(cache.slots.lock().unwrap()[&k].value.is_some());
        tokio::time::advance(cfg().fresh_ttl).await;
        assert!(waiter.await.unwrap().stale);
    }

    #[tokio::test]
    async fn caches_within_ttl_and_refreshes_after() {
        let calls = Arc::new(AtomicUsize::new(0));
        let catalog = ProviderModelCatalog::new(cfg());
        let f = scripted(
            calls.clone(),
            Duration::ZERO,
            vec![Some(vec![entry("a", 1)]), Some(vec![entry("a", 2)])],
        );
        let first = catalog.lookup(&key(), f.clone()).await.unwrap();
        assert_eq!(first.models[0].context.runtime, Some(1));
        assert!(!first.stale);
        let again = catalog.lookup(&key(), f.clone()).await.unwrap();
        assert_eq!(again.models[0].context.runtime, Some(1));
        assert_eq!(calls.load(Ordering::SeqCst), 1, "served from cache");

        tokio::time::sleep(Duration::from_millis(120)).await;
        // Expired: stale value is served immediately, refresh runs behind it.
        let stale = catalog.lookup(&key(), f.clone()).await.unwrap();
        assert!(stale.stale);
        assert_eq!(stale.models[0].context.runtime, Some(1));
        tokio::time::sleep(Duration::from_millis(60)).await;
        let fresh = catalog.lookup(&key(), f).await.unwrap();
        assert!(!fresh.stale);
        assert_eq!(fresh.models[0].context.runtime, Some(2));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn concurrent_callers_share_one_in_flight_fetch() {
        let calls = Arc::new(AtomicUsize::new(0));
        let catalog = ProviderModelCatalog::new(cfg());
        let f = scripted(
            calls.clone(),
            Duration::from_millis(60),
            vec![Some(vec![entry("a", 7)])],
        );
        let k = key();
        let results =
            futures::future::join_all((0..8).map(|_| catalog.lookup(&k, f.clone()))).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1, "single-flight");
        assert!(results.iter().all(|r| r
            .as_ref()
            .is_some_and(|s| s.models[0].context.runtime == Some(7))));
    }

    #[tokio::test]
    async fn stale_while_error_then_falls_back_after_max_stale() {
        let calls = Arc::new(AtomicUsize::new(0));
        let catalog = ProviderModelCatalog::new(cfg());
        let f = scripted(
            calls.clone(),
            Duration::ZERO,
            vec![Some(vec![entry("a", 9)]), None],
        );
        assert!(catalog.lookup(&key(), f.clone()).await.is_some());
        tokio::time::sleep(Duration::from_millis(120)).await;
        // Refresh fails (script entry 2 = None) but the old value survives.
        let served = catalog.lookup(&key(), f.clone()).await.unwrap();
        assert!(served.stale);
        tokio::time::sleep(Duration::from_millis(60)).await;
        let still = catalog.lookup(&key(), f.clone()).await.unwrap();
        assert!(still.stale, "kept after a failed refresh");
        assert_eq!(still.models[0].context.runtime, Some(9));
        // Beyond max_stale the failed provider falls back to None.
        tokio::time::sleep(Duration::from_millis(450)).await;
        assert!(catalog.lookup(&key(), f).await.is_none());
    }

    #[tokio::test]
    async fn failures_back_off_instead_of_hammering() {
        let calls = Arc::new(AtomicUsize::new(0));
        let catalog = ProviderModelCatalog::new(cfg());
        let f = scripted(calls.clone(), Duration::ZERO, vec![None]);
        assert!(catalog.lookup(&key(), f.clone()).await.is_none());
        for _ in 0..5 {
            assert!(catalog.lookup(&key(), f.clone()).await.is_none());
        }
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "negative TTL suppresses retries"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        let _ = catalog.lookup(&key(), f).await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn hung_provider_does_not_block_beyond_cold_wait_nor_other_providers() {
        let catalog = ProviderModelCatalog::new(cfg());
        let hung: ModelFetcher = Arc::new(|| {
            Box::pin(async {
                tokio::time::sleep(Duration::from_secs(30)).await;
                None
            })
        });
        let calls = Arc::new(AtomicUsize::new(0));
        let ok = scripted(calls, Duration::ZERO, vec![Some(vec![entry("m", 5)])]);
        let hung_key = CatalogKey::new("openai", "http://hung.test/v1", None);
        let ok_key = CatalogKey::new("openrouter", "http://ok.test/v1", None);

        let started = std::time::Instant::now();
        let (hung_res, ok_res) =
            tokio::join!(catalog.lookup(&hung_key, hung), catalog.lookup(&ok_key, ok));
        assert!(hung_res.is_none());
        assert_eq!(ok_res.unwrap().models[0].context.runtime, Some(5));
        assert!(
            started.elapsed() < Duration::from_millis(900),
            "bounded by cold_wait, not by the hung fetch"
        );
    }

    #[tokio::test]
    async fn hung_fetch_is_cancelled_by_deadline_and_slot_recovers() {
        let catalog = ProviderModelCatalog::new(cfg());
        let hung: ModelFetcher = Arc::new(|| {
            Box::pin(async {
                tokio::time::sleep(Duration::from_secs(30)).await;
                None
            })
        });
        assert!(catalog.lookup(&key(), hung).await.is_none());
        tokio::time::sleep(Duration::from_millis(700)).await; // deadline 500ms + backoff
        let calls = Arc::new(AtomicUsize::new(0));
        let ok = scripted(calls, Duration::ZERO, vec![Some(vec![entry("a", 3)])]);
        assert!(
            catalog.lookup(&key(), ok).await.is_some(),
            "slot not pinned in-flight"
        );
    }

    #[tokio::test]
    async fn panicking_fetcher_is_a_failure_not_a_stuck_slot() {
        let catalog = ProviderModelCatalog::new(cfg());
        let boom: ModelFetcher = Arc::new(|| Box::pin(async { panic!("boom") }));
        assert!(catalog.lookup(&key(), boom).await.is_none());
        tokio::time::sleep(Duration::from_millis(100)).await;
        let calls = Arc::new(AtomicUsize::new(0));
        let ok = scripted(calls, Duration::ZERO, vec![Some(vec![entry("a", 3)])]);
        assert!(catalog.lookup(&key(), ok).await.is_some());
    }

    #[tokio::test]
    async fn panic_in_the_fetcher_constructor_is_a_failure_and_the_slot_recovers() {
        let catalog = ProviderModelCatalog::new(cfg());
        // Panics synchronously, before any future exists to catch.
        let boom: ModelFetcher = Arc::new(|| -> ModelFetchFuture { panic!("constructor boom") });
        assert!(catalog.lookup(&key(), boom).await.is_none());
        tokio::time::sleep(Duration::from_millis(150)).await; // past the backoff
        let calls = Arc::new(AtomicUsize::new(0));
        let ok = scripted(
            calls.clone(),
            Duration::ZERO,
            vec![Some(vec![entry("a", 3)])],
        );
        let got = catalog.lookup(&key(), ok).await;
        assert!(got.is_some(), "slot not pinned in-flight by the panic");
        assert_eq!(calls.load(Ordering::SeqCst), 1, "recovery fetch ran");
    }

    #[tokio::test]
    async fn empty_success_does_not_replace_a_cached_non_empty_snapshot() {
        let catalog = ProviderModelCatalog::new(cfg());
        let calls = Arc::new(AtomicUsize::new(0));
        let good = scripted(
            calls.clone(),
            Duration::ZERO,
            vec![Some(vec![entry("a", 3)])],
        );
        let first = catalog.lookup(&key(), good).await.expect("first");
        assert_eq!(first.models.len(), 1);

        tokio::time::sleep(Duration::from_millis(120)).await; // fresh_ttl 80ms passed
        let empty_calls = Arc::new(AtomicUsize::new(0));
        // A 200 with `{}` / `{"data":[]}` parses to an empty list.
        let empty = scripted(empty_calls.clone(), Duration::ZERO, vec![Some(Vec::new())]);
        let stale = catalog.lookup(&key(), empty.clone()).await.expect("stale");
        assert!(stale.stale);
        tokio::time::sleep(Duration::from_millis(30)).await; // refresh finished
        assert_eq!(empty_calls.load(Ordering::SeqCst), 1);

        let after = catalog.lookup(&key(), empty).await.expect("still served");
        assert_eq!(after.models.len(), 1, "empty success was not accepted");
        assert_eq!(after.models[0].id, "a");
        assert!(after.stale, "the old value is still stale, not freshened");
    }

    #[tokio::test]
    async fn empty_success_is_accepted_when_nothing_non_empty_is_cached() {
        let catalog = ProviderModelCatalog::new(cfg());
        let calls = Arc::new(AtomicUsize::new(0));
        let empty = scripted(calls, Duration::ZERO, vec![Some(Vec::new())]);
        let got = catalog.lookup(&key(), empty).await.expect("empty snapshot");
        assert!(got.models.is_empty());
    }

    #[tokio::test]
    async fn slot_count_is_bounded() {
        let catalog = ProviderModelCatalog::new(cfg());
        for i in 0..4 {
            let calls = Arc::new(AtomicUsize::new(0));
            let f = scripted(calls, Duration::ZERO, vec![Some(vec![entry("a", 1)])]);
            let k = CatalogKey::new("openai", &format!("http://h{i}.test/v1"), None);
            assert!(catalog.lookup(&k, f).await.is_some());
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let f = scripted(
            calls.clone(),
            Duration::ZERO,
            vec![Some(vec![entry("a", 1)])],
        );
        let extra = CatalogKey::new("openai", "http://extra.test/v1", None);
        assert!(catalog.lookup(&extra, f).await.is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(catalog.len(), 4);
    }

    // ---- F1: policy-routed fetch -------------------------------------------

    fn models_body(ctx: usize) -> serde_json::Value {
        json!({"data": [{"id": "proxy-model", "context_length": ctx}]})
    }

    fn addr(server: &MockServer) -> SocketAddr {
        *server.address()
    }

    #[tokio::test]
    async fn policy_fetch_pins_dns_to_approved_answers() {
        // The hostname does not resolve anywhere; reaching the mock proves the
        // client is pinned to the policy-approved answers.
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(models_body(272_000)))
            .expect(1)
            .mount(&server)
            .await;
        let policy = OutboundDestinationPolicy::new(false, None).unwrap();
        let port = addr(&server).port();
        let target = addr(&server);
        let got = fetch_models_via_policy_with_resolver(
            &policy,
            "llamacpp",
            &format!("http://models.pinned.test:{port}/v1"),
            Some("test-key"),
            &ModelListLimits::default(),
            move |_, _| async move { Ok(vec![target]) },
        )
        .await
        .expect("approved fetch");
        assert_eq!(got[0].context.runtime, Some(272_000));
    }

    #[tokio::test]
    async fn policy_fetch_refuses_after_dns_changes_to_denied_address() {
        // First resolution is approved and fetches; a later refresh sees a
        // link-local/metadata answer and must not send any request.
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(models_body(1000)))
            .mount(&server)
            .await;
        let policy = OutboundDestinationPolicy::new(false, None).unwrap();
        let port = addr(&server).port();
        let target = addr(&server);
        let base = format!("http://models.rebind.test:{port}/v1");

        let first = fetch_models_via_policy_with_resolver(
            &policy,
            "llamacpp",
            &base,
            Some("test-key"),
            &ModelListLimits::default(),
            move |_, _| async move { Ok(vec![target]) },
        )
        .await;
        assert!(first.is_some());
        let before = server.received_requests().await.unwrap().len();

        let denied: SocketAddr = format!("169.254.169.254:{port}").parse().unwrap();
        let second = fetch_models_via_policy_with_resolver(
            &policy,
            "llamacpp",
            &base,
            Some("test-key"),
            &ModelListLimits::default(),
            move |_, _| async move { Ok(vec![denied]) },
        )
        .await;
        assert!(second.is_none());
        assert_eq!(
            server.received_requests().await.unwrap().len(),
            before,
            "no request (and no credential) sent to the substituted address"
        );
    }

    #[tokio::test]
    async fn policy_fetch_refuses_public_provider_rebinding_to_private() {
        // Hosted/public profile: an official provider host that starts
        // answering with a private address is denied before any connection.
        let policy = OutboundDestinationPolicy::new(true, None).unwrap();
        let private: SocketAddr = "10.1.2.3:443".parse().unwrap();
        let got = fetch_models_via_policy_with_resolver(
            &policy,
            "openai",
            "https://api.openai.com/v1",
            Some("test-key"),
            &ModelListLimits::default(),
            move |_, _| async move { Ok(vec![private]) },
        )
        .await;
        assert!(got.is_none());

        let mixed: Vec<SocketAddr> = vec![
            "104.18.7.192:443".parse().unwrap(),
            "10.1.2.3:443".parse().unwrap(),
        ];
        let got = fetch_models_via_policy_with_resolver(
            &policy,
            "openai",
            "https://api.openai.com/v1",
            Some("test-key"),
            &ModelListLimits::default(),
            move |_, _| async move { Ok(mixed) },
        )
        .await;
        assert!(got.is_none(), "mixed public/private answers are denied");
    }

    #[tokio::test]
    async fn policy_fetch_does_not_follow_redirects() {
        let internal = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(models_body(1)))
            .mount(&internal)
            .await;
        let provider = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(
                ResponseTemplate::new(302)
                    .insert_header("Location", format!("{}/v1/models", internal.uri())),
            )
            .mount(&provider)
            .await;

        let policy = OutboundDestinationPolicy::new(false, None).unwrap();
        let got = fetch_models_via_policy(
            &policy,
            "llamacpp",
            &format!("{}/v1", provider.uri()),
            Some("test-key"),
            &ModelListLimits::default(),
        )
        .await;
        assert!(got.is_none());
        assert_eq!(provider.received_requests().await.unwrap().len(), 1);
        assert_eq!(
            internal.received_requests().await.unwrap().len(),
            0,
            "the redirect target must never be contacted"
        );
    }

    #[tokio::test]
    async fn policy_fetch_denies_prohibited_urls_without_a_request() {
        let policy = OutboundDestinationPolicy::new(false, None).unwrap();
        for raw in [
            "http://user:pass@127.0.0.1:1/v1",
            "http://127.0.0.1:1/v1?token=1",
            "ftp://127.0.0.1/v1",
            "http://169.254.169.254/v1",
        ] {
            assert!(
                fetch_models_via_policy(
                    &policy,
                    "llamacpp",
                    raw,
                    Some("k"),
                    &ModelListLimits::default()
                )
                .await
                .is_none(),
                "{raw}"
            );
        }
    }

    #[tokio::test]
    async fn policy_fetcher_through_catalog_caches_one_policy_checked_fetch() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(models_body(64_000)))
            .expect(1)
            .mount(&server)
            .await;
        let policy = Arc::new(OutboundDestinationPolicy::new(false, None).unwrap());
        let base = format!("{}/v1", server.uri());
        let fetcher = policy_fetcher(policy, "llamacpp".into(), base.clone(), Some("k".into()));
        let catalog = ProviderModelCatalog::default();
        let k = CatalogKey::new("llamacpp", &base, Some("k"));
        for _ in 0..3 {
            let got = catalog.lookup(&k, fetcher.clone()).await.expect("snapshot");
            assert_eq!(got.models[0].context.runtime, Some(64_000));
        }
    }
}
