//! External profile embedding run import handlers.

use std::{fmt, path::PathBuf};

use axum::{
    extract::{Path, Request, State},
    http::{header, HeaderMap},
    response::IntoResponse,
    Extension, Json,
};
use matric_core::AuthPrincipal;
use serde::Deserialize;
use sqlx::Row;
use uuid::Uuid;

use crate::{
    telemetry_text_len, with_request_schema, ApiError, AppState, ArchiveContext, Auth,
    TenantRequestScope,
};
#[cfg(feature = "hosted-auth")]
use matric_api::external_oidc::RequestPrincipal;

const VECTOR_IMPORT_ROOT_ENV: &str = "FORTEMI_VECTOR_IMPORT_ROOT";
const VECTOR_IMPORT_MAX_LINE_BYTES_ENV: &str = "FORTEMI_VECTOR_IMPORT_MAX_LINE_BYTES";

#[derive(Deserialize, utoipa::ToSchema)]
pub struct ImportEmbeddingRunRequest {
    /// Server-local run folder containing manifest.json and JSONL/NDJSON files.
    pub path: String,
}

impl fmt::Debug for ImportEmbeddingRunRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportEmbeddingRunRequest")
            .field("path_len", &telemetry_text_len(&self.path))
            .finish()
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/embedding-sets/{slug}/runs",
    tag = "Embeddings",
    request_body = ImportEmbeddingRunRequest,
    params(("slug" = String, Path, description = "Embedding set slug or UUID")),
    responses((status = 200, description = "Import run report", body = matric_db::EmbeddingImportRunReport))
)]
pub async fn import_embedding_run(
    auth: Auth,
    scope: Option<Extension<TenantRequestScope>>,
    State(state): State<AppState>,
    Extension(archive_ctx): Extension<ArchiveContext>,
    #[cfg(feature = "hosted-auth")] principal: Option<Extension<RequestPrincipal>>,
    Path(slug_or_id): Path<String>,
    request: Request,
) -> Result<impl IntoResponse, ApiError> {
    let (parts, body) = request.into_parts();
    let headers = parts.headers;
    let tenant = match scope {
        Some(Extension(scope)) => {
            scope.release_preliminary().await?;
            scope.tenant().tenant_id()
        }
        None if state.multi_tenant => {
            return Err(ApiError::Forbidden(
                "Verified import tenant required".into(),
            ))
        }
        None => Uuid::nil(),
    };
    let caller = match &auth.principal {
        AuthPrincipal::Anonymous if state.multi_tenant => {
            return Err(ApiError::Forbidden(
                "Verified import caller required".into(),
            ));
        }
        AuthPrincipal::ApiKey { key_id, scope } => serde_json::json!(["key", key_id, scope]),
        AuthPrincipal::OAuthClient {
            client_id,
            user_id,
            scope,
        } => serde_json::json!(["oauth", client_id, user_id, scope]),
        AuthPrincipal::Anonymous => serde_json::json!(["personal"]),
    };
    #[cfg(feature = "hosted-auth")]
    let caller = if let Some(Extension(p)) = &principal {
        if p.tenant_id.is_some_and(|id| id != tenant) {
            return Err(ApiError::Forbidden(
                "Import principal tenant mismatch".into(),
            ));
        }
        serde_json::json!([caller, p.iss, p.sub, p.azp, p.pat_id, p.scopes])
    } else {
        caller
    };
    let repository = matric_db::PgEmbeddingImportRepository::new(state.db.pool.clone())
        .for_request(tenant, caller.to_string().as_bytes(), state.max_upload_size);
    #[cfg(feature = "hosted-auth")]
    let (initiated_by_user_id, initiated_by_kind) = principal
        .as_ref()
        .map(|Extension(principal)| (principal.user_id, Some(principal.kind_label().to_string())))
        .unwrap_or((None, None));
    #[cfg(not(feature = "hosted-auth"))]
    let (initiated_by_user_id, initiated_by_kind): (Option<uuid::Uuid>, Option<String>) =
        (None, None);
    let report = if is_ndjson_upload(&headers) {
        repository
            .import_run_ndjson(
                &archive_ctx.schema,
                &slug_or_id,
                body.into_data_stream(),
                vector_import_max_line_bytes(),
                initiated_by_user_id,
                initiated_by_kind.as_deref(),
            )
            .await
            .map_err(import_run_api_error)?
    } else if is_json_request(&headers) {
        require_admin_scope(&auth.principal)?;
        // Only the path descriptor belongs in memory. The folder contents
        // use the same aggregate staging budget as streamed uploads.
        let body = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            axum::body::to_bytes(body, state.max_upload_size.min(64 * 1024)),
        )
        .await
        .map_err(|_| matric_core::Error::DeadlineExceeded)?
        .map_err(|error| ApiError::BadRequest(format!("invalid import request body: {error}")))?;
        let request: ImportEmbeddingRunRequest =
            serde_json::from_slice(&body).map_err(|error| {
                ApiError::BadRequest(format!("invalid import request JSON: {error}"))
            })?;
        let run_dir = confined_import_path(&request.path).await?;
        repository
            .import_run_folder(
                &archive_ctx.schema,
                &slug_or_id,
                run_dir,
                initiated_by_user_id,
                initiated_by_kind.as_deref(),
            )
            .await
            .map_err(import_run_api_error)?
    } else {
        return Err(ApiError::BadRequest(
            "embedding import requires Content-Type application/x-ndjson or application/json"
                .to_string(),
        ));
    };
    Ok(Json(report))
}

