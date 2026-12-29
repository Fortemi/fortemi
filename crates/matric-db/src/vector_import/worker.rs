//! The service owns every admitted attempt until completion or its hard deadline.
//! The request only owns a result receiver. Shutdown drops the PostgreSQL
//! session and private spool. An authenticated full replay can then recover.
use super::*;
use super::{journal::Attempt, stage::Stage};
use std::sync::{LazyLock, Mutex};
use tokio::{sync::oneshot, task::JoinSet};

static WORKERS: LazyLock<Mutex<JoinSet<()>>> = LazyLock::new(|| Mutex::new(JoinSet::new()));
const APPLY_TIMEOUT: Duration = Duration::from_secs(3600);

struct Work {
    repo: PgEmbeddingImportRepository,
    schema: String,
    set: ImportSetInfo,
    stage: Stage,
    user: Option<Uuid>,
    kind: Option<String>,
}

impl PgEmbeddingImportRepository {
    pub(super) async fn execute(
        &self,
        slot: SemaphorePermit<'static>,
        schema: &str,
        set: ImportSetInfo,
        stage: Stage,
        user: Option<Uuid>,
        kind: Option<&str>,
    ) -> Result<EmbeddingImportRunReport> {
        let work = Work {
            repo: self.clone(),
            schema: schema.into(),
            set,
            stage,
            user,
            kind: kind.map(str::to_owned),
        };
        let (send, receive) = oneshot::channel();
        {
            let mut tasks = WORKERS
                .lock()
                .map_err(|_| Error::Internal("import executor unavailable".into()))?;
            while let Some(result) = tasks.try_join_next() {
                if result.is_err() {
                    tracing::error!("embedding import worker interrupted");
                }
            }
            tasks.spawn(async move {
                let result = timeout(APPLY_TIMEOUT, work.run())
                    .await
                    .unwrap_or(Err(Error::DeadlineExceeded));
                drop(slot);
                if result.is_err() {
                    tracing::warn!("embedding import stopped; check durable run status");
                }
                let _ = send.send(result);
            });
        }
        receive
            .await
            .map_err(|_| Error::Internal("embedding import interrupted".into()))?
    }
}

impl Work {
    async fn transaction<'a>(
        &self,
        conn: &'a mut PgConnection,
    ) -> Result<sqlx::Transaction<'a, sqlx::Postgres>> {
        let mut tx = conn.begin().await?;
        self.repo.bind(&mut tx, &self.schema).await?;
        if self.repo.resolve(&mut tx, &self.set.id.to_string()).await? != self.set {
            return Err(Error::InvalidInput(IMPORT_INPUT_CONFLICT.into()));
        }
        if let Some(user) = self.user {
            let active: Option<Uuid> = sqlx::query_scalar(
                "SELECT id FROM public.app_user
                WHERE tenant_id=$1 AND id=$2 AND status='active' FOR SHARE",
            )
            .bind(self.repo.tenant)
            .bind(user)
            .fetch_optional(&mut *tx)
            .await?;
            if active.is_none() {
                return Err(Error::InvalidInput(IMPORT_INPUT_CONFLICT.into()));
            }
        }
        Ok(tx)
    }

    async fn run(mut self) -> Result<EmbeddingImportRunReport> {
        let mut conn = self.repo.pool.acquire().await?;
        // Never return a locked session to the pool, including cancellation
        // while waiting for the lock result or for a COMMIT acknowledgement.
        conn.close_on_drop();
        let key = format!(
            "embedding-import:{}:{}:{}",
            self.repo.tenant, self.set.archive_id, self.set.id
        );
        let exclusive: bool =
            sqlx::query_scalar("SELECT pg_try_advisory_lock(hashtextextended($1,0))")
                .bind(key)
                .fetch_one(&mut *conn)
                .await?;
        if !exclusive {
            return Err(Error::InvalidInput(IMPORT_RUN_IN_PROGRESS.into()));
        }
        let mut tx = self.transaction(&mut conn).await?;
        let mut attempt = self
            .repo
            .claim(
                &mut tx,
                &self.set,
                &self.stage,
                self.user,
                self.kind.as_deref(),
            )
            .await?;
        commit(tx).await?;
        if attempt.report.status == "already_applied" {
            return Ok(attempt.report);
        }
        let mut page = self.stage.cursor(attempt.rows)?;
        while let Some(rows) = self.stage.page(page).await? {
            let next = attempt.rows + rows.len();
            let mut tx = self.transaction(&mut conn).await?;
            let mut report = attempt.report.clone();
            if let Err(error) = self
                .repo
                .apply_page(
                    &mut tx,
                    &self.set,
                    &self.stage.manifest,
                    &mut report,
                    rows,
                    attempt.rows,
                )
                .await
            {
                tx.rollback().await?;
                // A confirmed page failure retains the *last committed* counters.
                self.settle(&mut conn, &attempt, "failed").await?;
                return Err(error);
            }
            attempt.save(&mut tx, &report, next).await?;
            // Commit errors are indeterminate. Do not publish a failure or
            // advance memory. A new session must read the durable checkpoint.
            commit(tx).await?;
            attempt.rows = next;
            attempt.report = report;
            page += 1;
        }
        self.settle(&mut conn, &attempt, "applied").await
    }

    async fn settle(
        &self,
        conn: &mut PgConnection,
        attempt: &Attempt,
        status: &str,
    ) -> Result<EmbeddingImportRunReport> {
        let mut tx = self.transaction(conn).await?;
        let mut report = attempt.report.clone();
        report.status = status.into();
        attempt.save(&mut tx, &report, attempt.rows).await?;
        crate::index_maintenance::schedule_post_batch_maintenance_tx(
            &mut tx,
            &self.schema,
            self.set.id,
            (report.inserted + report.updated + report.deleted) as i64,
            Some("vector_import"),
        )
        .await?;
        commit(tx).await?;
        Ok(report)
    }
}

// Only a server error confirms rejection. A broken session may have committed.
async fn commit(tx: sqlx::Transaction<'_, sqlx::Postgres>) -> Result<()> {
    tx.commit().await.map_err(|error| match error {
        sqlx::Error::Database(_) => Error::Database(error),
        _ => Error::Internal(IMPORT_ACK_UNKNOWN.into()),
    })
}
