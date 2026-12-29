//! Process-local admission. Only startup configuration can allocate buckets.
//! Governor applies one quota per limiter, so each override owns its own limiter.

use std::collections::BTreeMap;
use std::time::Duration;

use axum::{
    extract::Request,
    http::{header, HeaderValue},
    middleware::Next,
    response::Response,
};
use governor::{
    clock::{Clock, DefaultClock},
    middleware::StateInformationMiddleware,
    DefaultDirectRateLimiter, RateLimiter,
};
use serde::de::{Error, MapAccess, Visitor};
use serde::Deserializer;

use crate::{global_rate_quota::quota_for_requests, Auth, AuthPrincipal, RateLimitConfig};

pub(super) type Overrides = BTreeMap<String, u32>;

pub(super) fn parse_overrides(raw: Option<&str>) -> anyhow::Result<Overrides> {
    let Some(raw) = raw else {
        return Ok(Overrides::new());
    };

    // Deserializing straight to a map would silently accept duplicate quotas.
    struct Clients;
    impl<'de> Visitor<'de> for Clients {
        type Value = Overrides;

        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a JSON object mapping client IDs to request counts")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Overrides, A::Error> {
            let mut clients = Overrides::new();
            while let Some((id, limit)) = map.next_entry::<String, u32>()? {
                if id.is_empty() || id.len() > 256 || !id.bytes().all(|b| b.is_ascii_graphic()) {
                    return Err(A::Error::custom("invalid client ID"));
                }
                if !(1..=crate::MAX_RATE_LIMIT_REQUESTS).contains(&limit) {
                    return Err(A::Error::custom("invalid request count"));
                }
                if clients.insert(id, limit).is_some() {
                    return Err(A::Error::custom("duplicate client ID"));
                }
            }
            Ok(clients)
        }
    }

    let mut json = serde_json::Deserializer::from_str(raw);
    json.deserialize_map(Clients)
        .and_then(|map| json.end().map(|_| map))
        .map_err(|err| anyhow::anyhow!("RATE_LIMIT_CLIENT_OVERRIDES: {err}"))
}

// Use only extensions populated by auth_middleware. A missing OIDC azp must
// never fall through to the synthetic OAuth client used by the auth bridge.
fn client_id(request: &Request) -> Option<&str> {
    let extensions = request.extensions();
    #[cfg(feature = "hosted-auth")]
    {
        use matric_api::external_oidc::{CredentialClass, RequestPrincipal};
        if let Some(context) = extensions.get::<fortemi_auth_core::AuthContext>() {
            return context.token_attribution.as_ref()?.azp.as_deref();
        }
        if let Some(principal) = extensions.get::<RequestPrincipal>() {
            match principal.credential_class {
                CredentialClass::Oidc => return principal.azp.as_deref(),
                CredentialClass::Pat => return None,
                CredentialClass::Legacy => {}
            }
        }
    }
    match &extensions.get::<Auth>()?.principal {
        AuthPrincipal::OAuthClient { client_id, .. } => Some(client_id),
        AuthPrincipal::ApiKey { .. } | AuthPrincipal::Anonymous => None,
    }
}

struct Bucket {
    limit: u32,
    limiter: DefaultDirectRateLimiter<StateInformationMiddleware>,
    #[cfg(feature = "otel")]
    slot: i64,
}

impl Bucket {
    fn new(limit: u32, period_secs: u64, _slot: usize) -> anyhow::Result<Self> {
        let quota = quota_for_requests(limit, period_secs)?;
        Ok(Self {
            limit,
            limiter: RateLimiter::direct(quota).with_middleware(),
            #[cfg(feature = "otel")]
            slot: _slot as i64,
        })
    }
}

pub(super) struct RateLimits {
    default: Bucket,
    clients: BTreeMap<String, Bucket>,
    period_secs: u64,
    #[cfg(feature = "otel")]
    metrics: Metrics,
}

#[derive(Clone, Copy, serde::Serialize)]
pub(super) struct Capacity {
    limit: u32,
    remaining: u32,
    period_secs: u64,
}

