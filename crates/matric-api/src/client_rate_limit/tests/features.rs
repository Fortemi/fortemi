//! Verify the authentication bridge and exported metrics with their feature flags enabled.
use super::*;

#[cfg(feature = "hosted-auth")]
#[tokio::test]
async fn verified_azp_wins_and_missing_azp_never_uses_the_bridge_client() {
    use fortemi_auth_core::{AuthContext, Credential, JwtToken, TokenAttribution};

    let router = app(Some(limits()), false).await;
    let now = chrono::Utc::now();
    let mut context = AuthContext::new(
        uuid::Uuid::new_v4(),
        "same-user",
        Credential::Bearer(JwtToken {
            jti: None,
            algorithm: "RS256".into(),
            key_id: "test".into(),
        }),
        now,
        now + chrono::Duration::minutes(5),
        vec!["read".into()],
    );
    for (azp, limit, left, denied) in [
        (Some("web"), 1, 0, false),
        (Some("unconfigured"), 2, 1, false),
        (None, 2, 0, false),
        (Some("batch"), 3, 2, false),
        (Some("web"), 1, 0, true),
    ] {
        context.token_attribution = azp.map(|id| {
            let mut attribution = TokenAttribution::default();
            attribution.azp = Some(id.into());
            attribution
        });
        let mut req = request(STATUS, Some("batch"));
        req.extensions_mut().insert(context.clone());
        let response = router.clone().oneshot(req).await.unwrap();
        assert_capacity(&response, limit, left, denied);
    }
}

#[cfg(feature = "hosted-auth")]
#[test]
fn request_principal_distinguishes_oidc_pat_and_legacy_credentials() {
    use matric_api::external_oidc::{CredentialClass, RequestPrincipal};

    let mut req = request(STATUS, Some("batch"));
    let mut principal =
        RequestPrincipal::legacy(&req.extensions().get::<Auth>().unwrap().principal);
    req.extensions_mut().insert(principal.clone());
    assert_eq!(client_id(&req), Some("batch"));
    principal.credential_class = CredentialClass::Oidc;
    principal.azp = Some("web".into());
    req.extensions_mut().insert(principal.clone());
    assert_eq!(client_id(&req), Some("web"));
    principal.credential_class = CredentialClass::Pat;
    req.extensions_mut().insert(principal);
    assert_eq!(client_id(&req), None);
}

#[cfg(feature = "otel")]
#[tokio::test]
async fn metrics_report_each_configured_bucket_and_one_shared_default() {
    use opentelemetry::metrics::MeterProvider;
    use opentelemetry_sdk::metrics::{
        data::{AggregatedMetrics, MetricData},
        InMemoryMetricExporter, PeriodicReader, SdkMeterProvider,
    };

    let exporter = InMemoryMetricExporter::default();
    let provider = SdkMeterProvider::builder()
        .with_reader(PeriodicReader::builder(exporter.clone()).build())
        .build();
    let mut limiter = limits();
    limiter.metrics = Metrics::new(&provider.meter("test"));
    let router = app(Some(limiter), false).await;
    for id in [
        Some("batch"),
        Some("web"),
        Some("web"),
        Some("unknown"),
        None,
    ] {
        call(&router, id).await;
    }
    provider.force_flush().unwrap();
    let mut points = BTreeMap::new();
    for resource in exporter.get_finished_metrics().unwrap() {
        for scope in resource.scope_metrics() {
            for metric in scope.metrics() {
                let AggregatedMetrics::U64(MetricData::Gauge(gauge)) = metric.data() else {
                    panic!("expected an unsigned gauge");
                };
                for point in gauge.data_points() {
                    let mut attrs = point.attributes();
                    let slot = attrs.next().unwrap();
                    assert_eq!(slot.key.as_str(), "fortemi.rate_limit.bucket");
                    assert!(attrs.next().is_none());
                    points.insert(
                        (metric.name().to_owned(), slot.value.to_string()),
                        point.value(),
                    );
                }
            }
        }
    }
    assert_eq!(points.len(), 6);
    for (slot, limit, left) in [("0", 2, 0), ("1", 3, 2), ("2", 1, 0)] {
        assert_eq!(
            points[&("fortemi.rate_limit.limit".into(), slot.into())],
            limit
        );
        assert_eq!(
            points[&("fortemi.rate_limit.remaining".into(), slot.into())],
            left
        );
    }
}
