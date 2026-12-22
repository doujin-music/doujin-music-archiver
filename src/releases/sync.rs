//! Paged release lookups independent of album, song and lyric cursors.

use super::{album, ingest};
use crate::cache::{save_progress, MetadataCache};
use crate::models::ProviderKind;
use crate::providers::{ProviderEndpoints, DEFAULT_USER_AGENT};
use crate::sync::{parse_album_release, VocaAlbumEntry, VocaPagedResponse};
use anyhow::{bail, ensure, Context, Result};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use reqwest::blocking::Client;
use rusqlite::{Transaction, TransactionBehavior};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

const PAGE_SIZE: usize = 100;
const FIELDS: &str = "WebLinks,Discs,Identifiers";
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const REQUEST_DELAY: Duration = Duration::from_secs(1);

/// One targeted album or a bounded batch of album pages.
pub struct ReleaseSync {
    pub provider: ProviderKind,
    pub album_id: Option<u64>,
    pub pages: u32,
    pub cache_dir: Option<PathBuf>,
    pub offline: bool,
}

/// Checked upstream records and actual changes, not inferred CD counts.
#[derive(Default, Debug)]
pub struct SyncReport {
    pub checked: usize,
    pub skipped: usize,
    pub changed: usize,
    pub next_offset: Option<u64>,
}

pub(super) fn read_limited(input: impl Read) -> Result<String> {
    let mut raw = String::new();
    let bytes = input.take(MAX_BYTES + 1).read_to_string(&mut raw)?;
    ensure!(
        u64::try_from(bytes)? <= MAX_BYTES,
        "release response exceeds 16 MiB"
    );
    Ok(raw)
}

struct Snapshot {
    body: String,
    save_to: Option<PathBuf>,
}

impl Snapshot {
    fn read(dir: Option<&Path>, path: &str, client: Option<&Client>, url: &str) -> Result<Self> {
        let file = dir.map(|d| d.join(path));
        if let Some(path) = file.as_ref() {
            ensure!(
                !path.is_symlink(),
                "unexpected snapshot symlink {}",
                path.display()
            );
            if path.try_exists()? {
                let body = read_limited(GzDecoder::new(File::open(path)?))
                    .with_context(|| format!("read release snapshot {}", path.display()))?;
                return Ok(Self {
                    body,
                    save_to: None,
                });
            }
        }
        let http = client.with_context(|| format!("missing offline snapshot {path}"))?;
        let response = http.get(url).send()?.error_for_status()?;
        let body = read_limited(response)?;
        Ok(Self {
            body,
            save_to: file,
        })
    }

    // Save only parsed responses. An existing cache entry is never replaced.
    fn persist(self) -> Result<()> {
        if let Some(path) = self.save_to {
            // A power loss mid-write must not turn a partial gzip
            // stream into the next run's only cached response.
            let pending = path.with_extension(format!("gz.{}.tmp", std::process::id()));
            let file = File::create_new(&pending)?;
            let mut zip = GzEncoder::new(file, Compression::fast());
            zip.write_all(self.body.as_bytes())?;
            zip.finish()?.sync_all()?;
            fs::rename(pending, path)?;
        }
        Ok(())
    }
}

/// Import a single album or resume an independent release backfill.
/// A malformed page or failed download leaves its offset unchanged.
pub fn sync_releases(
    cache: &MetadataCache,
    endpoints: &ProviderEndpoints,
    options: &ReleaseSync,
) -> Result<SyncReport> {
    ensure!(
        (1..=100).contains(&options.pages),
        "expected 1 to 100 pages"
    );
    let base = match options.provider {
        ProviderKind::TouhouDb => &endpoints.touhoudb_base,
        ProviderKind::VocaDb => &endpoints.vocadb_base,
        ProviderKind::UtaiteDb => &endpoints.utaitedb_base,
        _ => bail!("release sync requires touhoudb, vocadb or utaitedb"),
    }
    .trim_end_matches('/');
    let provider = options.provider.as_str();
    let client = if options.offline {
        ensure!(
            options.cache_dir.is_some(),
            "offline release replay requires a cache directory"
        );
        None
    } else {
        if let Some(dir) = options.cache_dir.as_ref() {
            fs::create_dir_all(dir)?;
        }
        Some(
            Client::builder()
                .timeout(Duration::from_secs(30))
                .user_agent(DEFAULT_USER_AGENT)
                .build()?,
        )
    };
    let root = options
        .cache_dir
        .as_deref()
        .map(Path::canonicalize)
        .transpose()?;
    let snapshot =
        |path: &str, url: &str| Snapshot::read(root.as_deref(), path, client.as_ref(), url);
    if let Some(id) = options.album_id {
        let id = id.to_string();
        let url = format!("{base}/api/albums/{id}?fields={FIELDS}");
        let item = snapshot(&format!("{provider}-album-{id}.json.gz"), &url)?;
        let (title, evidence) = parse_album_release(&item.body, &id)?;
        let tx = Transaction::new_unchecked(&cache.conn, TransactionBehavior::Immediate)?;
        let local = album(&tx, provider, &id)?.context("unknown local album")?;
        ensure!(
            local.title.trim() == title.trim(),
            "title mismatch for {provider} album {id}"
        );
        let changed = ingest(&tx, provider, &id, &title, &evidence)?;
        item.persist()?;
        tx.commit()?;
        return Ok(SyncReport {
            checked: 1,
            skipped: 0,
            changed,
            next_offset: None,
        });
    }
    let key = format!("{provider}:releases:v1");
    let mut offset = cache.backfill_offset(&key)?;
    let mut report = SyncReport::default();
    for page in 0..options.pages {
        if client.is_some() && page > 0 {
            thread::sleep(REQUEST_DELAY);
        }
        let url = format!(
            "{base}/api/albums?start={offset}&maxResults={PAGE_SIZE}&getTotalCount=true&fields={FIELDS}"
        );
        let entry = snapshot(&format!("{provider}-page-{offset}.json.gz"), &url)
            .with_context(|| format!("reading {provider} release page at offset {offset}"))?;
        let response: VocaPagedResponse<VocaAlbumEntry> = serde_json::from_str(&entry.body)?;
        let total = response
            .total_count
            .context("missing totalCount on release page")?;
        let count = response.items.len();
        ensure!(
            count > 0 || offset >= total,
            "empty release page before totalCount"
        );
        ensure!(count <= PAGE_SIZE, "oversize release page");
        // Reserve the writer after I/O. An upgrade from a stale WAL
        // read snapshot cannot wait for a concurrent provider's write.
        let tx = Transaction::new_unchecked(&cache.conn, TransactionBehavior::Immediate)?;
        ensure!(
            cache.backfill_offset(&key)? == offset,
            "another {provider} release job already advanced the cursor"
        );
        for item in response.items {
            if item.is_release_placeholder() {
                report.skipped += 1;
                continue;
            }
            let id = item.id.to_string();
            let (title, evidence) = item
                .into_release()
                .with_context(|| format!("invalid {provider} album {id}"))?;
            report.changed += ingest(&tx, provider, &id, &title, &evidence)?;
        }
        offset += u64::try_from(count)?;
        save_progress(&tx, &key, offset)?;
        entry.persist()?;
        tx.commit()?;
        report.checked += count;
        report.next_offset = Some(offset);
        if offset >= total {
            break;
        }
    }
    Ok(report)
}
