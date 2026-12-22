use anyhow::{ensure, Context, Result};
use clap::{Parser, Subcommand};
use doujin_music_archiver::bangumi::backfill_bangumi;
use doujin_music_archiver::cache::MetadataCache;
use doujin_music_archiver::executor::{
    apply_archive_plan, verify_ffmpeg_available, ExecuteOptions,
};
use doujin_music_archiver::incremental::run_incremental_catalog_sync;
use doujin_music_archiver::lyric_sync::sync_lyrics;
use doujin_music_archiver::lyrics::import_lyrics;
use doujin_music_archiver::models::{ArchivePlan, OutputAudioFormat, ProviderKind};
use doujin_music_archiver::planner::{build_archive_plan, PlanOptions};
use doujin_music_archiver::providers::{ProviderClient, ProviderEndpoints};
use doujin_music_archiver::releases::{match_release, sync_releases, ReleaseSync};
use doujin_music_archiver::server::{run_web_server, ServerConfig};
use doujin_music_archiver::sync::{run_full_catalog_sync, SyncOptions};
use doujin_music_archiver::vocadb_import::import_vocadb_bundle;
use std::fs;
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "doujin-music-archiver",
    version,
    about = concat!(
        "Non-destructive doujin music & character song archiver with Shift-JIS recovery, ",
        "CUE lossless splitting, circle alias normalization, and original track lineage",
    )
)]
struct Cli {
    /// Local SQLite cache database path
    #[arg(long, default_value = "data/cache.db", global = true)]
    cache_db: PathBuf,

    /// Optional Bangumi API v0 access token (read from environment variable, never hardcoded)
    #[arg(long, env = "BGM_ACCESS_TOKEN", hide_env_values = true, global = true)]
    bgm_token: Option<String>,

    #[arg(long, default_value = "https://touhoudb.com", global = true)]
    touhoudb_url: String,

    #[arg(long, default_value = "https://vocadb.net", global = true)]
    vocadb_url: String,

    #[arg(long, default_value = "https://utaitedb.net", global = true)]
    utaitedb_url: String,

    #[arg(long, default_value = "https://musicbrainz.org/ws/2", global = true)]
    musicbrainz_url: String,

    #[arg(long, default_value = "https://api.bgm.tv", global = true)]
    bangumi_url: String,

