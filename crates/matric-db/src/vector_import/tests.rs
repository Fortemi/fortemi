use super::*;
use serde_json::json;

fn stored_report(status: &str) -> Value {
    json!({
        "run_id": "run-42",
        "status": status,
        "inserted": 12,
        "updated": 3,
        "unchanged": 4,
        "deleted": 2,
        "rejected": {"total": 1, "rows": [{"entity_id": "bad", "reason": "invalid"}]}
    })
}

#[test]
fn legacy_unfinished_applying_report_uses_actual_row_identity() {
    for run_id in ["run-42", "other-run"] {
        let decoded =
            EmbeddingImportRunReport::decode_stored(json!({}), run_id, "applying", None).unwrap();
        assert_eq!(
            serde_json::to_value(decoded).unwrap(),
            json!({
                "run_id": run_id, "status": "applying",
                "inserted": 0, "updated": 0, "unchanged": 0, "deleted": 0,
                "rejected": {"total": 0, "rows": []}
            })
        );
    }
}

#[test]
fn complete_reports_preserve_counts_and_rejections() {
    let finished = Utc::now();
    for (status, finished_at) in [
        ("applying", None),
        ("applied", Some(&finished)),
        ("failed", Some(&finished)),
    ] {
        let original = stored_report(status);
        let decoded = EmbeddingImportRunReport::decode_stored(
            original.clone(),
            "run-42",
            status,
            finished_at,
        )
        .unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), original);
    }
}

#[test]
fn legacy_sentinel_requires_unfinished_applying_row() {
    let finished = Utc::now();
    for (status, finished_at) in [
        ("applied", None),
        ("failed", None),
        ("applied", Some(&finished)),
        ("failed", Some(&finished)),
        ("applying", Some(&finished)),
    ] {
        assert!(
            matches!(
                EmbeddingImportRunReport::decode_stored(json!({}), "run-42", status, finished_at,),
                Err(Error::Config(_))
            ),
            "accepted empty {status} report"
        );
    }
}

#[test]
fn malformed_reports_are_never_replaced_with_zero_counts() {
    let mut missing_nested = stored_report("applying");
    missing_nested["rejected"]
        .as_object_mut()
        .unwrap()
        .remove("rows");
    let mut wrong_count = stored_report("applying");
    wrong_count["inserted"] = json!("12");
    let mut negative_count = stored_report("applying");
    negative_count["updated"] = json!(-1);
    let mut wrong_nested = stored_report("applying");
    wrong_nested["rejected"]["rows"] = json!({});
    let mut null_nested = stored_report("applying");
    null_nested["rejected"] = Value::Null;
    let mut missing_reason = stored_report("applying");
    missing_reason["rejected"]["rows"][0]
        .as_object_mut()
        .unwrap()
        .remove("reason");
    let mut missing_count = stored_report("applying");
    missing_count.as_object_mut().unwrap().remove("deleted");
    for value in [
        Value::Null,
        json!([]),
        json!("{}"),
        json!(0),
        json!({"run_id": "run-42"}),
        missing_nested,
        wrong_count,
        negative_count,
        wrong_nested,
        null_nested,
        missing_reason,
        missing_count,
    ] {
        for status in ["applying", "applied", "failed"] {
            assert!(
                matches!(
                    EmbeddingImportRunReport::decode_stored(value.clone(), "run-42", status, None,),
                    Err(Error::Config(_))
                ),
                "accepted malformed report: {value}"
            );
        }
    }
}

#[test]
fn report_identity_and_status_must_match_row_except_applied_replay_display() {
    let mut wrong_id = stored_report("applying");
    wrong_id["run_id"] = json!("another-run");
    for (value, status) in [
        (wrong_id, "applying"),
        (stored_report("applied"), "applying"),
        (stored_report("applying"), "failed"),
        (stored_report("already_applied"), "failed"),
        (stored_report("already_applied"), "applying"),
    ] {
        assert!(matches!(
            EmbeddingImportRunReport::decode_stored(value, "run-42", status, None,),
            Err(Error::Config(_))
        ));
    }
    let replay = stored_report("already_applied");
    let decoded = EmbeddingImportRunReport::decode_stored(
        replay.clone(),
        "run-42",
        "applied",
        Some(&Utc::now()),
    )
    .unwrap();
    assert_eq!(serde_json::to_value(decoded).unwrap(), replay);
}

fn fixture_set() -> ImportSetInfo {
    ImportSetInfo {
        archive_id: Uuid::new_v4(),
        id: Uuid::new_v4(),
        config_id: Uuid::new_v4(),
        model: "external".into(),
        vector_source: EmbeddingVectorSource::External,
        dimension: 3,
        space_id: Some("a".repeat(64)),
        space_contract: None,
    }
}

#[tokio::test]
async fn framing_cannot_hide_overlong_lines_or_change_input_identity() {
    let set = fixture_set();
    let body = format!(
        "{}\n",
        json!({"type":"deletion","entity_id":"item","source":"s","run_id":"run"})
    );
    let manifest = json!({"type":"manifest","run_id":"run","space_id":set.space_id,
        "created_at":"2026-12-29T00:00:00Z","template_version":"v1",
        "counts":{"profiles":0,"deletions":1},
        "body_sha256":hex::encode(Sha256::digest(&body))});
    let mut identity = None;
    for ending in ["\n", "\r\n", ""] {
        let input = format!("{manifest}\n{}{ending}", body.trim_end());
        for size in [1, 5, 4096] {
            let stream =
                futures::stream::iter(input.as_bytes().chunks(size).map(Ok::<_, std::io::Error>));
            let stage = stage::upload(stream, 512, input.len(), &set).await.unwrap();
            assert_eq!(identity.get_or_insert(stage.input.clone()), &stage.input);
        }
    }
    for ending in ["\n", ""] {
        let input = format!("{manifest}\n{body}{}{ending}", " ".repeat(513));
        for size in [1, 27, 4096] {
            let stream =
                futures::stream::iter(input.as_bytes().chunks(size).map(Ok::<_, std::io::Error>));
            assert!(matches!(stage::upload(stream,512,input.len(),&set).await,
                Err(Error::InvalidInput(message)) if message.contains("line exceeds")));
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn folder_rejects_links_before_staging() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::NamedTempFile::new().unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join("manifest.json")).unwrap();
    let result = stage::folder(dir.path(), 4096, &fixture_set()).await;
    assert!(matches!(result,Err(Error::InvalidInput(message)) if message.contains("inaccessible")));
}

#[test]
fn staging_and_workers_share_bounded_capacity() {
    let mut permits = Vec::new();
    for _ in 0..4 {
        permits.push(PgEmbeddingImportRepository::reserve().unwrap());
    }
    assert!(
        matches!(PgEmbeddingImportRepository::reserve(),Err(Error::InvalidInput(message)) if message==IMPORT_BUSY)
    );
    permits.pop();
    assert!(PgEmbeddingImportRepository::reserve().is_ok());
}
