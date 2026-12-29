//! Entity-keyed import of externally generated profile embeddings.

use std::{collections::HashMap, fmt, path::Path, time::Duration};

use chrono::{DateTime, Utc};
use futures::{Stream, StreamExt};
use pgvector::Vector;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{Connection, PgConnection, PgPool, Row};
use tokio::{
    fs::File,
    io::AsyncReadExt,
    sync::{Semaphore, SemaphorePermit},
    time::timeout,
};
use uuid::Uuid;

use matric_core::{
    check_row_space, validate_embedding_values, EmbeddingVectorSource, Error, Result,
    SourceUpsertItem, SourceUpsertItemOutcome, SourceUpsertPolicy, SourceUpsertRequest,
};

use crate::{
    delete_profile_vector_tx, upsert_profile_vectors_tx, EntityProfileVectorBatchOutcome,
    EntityProfileVectorRow, PgSourceUpsertRepository,
};

mod apply;
mod journal;
mod stage;
#[cfg(test)]
mod tests;
mod validation;
mod worker;

pub const IMPORT_INPUT_CONFLICT: &str =
    "embedding import identity differs or requires reconciliation";
pub const IMPORT_ACK_UNKNOWN: &str =
    "embedding import commit acknowledgement unavailable; verify run status and replay exact input";
pub const IMPORT_BUSY: &str = "embedding import capacity exhausted";
static SLOTS: Semaphore = Semaphore::const_new(4);
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);

const IMPORT_BATCH_ROWS: usize = 1_000;
const SOURCE_UPSERT_BATCH_ROWS: usize = matric_core::SOURCE_UPSERT_MAX_ITEMS;
const REJECTION_SAMPLE_LIMIT: usize = 100;
pub const DEFAULT_VECTOR_IMPORT_MAX_LINE_BYTES: usize = 1024 * 1024;
pub const IMPORT_RUN_IN_PROGRESS: &str = "embedding import run is already in progress";
pub const IMPORT_RUN_RETRY_UNSUPPORTED: &str =
    "embedding import run already exists and cannot be retried";

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct EmbeddingImportManifest {
    pub run_id: String,
    pub previous_run_id: Option<String>,
    pub space_id: String,
    pub created_at: DateTime<Utc>,
    pub counts: EmbeddingImportManifestCounts,
    #[serde(default)]
    pub files: Vec<EmbeddingImportManifestFile>,
    pub template_version: String,
    #[serde(default)]
    pub body_sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
pub struct EmbeddingImportManifestCounts {
    pub profiles: usize,
    pub deletions: usize,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct EmbeddingImportManifestFile {
    pub path: String,
    pub sha256: String,
    pub rows: usize,
}

#[derive(Debug, Clone, Deserialize, Serialize, utoipa::ToSchema)]
pub struct EmbeddingImportRejectedRow {
    pub entity_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, utoipa::ToSchema)]
pub struct EmbeddingImportRejected {
    pub total: usize,
    pub rows: Vec<EmbeddingImportRejectedRow>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, utoipa::ToSchema)]
pub struct EmbeddingImportRunReport {
    pub run_id: String,
    pub status: String,
    pub inserted: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub deleted: usize,
    pub rejected: EmbeddingImportRejected,
}

impl EmbeddingImportRunReport {
    fn applying(run_id: &str) -> Self {
        Self {
            run_id: run_id.to_string(),
            status: "applying".to_string(),
            ..Self::default()
        }
    }

    /// Decode a stored report using its journal row identity and lifecycle state.
    ///
    /// Only the legacy unfinished applying `{}` sentinel is synthesized. Its zero
    /// counts mean unknown progress, not proof that no effects were committed.
    /// This compatibility read neither updates nor settles the journal row.
    pub fn decode_stored(
        report: Value,
        run_id: &str,
        status: &str,
        finished_at: Option<&DateTime<Utc>>,
    ) -> Result<Self> {
        if report.as_object().is_some_and(|object| object.is_empty())
            && status == "applying"
            && finished_at.is_none()
        {
            return Ok(Self::applying(run_id));
        }
        let report: Self = serde_json::from_value(report).map_err(|_| {
            Error::Config("embedding import run report could not be decoded".to_string())
        })?;
        // already_applied is the existing successful replay display status.
        if report.run_id != run_id
            || (report.status != status
                && !(status == "applied" && report.status == "already_applied"))
        {
            return Err(Error::Config(
                "embedding import run report does not match journal identity/status".to_string(),
            ));
        }
        Ok(report)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, utoipa::ToSchema)]
