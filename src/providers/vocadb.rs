use crate::cache::MetadataCache;
use crate::models::{AlbumMetadata, OriginalTrackLineage, ProviderKind, TrackMetadata};
use crate::providers::{url_encode_component, ProviderClient, SearchQuery};
use anyhow::Result;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct VocaAlbumListResponse {
    #[serde(default)]
    items: Vec<VocaAlbumContract>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaAlbumContract {
    id: u64,
    name: String,
    #[serde(default)]
    artist_string: Option<String>,
    #[serde(default)]
    catalog_number: Option<String>,
    #[serde(default)]
    release_event: Option<VocaReleaseEvent>,
    #[serde(default)]
    release_date: Option<VocaOptionalDate>,
    #[serde(default)]
    main_picture: Option<VocaPicture>,
    #[serde(default)]
    artists: Vec<VocaArtistForAlbum>,
    #[serde(default)]
    tracks: Vec<VocaTrackInAlbum>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaReleaseEvent {
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaOptionalDate {
    year: Option<u32>,
    month: Option<u32>,
    day: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaPicture {
    url_original: Option<String>,
    url_thumb: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaArtistForAlbum {
    #[serde(default)]
    categories: String,
    roles: Option<String>,
    effective_roles: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    artist: Option<VocaArtistInner>,
}

impl VocaArtistForAlbum {
    fn is_circle(&self) -> bool {
        match self.artist.as_ref().and_then(|a| a.artist_type.as_deref()) {
            Some("Circle") => return true,
            Some("Label") => return false,
            _ => {}
        }
        // The upstream category also groups publishers and distributors.
        let roles = self.effective_roles.as_deref().or(self.roles.as_deref());
        let roles = roles
            .filter(|r| *r != "Default")
            .unwrap_or(&self.categories);
        roles.split(',').any(|role| role.trim() == "Circle")
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaArtistInner {
    id: Option<u64>,
    name: String,
    #[serde(default)]
    additional_names: Option<String>,
    #[serde(default)]
    artist_type: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaTrackInAlbum {
    #[serde(default = "default_one")]
    disc_number: u32,
    track_number: u32,
    name: String,
    #[serde(default)]
    song: Option<VocaSongContract>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaSongContract {
    #[allow(dead_code)]
    id: u64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    default_name: Option<String>,
    #[serde(default)]
    artist_string: Option<String>,
    #[serde(default)]
    length_seconds: Option<u32>,
    #[serde(default)]
    song_type: Option<String>,
    #[serde(default)]
    original_version_id: Option<u64>,
    #[serde(default)]
    albums: Vec<VocaSongAlbumRef>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaSongAlbumRef {
    name: String,
    #[serde(default)]
    disc_type: Option<String>,
}

fn default_one() -> u32 {
    1
}

/// Query TouhouDB / VocaDB / UtaiteDB REST API for album metadata, circle alias sets,
/// and original song (`originalVersionId`) lineage.
pub fn search_vocadb_family(
    client: &mut ProviderClient,
    kind: ProviderKind,
    base_url: &str,
    query: &SearchQuery,
    cache: &MetadataCache,
) -> Result<Vec<AlbumMetadata>> {
    let base = base_url.trim_end_matches('/');
    let mut search_terms = Vec::new();
    if let Some(cat) = &query.catalog_number {
        if !cat.trim().is_empty() {
            search_terms.push(cat.trim().to_string());
        }
    }
    if !query.title.trim().is_empty() {
        search_terms.push(query.title.trim().to_string());
    }

    let mut results = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();

    for term in search_terms {
        let url = format!(
            concat!(
                "{}/api/albums?query={}&maxResults=5&nameMatchMode=Auto",
                "&fields=Artists,Tracks,Names,MainPicture,ReleaseEvent",
                "&songFields=AdditionalNames,Artists",
            ),
            base,
            url_encode_component(&term)
        );
        let raw = client.get_json_cached(kind, &url, cache)?;
        let parsed: VocaAlbumListResponse = serde_json::from_str(&raw)?;

        for item in parsed.items {
            if !seen_ids.insert(item.id) {
                continue;
            }
            let meta = convert_voca_album(client, kind, base, item, cache)?;
            results.push(meta);
        }

        if !results.is_empty() {
            break;
        }
    }

    Ok(results)
}

fn convert_voca_album(
    client: &mut ProviderClient,
    kind: ProviderKind,
    base: &str,
    album: VocaAlbumContract,
    cache: &MetadataCache,
) -> Result<AlbumMetadata> {
    let mut circle_name: Option<String> = None;
    let mut circle_aliases: Vec<String> = Vec::new();
    let mut circle_source_id: Option<String> = None;

    for a in &album.artists {
        if !a.is_circle() {
            continue;
        }
        if let Some(inner) = &a.artist {
            circle_name = Some(inner.name.clone());
            circle_source_id = inner.id.map(|v| v.to_string());
            if let Some(extra) = &inner.additional_names {
                circle_aliases.extend(
                    extra
                        .split(',')
                        .map(str::trim)
                        .filter(|part| !part.is_empty())
                        .map(str::to_owned),
                );
            }
        } else {
            circle_name = a.name.clone();
        }
        // Distinct contributors on the same album are not aliases.
        if circle_name.is_some() {
            break;
        }
    }

    if let Some(canon) = &circle_name {
        cache.register_circle_aliases(
            canon,
            &circle_aliases,
            kind.as_str(),
            circle_source_id.as_deref(),
        )?;
    }

    let release_date = album
        .release_date
        .and_then(|d| match (d.year, d.month, d.day) {
            (Some(y), Some(m), Some(day)) => Some(format!("{y:04}-{m:02}-{day:02}")),
            (Some(y), Some(m), None) => Some(format!("{y:04}-{m:02}")),
            (Some(y), None, None) => Some(format!("{y:04}")),
            _ => None,
        });

    let event_name = album
        .release_event
        .and_then(|e| e.name)
        .filter(|s| !s.is_empty());
    let cover_url = album
        .main_picture
        .and_then(|p| p.url_original.or(p.url_thumb))
        .filter(|s| !s.is_empty());

    let mut tracks = Vec::with_capacity(album.tracks.len());
    for trk in album.tracks {
        let mut artist = None;
        let mut duration_seconds = None;
        let mut original = None;

        if let Some(song) = trk.song {
            artist = song.artist_string.filter(|s| !s.is_empty());
            duration_seconds = song.length_seconds.filter(|&d| d > 0);
            if let Some(orig_id) = song.original_version_id.filter(|&id| id > 0) {
                if let Ok(orig_lineage) = fetch_original_song(
                    client,
                    kind,
                    base,
                    orig_id,
                    song.song_type.as_deref(),
                    cache,
                ) {
                    original = Some(orig_lineage);
                }
            }
        }

        tracks.push(TrackMetadata {
            disc_number: trk.disc_number.max(1),
            track_number: trk.track_number,
            title: trk.name,
            artist,
            duration_seconds,
            original,
        });
    }

    Ok(AlbumMetadata {
        provider: kind,
        source_id: album.id.to_string(),
        source_url: Some(format!("{base}/Al/{}", album.id)),
        title: album.name,
        circle: circle_name.clone(),
        circle_aliases,
        album_artist: album.artist_string.or(circle_name),
        catalog_number: album.catalog_number.filter(|s| !s.trim().is_empty()),
        event_name,
        release_date,
        cover_url,
        tracks,
        confidence: 0.0,
    })
}

fn fetch_original_song(
    client: &mut ProviderClient,
    kind: ProviderKind,
    base: &str,
    orig_id: u64,
    relation_type: Option<&str>,
    cache: &MetadataCache,
) -> Result<OriginalTrackLineage> {
    let url = format!("{base}/api/songs/{orig_id}?fields=Albums,Artists,Names");
    let raw = client.get_json_cached(kind, &url, cache)?;
    let song: VocaSongContract = serde_json::from_str(&raw)?;

    let title = song
        .default_name
        .or(song.name)
        .unwrap_or_else(|| format!("Song #{orig_id}"));

    let source_work = song
        .albums
        .iter()
        .find(|a| {
            a.disc_type
                .as_deref()
                .map(|dt| matches!(dt, "Album" | "OriginalAlbum" | "VideoGame" | "Game"))
                .unwrap_or(false)
        })
        .or_else(|| song.albums.first())
        .map(|a| a.name.clone());

    Ok(OriginalTrackLineage {
        title,
        artist: song.artist_string.filter(|s| !s.is_empty()),
        source_work,
        source_url: Some(format!("{base}/S/{orig_id}")),
        relation_type: relation_type.map(|s| s.to_string()),
    })
}
