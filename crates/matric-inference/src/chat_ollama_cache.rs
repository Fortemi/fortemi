//! Bounded, single-flight cache of Ollama `/api/tags` discovery (#1347).
//!
//! Chat needs Ollama's installed-model metadata (family, parameter size) only
//! to *describe* models. That optional enrichment must never sit on the
//! generation path, so [`OllamaDiscoveryCache`] mirrors the timing semantics of
//! [`ProviderModelCatalog`](crate::chat_catalog::ProviderModelCatalog) for the
//! richer [`DiscoveryResult`]:
//!
//! - entries are keyed like the provider catalog (provider id, normalized
//!   registered base URL, credential fingerprint), so a hot-swapped Ollama URL
//!   never reuses another configuration's data;
//! - concurrent callers share one in-flight refresh per key (single flight),
//!   run in a background task bounded by [`CatalogConfig::refresh_deadline`];
//! - failed refreshes back off for [`CatalogConfig::negative_ttl`]. An empty
//!   response preserves a nonempty inventory only until its original age
//!   reaches [`CatalogConfig::max_stale`]. The next success can be empty.
//! - [`peek`](OllamaDiscoveryCache::peek) never waits: it returns what is cached
//!   and, when needed, starts a background refresh. [`lookup`](OllamaDiscoveryCache::lookup)
//!   additionally waits at most the caller's bound for a cold fetch.
//!
//! The fetcher supplied by the caller is responsible for destination-policy
//! authorization (`ModelDiscovery::via_policy`), the response byte cap and the
//! request deadline; the cache stores only the parsed result.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::FutureExt;
use tokio::sync::watch;
use tokio::time::Instant;
use tracing::warn;

use crate::chat_catalog::{CatalogConfig, CatalogKey};
use crate::discovery::{DiscoveryResult, DISCOVERY_TIMEOUT};

/// Boxed future produced by a [`DiscoveryFetcher`].
pub type DiscoveryFetchFuture =
    Pin<Box<dyn Future<Output = Option<DiscoveryResult>> + Send + 'static>>;

/// Performs one policy-authorized discovery. Called at most once per refresh.
pub type DiscoveryFetcher = Arc<dyn Fn() -> DiscoveryFetchFuture + Send + Sync>;

/// A cached discovery result.
#[derive(Clone)]
pub struct DiscoverySnapshot {
    /// The parsed discovery result.
    pub result: Arc<DiscoveryResult>,
    /// True when the value is past its fresh TTL.
    pub stale: bool,
}

impl std::fmt::Debug for DiscoverySnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscoverySnapshot")
            .field("model_count", &self.result.models.len())
            .field("stale", &self.stale)
            .finish()
    }
}

struct CachedValue {
    result: Arc<DiscoveryResult>,
    fetched_at: Instant,
}

#[derive(Default)]
struct Slot {
    value: Option<CachedValue>,
    retry_at: Option<Instant>,
    inflight: Option<watch::Receiver<bool>>,
}

/// Shared Ollama discovery cache. Cheap to clone; clones share one cache.
#[derive(Clone)]
pub struct OllamaDiscoveryCache {
    slots: Arc<Mutex<HashMap<CatalogKey, Slot>>>,
    config: CatalogConfig,
}

impl std::fmt::Debug for OllamaDiscoveryCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OllamaDiscoveryCache")
            .field("slots", &self.slots.lock().map(|s| s.len()).unwrap_or(0))
            .finish()
    }
}

impl Default for OllamaDiscoveryCache {
    fn default() -> Self {
        // The installed-model list changes when an operator pulls a model, so
        // its fresh window is shorter than the provider-context catalog's.
        Self::new(CatalogConfig {
            fresh_ttl: Duration::from_secs(30),
            refresh_deadline: DISCOVERY_TIMEOUT + Duration::from_secs(5),
            ..CatalogConfig::default()
        })
    }
}

enum Plan {
    Ready(Option<DiscoverySnapshot>),
    Wait(watch::Receiver<bool>),
}

impl OllamaDiscoveryCache {
    /// Create an empty cache.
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