pub struct EmbeddingImportRunRecord {
    pub run_id: String,
    pub set_id: Uuid,
    pub previous_run_id: Option<String>,
    pub status: String,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub initiated_by_user_id: Option<Uuid>,
    pub initiated_by_kind: Option<String>,
    pub report: EmbeddingImportRunReport,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
struct ImportSetInfo {
    archive_id: Uuid,
    config_id: Uuid,
    model: String,
    id: Uuid,
    vector_source: EmbeddingVectorSource,
    dimension: usize,
    space_id: Option<String>,
    space_contract: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct ProfileInputRow {
    entity_id: String,
    source: String,
    profile_hash: String,
    profile_text: Option<String>,
    template_version: String,
    space_id: String,
    dims: usize,
    embedding: Vec<f32>,
    #[serde(default)]
    metadata: Value,
}

#[derive(Debug, Deserialize)]
struct DeletionInputRow {
    entity_id: String,
    source: String,
    run_id: String,
}

#[derive(Serialize, Deserialize)]
struct ValidProfileRow {
    entity_id: String,
    source: String,
    profile_hash: String,
    profile_text: String,
    template_version: String,
    embedding: Vec<f32>,
    metadata: Value,
}

#[derive(Serialize, Deserialize)]
struct ValidDeletionRow {
    entity_id: String,
    source: String,
}

#[derive(Debug, Deserialize)]
struct UploadManifestLine {
    #[serde(rename = "type")]
    line_type: String,
    #[serde(flatten)]
    manifest: EmbeddingImportManifest,
}

enum UploadRow {
    Profile(ProfileInputRow),
    Deletion(DeletionInputRow),
}

#[derive(Clone)]
pub struct PgEmbeddingImportRepository {
    pool: PgPool,
    tenant: Uuid,
    caller: String,
    max_bytes: usize,
}

impl PgEmbeddingImportRepository {
    /// Personal-server repository. Hosted handlers must bind the verified tenant.
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            tenant: Uuid::nil(),
            caller: String::new(),
            max_bytes: stage::MAX_BYTES,
        }
    }

    pub fn for_request(mut self, tenant: Uuid, caller_context: &[u8], max_bytes: usize) -> Self {
        self.tenant = tenant;
        self.caller = hex::encode(Sha256::digest(caller_context));
        self.max_bytes = max_bytes.min(stage::MAX_BYTES);
        self
    }

    fn reserve() -> Result<SemaphorePermit<'static>> {
        SLOTS
            .try_acquire()
            .map_err(|_| Error::InvalidInput(IMPORT_BUSY.into()))
    }

    pub async fn import_run_folder(
        &self,
        schema: &str,
        set_ref: &str,
        run_dir: impl AsRef<Path>,
        initiated_by_user_id: Option<Uuid>,
        initiated_by_kind: Option<&str>,
    ) -> Result<EmbeddingImportRunReport> {
        let slot = Self::reserve()?;
        let set = self.load_set(schema, set_ref).await?;
        let stage = timeout(
            UPLOAD_TIMEOUT,
            stage::folder(run_dir.as_ref(), self.max_bytes, &set),
        )
        .await
        .map_err(|_| Error::DeadlineExceeded)??;
        self.execute(
            slot,
            schema,
            set,
            stage,
            initiated_by_user_id,
            initiated_by_kind,
        )
        .await
    }

    pub async fn import_run_ndjson<S, B, E>(
        &self,
        schema: &str,
        set_ref: &str,
        stream: S,
        max_line_bytes: usize,
        initiated_by_user_id: Option<Uuid>,
        initiated_by_kind: Option<&str>,
    ) -> Result<EmbeddingImportRunReport>
    where
        S: Stream<Item = std::result::Result<B, E>> + Unpin,
        B: AsRef<[u8]>,
        E: fmt::Display,
    {
        let slot = Self::reserve()?;
        let set = self.load_set(schema, set_ref).await?;
        let stage = timeout(
            UPLOAD_TIMEOUT,
            stage::upload(stream, max_line_bytes, self.max_bytes, &set),
        )
        .await
        .map_err(|_| Error::DeadlineExceeded)??;
        self.execute(
            slot,
            schema,
            set,
            stage,
            initiated_by_user_id,
            initiated_by_kind,
        )
        .await
    }
    pub async fn list_runs(
        &self,
        schema: &str,
        set_ref: &str,
    ) -> Result<Vec<EmbeddingImportRunRecord>> {
        let set = self.load_set(schema, set_ref).await?;
        let mut tx = self.transaction(schema).await?;
        let rows = sqlx::query(
            r#"
            SELECT run_id, set_id, previous_run_id, status, started_at, finished_at,
                   initiated_by_user_id, initiated_by_kind, report
            FROM embedding_import_run
            WHERE tenant_id=current_setting('app.current_tenant')::uuid AND set_id = $1
            ORDER BY started_at DESC, run_id DESC
            "#,
        )
        .bind(set.id)
        .fetch_all(&mut *tx)
        .await
        .map_err(Error::Database)?;
        tx.commit().await.map_err(Error::Database)?;
        rows.into_iter().map(run_record_from_row).collect()
    }

    pub async fn get_run(
        &self,
        schema: &str,
        set_ref: &str,
        run_id: &str,
    ) -> Result<Option<EmbeddingImportRunRecord>> {
        let set = self.load_set(schema, set_ref).await?;
        let mut tx = self.transaction(schema).await?;
        let row = sqlx::query(
            r#"
            SELECT run_id, set_id, previous_run_id, status, started_at, finished_at,
                   initiated_by_user_id, initiated_by_kind, report
            FROM embedding_import_run
            WHERE tenant_id=current_setting('app.current_tenant')::uuid AND set_id = $1 AND run_id = $2
            "#,
        )
        .bind(set.id)
        .bind(run_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(Error::Database)?;
        tx.commit().await.map_err(Error::Database)?;
        row.map(run_record_from_row).transpose()
    }
}