    #[arg(long, default_value = "https://vgmdb.info", global = true)]
    vgmdb_url: String,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Generate a non-destructive Dry-Run JSON archive plan without modifying source rips
    Plan {
        /// Source rip directory (single album or batch parent directory)
        #[arg(short, long)]
        source: PathBuf,

        /// Destination archive directory (must not overlap source)
        #[arg(short, long)]
        target: PathBuf,

        /// Output path for the generated Dry-Run JSON plan
        #[arg(short, long, default_value = "plan.json")]
        out: PathBuf,

        /// Target audio format: flac, wav, or copy
        #[arg(short, long, default_value = "flac")]
        format: OutputAudioFormat,

        /// Comma-separated metadata provider chain
        #[arg(
            long,
            value_delimiter = ',',
            default_value = "touhoudb,vocadb,utaitedb,vgmdb,bangumi,musicbrainz"
        )]
        providers: Vec<ProviderKind>,

        /// Skip online metadata queries and use local CUE/folder recovery + SQLite cache only
        #[arg(long)]
        offline: bool,
    },

    /// Execute an approved Dry-Run JSON plan via external ffmpeg into the target directory
    Apply {
        /// Path to the Dry-Run plan JSON produced by `plan`
        #[arg(short, long, default_value = "plan.json")]
        plan: PathBuf,

        /// External ffmpeg binary name or path
        #[arg(long, default_value = "ffmpeg")]
        ffmpeg_bin: String,

        /// Disable checkpoint resume and re-check every album
        #[arg(long)]
        no_resume: bool,
    },

    /// Inspect or maintain the local SQLite metadata & circle alias cache
    Cache {
        #[command(subcommand)]
        action: CacheCommands,
    },

    /// Check external ffmpeg availability and local SQLite cache health
    Doctor {
        #[arg(long, default_value = "ffmpeg")]
        ffmpeg_bin: String,
    },

    /// Serve the HTTP API and the Web console built in ui/dist or DMA_UI_DIR
    Serve {
        /// Listen address for the HTTP Web console
        #[arg(long, default_value = "127.0.0.1:8787")]
        bind: String,

        /// Source rip directory
        #[arg(short, long)]
        source: PathBuf,

        /// Destination archive directory
        #[arg(short, long)]
        target: PathBuf,

        /// Path to load/persist Dry-Run plan JSON
        #[arg(short, long, default_value = "plan.json")]
        plan: PathBuf,

        /// Target audio format: flac, wav, or copy
        #[arg(short, long, default_value = "flac")]
        format: OutputAudioFormat,

        /// Comma-separated metadata provider chain
        #[arg(
            long,
            value_delimiter = ',',
            default_value = "touhoudb,vocadb,utaitedb,vgmdb,bangumi,musicbrainz"
        )]
        providers: Vec<ProviderKind>,

        /// Skip online metadata queries
        #[arg(long)]
        offline: bool,

        /// External ffmpeg binary name or path
        #[arg(long, default_value = "ffmpeg")]
        ffmpeg_bin: String,
    },

    /// Incrementally sync full metadata catalogs into local SQLite with exact offset resume
    Sync {
        /// Comma-separated providers to sync: touhoudb,utaitedb,vocadb,bangumi
        #[arg(
            long,
            value_delimiter = ',',
            default_value = "touhoudb,utaitedb,bangumi,vocadb"
        )]
        providers: Vec<ProviderKind>,

        /// Polite delay between paginated API requests in milliseconds
        #[arg(long, default_value_t = 250)]
        page_delay_ms: u64,

        /// Optional GitHub Release mirror prefix for Bangumi official Archive dump
        #[arg(long, default_value = "https://gh-proxy.com")]
        bangumi_mirror: String,

        /// Optional page limit per shard (omit for unlimited full-catalog sync)
        #[arg(long)]
        max_pages: Option<u64>,

        /// Also sweep newly added items (AdditionDate) and edited entries (activityEntries)
        #[arg(long)]
        incremental: bool,
    },

    /// Enrich an existing catalog offline, without changing sync cursors
    Backfill {
        /// Reparse subjects, people, credits and episodes from a Bangumi Archive ZIP
        #[arg(long)]
        bangumi_archive: Option<PathBuf>,

        /// Reuse cached VocaDB-family responses, including expired entries
        #[arg(long)]
        http_cache: bool,

        /// Directory containing the sharded data_enrichment album cache
        #[arg(long)]
        details_dir: Option<PathBuf>,

        /// Finish rebuilding pending search documents before returning
        #[arg(long)]
        index: bool,
    },

    /// Import attributed text, translations and synchronized LRC from UTF-8 JSONL
    ImportLyrics {
        #[arg(short, long)]
        input: PathBuf,
    },

    /// Enrich existing albums with edition, barcode and shop candidates
    SyncReleases {
        /// Read a Bangumi Archive without fetching anything over the network
        #[arg(long, conflicts_with_all = ["provider", "album_id", "cache_dir", "pages"])]
        bangumi_archive: Option<PathBuf>,
        /// touhoudb, vocadb or utaitedb
        #[arg(long, required_unless_present = "bangumi_archive")]
        provider: Option<ProviderKind>,
        /// Restrict to one linked album, independent of the page checkpoint
        #[arg(long, conflicts_with = "pages", value_parser = clap::value_parser!(u64).range(1..))]
        album_id: Option<u64>,
        /// Number of upstream album pages in this batch
        #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u32).range(1..=100))]
        pages: u32,
        /// Reuse public JSON snapshots between machines
        #[arg(long)]
        cache_dir: Option<PathBuf>,
        /// Read snapshots only, never contact the upstream site
        #[arg(long, requires = "cache_dir")]
        offline: bool,
    },

    /// Fetch lyrics for linked songs from one VocaDB-family provider
    SyncLyrics {
        #[arg(long)]
        provider: ProviderKind,
        /// Refresh a specific linked song, even if previously checked
        #[arg(long, conflicts_with = "limit", value_parser = clap::value_parser!(u64).range(1..))]
        song_id: Option<u64>,
        /// Maximum number of distinct songs in one batch
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=100))]
        limit: u32,
    },

    /// Check a physical product, or extract shop candidates from an album website
    MatchRelease {
        #[arg(long)]
        provider: ProviderKind,
        #[arg(long)]
        album_id: String,
        /// Store product URL or original HTTPS album website URL
        #[arg(long)]
        url: String,
        /// Local HTML snapshot (required for arbitrary circle websites)
        #[arg(long)]
        html: Option<PathBuf>,
    },

    /// Import an offline VocaDB bundle (`.jsonl` or `.jsonl.gz`) and backfill track lineages
    ImportVocadb {
        /// Path to `.jsonl` or `.jsonl.gz` VocaDB bundle
        #[arg(short, long)]
        input: PathBuf,
    },
}

