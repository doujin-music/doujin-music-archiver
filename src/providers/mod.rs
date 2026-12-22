pub mod bangumi;
pub mod musicbrainz;
pub mod vgmdb;
pub mod vocadb;

use crate::cache::MetadataCache;
use crate::models::{AlbumMetadata, ProviderKind};
use anyhow::{anyhow, Context, Result};
use reqwest::blocking::Client;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

pub const DEFAULT_USER_AGENT: &str =
    "doujin-music-archiver/0.1.0 (+https://github.com/doujin-music/doujin-music-archiver)";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderEndpoints {
    pub touhoudb_base: String,
    pub vocadb_base: String,
    pub utaitedb_base: String,
    pub musicbrainz_base: String,
    pub bangumi_base: String,
    pub vgmdb_base: String,
    pub cache_ttl_secs: i64,
}

impl Default for ProviderEndpoints {
    fn default() -> Self {
        Self {
            touhoudb_base: "https://touhoudb.com".to_string(),
            vocadb_base: "https://vocadb.net".to_string(),
            utaitedb_base: "https://utaitedb.net".to_string(),
            musicbrainz_base: "https://musicbrainz.org/ws/2".to_string(),
            bangumi_base: "https://api.bgm.tv".to_string(),
            vgmdb_base: "https://vgmdb.info".to_string(),
            cache_ttl_secs: 7 * 24 * 3600,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SearchQuery {
    pub catalog_number: Option<String>,
    pub title: String,
    pub circle: Option<String>,
    pub expected_tracks: usize,
}

pub struct ProviderClient {
    http: Client,
    pub endpoints: ProviderEndpoints,
    bangumi_token: Option<String>,
    last_mb_request: Option<Instant>,
}

impl ProviderClient {
    pub fn new(endpoints: ProviderEndpoints, bangumi_token: Option<String>) -> Result<Self> {
        let http = Client::builder()
            .user_agent(DEFAULT_USER_AGENT)
            .timeout(Duration::from_secs(12))
            .build()
            .context("failed to build HTTP client")?;
        Ok(Self {
            http,
            endpoints,
            bangumi_token: bangumi_token.filter(|t| !t.trim().is_empty()),
            last_mb_request: None,
        })
    }

    pub fn search_provider(
        &mut self,
        kind: ProviderKind,
        query: &SearchQuery,
        cache: &MetadataCache,
    ) -> Result<Vec<AlbumMetadata>> {
        match kind {
            ProviderKind::TouhouDb => {
                let base = self.endpoints.touhoudb_base.clone();
                vocadb::search_vocadb_family(self, ProviderKind::TouhouDb, &base, query, cache)
            }
            ProviderKind::VocaDb => {
                let base = self.endpoints.vocadb_base.clone();
                vocadb::search_vocadb_family(self, ProviderKind::VocaDb, &base, query, cache)
            }
            ProviderKind::UtaiteDb => {
                let base = self.endpoints.utaitedb_base.clone();
                vocadb::search_vocadb_family(self, ProviderKind::UtaiteDb, &base, query, cache)
            }
            ProviderKind::MusicBrainz => musicbrainz::search_musicbrainz(self, query, cache),
            ProviderKind::Bangumi => bangumi::search_bangumi(self, query, cache),
            ProviderKind::Vgmdb => vgmdb::search_vgmdb(self, query, cache),
        }
    }

    pub fn get_json_cached(
        &mut self,
        provider: ProviderKind,
        url: &str,
        cache: &MetadataCache,
    ) -> Result<String> {
        let cache_key = hash_key(&format!("GET:{}:{url}", provider.as_str()));
        if let Some(hit) = cache.get_http_json(&cache_key)? {
            return Ok(hit);
        }

        if provider == ProviderKind::MusicBrainz {
            self.throttle_musicbrainz();
        }

        let mut last_err = None;
        for attempt in 0..3 {
            if attempt > 0 {
                thread::sleep(Duration::from_millis(700 * (attempt as u64)));
            }
            let mut req = self.http.get(url).header("Accept", "application/json");
            if provider == ProviderKind::Bangumi {
                if let Some(tok) = &self.bangumi_token {
                    req = req.bearer_auth(tok);
                }
            }
            match req.send() {
                Ok(resp) => {
                    let status = resp.status();
                    if status == StatusCode::TOO_MANY_REQUESTS
                        || status == StatusCode::SERVICE_UNAVAILABLE
                    {
                        last_err = Some(anyhow!("{} HTTP {} for {}", provider, status, url));
                        continue;
                    }
                    if !status.is_success() {
                        return Err(anyhow!("{} HTTP {} for {}", provider, status, url));
                    }
                    let body = resp.text()?;
                    cache.put_http_json(
                        &cache_key,
                        provider.as_str(),
                        url,
                        status.as_u16(),
                        &body,
                        self.endpoints.cache_ttl_secs,
                    )?;
                    return Ok(body);
                }
                Err(e) => {
                    last_err = Some(anyhow!("{} request error for {}: {}", provider, url, e));
                }
            }
        }

        Err(last_err.unwrap_or_else(|| anyhow!("failed GET {}", url)))
    }

    pub fn post_json_cached(
        &mut self,
        provider: ProviderKind,
        url: &str,
        json_body: &str,
        cache: &MetadataCache,
    ) -> Result<String> {
        let cache_key = hash_key(&format!("POST:{}:{url}:{json_body}", provider.as_str()));
        if let Some(hit) = cache.get_http_json(&cache_key)? {
            return Ok(hit);
        }

        let mut req = self
            .http
            .post(url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .body(json_body.to_string());
        if provider == ProviderKind::Bangumi {
            if let Some(tok) = &self.bangumi_token {
                req = req.bearer_auth(tok);
            }
        }
        let resp = req
            .send()
            .with_context(|| format!("{} POST failed for {}", provider, url))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(anyhow!("{} POST HTTP {} for {}", provider, status, url));
        }
        let body = resp.text()?;
        cache.put_http_json(
            &cache_key,
            provider.as_str(),
            url,
            status.as_u16(),
            &body,
            self.endpoints.cache_ttl_secs,
        )?;
        Ok(body)
    }

    pub fn download_file(&self, url: &str, dest: &Path) -> Result<()> {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let resp = self
            .http
            .get(url)
            .send()
            .with_context(|| format!("cover download failed: {url}"))?;
        if !resp.status().is_success() {
            return Err(anyhow!("cover download HTTP {} for {}", resp.status(), url));
        }
        let bytes = resp.bytes()?;
        fs::write(dest, &bytes)
            .with_context(|| format!("failed to write cover to {}", dest.display()))?;
        Ok(())
    }

    fn throttle_musicbrainz(&mut self) {
        let min_gap = Duration::from_millis(1100);
        if let Some(prev) = self.last_mb_request {
            let elapsed = prev.elapsed();
            if elapsed < min_gap {
                thread::sleep(min_gap - elapsed);
            }
        }
        self.last_mb_request = Some(Instant::now());
    }
}

pub fn url_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push_str("%20"),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn hash_key(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}