#[utoipa::path(
    get,
    path = "/api/v1/embedding-sets/{slug}/runs",
    tag = "Embeddings",
    params(("slug" = String, Path, description = "Embedding set slug or UUID")),
    responses((status = 200, description = "Embedding import runs", body = Vec<matric_db::EmbeddingImportRunRecord>))
)]
pub async fn list_embedding_runs(
    State(state): State<AppState>,
    scope: Option<Extension<TenantRequestScope>>,
    Extension(archive_ctx): Extension<ArchiveContext>,
    Path(slug_or_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let schema = archive_ctx.schema.clone();
    let set = resolve_embedding_set(&state, scope.clone(), schema.clone(), slug_or_id).await?;
    let runs = with_request_schema(
        &state,
        scope.map(|Extension(scope)| scope),
        schema,
        move |connection| {
            Box::pin(async move {
                let rows = sqlx::query(
                    r#"
                SELECT run_id, set_id, previous_run_id, status, started_at, finished_at,
                       initiated_by_user_id, initiated_by_kind, report
                FROM embedding_import_run
                WHERE set_id = $1
                ORDER BY started_at DESC, run_id DESC
                "#,
                )
                .bind(set.id)
                .fetch_all(connection)
                .await
                .map_err(matric_core::Error::Database)?;
                rows.into_iter()
                    .map(embedding_import_run_record)
                    .collect::<matric_core::Result<Vec<_>>>()
            })
        },
    )
    .await?;
    Ok(Json(runs))
}

#[utoipa::path(
    get,
    path = "/api/v1/embedding-sets/{slug}/runs/{run_id}",
    tag = "Embeddings",
    params(
        ("slug" = String, Path, description = "Embedding set slug or UUID"),
        ("run_id" = String, Path, description = "Import run ID")
    ),
    responses((status = 200, description = "Embedding import run", body = matric_db::EmbeddingImportRunRecord))
)]
pub async fn get_embedding_run(
    State(state): State<AppState>,
    scope: Option<Extension<TenantRequestScope>>,
    Extension(archive_ctx): Extension<ArchiveContext>,
    Path((slug_or_id, run_id)): Path<(String, String)>,
) -> Result<impl IntoResponse, ApiError> {
    let schema = archive_ctx.schema.clone();
    let set = resolve_embedding_set(&state, scope.clone(), schema.clone(), slug_or_id).await?;
    let run = with_request_schema(
        &state,
        scope.map(|Extension(scope)| scope),
        schema,
        move |connection| {
            Box::pin(async move {
                let row = sqlx::query(
                    r#"
                SELECT run_id, set_id, previous_run_id, status, started_at, finished_at,
                       initiated_by_user_id, initiated_by_kind, report
                FROM embedding_import_run
                WHERE set_id = $1 AND run_id = $2
                "#,
                )
                .bind(set.id)
                .bind(run_id)
                .fetch_optional(connection)
                .await
                .map_err(matric_core::Error::Database)?;
                row.map(embedding_import_run_record).transpose()
            })
        },
    )
    .await?
    .ok_or_else(|| ApiError::NotFound("Embedding import run not found".to_string()))?;
    Ok(Json(run))
}

fn import_run_api_error(error: matric_core::Error) -> ApiError {
    match &error {
        matric_core::Error::Internal(message)
            if message == matric_db::vector_import::IMPORT_ACK_UNKNOWN =>
        {
            ApiError::ServiceUnavailable(message.clone())
        }
        matric_core::Error::InvalidInput(message)
            if message == matric_db::vector_import::IMPORT_BUSY =>
        {
            ApiError::ServiceUnavailable(message.clone())
        }
        matric_core::Error::InvalidInput(message)
            if message == matric_db::vector_import::IMPORT_INPUT_CONFLICT
                || message == matric_db::vector_import::IMPORT_RUN_IN_PROGRESS
                || message == matric_db::vector_import::IMPORT_RUN_RETRY_UNSUPPORTED =>
        {
            ApiError::Conflict(message.clone())
        }
        _ => ApiError::from(error),
    }
}

