//! Private, bounded upload spool. No database writes until EOF, file hashes,
//! manifest counts and all rows have been checked.
use super::validation::*;
use super::*;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

#[derive(Serialize, Deserialize)]
pub(super) enum PreparedRow {
    Profile(ValidProfileRow),
    Deletion(ValidDeletionRow),
    Rejected(String, String),
}

pub(super) const MAX_BYTES: usize = 2 * 1024 * 1024 * 1024;
const MAX_ROWS: usize = 2_000_000;
const MAX_FILES: usize = 1024;
const PAGE_BYTES: usize = 4 * 1024 * 1024;

fn invalid(message: &str) -> Error {
    Error::InvalidInput(message.into())
}

fn io_error(_: std::io::Error) -> Error {
    Error::Internal("embedding import spool unavailable".into())
}

pub(super) struct Stage {
    pub manifest: EmbeddingImportManifest,
    pub input: String,
    spool_limit: usize,
    file: File,
    pages: Vec<Page>,
    buffer: Vec<u8>,
    rows: usize,
    profiles: usize,
    deletions: usize,
}

struct Page {
    start: usize,
    end: usize,
    offset: u64,
    bytes: usize,
    digest: [u8; 32],
}

fn parse(tag: u8, bytes: &[u8]) -> Result<UploadRow> {
    match tag {
        b'p' => serde_json::from_slice(bytes)
            .map(UploadRow::Profile)
            .map_err(|_| invalid("invalid profile JSONL row")),
        b'd' => serde_json::from_slice(bytes)
            .map(UploadRow::Deletion)
            .map_err(|_| invalid("invalid deletion JSONL row")),
        _ => parse_upload_row(bytes),
    }
}

impl Stage {
    fn new(
        manifest: EmbeddingImportManifest,
        raw: &[u8],
        set: &ImportSetInfo,
        max: usize,
    ) -> Result<Self> {
        if !set.vector_source.is_external() {
            return Err(invalid(
                "embedding import requires an external embedding set",
            ));
        }
        check_row_space(set.space_id.as_deref(), &manifest.space_id)
            .map_err(|error| Error::InvalidInput(error.to_string()))?;
        if manifest
            .counts
            .profiles
            .saturating_add(manifest.counts.deletions)
            > MAX_ROWS
            || manifest.files.len() > MAX_FILES
            || manifest.run_id.is_empty()
            || manifest.run_id.len() > 200
        {
            return Err(invalid("invalid import run id or manifest limits exceeded"));
        }
        // The exact manifest commits to the validated NDJSON digest or ordered
        // file names, row counts and byte digests. Include unknown fields too.
        Ok(Self {
            manifest,
            input: hex::encode(Sha256::digest(raw)),
            spool_limit: max.saturating_mul(2).min(MAX_BYTES),
            file: File::from_std(tempfile::tempfile().map_err(io_error)?),
            pages: vec![],
            buffer: vec![],
            rows: 0,
            profiles: 0,
            deletions: 0,
        })
    }

    async fn append(&mut self, tag: u8, line: &[u8], set: &ImportSetInfo) -> Result<()> {
        // Row-level validation failures are part of the existing rejection
        // contract. Syntax, inventory and integrity errors abort the upload.
        let prepared = match parse(tag, line)? {
            UploadRow::Profile(row) => {
                self.profiles += 1;
                match validate_profile_row(row, set, &self.manifest) {
                    Ok(profile) => PreparedRow::Profile(profile),
                    Err((entity, reason)) => PreparedRow::Rejected(entity, reason),
                }
            }
            UploadRow::Deletion(row) => {
                self.deletions += 1;
                if row.run_id != self.manifest.run_id {
                    PreparedRow::Rejected(
                        row.entity_id,
                        "deletion run_id does not match manifest".into(),
                    )
                } else {
                    PreparedRow::Deletion(ValidDeletionRow {
                        entity_id: row.entity_id,
                        source: row.source,
                    })
                }
            }
        };
        if self.profiles > self.manifest.counts.profiles
            || self.deletions > self.manifest.counts.deletions
        {
            return Err(invalid("manifest row count exceeded"));
        }
        serde_json::to_writer(&mut self.buffer, &prepared)
            .map_err(|_| invalid("could not stage import row"))?;
        self.buffer.push(b'\n');
        self.rows += 1;
        if self.rows == IMPORT_BATCH_ROWS || self.buffer.len() >= PAGE_BYTES {
            self.flush().await?;
        }
        Ok(())
    }