#[derive(Subcommand, Debug)]
enum CacheCommands {
    /// Print entry counts in the SQLite cache
    Stats,
    /// Manually pin a canonical circle name and one or more aliases
    AddAlias {
        #[arg(long)]
        canonical: String,
        #[arg(long, value_delimiter = ',', required = true)]
        aliases: Vec<String>,
    },
    /// Resolve a circle alias/romaji/variant name to its canonical name
    LookupCircle { name: String },
    /// Purge expired HTTP cache rows
    ClearExpired,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if matches!(
        cli.command,
        Commands::Backfill { .. }
            | Commands::ImportLyrics { .. }
            | Commands::SyncLyrics { .. }
            | Commands::SyncReleases { .. }
            | Commands::MatchRelease { .. }
    ) {
        ensure!(
            cli.cache_db.is_file(),
            "catalog enrichment requires an existing --cache-db"
        );
    }
    let cache = MetadataCache::open(&cli.cache_db)?;
    let endpoints = ProviderEndpoints {
        touhoudb_base: cli.touhoudb_url,
        vocadb_base: cli.vocadb_url,
        utaitedb_base: cli.utaitedb_url,
        musicbrainz_base: cli.musicbrainz_url,
        bangumi_base: cli.bangumi_url,
        vgmdb_base: cli.vgmdb_url,
        ..ProviderEndpoints::default()
    };

