//! Apply a page on the fenced checkpoint transaction. Keep mixed rows in input order.
use super::stage::PreparedRow;
use super::*;

impl PgEmbeddingImportRepository {
    pub(super) async fn apply_page(
        &self,
        tx: &mut PgConnection,
        set: &ImportSetInfo,
        manifest: &EmbeddingImportManifest,
        report: &mut EmbeddingImportRunReport,
        rows: Vec<PreparedRow>,
        start: usize,
    ) -> Result<()> {
        let mut profiles = Vec::new();
        let mut deletions = Vec::new();
        let mut base = start;
        for (index, row) in rows.into_iter().enumerate() {
            match row {
                PreparedRow::Profile(row) => {
                    self.apply_deletion_batch(tx, set.id, report, &mut deletions)
                        .await?;
                    if profiles.is_empty() {
                        base = start + index;
                    }
                    profiles.push(row);
                }
                PreparedRow::Deletion(row) => {
                    self.apply_profile_batch(tx, set.id, manifest, base, report, &mut profiles)
                        .await?;
                    deletions.push(row);
                }
                PreparedRow::Rejected(entity, reason) => {
                    push_rejection(report, entity, reason);
                }
            }
        }
        self.apply_profile_batch(tx, set.id, manifest, base, report, &mut profiles)
            .await?;
        self.apply_deletion_batch(tx, set.id, report, &mut deletions)
            .await
    }

    async fn apply_profile_batch(
        &self,
        tx: &mut PgConnection,
        set_id: Uuid,
        manifest: &EmbeddingImportManifest,
        start: usize,
        report: &mut EmbeddingImportRunReport,
        batch: &mut Vec<ValidProfileRow>,
    ) -> Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        let rows = std::mem::take(batch);
        let source_upserts = PgSourceUpsertRepository::new(self.pool.clone());
        let mut vector_rows = Vec::with_capacity(rows.len());
        let mut grouped: HashMap<String, Vec<(usize, ValidProfileRow)>> = HashMap::new();
        for (index, row) in rows.into_iter().enumerate() {
            grouped
                .entry(row.source.clone())
                .or_default()
                .push((index, row));
        }

        for (source, group) in grouped {
            for chunk in group.chunks(SOURCE_UPSERT_BATCH_ROWS) {
                let request = SourceUpsertRequest {
                    source_namespace: source.clone(),
                    source_id: Some(source.clone()),
                    source_schema_version: "embedding-profile-run-v1".to_string(),
                    import_run_id: manifest.run_id.clone(),
                    batch_id: Some(format!("profile-v1:{set_id}:{}", start + chunk[0].0)),
                    workspace_id: None,
                    checkpoint: None,
                    dry_run: false,
                    policy: SourceUpsertPolicy::Replace,
                    items: chunk
                        .iter()
                        .map(|(_, row)| SourceUpsertItem {
                            external_id: row.entity_id.clone(),
                            content: source_upsert_content(row),
                            content_digest: None,
                            caller_stable_id: None,
                            title: None,
                            format: "markdown".to_string(),
                            metadata: source_upsert_metadata(row),
                            policy: None,
                        })
                        .collect(),
                };
                let receipt = source_upserts.upsert_tx(tx, request).await?;
                for item in receipt.items {
                    let row = &chunk[item.index].1;
                    match item.outcome {
                        SourceUpsertItemOutcome::Conflict | SourceUpsertItemOutcome::Rejected => {
                            push_rejection(
                                report,
                                row.entity_id.clone(),
                                item.reason_code
                                    .unwrap_or_else(|| "source upsert rejected row".to_string()),
                            );
                        }
                        _ => {
                            if let Some(note_id) = item.note_id {
                                vector_rows.push(EntityProfileVectorRow {
                                    note_id,
                                    profile_hash: row.profile_hash.clone(),
                                    template_version: row.template_version.clone(),
                                    profile_text: row.profile_text.clone(),
                                    vector: Vector::from(row.embedding.clone()),
                                });
                            } else {
                                push_rejection(
                                    report,
                                    row.entity_id.clone(),
                                    "source upsert did not return a note id".to_string(),
                                );
                            }
                        }
                    }
                }
            }
        }

        let outcome = upsert_profile_vectors_tx(tx, set_id, vector_rows).await?;
        observe_outcome(report, outcome);
        Ok(())
    }

    async fn apply_deletion_batch(
        &self,
        tx: &mut PgConnection,
        set_id: Uuid,
        report: &mut EmbeddingImportRunReport,
        batch: &mut Vec<ValidDeletionRow>,
    ) -> Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        let rows = std::mem::take(batch);
        for row in rows {
            let note_id =
                crate::note_id_for_source_identity_tx(tx, &row.source, &row.entity_id).await;
            match note_id {
                Ok(note_id) => {
                    let mut outcome = delete_profile_vector_tx(tx, set_id, note_id).await?;
                    if outcome.deleted == 0 {
                        outcome.unchanged = 1;
                    }
                    observe_outcome(report, outcome);
                }
                Err(Error::NotFound(_)) => push_rejection(
                    report,
                    row.entity_id,
                    "source entity not found for deletion".to_string(),
                ),
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}