    /// Return cached (fresh or stale) discovery without ever waiting on I/O.
    /// When the value is missing or expired and no refresh is running or backing
    /// off, one background refresh starts. `None` means nothing usable is cached.
    pub fn peek(&self, key: &CatalogKey, fetcher: DiscoveryFetcher) -> Option<DiscoverySnapshot> {
        match self.plan(key, fetcher) {
            Plan::Ready(snapshot) => snapshot,
            Plan::Wait(_) => None,
        }
    }

    /// Like [`peek`](Self::peek), but with nothing cached waits at most `wait`
    /// for the in-flight refresh (which keeps running afterwards).
    pub async fn lookup(
        &self,
        key: &CatalogKey,
        fetcher: DiscoveryFetcher,
        wait: Duration,
    ) -> Option<DiscoverySnapshot> {
        match self.plan(key, fetcher) {
            Plan::Ready(snapshot) => snapshot,
            Plan::Wait(mut rx) => {
                let _ = tokio::time::timeout(wait, rx.wait_for(|done| *done)).await;
                let slots = self.slots.lock().ok()?;
                let value = slots.get(key)?.value.as_ref()?;
                let age = value.fetched_at.elapsed();
                (age < self.config.max_stale).then(|| DiscoverySnapshot {
                    result: value.result.clone(),
                    stale: age >= self.config.fresh_ttl,
                })
            }
        }
    }

    fn plan(&self, key: &CatalogKey, fetcher: DiscoveryFetcher) -> Plan {
        let now = Instant::now();
        let mut spawn: Option<watch::Sender<bool>> = None;
        let plan = {
            let Ok(mut slots) = self.slots.lock() else {
                return Plan::Ready(None);
            };
            if !slots.contains_key(key) && slots.len() >= self.config.max_slots {
                let max_stale = self.config.max_stale;
                slots.retain(|_, slot| {
                    slot.inflight.is_some()
                        || slot
                            .value
                            .as_ref()
                            .is_some_and(|v| now.duration_since(v.fetched_at) < max_stale)
                });
                if slots.len() >= self.config.max_slots {
                    return Plan::Ready(None);
                }
            }
            let slot = slots.entry(key.clone()).or_default();
            let age = slot
                .value
                .as_ref()
                .map(|v| now.duration_since(v.fetched_at));
            if let (Some(value), Some(age)) = (slot.value.as_ref(), age) {
                if age < self.config.fresh_ttl {
                    return Plan::Ready(Some(DiscoverySnapshot {
                        result: value.result.clone(),
                        stale: false,
                    }));
                }
            }
            let backing_off = slot.retry_at.is_some_and(|retry_at| now < retry_at);
            if slot.inflight.is_none() && !backing_off {
                let (tx, rx) = watch::channel(false);
                slot.inflight = Some(rx);
                spawn = Some(tx);
            }
            match (slot.value.as_ref(), age) {
                (Some(value), Some(age)) if age < self.config.max_stale => {
                    Plan::Ready(Some(DiscoverySnapshot {
                        result: value.result.clone(),
                        stale: true,
                    }))
                }
                _ => match slot.inflight.clone() {
                    Some(rx) => Plan::Wait(rx),
                    None => Plan::Ready(None),
                },
            }
        };
        if let Some(done) = spawn {
            self.spawn_refresh(key.clone(), fetcher, done);
        }
        plan
    }