async fn resolve_embedding_set(
    state: &AppState,
    scope: Option<Extension<TenantRequestScope>>,
    schema: String,
    slug_or_id: String,
) -> Result<matric_core::EmbeddingSet, ApiError> {
    let repository = matric_db::PgEmbeddingSetRepository::new(state.db.pool.clone());
    let set = with_request_schema(
        state,
        scope.map(|Extension(scope)| scope),
        schema,
        move |connection| {
            Box::pin(async move {
                if let Ok(id) = Uuid::parse_str(&slug_or_id) {
                    repository.get_by_id_connection(connection, id).await
                } else {
                    repository.get_by_slug_tx(connection, &slug_or_id).await
                }
            })
        },
    )
    .await?;
    set.ok_or_else(|| ApiError::NotFound("Embedding set not found".to_string()))
}

fn embedding_import_run_record(
    row: sqlx::postgres::PgRow,
) -> matric_core::Result<matric_db::EmbeddingImportRunRecord> {
    let run_id: String = row
        .try_get("run_id")
        .map_err(matric_core::Error::Database)?;
    let status: String = row
        .try_get("status")
        .map_err(matric_core::Error::Database)?;
    let finished_at: Option<chrono::DateTime<chrono::Utc>> = row
        .try_get("finished_at")
        .map_err(matric_core::Error::Database)?;
    let report = matric_db::EmbeddingImportRunReport::decode_stored(
        row.try_get("report")
            .map_err(matric_core::Error::Database)?,
        &run_id,
        &status,
        finished_at.as_ref(),
    )?;
    Ok(matric_db::EmbeddingImportRunRecord {
        run_id,
        set_id: row
            .try_get("set_id")
            .map_err(matric_core::Error::Database)?,
        previous_run_id: row
            .try_get("previous_run_id")
            .map_err(matric_core::Error::Database)?,
        status,
        started_at: row
            .try_get("started_at")
            .map_err(matric_core::Error::Database)?,
        finished_at,
        initiated_by_user_id: row
            .try_get("initiated_by_user_id")
            .map_err(matric_core::Error::Database)?,
        initiated_by_kind: row
            .try_get("initiated_by_kind")
            .map_err(matric_core::Error::Database)?,
        report,
    })
}

fn is_ndjson_upload(headers: &HeaderMap) -> bool {
    content_type(headers).is_some_and(|value| {
        value == "application/x-ndjson"
            || value == "application/ndjson"
            || value == "application/jsonl"
    })
}

fn is_json_request(headers: &HeaderMap) -> bool {
    content_type(headers).is_some_and(|value| value == "application/json")
}

fn content_type(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(str::trim)
        .map(str::to_ascii_lowercase)
}

fn vector_import_max_line_bytes() -> usize {
    std::env::var(VECTOR_IMPORT_MAX_LINE_BYTES_ENV)
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(matric_db::DEFAULT_VECTOR_IMPORT_MAX_LINE_BYTES)
}

pub(crate) fn require_admin_scope(principal: &AuthPrincipal) -> Result<(), ApiError> {
    if principal.has_scope("admin") {
        Ok(())
    } else {
        Err(ApiError::Forbidden(
            "server-side embedding import paths require the admin scope".to_string(),
        ))
    }
}

pub(crate) async fn confined_import_path(path: &str) -> Result<PathBuf, ApiError> {
    let root = std::env::var_os(VECTOR_IMPORT_ROOT_ENV).ok_or_else(|| {
        ApiError::Forbidden(
            "server-side embedding import paths are disabled until FORTEMI_VECTOR_IMPORT_ROOT is set"
                .to_string(),
        )
    })?;
    let root = tokio::fs::canonicalize(PathBuf::from(root))
        .await
        .map_err(|error| {
            ApiError::Forbidden(format!(
                "server-side embedding import root is not readable: {error}"
            ))
        })?;
    let requested = PathBuf::from(path);
    let candidate = if requested.is_absolute() {
        requested
    } else {
        root.join(requested)
    };
    let canonical = tokio::fs::canonicalize(&candidate).await.map_err(|error| {
        ApiError::BadRequest(format!(
            "server-side embedding import path is not readable: {error}"
        ))
    })?;
    if !canonical.starts_with(&root) {
        return Err(ApiError::Forbidden(
            "server-side embedding import path must stay under FORTEMI_VECTOR_IMPORT_ROOT"
                .to_string(),
        ));
    }
    Ok(canonical)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_run_in_progress_and_failed_retry_are_conflicts() {
        for message in [
            matric_db::vector_import::IMPORT_INPUT_CONFLICT,
            matric_db::vector_import::IMPORT_RUN_IN_PROGRESS,
            matric_db::vector_import::IMPORT_RUN_RETRY_UNSUPPORTED,
        ] {
            assert!(matches!(
                import_run_api_error(matric_core::Error::InvalidInput(message.to_string())),
                ApiError::Conflict(detail) if detail == message
            ));
        }
        assert!(matches!(
            import_run_api_error(matric_core::Error::InvalidInput(
                "invalid manifest".to_string()
            )),
            ApiError::BadRequest(_)
        ));
    }
}

#[cfg(test)]
mod recovery_tests;