impl RateLimits {
    pub(super) fn new(config: RateLimitConfig) -> anyhow::Result<Self> {
        let period_secs = config.period_secs;
        let mut clients = BTreeMap::new();
        for (index, (id, limit)) in config.overrides.into_iter().enumerate() {
            clients.insert(id, Bucket::new(limit, period_secs, index + 1)?);
        }
        Ok(Self {
            default: Bucket::new(config.requests, period_secs, 0)?,
            clients,
            period_secs,
            #[cfg(feature = "otel")]
            metrics: Metrics::new(&opentelemetry::global::meter(
                matric_core::telemetry::INSTRUMENTATION_SCOPE,
            )),
        })
    }

    pub(super) fn has_overrides(&self) -> bool {
        !self.clients.is_empty()
    }

    fn check(&self, id: Option<&str>) -> (Capacity, Option<Duration>) {
        let bucket = id
            .and_then(|id| self.clients.get(id))
            .unwrap_or(&self.default);
        let (remaining, wait) = match bucket.limiter.check() {
            Ok(state) => (state.remaining_burst_capacity(), None),
            Err(denied) => (
                0,
                Some(denied.wait_time_from(DefaultClock::default().now())),
            ),
        };
        let capacity = Capacity {
            limit: bucket.limit,
            remaining,
            period_secs: self.period_secs,
        };
        #[cfg(feature = "otel")]
        if self.has_overrides() {
            self.metrics.record(bucket.slot, capacity);
        }
        (capacity, wait)
    }

    pub(super) async fn admit(&self, mut request: Request, next: Next) -> Response {
        let keyed = self.has_overrides();
        let id = if keyed && !crate::is_auth_exempt(request.method(), request.uri().path()) {
            client_id(&request)
        } else {
            None
        };
        let (capacity, wait) = self.check(id);
        let mut response = if let Some(wait) = wait {
            tracing::warn!("Rate limit exceeded");
            crate::rate_limit_rejection_response(wait)
        } else {
            if keyed {
                request.extensions_mut().insert(capacity);
            }
            next.run(request).await
        };
        if keyed {
            // Even cacheable reference data now carries caller-specific fields.
            response
                .headers_mut()
                .append(header::VARY, HeaderValue::from_static("Authorization"));
            // A continuously replenished bucket has no fixed window reset.
            // Only advertise a retry delay when governor actually denies a request.
            let mut state = format!("\"api\";r={}", capacity.remaining);
            if let Some(wait) = wait {
                state.push_str(&format!(";t={}", crate::retry_after_delay_seconds(wait)));
            }
            crate::insert_quota_headers(
                &mut response,
                format!("\"api\";q={};w={}", capacity.limit, capacity.period_secs),
                state,
            );
        }
        response
    }
}

#[cfg(feature = "otel")]
struct Metrics {
    limit: opentelemetry::metrics::Gauge<u64>,
    remaining: opentelemetry::metrics::Gauge<u64>,
}

#[cfg(feature = "otel")]
impl Metrics {
    fn new(meter: &opentelemetry::metrics::Meter) -> Self {
        use matric_core::telemetry::metric_names;
        Self {
            limit: meter
                .u64_gauge(metric_names::RATE_LIMIT_LIMIT)
                .with_unit("{request}")
                .build(),
            remaining: meter
                .u64_gauge(metric_names::RATE_LIMIT_REMAINING)
                .with_unit("{request}")
                .build(),
        }
    }

    fn record(&self, slot: i64, capacity: Capacity) {
        // Zero is the default. Other slots follow sorted configuration keys.
        // Neither token claims nor operator-supplied IDs become metric labels.
        let attrs = [opentelemetry::KeyValue::new(
            matric_core::telemetry::attribute_names::RATE_LIMIT_BUCKET,
            slot,
        )];
        self.limit.record(capacity.limit.into(), &attrs);
        self.remaining.record(capacity.remaining.into(), &attrs);
    }
}

#[cfg(test)]
mod tests;