    fn spawn_refresh(&self, key: CatalogKey, fetcher: DiscoveryFetcher, done: watch::Sender<bool>) {
        let slots = self.slots.clone();
        let config = self.config;
        tokio::spawn(async move {
            // A panicking or hung fetcher must never leave the slot in flight.
            let fetch = async move { fetcher().await };
            let outcome = tokio::time::timeout(
                config.refresh_deadline,
                std::panic::AssertUnwindSafe(fetch).catch_unwind(),
            )
            .await;
            let result = match outcome {
                Ok(Ok(result)) => result,
                Ok(Err(_)) => {
                    warn!("Ollama discovery cache fetch panicked");
                    None
                }
                Err(_) => {
                    warn!("Ollama discovery cache fetch exceeded its deadline");
                    None
                }
            };
            if let Ok(mut slots) = slots.lock() {
                if let Some(slot) = slots.get_mut(&key) {
                    slot.inflight = None;
                    let now = Instant::now();
                    match (result, &slot.value) {
                        (Some(r), Some(value))
                            if r.models.is_empty()
                                && !value.result.models.is_empty()
                                && now.duration_since(value.fetched_at) < config.max_stale =>
                        {
                            warn!("Ollama discovery refresh returned no models; keeping the cached list");
                            // A transient empty response must not delay the next
                            // lookup past the original inventory's expiration.
                            slot.retry_at = Some(
                                (now + config.negative_ttl)
                                    .min(value.fetched_at + config.max_stale),
                            );
                        }
                        (Some(result), _) => {
                            slot.value = Some(CachedValue {
                                result: Arc::new(result),
                                fetched_at: now,
                            });
                            slot.retry_at = None;
                        }
                        (None, _) => slot.retry_at = Some(now + config.negative_ttl),
                    }
                }
            }
            let _ = done.send(true);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::DiscoveredModel;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn cfg() -> CatalogConfig {
        CatalogConfig {
            fresh_ttl: Duration::from_millis(100),
            negative_ttl: Duration::from_millis(50),
            max_stale: Duration::from_millis(500),
            cold_wait: Duration::from_millis(100),
            refresh_deadline: Duration::from_millis(300),
            max_slots: 2,
        }
    }

    fn key() -> CatalogKey {
        CatalogKey::new("ollama", "http://ollama.test:11434/", None)
    }

    fn model(name: &str) -> DiscoveredModel {
        DiscoveredModel {
            name: name.to_string(),
            size: 4_200_000_000,
            family: Some("testfam".to_string()),
            parameter_size: Some("7B".to_string()),
            quantization: Some("Q4_K_M".to_string()),
            context_window: None,
            has_known_capabilities: false,
            capabilities: None,
        }
    }

    fn result(n: usize) -> DiscoveryResult {
        DiscoveryResult {
            models: (0..n).map(|i| model(&format!("m{i}"))).collect(),
            embedding_models: Vec::new(),
            generation_models: (0..n).map(|i| format!("m{i}")).collect(),
            recommended_models: Vec::new(),
            discovered_at: String::new(),
        }
    }

    fn fetcher(calls: Arc<AtomicUsize>, delay: Duration, ok: bool) -> DiscoveryFetcher {
        Arc::new(move || {
            let calls = calls.clone();
            Box::pin(async move {
                calls.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(delay).await;
                ok.then(|| result(1))
            })
        })
    }

    #[tokio::test(start_paused = true)]
    async fn delayed_waiter_reports_stale_at_fresh_ttl() {
        let cache = OllamaDiscoveryCache::new(cfg());
        let k = key();
        let waiter = cache.lookup(
            &k,
            Arc::new(|| Box::pin(async { Some(result(1)) })),
            cfg().cold_wait,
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
    async fn peek_on_a_cold_cache_returns_immediately_and_fills_in_the_background() {
        let calls = Arc::new(AtomicUsize::new(0));
        let cache = OllamaDiscoveryCache::new(cfg());
        let f = fetcher(calls.clone(), Duration::from_millis(40), true);
        let started = std::time::Instant::now();
        assert!(cache.peek(&key(), f.clone()).is_none());
        assert!(started.elapsed() < Duration::from_millis(30));
        // Concurrent peeks share the one in-flight refresh.
        assert!(cache.peek(&key(), f.clone()).is_none());
        tokio::time::sleep(Duration::from_millis(100)).await;
        let warm = cache.peek(&key(), f).unwrap();
        assert!(!warm.stale);
        assert_eq!(calls.load(Ordering::SeqCst), 1, "single flight");
    }

    #[tokio::test]
    async fn peek_never_waits_on_a_hung_fetch_and_the_hang_is_bounded() {
        let cache = OllamaDiscoveryCache::new(cfg());
        let calls = Arc::new(AtomicUsize::new(0));
        let hung = fetcher(calls.clone(), Duration::from_secs(30), true);
        let started = std::time::Instant::now();
        assert!(cache.peek(&key(), hung.clone()).is_none());
        assert!(started.elapsed() < Duration::from_millis(30));
        // After the refresh deadline the slot is free again (and backing off).
        tokio::time::sleep(Duration::from_millis(450)).await;
        assert!(cache.peek(&key(), hung).is_none());
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn expired_value_is_served_stale_and_survives_failures_until_max_stale() {
        let calls = Arc::new(AtomicUsize::new(0));
        let cache = OllamaDiscoveryCache::new(cfg());
        let good = fetcher(calls.clone(), Duration::ZERO, true);
        let bad = fetcher(calls.clone(), Duration::ZERO, false);
        assert!(cache
            .lookup(&key(), good, Duration::from_millis(100))
            .await
            .is_some());
        tokio::time::sleep(Duration::from_millis(120)).await;
        let served = cache.peek(&key(), bad.clone()).unwrap();
        assert!(served.stale);
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(
            cache.peek(&key(), bad.clone()).unwrap().stale,
            "kept on error"
        );
        tokio::time::sleep(Duration::from_millis(450)).await;
        assert!(cache.peek(&key(), bad).is_none(), "dropped after max_stale");
    }

    #[tokio::test]
    async fn lookup_waits_at_most_its_bound_for_a_cold_fetch() {
        let cache = OllamaDiscoveryCache::new(cfg());
        let calls = Arc::new(AtomicUsize::new(0));
        let slow = fetcher(calls, Duration::from_secs(5), true);
        let started = std::time::Instant::now();
        assert!(cache
            .lookup(&key(), slow, Duration::from_millis(60))
            .await
            .is_none());
        assert!(started.elapsed() < Duration::from_millis(250));
    }

    #[tokio::test]
    async fn keys_are_isolated_by_base_url_and_slots_are_bounded() {
        let calls = Arc::new(AtomicUsize::new(0));
        let cache = OllamaDiscoveryCache::new(cfg());
        let f = fetcher(calls.clone(), Duration::ZERO, true);
        let a = CatalogKey::new("ollama", "http://a.test", None);
        let b = CatalogKey::new("ollama", "http://b.test", None);
        let c = CatalogKey::new("ollama", "http://c.test", None);
        assert!(cache
            .lookup(&a, f.clone(), Duration::from_millis(100))
            .await
            .is_some());
        assert!(cache
            .lookup(&b, f.clone(), Duration::from_millis(100))
            .await
            .is_some());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(cache.peek(&c, f).is_none(), "over max_slots is refused");
        assert_eq!(cache.len(), 2);
    }

    #[tokio::test]
    async fn a_panicking_fetcher_frees_the_slot() {
        let cache = OllamaDiscoveryCache::new(cfg());
        let boom: DiscoveryFetcher = Arc::new(|| panic!("constructor panic"));
        assert!(cache.peek(&key(), boom).is_none());
        tokio::time::sleep(Duration::from_millis(100)).await;
        let calls = Arc::new(AtomicUsize::new(0));
        let ok = fetcher(calls, Duration::ZERO, true);
        assert!(cache.peek(&key(), ok.clone()).is_none());
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(cache.peek(&key(), ok).is_some());
    }

    /// Fetcher answering `outcomes` in order (the last repeats): `Some(n)` is a
    /// successful discovery of `n` models, `None` a failure.
    fn scripted(calls: Arc<AtomicUsize>, outcomes: Vec<Option<usize>>) -> DiscoveryFetcher {
        Arc::new(move || {
            let i = calls.fetch_add(1, Ordering::SeqCst);
            let outcome = outcomes[i.min(outcomes.len() - 1)];
            Box::pin(async move { outcome.map(result) })
        })
    }

    #[tokio::test]
    async fn empty_success_preserves_a_non_empty_snapshot_within_max_stale() {
        let calls = Arc::new(AtomicUsize::new(0));
        let cache = OllamaDiscoveryCache::new(cfg());
        let f = scripted(calls.clone(), vec![Some(2), Some(0)]);
        let first = cache
            .lookup(&key(), f.clone(), Duration::from_millis(100))
            .await
            .unwrap();
        assert_eq!(first.result.models.len(), 2);
        assert_eq!(first.result.models[0].name, "m0");

        // Expire the fresh window; the refresh succeeds with no models.
        tokio::time::sleep(Duration::from_millis(120)).await;
        let served = cache.peek(&key(), f.clone()).unwrap();
        assert!(served.stale);
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 2, "the refresh ran");

        // The non-empty list is preserved with its model identity/metadata.
        let kept = cache.peek(&key(), f).unwrap();
        assert!(kept.stale, "still the old, expired snapshot");
        assert_eq!(kept.result.models.len(), 2);
        assert_eq!(kept.result.models[1].name, "m1");
        assert_eq!(kept.result.models[1].family.as_deref(), Some("testfam"));
        assert_eq!(kept.result.models[1].parameter_size.as_deref(), Some("7B"));
        assert_eq!(kept.result.generation_models, vec!["m0", "m1"]);
    }

    #[tokio::test]
    async fn empty_refresh_backs_off_and_preserved_snapshot_stops_at_original_max_stale() {
        let calls = Arc::new(AtomicUsize::new(0));
        let cache = OllamaDiscoveryCache::new(cfg());
        let f = scripted(calls.clone(), vec![Some(1), Some(0)]);
        assert!(cache
            .lookup(&key(), f.clone(), Duration::from_millis(100))
            .await
            .is_some());
        tokio::time::sleep(Duration::from_millis(120)).await;
        // Triggers the (empty) refresh; it is treated as a failure.
        assert!(cache.peek(&key(), f.clone()).unwrap().stale);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        // Within the failure backoff no new refresh is started.
        assert_eq!(
            cache.peek(&key(), f.clone()).unwrap().result.models.len(),
            1
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2, "backing off");

        // Past the backoff another refresh may run, but a repeated empty
        // success still never extends the original timestamp.
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(cache.peek(&key(), f.clone()).unwrap().stale);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 3);

        // ~200ms elapsed; wait past the original 500ms max_stale boundary.
        tokio::time::sleep(Duration::from_millis(350)).await;
        assert!(
            cache.peek(&key(), f).is_none(),
            "dropped at the original max_stale, not extended by empty refreshes"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn repeated_empty_refreshes_replace_a_warm_inventory_after_max_stale() {
        let config = cfg();
        let cache = OllamaDiscoveryCache::new(config);
        let calls = Arc::new(AtomicUsize::new(0));
        let f = scripted(calls.clone(), vec![Some(1), Some(0)]);
        let warm = cache
            .lookup(&key(), f.clone(), config.cold_wait)
            .await
            .unwrap();
        assert_eq!(warm.result.models.len(), 1);
        let expires = Instant::now() + config.max_stale;

        // The last empty refresh's normal backoff would outlive the snapshot.
        tokio::time::sleep(config.fresh_ttl).await;
        assert!(cache.peek(&key(), f.clone()).unwrap().stale);
        tokio::time::sleep_until(expires - config.negative_ttl / 2).await;
        assert_eq!(
            cache.peek(&key(), f.clone()).unwrap().result.models.len(),
            1
        );
        tokio::time::sleep_until(expires).await;
        assert_eq!(calls.load(Ordering::SeqCst), 3);

        let empty = cache
            .lookup(&key(), f.clone(), config.cold_wait)
            .await
            .expect("expired inventory must accept a valid empty response");
        assert!(!empty.stale);
        assert!(empty.result.models.is_empty());
        assert!(empty.result.generation_models.is_empty());
        assert!(cache.peek(&key(), f).unwrap().result.models.is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn non_empty_refresh_after_a_non_empty_snapshot_replaces_it() {
        let calls = Arc::new(AtomicUsize::new(0));
        let cache = OllamaDiscoveryCache::new(cfg());
        let f = scripted(calls.clone(), vec![Some(1), Some(3)]);
        assert_eq!(
            cache
                .lookup(&key(), f.clone(), Duration::from_millis(100))
                .await
                .unwrap()
                .result
                .models
                .len(),
            1
        );
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert!(cache.peek(&key(), f.clone()).unwrap().stale);
        tokio::time::sleep(Duration::from_millis(30)).await;
        let fresh = cache.peek(&key(), f).unwrap();
        assert!(!fresh.stale);
        assert_eq!(fresh.result.models.len(), 3);
    }

    #[tokio::test]
    async fn cold_empty_success_is_cached_as_empty() {
        let calls = Arc::new(AtomicUsize::new(0));
        let cache = OllamaDiscoveryCache::new(cfg());
        let f = scripted(calls.clone(), vec![Some(0)]);
        let snapshot = cache
            .lookup(&key(), f.clone(), Duration::from_millis(100))
            .await
            .expect("a cold empty success is a valid snapshot");
        assert!(snapshot.result.models.is_empty());
        assert!(!snapshot.stale);
        // Fresh: served without another fetch.
        assert!(cache.peek(&key(), f).is_some());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
