use crate::cache::MetadataCache;
use crate::models::{AlbumMetadata, ProviderKind, TrackMetadata};
use crate::providers::{ProviderClient, SearchQuery};
use anyhow::Result;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Deserialize)]
struct BgmSearchResponse {
    #[serde(default)]
    data: Vec<BgmSubjectSummary>,
}

#[derive(Debug, Deserialize)]
struct BgmSubjectSummary {
    id: u64,
}

#[derive(Debug, Deserialize)]
struct BgmSubjectDetail {
    id: u64,
    name: String,
    #[serde(default)]
    name_cn: String,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    images: Option<BgmImages>,
    #[serde(default)]
    infobox: Vec<BgmInfoboxItem>,
}

#[derive(Debug, Deserialize)]
struct BgmImages {
    large: Option<String>,
    common: Option<String>,
}

#[derive(Debug, Deserialize)]
struct BgmInfoboxItem {
    key: String,
    value: Value,
}

#[derive(Debug, Deserialize)]
struct BgmEpisodesResponse {
    #[serde(default)]
    data: Vec<BgmEpisode>,
}

#[derive(Debug, Deserialize)]
struct BgmEpisode {
    #[serde(default)]
    ep: Option<f64>,
    #[serde(default)]
    sort: Option<f64>,
    #[serde(default)]
    disc: u32,
    name: String,
    #[serde(default)]
    duration_seconds: Option<u32>,
}

pub fn search_bangumi(
    client: &mut ProviderClient,
    query: &SearchQuery,
    cache: &MetadataCache,
) -> Result<Vec<AlbumMetadata>> {
    let base = client
        .endpoints
        .bangumi_base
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

    let search_url = format!("{base}/v0/search/subjects?limit=3");
    let payload = json!({
        "keyword": keyword,
        "filter": { "type": [3] }
    })
    .to_string();

    let raw = client.post_json_cached(ProviderKind::Bangumi, &search_url, &payload, cache)?;
    let search_res: BgmSearchResponse = serde_json::from_str(&raw)?;

    let mut out = Vec::new();
    for item in search_res.data.into_iter().take(2) {
        let subj_url = format!("{base}/v0/subjects/{}", item.id);
        let subj_raw = client.get_json_cached(ProviderKind::Bangumi, &subj_url, cache)?;
        let subj: BgmSubjectDetail = serde_json::from_str(&subj_raw)?;

        let ep_url = format!("{base}/v0/episodes?subject_id={}&limit=100", item.id);
        let ep_raw = client.get_json_cached(ProviderKind::Bangumi, &ep_url, cache)?;
        let eps: BgmEpisodesResponse = serde_json::from_str(&ep_raw)?;

        out.push(convert_bgm_subject(subj, eps.data, cache)?);
    }

    Ok(out)
}

fn convert_bgm_subject(
    subj: BgmSubjectDetail,
    episodes: Vec<BgmEpisode>,
    cache: &MetadataCache,
) -> Result<AlbumMetadata> {
    let mut circle: Option<String> = None;
    let mut album_artist: Option<String> = None;
    let mut catalog_number: Option<String> = None;
    let mut release_date = subj.date.filter(|d| !d.trim().is_empty());
    let mut circle_aliases = Vec::new();

    for item in &subj.infobox {
        let vals = extract_infobox_values(&item.value);
        if vals.is_empty() {
            continue;
        }
        match item.key.as_str() {
            "厂牌" | "サークル" | "社团" | "录音" => {
                if circle.is_none() {
                    circle = Some(vals[0].clone());
                }
                for extra in vals.iter().skip(1) {
                    circle_aliases.push(extra.clone());
                }
            }
            "艺术家" | "歌手" => {
                if album_artist.is_none() {
                    album_artist = Some(vals.join(" / "));
                }
            }
            "发售日期" if release_date.is_none() => {
                release_date = Some(vals[0].clone());
            }
            "品番" | "目录编号" | "Catalog" if catalog_number.is_none() => {
                catalog_number = Some(vals[0].clone());
            }
            _ => {}
        }
    }

    if let Some(canon) = &circle {
        cache.register_circle_aliases(
            canon,
            &circle_aliases,
            "bangumi",
            Some(&subj.id.to_string()),
        )?;
    }

    let cover_url = subj
        .images
        .and_then(|img| img.large.or(img.common))
        .filter(|u| !u.is_empty());

    let mut tracks = Vec::with_capacity(episodes.len());
    for (idx, ep) in episodes.into_iter().enumerate() {
        let track_no = ep
            .ep
            .or(ep.sort)
            .map(|n| n.round() as u32)
            .filter(|&n| n > 0)
            .unwrap_or((idx + 1) as u32);
        tracks.push(TrackMetadata {
            disc_number: ep.disc.max(1),
            track_number: track_no,
            title: if ep.name.trim().is_empty() {
                format!("Track {:02}", track_no)
            } else {
                ep.name
            },
            artist: album_artist.clone(),
            duration_seconds: ep.duration_seconds.filter(|&s| s > 0),
            original: None,
        });
    }

    let title = if !subj.name.trim().is_empty() {
        subj.name
    } else {
        subj.name_cn
    };

    Ok(AlbumMetadata {
        provider: ProviderKind::Bangumi,
        source_id: subj.id.to_string(),
        source_url: Some(format!("https://bgm.tv/subject/{}", subj.id)),
        title,
        circle: circle.clone(),
        circle_aliases,
        album_artist: album_artist.or(circle),
        catalog_number,
        event_name: None,
        release_date,
        cover_url,
        tracks,
        confidence: 0.0,
    })
}

fn extract_infobox_values(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Vec::new()
            } else {
                vec![trimmed.to_string()]
            }
        }
        Value::Array(arr) => {
            let mut out = Vec::new();
            for elem in arr {
                if let Some(s) = elem.get("v").and_then(|x| x.as_str()) {
                    let t = s.trim();
                    if !t.is_empty() {
                        out.push(t.to_string());
                    }
                } else if let Some(s) = elem.as_str() {
                    let t = s.trim();
                    if !t.is_empty() {
                        out.push(t.to_string());
                    }
                }
            }
            out
        }
        _ => Vec::new(),
    }
}
