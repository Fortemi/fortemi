//! Input grammar and profile contract checks shared by folder and streamed imports.
use super::*;

pub(super) fn parse_upload_manifest(line: &[u8]) -> Result<EmbeddingImportManifest> {
    let typed: UploadManifestLine = serde_json::from_slice(line)
        .map_err(|error| Error::InvalidInput(format!("invalid upload manifest: {error}")))?;
    if typed.line_type != "manifest" {
        return Err(Error::InvalidInput(
            "embedding import upload first line must have type \"manifest\"".to_string(),
        ));
    }
    Ok(typed.manifest)
}

pub(super) fn parse_upload_row(line: &[u8]) -> Result<UploadRow> {
    let value: Value = serde_json::from_slice(line)
        .map_err(|error| Error::InvalidInput(format!("invalid upload JSON row: {error}")))?;
    let Some(line_type) = value.get("type").and_then(Value::as_str) else {
        return Err(Error::InvalidInput(
            "embedding import upload row is missing type".to_string(),
        ));
    };
    match line_type {
        "profile" => serde_json::from_value(value)
            .map(UploadRow::Profile)
            .map_err(|error| Error::InvalidInput(format!("invalid profile upload row: {error}"))),
        "deletion" => serde_json::from_value(value)
            .map(UploadRow::Deletion)
            .map_err(|error| Error::InvalidInput(format!("invalid deletion upload row: {error}"))),
        _ => Err(Error::InvalidInput(format!(
            "unsupported embedding import upload row type: {line_type}"
        ))),
    }
}

pub(super) fn reject_parquet_files(manifest: &EmbeddingImportManifest) -> Result<()> {
    if manifest
        .files
        .iter()
        .any(|file| file.path.ends_with(".parquet"))
    {
        #[cfg(feature = "parquet-vector-import")]
        let message = "Parquet embedding import is reserved; convert Parquet to the streamed NDJSON upload contract before importing";
        #[cfg(not(feature = "parquet-vector-import"))]
        let message = "Parquet embedding import requires conversion to the streamed NDJSON upload contract before importing";
        return Err(Error::InvalidInput(message.to_string()));
    }
    Ok(())
}

pub(super) fn validate_profile_row(
    row: ProfileInputRow,
    set: &ImportSetInfo,
    manifest: &EmbeddingImportManifest,
) -> std::result::Result<ValidProfileRow, (String, String)> {
    let entity_id = row.entity_id.clone();
    if row.profile_hash.trim().is_empty() || row.template_version.trim().is_empty() {
        return Err((
            entity_id,
            "profile_hash and template_version are required".into(),
        ));
    }
    if row.template_version != manifest.template_version {
        return Err((
            entity_id,
            "template_version does not match manifest".to_string(),
        ));
    }
    check_row_space(set.space_id.as_deref(), &row.space_id)
        .map_err(|error| (entity_id.clone(), error.to_string()))?;
    if row.dims != set.dimension {
        return Err((entity_id, "dims do not match embedding set".to_string()));
    }
    validate_embedding_values(&row.embedding, set.dimension)
        .map_err(|error| (entity_id.clone(), error.to_string()))?;
    if requires_l2_norm(set.space_contract.as_ref()) {
        let norm = l2_norm(&row.embedding);
        if (norm - 1.0).abs() > 1e-3 {
            return Err((
                entity_id,
                "embedding vector is not unit normalized".to_string(),
            ));
        }
    }
    if let Some(text) = row.profile_text.as_deref() {
        let expected = profile_text_hash(&row.template_version, text);
        if row.profile_hash != expected {
            return Err((
                entity_id,
                "profile_hash does not match profile_text".to_string(),
            ));
        }
    }
    Ok(ValidProfileRow {
        entity_id,
        source: row.source,
        profile_hash: row.profile_hash,
        profile_text: row.profile_text.unwrap_or_default(),
        template_version: row.template_version,
        embedding: row.embedding,
        metadata: row.metadata,
    })
}

fn requires_l2_norm(contract: Option<&Value>) -> bool {
    contract
        .and_then(|value| value.get("normalization"))
        .and_then(Value::as_str)
        .is_some_and(|value| matches!(value, "l2" | "l2-after-truncate"))
}

fn l2_norm(values: &[f32]) -> f32 {
    values.iter().map(|value| value * value).sum::<f32>().sqrt()
}

fn profile_text_hash(template_version: &str, text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(template_version.as_bytes());
    hasher.update(b"\n");
    hasher.update(text.as_bytes());
    hex::encode(hasher.finalize())
}

pub(super) fn is_profile_path(path: &str) -> bool {
    path.starts_with("profiles/") && (path.ends_with(".jsonl") || path.ends_with(".ndjson"))
}

pub(super) fn is_deletion_path(path: &str) -> bool {
    matches!(path, "deletions.jsonl" | "deletions.ndjson")
}

pub(super) fn normalize_sha256(value: &str) -> Result<String> {
    let trimmed = value.trim().strip_prefix("sha256:").unwrap_or(value.trim());
    if trimmed.len() == 64 && trimmed.chars().all(|ch| ch.is_ascii_hexdigit()) {
        Ok(trimmed.to_ascii_lowercase())
    } else {
        Err(Error::InvalidInput(
            "manifest file sha256 is invalid".to_string(),
        ))
    }
}

pub(super) fn normalize_body_sha256(value: &str) -> Result<String> {
    normalize_sha256(value).map_err(|_| {
        Error::InvalidInput("streamed embedding import body_sha256 is invalid".to_string())
    })
}