    match cli.command {
        Commands::Plan {
            source,
            target,
            out,
            format,
            providers,
            offline,
        } => {
            let mut client = ProviderClient::new(endpoints, cli.bgm_token)?;
            let opts = PlanOptions {
                source_root: source,
                target_root: target,
                output_format: format,
                providers,
                offline,
            };
            let plan = build_archive_plan(&opts, &mut client, &cache)?;
            if let Some(parent) = out.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)?;
                }
            }
            let json_str = serde_json::to_string_pretty(&plan)?;
            fs::write(&out, json_str.as_bytes())
                .with_context(|| format!("failed to write plan JSON to {}", out.display()))?;

            println!("Dry-Run plan written to: {}", out.display());
            println!("| Albums | Tracks | CUE Splits | Mojibake Fixed | Matched | Lineage |");
            println!("| ---: | ---: | ---: | ---: | ---: | ---: |");
            println!(
                "| {} | {} | {} | {} | {} | {} |",
                plan.summary.total_albums,
                plan.summary.total_tracks,
                plan.summary.cue_split_tracks,
                plan.summary.mojibake_repaired_items,
                plan.summary.metadata_matched_albums,
                plan.summary.original_lineage_tracks
            );
        }

        Commands::Apply {
            plan: plan_path,
            ffmpeg_bin,
            no_resume,
        } => {
            let raw = fs::read_to_string(&plan_path)
                .with_context(|| format!("failed to read plan JSON {}", plan_path.display()))?;
            let plan: ArchivePlan = serde_json::from_str(&raw)
                .with_context(|| format!("invalid ArchivePlan JSON in {}", plan_path.display()))?;
            let client = ProviderClient::new(endpoints, cli.bgm_token)?;
            let opts = ExecuteOptions {
                ffmpeg_bin,
                resume: !no_resume,
            };
            let report = apply_archive_plan(&plan, &opts, Some(&client), &cache)?;
            println!("| Job ID | Albums | Resumed | Written | Duplicates | Failures |");
            println!("| :--- | ---: | ---: | ---: | ---: | ---: |");
            println!(
                "| {} | {}/{} | {} | {} | {} | {} |",
                report.job_id,
                report.completed_albums,
                report.total_albums,
                report.resumed_from_checkpoint,
                report.written_tracks,
                report.duplicates,
                report.failures
            );
            if report.failures > 0 {
                for alb in &report.albums {
                    for err in &alb.errors {
                        eprintln!("[ERROR] {}: {}", alb.album_key, err);
                    }
                }
                anyhow::bail!("apply finished with {} failure(s)", report.failures);
            }
        }

        Commands::Cache { action } => match action {
            CacheCommands::Stats => {
                let st = cache.stats()?;
                println!("| HTTP Cache Rows | Circle Aliases | Checkpoints |");
                println!("| ---: | ---: | ---: |");
                println!(
                    "| {} | {} | {} |",
                    st.http_entries, st.circle_aliases, st.checkpoints
                );
            }
            CacheCommands::AddAlias { canonical, aliases } => {
                cache.register_circle_aliases(&canonical, &aliases, "manual", None)?;
                println!(
                    "Pinned canonical circle '{}' with {} alias(es).",
                    canonical,
                    aliases.len()
                );
            }
            CacheCommands::LookupCircle { name } => match cache.resolve_canonical_circle(&name)? {
                Some(canon) => println!("{canon}"),
                None => println!("(unregistered: {name})"),
            },
            CacheCommands::ClearExpired => {
                let removed = cache.clear_expired_http()?;
                println!("Cleared {removed} expired HTTP cache row(s).");
            }
        },

        Commands::Doctor { ffmpeg_bin } => {
            let ff_ver = verify_ffmpeg_available(&ffmpeg_bin)?;
            let st = cache.stats()?;
            println!("ffmpeg: OK ({ff_ver})");
            println!(
                "sqlite_cache: OK ({}, http={}, aliases={}, checkpoints={})",
                cli.cache_db.display(),
                st.http_entries,
                st.circle_aliases,
                st.checkpoints
            );
        }

        Commands::Serve {
            bind,
            source,
            target,
            plan,
            format,
            providers,
            offline,
            ffmpeg_bin,
        } => {
            drop(cache);
            let cfg = ServerConfig {
                cache_db: cli.cache_db,
                source_root: source,
                target_root: target,
                plan_path: plan,
                output_format: format,
                providers,
                offline,
                ffmpeg_bin,
                endpoints,
                bgm_token: cli.bgm_token,
            };
            run_web_server(&bind, cfg)?;
        }

        Commands::Sync {
            providers,
            page_delay_ms,
            bangumi_mirror,
            max_pages,
            incremental,
        } => {
            drop(cache);
            let sync_opts = SyncOptions {
                cache_db: cli.cache_db.clone(),
                providers,
                endpoints,
                bangumi_token: cli.bgm_token,
                bangumi_mirror_prefix: bangumi_mirror,
                page_delay_ms,
                max_pages_per_task: max_pages,
            };
            if incremental {
                run_incremental_catalog_sync(&sync_opts)?;
            } else {
                run_full_catalog_sync(&sync_opts)?;
            }
            let cache_after = MetadataCache::open(&cli.cache_db)?;
            let sum = cache_after.catalog_summary()?;
            println!("| Albums | Tracks | Original Songs | Aliases | Lineage Tracks |");
            println!("| ---: | ---: | ---: | ---: | ---: |");
            println!(
                "| {} | {} | {} | {} | {} |",
                sum.total_albums,
                sum.total_tracks,
                sum.total_original_songs,
                sum.total_circle_aliases,
                sum.tracks_with_lineage
            );
        }

        Commands::Backfill {
            bangumi_archive,
            http_cache,
            details_dir,
            index,
        } => {
            if let Some(archive) = bangumi_archive {
                let count = backfill_bangumi(&cache, &archive)?;
                println!("Bangumi albums updated this run: {count}");
            }
            if http_cache {
                let count = cache.backfill_http(&endpoints)?;
                println!("HTTP responses replayed: {count}");
            }
            if let Some(root) = details_dir {
                let report = cache.backfill_details(&root, &endpoints)?;
                println!(
                    "Album details applied: {}, unchanged: {}, missing: {}, unmatched: {}",
                    report.applied, report.unchanged, report.missing, report.mismatched
                );
            }
            let durations = cache.backfill_song_durations()?;
            println!("Missing durations filled from catalog songs: {durations}");
            if index {
                cache.refresh_search_index()?;
                println!("Search index up to date.");
            }
        }

        Commands::SyncReleases {
            bangumi_archive,
            provider,
            album_id,
            pages,
            cache_dir,
            offline,
        } => {
            if let Some(archive) = bangumi_archive {
                let changed =
                    doujin_music_archiver::bangumi::backfill_bangumi_releases(&cache, &archive)?;
                println!("Bangumi release import: {changed}");
            } else {
                let provider = provider.context("missing --provider")?;
                let options = ReleaseSync {
                    provider,
                    album_id,
                    pages,
                    cache_dir,
                    offline,
                };
                let report = sync_releases(&cache, &endpoints, &options)?;
                println!(
                    "{provider}: {} checked, {} placeholders skipped, {} rows changed, next offset {:?}",
                    report.checked, report.skipped, report.changed, report.next_offset
                );
            }
        }
        Commands::MatchRelease {
            provider,
            album_id,
            url,
            html,
        } => {
            let changed =
                match_release(&cache, provider.as_str(), &album_id, &url, html.as_deref())?;
            println!("Release and shop records changed: {changed}");
        }
        Commands::ImportLyrics { input } => {
            let changed = import_lyrics(&cache, &input)?;
            println!("Track lyric versions changed: {changed}");
        }
        Commands::SyncLyrics {
            provider,
            song_id,
            limit,
        } => {
            let report = sync_lyrics(&cache, &endpoints, provider, song_id, limit)?;
            println!(
                "{provider} songs checked: {}, unavailable: {}, track lyric versions changed: {}",
                report.checked, report.unavailable, report.changed
            );
        }
        Commands::ImportVocadb { input } => {
            let rep = import_vocadb_bundle(&cache, &input)?;
            let sum = cache.catalog_summary()?;
            println!("| Artists | Songs | Albums | Backfilled Tracks | Total DB Albums |");
            println!("| ---: | ---: | ---: | ---: | ---: |");
            println!(
                "| {} | {} | {} | {} | {} |",
                rep.artists_processed,
                rep.songs_processed,
                rep.albums_processed,
                rep.tracks_backfilled,
                sum.total_albums
            );
        }
    }

    Ok(())
}
