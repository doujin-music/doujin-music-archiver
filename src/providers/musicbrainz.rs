use crate::cache::MetadataCache;
use crate::models::{AlbumMetadata, OriginalTrackLineage, ProviderKind, TrackMetadata};
use crate::providers::{url_encode_component, ProviderClient, SearchQuery};
use anyhow::Result;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct MbSearchResponse {
    #[serde(default)]
    releases: Vec<MbReleaseSummary>,
}

#[derive(Debug, Deserialize)]
struct MbReleaseSummary {
    id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct MbReleaseDetail {
    id: String,
    title: String,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    artist_credit: Vec<MbArtistCredit>,
    #[serde(default)]
    label_info: Vec<MbLabelInfo>,
    #[serde(default)]
    cover_art_archive: Option<MbCoverArtArchive>,
    #[serde(default)]
    media: Vec<MbMedium>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct MbArtistCredit {
    name: Option<String>,
    #[serde(default)]
    joinphrase: String,
    artist: Option<MbArtist>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct MbArtist {
    name: String,
    #[serde(default)]
    sort_name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct MbLabelInfo {
    catalog_number: Option<String>,
    label: Option<MbLabel>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct MbLabel {
    id: Option<String>,
    name: String,
    #[serde(default)]
    sort_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MbCoverArtArchive {
    #[serde(default)]
    front: bool,
}

#[derive(Debug, Deserialize)]
struct MbMedium {
    #[serde(default)]
    position: Option<u32>,
    #[serde(default)]
    tracks: Vec<MbTrack>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct MbTrack {
    #[serde(default)]
    position: Option<u32>,
    title: String,
    #[serde(default)]
    length: Option<u64>,
    #[serde(default)]
    artist_credit: Vec<MbArtistCredit>,
    #[serde(default)]
    recording: Option<MbRecording>,
}

#[derive(Debug, Deserialize)]
struct MbRecording {
    #[serde(default)]
    relations: Vec<MbRelation>,
}

#[derive(Debug, Deserialize)]
struct MbRelation {
    #[serde(rename = "type", default)]
    rel_type: Option<String>,
    #[serde(default)]
    work: Option<MbWork>,
}

#[derive(Debug, Deserialize)]
struct MbWork {
    id: Option<String>,
    title: String,
    #[serde(default)]
    relations: Vec<MbWorkRelation>,
}

#[derive(Debug, Deserialize)]
struct MbWorkRelation {
    #[serde(rename = "type", default)]
    rel_type: Option<String>,
    #[serde(default)]
    direction: Option<String>,
    #[serde(default)]
    work: Option<MbParentWork>,
}

#[derive(Debug, Deserialize)]
struct MbParentWork {
    id: Option<String>,
    title: String,
}

pub fn search_musicbrainz(
    client: &mut ProviderClient,
    query: &SearchQuery,
    cache: &MetadataCache,
) -> Result<Vec<AlbumMetadata>> {
    let base = client
        .endpoints
        .musicbrainz_base
        .trim_end_matches('/')
        .to_string();

    let mut lucene_queries = Vec::new();
    if let Some(cat) = &query.catalog_number {
        if !cat.trim().is_empty() {
            lucene_queries.push(format!("catno:\"{}\"", cat.trim()));
        }
    }
    if !query.title.trim().is_empty() {
        if let Some(circle) = &query.circle {
            if !circle.trim().is_empty() {
                lucene_queries.push(format!(
                    "release:\"{}\" AND artist:\"{}\"",
                    query.title.trim(),
                    circle.trim()
                ));
            }
        }
        lucene_queries.push(format!("release:\"{}\"", query.title.trim()));
    }

    let mut release_ids = Vec::new();
    for lq in lucene_queries {
        let search_url = format!(
            "{base}/release/?query={}&limit=2&fmt=json",
            url_encode_component(&lq)
        );
        let raw = client.get_json_cached(ProviderKind::MusicBrainz, &search_url, cache)?;
        let parsed: MbSearchResponse = serde_json::from_str(&raw)?;
        for r in parsed.releases {
            if !release_ids.contains(&r.id) {
                release_ids.push(r.id);
            }
        }
        if !release_ids.is_empty() {
            break;
        }
    }

    let mut out = Vec::new();
    for mbid in release_ids.into_iter().take(2) {
        let detail_url = format!(
            concat!(
                "{}/release/{}",
                "?inc=recordings+artist-credits+labels+recording-level-rels",
                "+work-rels+work-level-rels&fmt=json",
            ),
            base, mbid
        );
        let raw = client.get_json_cached(ProviderKind::MusicBrainz, &detail_url, cache)?;
        let detail: MbReleaseDetail = serde_json::from_str(&raw)?;
        out.push(convert_mb_release(detail, cache)?);
    }

    Ok(out)
}

fn convert_mb_release(detail: MbReleaseDetail, cache: &MetadataCache) -> Result<AlbumMetadata> {
    let album_artist = join_artist_credits(&detail.artist_credit);

    let mut catalog_number = None;
    let mut circle = None;
    let mut circle_aliases = Vec::new();
    let mut label_id = None;

    for li in &detail.label_info {
        if catalog_number.is_none() {
            catalog_number = li.catalog_number.clone().filter(|s| !s.trim().is_empty());
        }
        if let Some(lbl) = &li.label {
            if circle.is_none() {
                circle = Some(lbl.name.clone());
                label_id = lbl.id.clone();
            } else {
                circle_aliases.push(lbl.name.clone());
            }
            if let Some(sn) = &lbl.sort_name {
                if sn != &lbl.name {
                    circle_aliases.push(sn.clone());
                }
            }
        }
    }

    if circle.is_none() {
        circle = album_artist.clone();
        for ac in &detail.artist_credit {
            if let Some(art) = &ac.artist {
                if let Some(sn) = &art.sort_name {
                    if sn != &art.name {
                        circle_aliases.push(sn.clone());
                    }
                }
            }
        }
    }

    if let Some(canon) = &circle {
        cache.register_circle_aliases(
            canon,
            &circle_aliases,
            "musicbrainz",
            label_id.as_deref(),
        )?;
    }

    let cover_url = detail.cover_art_archive.filter(|caa| caa.front).map(|_| {
        format!(
            "https://coverartarchive.org/release/{}/front-500",
            detail.id
        )
    });

    let mut tracks = Vec::new();
    for (m_idx, medium) in detail.media.into_iter().enumerate() {
        let disc_number = medium.position.unwrap_or((m_idx + 1) as u32);
        for (t_idx, trk) in medium.tracks.into_iter().enumerate() {
            let track_number = trk.position.unwrap_or((t_idx + 1) as u32);
            let artist = join_artist_credits(&trk.artist_credit).or_else(|| album_artist.clone());
            let duration_seconds = trk.length.map(|ms| (ms / 1000) as u32).filter(|&s| s > 0);
            let original = trk.recording.and_then(extract_mb_original_work);
            tracks.push(TrackMetadata {
                disc_number,
                track_number,
                title: trk.title,
                artist,
                duration_seconds,
                original,
            });
        }
    }

    Ok(AlbumMetadata {
        provider: ProviderKind::MusicBrainz,
        source_id: detail.id.clone(),
        source_url: Some(format!("https://musicbrainz.org/release/{}", detail.id)),
        title: detail.title,
        circle,
        circle_aliases,
        album_artist,
        catalog_number,
        event_name: None,
        release_date: detail.date.filter(|d| !d.is_empty()),
        cover_url,
        tracks,
        confidence: 0.0,
    })
}

fn join_artist_credits(credits: &[MbArtistCredit]) -> Option<String> {
    if credits.is_empty() {
        return None;
    }
    let mut out = String::new();
    for c in credits {
        if let Some(n) = c
            .name
            .as_deref()
            .or_else(|| c.artist.as_ref().map(|a| a.name.as_str()))
        {
            out.push_str(n);
            out.push_str(&c.joinphrase);
        }
    }
    let trimmed = out.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn extract_mb_original_work(rec: MbRecording) -> Option<OriginalTrackLineage> {
    for rel in rec.relations {
        let rec_rel_type = rel.rel_type;
        let Some(work) = rel.work else {
            continue;
        };
        for wrel in work.relations {
            let is_origin = wrel
                .rel_type
                .as_deref()
                .map(|t| matches!(t, "based on" | "arrangement" | "medley"))
                .unwrap_or(false)
                && wrel.direction.as_deref() != Some("backward");
            if is_origin {
                if let Some(parent) = wrel.work {
                    let url = parent
                        .id
                        .as_ref()
                        .map(|id| format!("https://musicbrainz.org/work/{id}"));
                    return Some(OriginalTrackLineage {
                        title: parent.title,
                        artist: None,
                        source_work: None,
                        source_url: url,
                        relation_type: wrel.rel_type,
                    });
                }
            }
        }
        if matches!(rec_rel_type.as_deref(), Some("arrangement" | "medley")) {
            let url = work
                .id
                .as_ref()
                .map(|id| format!("https://musicbrainz.org/work/{id}"));
            return Some(OriginalTrackLineage {
                title: work.title,
                artist: None,
                source_work: None,
                source_url: url,
                relation_type: rec_rel_type,
            });
        }
    }
    None
}
