//! The session lock proves exclusion. The owner token, epoch and cursor fence
//! every page and settlement even if a previously admitted attempt is delayed.
use super::stage::Stage;
use super::*;
use sqlx::{Postgres, Transaction};

pub(super) struct Attempt {
    pub id: Uuid,
    pub owner: Uuid,
    pub epoch: i64,
    pub rows: usize,
    pub report: EmbeddingImportRunReport,
}

fn conflict() -> Error {
    Error::InvalidInput(IMPORT_INPUT_CONFLICT.into())
}

impl PgEmbeddingImportRepository {
    pub(super) async fn transaction(&self, schema: &str) -> Result<Transaction<'static, Postgres>> {
        let mut tx = self.pool.begin().await?;
        self.bind(&mut tx, schema).await?;
        Ok(tx)
    }

    pub(super) async fn bind(&self, tx: &mut PgConnection, schema: &str) -> Result<()> {
        crate::validate_schema_name(schema)?;
        sqlx::query(
            "SELECT set_config('app.current_tenant',$1,true), set_config('search_path',$2,true)",
        )
        .bind(self.tenant.to_string())
        .bind(format!("{schema}, public"))
        .execute(&mut *tx)
        .await?;
        // Refuse a missing archive table instead of falling through to public.
        let local: bool = sqlx::query_scalar(
            "SELECT current_schema()=$1 AND NOT EXISTS(
            SELECT FROM unnest($2::text[]) required(name) WHERE NOT EXISTS(
            SELECT FROM pg_class c JOIN pg_namespace n ON c.relnamespace=n.oid
            WHERE n.nspname=$1 AND c.oid=to_regclass(required.name) AND c.relname=required.name
              AND c.relrowsecurity AND c.relforcerowsecurity))",
        )
        .bind(schema)
        .bind(
            &[
                "note",
                "note_original",
                "note_revised_current",
                "embedding",
                "embedding_set",
                "embedding_import_run",
                "source_identity",
                "source_import_batch",
                "source_import_run",
                "activity_log",
            ][..],
        )
        .fetch_one(&mut *tx)
        .await?;
        if !local {
            return Err(Error::Config("embedding import archive unavailable".into()));
        }
        Ok(())
    }

    pub(super) async fn load_set(&self, schema: &str, set_ref: &str) -> Result<ImportSetInfo> {
        let mut tx = self.transaction(schema).await?;
        let set = self.resolve(&mut tx, set_ref).await?;
        tx.commit().await?;
        Ok(set)
    }

    pub(super) async fn resolve(
        &self,
        tx: &mut PgConnection,
        set_ref: &str,
    ) -> Result<ImportSetInfo> {
        let row = sqlx::query(
            "SELECT es.id, es.vector_source, ec.id AS config_id, ec.model,
            COALESCE(es.truncate_dim,ec.dimension) AS dimension, ec.space_id, ec.space_contract,
            ar.id AS archive_id FROM embedding_set es
            JOIN public.embedding_config ec ON ec.id=es.embedding_config_id AND ec.tenant_id=es.tenant_id
            JOIN public.archive_registry ar ON ar.schema_name=current_schema() AND ar.tenant_id=es.tenant_id
            JOIN public.tenant_registry t ON t.id=es.tenant_id AND t.status='active'
            WHERE es.tenant_id=$1 AND (es.id=$2 OR ($2 IS NULL AND es.slug=$3))
            FOR SHARE OF es,ec,ar",
        )
        .bind(self.tenant)
        .bind(Uuid::parse_str(set_ref).ok())
        .bind(set_ref)
        .fetch_optional(tx)
        .await?
        .ok_or_else(|| Error::NotFound("Embedding set not found".into()))?;
        Ok(ImportSetInfo {
            id: row.try_get("id")?,
            archive_id: row.try_get("archive_id")?,
            config_id: row.try_get("config_id")?,
            model: row.try_get("model")?,
            vector_source: row
                .try_get::<Option<String>, _>("vector_source")?
                .and_then(|s| s.parse().ok())
                .unwrap_or_default(),
            dimension: usize::try_from(row.try_get::<i32, _>("dimension")?)
                .map_err(|_| conflict())?,
            space_id: row.try_get("space_id")?,
            space_contract: row.try_get("space_contract")?,
        })
    }

    pub(super) async fn claim(
        &self,
        tx: &mut PgConnection,
        set: &ImportSetInfo,
        stage: &Stage,
        user: Option<Uuid>,
        kind: Option<&str>,
    ) -> Result<Attempt> {
        let manifest = &stage.manifest;
        let owner = Uuid::new_v4();
        let caller = hex::encode(Sha256::digest(
            serde_json::json!([self.caller, user, kind]).to_string(),
        ));
        let contract = hex::encode(Sha256::digest(serde_json::json!(set).to_string()));
        let existing = sqlx::query(
            "SELECT * FROM embedding_import_run WHERE tenant_id=$1
            AND set_id=$2 AND run_id=$3 FOR UPDATE",
        )
        .bind(self.tenant)
        .bind(set.id)
        .bind(&manifest.run_id)
        .fetch_optional(&mut *tx)
        .await?;
        let mut prior = None;
        if let Some(row) = existing {
            let status: String = row.try_get("status")?;
            let stored: Value = row.try_get("report")?;
            let finished: Option<DateTime<Utc>> = row.try_get("finished_at")?;
            let report = EmbeddingImportRunReport::decode_stored(
                stored.clone(),
                &manifest.run_id,
                &status,
                finished.as_ref(),
            )?;
            if row.try_get::<Option<String>, _>("input_sha256")?.as_ref() != Some(&stage.input)
                || row.try_get::<Option<Uuid>, _>("archive_id")? != Some(set.archive_id)
                || row
                    .try_get::<Option<String>, _>("contract_sha256")?
                    .as_ref()
                    != Some(&contract)
                || stored == serde_json::json!({})
            {
                return Err(conflict());
            }
            let rows = row.try_get::<i32, _>("committed_rows")? as usize;
            stage.cursor(rows)?;
            for (name, count) in [
                ("inserted_count", report.inserted),
                ("updated_count", report.updated),
                ("unchanged_count", report.unchanged),
                ("deleted_count", report.deleted),
                ("rejected_count", report.rejected.total),
            ] {
                if row.try_get::<i32, _>(name)? as usize != count {
                    return Err(conflict());
                }
            }
            let mut attempt = Attempt {
                id: row.try_get("id")?,
                owner,
                epoch: row.try_get("attempt")?,
                rows,
                report,
            };
            if status == "applied" {
                attempt.report.status = "already_applied".into();
                return Ok(attempt);
            }
            if status != "applying" {
                return Err(Error::InvalidInput(IMPORT_RUN_RETRY_UNSUPPORTED.into()));
            }
            if row.try_get::<String, _>("caller_sha256")? != caller {
                return Err(conflict());
            }
            attempt.epoch = attempt.epoch.checked_add(1).ok_or_else(conflict)?;
            prior = Some(attempt);
        }
        // Never fork past an unknown legacy writer or a partially failed run.
        let blocked: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM embedding_import_run
            WHERE tenant_id=$1 AND set_id=$2 AND run_id<>$3 AND
            (status='applying' OR (status='failed' AND committed_rows IS DISTINCT FROM 0)))",
        )
        .bind(self.tenant)
        .bind(set.id)
        .bind(&manifest.run_id)
        .fetch_one(&mut *tx)
        .await?;
        if blocked {
            return Err(conflict());
        }
        let last: Option<String> = sqlx::query_scalar(
            "SELECT run_id FROM embedding_import_run
            WHERE tenant_id=$1 AND set_id=$2 AND status='applied'
            ORDER BY finished_at DESC NULLS LAST, started_at DESC LIMIT 1",
        )
        .bind(self.tenant)
        .bind(set.id)
        .fetch_optional(&mut *tx)
        .await?;
        if last != manifest.previous_run_id {
            return Err(Error::InvalidInput(
                "embedding import run is out of order for this set".into(),
            ));
        }
        if let Some(attempt) = prior {
            let n = sqlx::query(
                "UPDATE embedding_import_run SET attempt=attempt+1,owner_id=$2
                WHERE id=$1 AND status='applying' AND attempt=$3",
            )
            .bind(attempt.id)
            .bind(owner)
            .bind(attempt.epoch - 1)
            .execute(tx)
            .await?;
            if n.rows_affected() != 1 {
                return Err(conflict());
            }
            return Ok(attempt);
        }
        let report = EmbeddingImportRunReport::applying(&manifest.run_id);
        let id = sqlx::query_scalar(
            "INSERT INTO embedding_import_run
            (set_id,run_id,previous_run_id,status,manifest,profiles_count,deletions_count,
             initiated_by_user_id,initiated_by_kind,report,input_sha256,archive_id,contract_sha256,
             caller_sha256,owner_id,attempt,committed_rows)
            VALUES($1,$2,$3,'applying',$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,1,0) RETURNING id",
        )
        .bind(set.id)
        .bind(&manifest.run_id)
        .bind(&manifest.previous_run_id)
        .bind(serde_json::json!(manifest))
        .bind(manifest.counts.profiles as i32)
        .bind(manifest.counts.deletions as i32)
        .bind(user)
        .bind(kind)
        .bind(serde_json::json!(report))
        .bind(&stage.input)
        .bind(set.archive_id)
        .bind(contract)
        .bind(caller)
        .bind(owner)
        .fetch_one(tx)
        .await?;
        Ok(Attempt {
            id,
            owner,
            epoch: 1,
            rows: 0,
            report,
        })
    }
}

