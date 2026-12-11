use crate::cache::MetadataCache;
use crate::models::{AlbumMetadata, OriginalTrackLineage, ProviderKind, TrackMetadata};
use crate::providers::{url_encode_component, ProviderClient, SearchQuery};
use anyhow::Result;
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Debug, Deserialize)]
struct VgmdbSearchResponse {
    #[serde(default)]
    results: VgmdbSearchResults,
}

#[derive(Debug, Deserialize, Default)]
struct VgmdbSearchResults {
    #[serde(default)]
    albums: Vec<VgmdbAlbumSearchHit>,
}

#[derive(Debug, Deserialize)]
struct VgmdbAlbumSearchHit {
    link: String,
    #[allow(dead_code)]
    catalog: Option<String>,
}

#[derive(Debug, Deserialize)]
struct VgmdbAlbumDetail {
    link: Option<String>,
    name: Option<String>,
    #[serde(default)]
    names: HashMap<String, String>,
    catalog: Option<String>,
    release_date: Option<String>,
    #[serde(default)]
    release_events: Vec<VgmdbNamedLink>,
    #[serde(default)]
    organizations: Vec<VgmdbOrganization>,
    #[serde(default)]
    products: Vec<VgmdbProduct>,
    #[serde(default)]
    covers: Vec<VgmdbCover>,
    #[serde(default)]
    discs: Vec<VgmdbDisc>,
}

#[derive(Debug, Deserialize)]
struct VgmdbNamedLink {
    name: Option<String>,
    #[serde(default)]
    names: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct VgmdbOrganization {
    role: Option<String>,
    #[serde(default)]
    names: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct VgmdbProduct {
    #[serde(default)]
    names: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct VgmdbCover {
    full: Option<String>,
    medium: Option<String>,
}

#[derive(Debug, Deserialize)]
struct VgmdbDisc {
    #[serde(default)]
    tracks: Vec<VgmdbTrack>,
}

#[derive(Debug, Deserialize)]
struct VgmdbTrack {
    #[serde(default)]
    names: HashMap<String, String>,
    track_length: Option<String>,
}

pub fn search_vgmdb(
    client: &mut ProviderClient,
    query: &SearchQuery,
    cache: &MetadataCache,
) -> Result<Vec<AlbumMetadata>> {
    let base = client
        .endpoints
        .vgmdb_base
        .trim_end_matches('/')
        .to_string();
    let keyword = query
        .catalog_number
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(query.title.as_str())
        .trim();
    if keyword.is_empty() {
        return Ok(Vec::new());
    }

    let search_url = format!(
        "{base}/search/albums/{}?format=json",
        url_encode_component(keyword)
    );
    let raw = client.get_json_cached(ProviderKind::Vgmdb, &search_url, cache)?;
    let search_res: VgmdbSearchResponse = serde_json::from_str(&raw)?;

    let mut out = Vec::new();
    for hit in search_res.results.albums.into_iter().take(2) {
        let link = hit.link.trim_start_matches('/');
        let detail_url = format!("{base}/{link}?format=json");
        let detail_raw = client.get_json_cached(ProviderKind::Vgmdb, &detail_url, cache)?;
        let detail: VgmdbAlbumDetail = serde_json::from_str(&detail_raw)?;
        out.push(convert_vgmdb_album(detail, cache)?);
    }

    Ok(out)
}

fn convert_vgmdb_album(detail: VgmdbAlbumDetail, cache: &MetadataCache) -> Result<AlbumMetadata> {
    let title = pick_localized(&detail.names)
        .or(detail.name)
        .unwrap_or_else(|| "Untitled Album".to_string());

    let mut circle: Option<String> = None;
    let mut circle_aliases = Vec::new();

    for org in &detail.organizations {
        let is_pub = org
            .role
            .as_deref()
            .map(|r| {
                let lower = r.to_ascii_lowercase();
                lower.contains("publisher")
                    || lower.contains("label")
                    || lower.contains("circle")
                    || lower.contains("manufacturer")
            })
            .unwrap_or(true);
        if is_pub {
            if let Some(primary) = pick_localized(&org.names) {
                if circle.is_none() {
                    circle = Some(primary.clone());
                }
                for val in org.names.values() {
                    let t = val.trim();
                    if !t.is_empty() && Some(t) != circle.as_deref() {
                        circle_aliases.push(t.to_string());
                    }
                }
            }
        }
    }

    let source_id = detail
        .link
        .clone()
        .unwrap_or_default()
        .trim_start_matches("album/")
        .to_string();

    if let Some(canon) = &circle {
        cache.register_circle_aliases(canon, &circle_aliases, "vgmdb", Some(&source_id))?;
    }

    let event_name = detail
        .release_events
        .first()
        .and_then(|ev| pick_localized(&ev.names).or_else(|| ev.name.clone()));

    let represented_work = detail
        .products
        .first()
        .and_then(|p| pick_localized(&p.names));

    let cover_url = detail
        .covers
        .first()
        .and_then(|c| c.full.clone().or_else(|| c.medium.clone()));

    let mut tracks = Vec::new();
    for (d_idx, disc) in detail.discs.into_iter().enumerate() {
        let disc_number = (d_idx + 1) as u32;
        for (t_idx, trk) in disc.tracks.into_iter().enumerate() {
            let track_number = (t_idx + 1) as u32;
            let track_title =
                pick_localized(&trk.names).unwrap_or_else(|| format!("Track {:02}", track_number));
            let duration_seconds = trk.track_length.as_deref().and_then(parse_mm_ss);
            let original = represented_work.as_ref().map(|work| OriginalTrackLineage {
                title: track_title.clone(),
                artist: None,
                source_work: Some(work.clone()),
                source_url: None,
                relation_type: Some("Game/Franchise".to_string()),
            });

            tracks.push(TrackMetadata {
                disc_number,
                track_number,
                title: track_title,
                artist: circle.clone(),
                duration_seconds,
                original,
            });
        }
    }

    let source_url = if source_id.is_empty() {
        None
    } else {
        Some(format!("https://vgmdb.net/album/{source_id}"))
    };

    Ok(AlbumMetadata {
        provider: ProviderKind::Vgmdb,
        source_id,
        source_url,
        title,
        circle: circle.clone(),
        circle_aliases,
        album_artist: circle,
        catalog_number: detail
            .catalog
            .filter(|c| !c.trim().is_empty() && c != "N/A"),
        event_name,
        release_date: detail.release_date.filter(|d| !d.trim().is_empty()),
        cover_url,
        tracks,
        confidence: 0.0,
    })
}

fn pick_localized(names: &HashMap<String, String>) -> Option<String> {
    for key in ["ja", "Japanese", "en", "English", "ja-latn", "Romaji"] {
        if let Some(v) = names.get(key) {
            let t = v.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    names
        .values()
        .map(|s| s.trim())
        .find(|s| !s.is_empty())
        .map(|s| s.to_string())
}

fn parse_mm_ss(s: &str) -> Option<u32> {
    let mut parts = s.trim().split(':');
    let mm: u32 = parts.next()?.parse().ok()?;
    let ss: u32 = parts.next()?.parse().ok()?;
    Some(mm * 60 + ss)
}