    async fn flush(&mut self) -> Result<()> {
        if self.rows == 0 {
            return Ok(());
        }
        let start = self.pages.last().map_or(0, |p| p.end);
        let offset = self.pages.last().map_or(0, |p| p.offset + p.bytes as u64);
        if offset + self.buffer.len() as u64 > self.spool_limit as u64 {
            return Err(invalid("embedding import spool limit exceeded"));
        }
        self.file.write_all(&self.buffer).await.map_err(io_error)?;
        self.pages.push(Page {
            start,
            end: start + self.rows,
            offset,
            bytes: self.buffer.len(),
            digest: Sha256::digest(&self.buffer).into(),
        });
        self.buffer.clear();
        self.rows = 0;
        Ok(())
    }

    async fn finish(mut self) -> Result<Self> {
        if self.profiles != self.manifest.counts.profiles
            || self.deletions != self.manifest.counts.deletions
        {
            return Err(invalid("manifest row count mismatch"));
        }
        self.flush().await?;
        self.file.flush().await.map_err(io_error)?;
        // Version the page algorithm and bind the exact prepared representation,
        // so an incompatible worker upgrade cannot reinterpret an old cursor.
        let mut digest = Sha256::new();
        digest.update(b"embedding-import-v1");
        digest.update(self.input.as_bytes());
        for page in &self.pages {
            digest.update(page.digest);
        }
        self.input = hex::encode(digest.finalize());
        self.buffer = Vec::new();
        Ok(self)
    }

    pub fn cursor(&self, rows: usize) -> Result<usize> {
        if rows == self.profiles + self.deletions {
            return Ok(self.pages.len());
        }
        self.pages
            .binary_search_by_key(&rows, |p| p.start)
            .map_err(|_| Error::Config("invalid embedding import checkpoint".into()))
    }

    pub async fn page(&mut self, index: usize) -> Result<Option<Vec<PreparedRow>>> {
        let Some(page) = self.pages.get(index) else {
            return Ok(None);
        };
        self.file
            .seek(std::io::SeekFrom::Start(page.offset))
            .await
            .map_err(io_error)?;
        self.buffer.resize(page.bytes, 0);
        self.file
            .read_exact(&mut self.buffer)
            .await
            .map_err(io_error)?;
        if <[u8; 32]>::from(Sha256::digest(&self.buffer)) != page.digest {
            return Err(Error::Config(
                "embedding import spool digest mismatch".into(),
            ));
        }
        self.buffer
            .split(|b| *b == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| {
                serde_json::from_slice(line)
                    .map_err(|_| Error::Config("invalid staged import row".into()))
            })
            .collect::<Result<_>>()
            .map(Some)
    }
}

// Check every line regardless of transport framing, including an unterminated
// final line. Each chunk is charged before copying any of it into the spool.
struct Lines {
    remaining: usize,
    limit: usize,
    pending: Vec<u8>,
}

impl Lines {
    fn charge(&mut self, bytes: usize) -> Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(bytes)
            .ok_or_else(|| invalid("embedding import byte limit exceeded"))?;
        Ok(())
    }

    fn line(&mut self, fragment: &[u8], eof: bool) -> Result<Option<Vec<u8>>> {
        let part = fragment.strip_suffix(b"\n").unwrap_or(fragment);
        if self.pending.len().saturating_add(part.len()) > self.limit {
            return Err(invalid("embedding import upload line exceeds byte limit"));
        }
        self.pending.extend_from_slice(part);
        if !eof && part.len() == fragment.len() {
            return Ok(None);
        }
        if self.pending.last() == Some(&b'\r') {
            self.pending.pop();
        }
        Ok(Some(std::mem::take(&mut self.pending)))
    }
}