impl Attempt {
    pub async fn save(
        &self,
        tx: &mut PgConnection,
        report: &EmbeddingImportRunReport,
        rows: usize,
    ) -> Result<()> {
        let n = sqlx::query(
            "UPDATE embedding_import_run SET status=$1,report=$2,committed_rows=$3,
            inserted_count=$4,updated_count=$5,unchanged_count=$6,deleted_count=$7,rejected_count=$8,
            finished_at=CASE WHEN $1='applying' THEN NULL ELSE clock_timestamp() END
            WHERE tenant_id=current_setting('app.current_tenant')::uuid AND id=$9 AND owner_id=$10
            AND attempt=$11 AND status='applying' AND committed_rows=$12 AND report=$13",
        )
        .bind(&report.status)
        .bind(serde_json::json!(report))
        .bind(rows as i32)
        .bind(report.inserted as i32)
        .bind(report.updated as i32)
        .bind(report.unchanged as i32)
        .bind(report.deleted as i32)
        .bind(report.rejected.total as i32)
        .bind(self.id)
        .bind(self.owner)
        .bind(self.epoch)
        .bind(self.rows as i32)
        .bind(serde_json::json!(self.report))
        .execute(tx)
        .await?;
        if n.rows_affected() != 1 {
            return Err(conflict());
        }
        Ok(())
    }
}