fn source_upsert_content(row: &ValidProfileRow) -> String {
    if row.profile_text.trim().is_empty() {
        format!(
            "External profile entity\n\nsource: {}\nentity: {}",
            row.source, row.entity_id
        )
    } else {
        row.profile_text.clone()
    }
}

fn source_upsert_metadata(row: &ValidProfileRow) -> Value {
    let mut metadata = match &row.metadata {
        Value::Object(map) => Value::Object(map.clone()),
        _ => Value::Object(Default::default()),
    };
    if let Value::Object(map) = &mut metadata {
        map.insert(
            "embedding_import_source".to_string(),
            Value::String(row.source.clone()),
        );
        map.insert(
            "embedding_profile_hash".to_string(),
            Value::String(row.profile_hash.clone()),
        );
        map.insert(
            "embedding_template_version".to_string(),
            Value::String(row.template_version.clone()),
        );
    }
    metadata
}

fn push_rejection(report: &mut EmbeddingImportRunReport, entity_id: String, reason: String) {
    report.rejected.total += 1;
    if report.rejected.rows.len() < REJECTION_SAMPLE_LIMIT {
        report.rejected.rows.push(EmbeddingImportRejectedRow {
            entity_id: entity_id.chars().take(1000).collect(),
            reason: reason.chars().take(512).collect(),
        });
    }
}

fn observe_outcome(
    report: &mut EmbeddingImportRunReport,
    outcome: EntityProfileVectorBatchOutcome,
) {
    report.inserted += outcome.inserted;
    report.updated += outcome.updated;
    report.unchanged += outcome.unchanged;
    report.deleted += outcome.deleted;
}

fn run_record_from_row(row: sqlx::postgres::PgRow) -> Result<EmbeddingImportRunRecord> {
    let run_id: String = row.try_get("run_id").map_err(Error::Database)?;
    let status: String = row.try_get("status").map_err(Error::Database)?;
    let finished_at: Option<DateTime<Utc>> = row.try_get("finished_at").map_err(Error::Database)?;
    let report = EmbeddingImportRunReport::decode_stored(
        row.try_get("report").map_err(Error::Database)?,
        &run_id,
        &status,
        finished_at.as_ref(),
    )?;
    Ok(EmbeddingImportRunRecord {
        run_id,
        set_id: row.try_get("set_id").map_err(Error::Database)?,
        previous_run_id: row.try_get("previous_run_id").map_err(Error::Database)?,
        status,
        started_at: row.try_get("started_at").map_err(Error::Database)?,
        finished_at,
        initiated_by_user_id: row
            .try_get("initiated_by_user_id")
            .map_err(Error::Database)?,
        initiated_by_kind: row.try_get("initiated_by_kind").map_err(Error::Database)?,
        report,
    })
}