pub(super) async fn upload<S, B, E>(
    mut stream: S,
    limit: usize,
    max: usize,
    set: &ImportSetInfo,
) -> Result<Stage>
where
    S: Stream<Item = std::result::Result<B, E>> + Unpin,
    B: AsRef<[u8]>,
    E: fmt::Display,
{
    let mut lines = Lines {
        remaining: max,
        limit: limit.min(PAGE_BYTES),
        pending: vec![],
    };
    let mut stage: Option<Stage> = None;
    let mut hash = Sha256::new();
    loop {
        let next = stream
            .next()
            .await
            .transpose()
            .map_err(|_| invalid("could not read embedding import upload"))?;
        let chunk = next.as_ref().map(AsRef::as_ref).unwrap_or(b"");
        lines.charge(chunk.len())?;
        for fragment in chunk
            .split_inclusive(|b| *b == b'\n')
            .chain(next.is_none().then_some(&b""[..]))
        {
            let Some(line) = lines.line(fragment, next.is_none())? else {
                continue;
            };
            if let Some(stage) = stage.as_mut() {
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                hash.update(&line);
                hash.update(b"\n");
                stage.append(b'u', &line, set).await?;
            } else {
                let manifest = parse_upload_manifest(&line)?;
                if !manifest.files.is_empty() || manifest.body_sha256.is_none() {
                    return Err(invalid("streamed import requires body_sha256 and no files"));
                }
                stage = Some(Stage::new(manifest, &line, set, max)?);
            }
        }
        if next.is_none() {
            break;
        }
    }
    let stage = stage.ok_or_else(|| invalid("missing upload manifest"))?;
    if normalize_body_sha256(stage.manifest.body_sha256.as_deref().unwrap_or_default())?
        != hex::encode(hash.finalize())
    {
        return Err(invalid("streamed embedding import body_sha256 mismatch"));
    }
    stage.finish().await
}

async fn open_file(root: &Path, relative: &str) -> Result<File> {
    let bad = || invalid("invalid or inaccessible import file");
    let path = Path::new(relative);
    if !path
        .components()
        .all(|p| matches!(p, std::path::Component::Normal(_)))
    {
        return Err(bad());
    }
    let path = root.join(path);
    if tokio::fs::canonicalize(&path).await.map_err(|_| bad())? != path
        || !tokio::fs::metadata(&path)
            .await
            .map_err(|_| bad())?
            .is_file()
    {
        return Err(bad());
    }
    let file = File::open(&path).await.map_err(|_| bad())?;
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let opened = tokio::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
            .await
            .map_err(|_| bad())?;
        if opened != path {
            return Err(bad());
        }
    }
    if !file.metadata().await.map_err(|_| bad())?.is_file() {
        return Err(bad());
    }
    Ok(file)
}

pub(super) async fn folder(root: &Path, max: usize, set: &ImportSetInfo) -> Result<Stage> {
    let canonical = tokio::fs::canonicalize(root)
        .await
        .map_err(|_| invalid("invalid import folder"))?;
    if root.is_absolute() && canonical != root {
        return Err(invalid("import directory changed"));
    }
    let root = canonical;
    let limit = DEFAULT_VECTOR_IMPORT_MAX_LINE_BYTES.min(max);
    let mut lines = Lines {
        remaining: max,
        limit,
        pending: vec![],
    };
    let mut raw = vec![];
    open_file(&root, "manifest.json")
        .await?
        .take(limit as u64 + 1)
        .read_to_end(&mut raw)
        .await
        .map_err(io_error)?;
    if raw.len() > limit {
        return Err(invalid("import manifest exceeds byte limit"));
    }
    lines.charge(raw.len())?;
    let manifest = serde_json::from_slice(&raw).map_err(|_| invalid("invalid import manifest"))?;
    reject_parquet_files(&manifest)?;
    let mut stage = Stage::new(manifest, &raw, set, max)?;
    let mut buf = vec![0; 65536];
    for entry in stage.manifest.files.clone() {
        let tag = if is_profile_path(&entry.path) {
            b'p'
        } else if is_deletion_path(&entry.path) {
            b'd'
        } else {
            return Err(invalid("unsupported import file path"));
        };
        let mut file = open_file(&root, &entry.path).await?;
        let mut hash = Sha256::new();
        let mut rows = 0;
        loop {
            let n = file.read(&mut buf).await.map_err(io_error)?;
            lines.charge(n)?;
            hash.update(&buf[..n]);
            for fragment in buf[..n]
                .split_inclusive(|b| *b == b'\n')
                .chain((n == 0).then_some(&b""[..]))
            {
                if let Some(line) = lines.line(fragment, n == 0)? {
                    if !line.iter().all(u8::is_ascii_whitespace) {
                        stage.append(tag, &line, set).await?;
                        rows += 1;
                    }
                }
            }
            if n == 0 {
                break;
            }
        }
        if rows != entry.rows || normalize_sha256(&entry.sha256)? != hex::encode(hash.finalize()) {
            return Err(invalid("manifest file checksum or count mismatch"));
        }
    }
    stage.finish().await
}
