//! Check live SSE delivery on both sides of the validated credential expiry.

use super::*;
use std::time::Duration;
use tokio::time::timeout;

pub(super) async fn assert_stream_expires(
    state: &AppState,
    response: Response,
    selected: &(String, String),
    expiry: DateTime<Utc>,
    tenant: Option<Uuid>,
) {
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body().into_data_stream();
    emit(&state.event_bus, Some(&selected.0), tenant, Uuid::new_v4());
    assert_eq!(next_frame(&mut stream).await["archive_schema"], selected.1);

    // Poll through expiry so an early disconnect cannot pass unnoticed.
    let remaining = (expiry - Utc::now()).to_std().unwrap_or_default();
    let frame = match timeout(remaining + Duration::from_millis(20), stream.next()).await {
        Ok(frame) => frame,
        Err(_) => {
            // Probe any still-open stream with a matching post-expiry event.
            emit(&state.event_bus, Some(&selected.0), tenant, Uuid::new_v4());
            timeout(Duration::from_secs(1), stream.next())
                .await
                .unwrap_or_else(|_| panic!("SSE stream still open over 1s after expiry {expiry}"))
        }
    };
    let ended = Utc::now();
    assert!(
        frame.is_none(),
        "unexpected SSE frame or error after initial delivery, expected EOF at {expiry}"
    );
    assert!(
        ended >= expiry,
        "SSE stream ended at {ended} before validated expiry {expiry}"
    );
}
