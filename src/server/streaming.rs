//! On-demand catalog lookups. No audio, account credentials or file paths.
use crate::cache::normalize_circle_key;
use crate::providers::DEFAULT_USER_AGENT;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::thread;
use std::time::Duration;

const SEARCH_TIMEOUT: Duration = Duration::from_secs(8);
const RESULT_LIMIT: &str = "25";
const MAX_FIELD_CHARS: usize = 512;

pub(super) struct Search<'a> {
    album: &'a str,
    title: Option<&'a str>,
    artist: Option<&'a str>,
    circle: Option<&'a str>,
}

#[derive(Serialize)]
pub(super) struct PlatformResult {
    platform: &'static str,
    #[serde(flatten)]
    result: Outcome,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Outcome {
    Matched(Listing),
    NotFound,
    Failed,
}

#[derive(Serialize)]
struct Listing {
    title: String,
    artist: String,
    album: String,
    url: String,
}

impl<'a> Search<'a> {
    /// Only accept short metadata fields, never a caller-provided endpoint.
    pub(super) fn from_query(query: &'a HashMap<String, String>) -> Result<Self, &'static str> {
        let field = |name: &str| query.get(name).map(|s| s.trim()).filter(|s| !s.is_empty());
        let search = Self {
            album: field("album").ok_or("请提供专辑名称")?,
            title: field("title"),
            artist: field("artist"),
            circle: field("circle"),
        };
        for value in [
            Some(search.album),
            search.title,
            search.artist,
            search.circle,
        ]
        .into_iter()
        .flatten()
        {
            if value.chars().count() > MAX_FIELD_CHARS {
                return Err("流媒体查询字段过长");
            }
        }
        Ok(search)
    }

    /// Query both catalogs concurrently and preserve partial results.
    pub(super) fn lookup(&self) -> reqwest::Result<[PlatformResult; 2]> {
        let client = Client::builder()
            .timeout(SEARCH_TIMEOUT)
            .user_agent(DEFAULT_USER_AGENT)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let term = self.term();
        Ok(thread::scope(|scope| {
            let apple = scope.spawn(|| self.apple(&client, &term));
            let deezer = self.deezer(&client, &term);
            [
                PlatformResult {
                    platform: "Apple Music 日本区",
                    result: match apple.join() {
                        Ok(result) => self.select(result),
                        Err(_) => Outcome::Failed,
                    },
                },
                PlatformResult {
                    platform: "Deezer",
                    result: self.select(deezer),
                },
            ]
        }))
    }

    fn term(&self) -> String {
        // Stores often credit the circle instead of each arranger and vocalist.
        let name = self.title.map_or(self.album, without_feature);
        match self.circle.or(self.artist) {
            Some(credit) => format!("{name} {credit}"),
            None => name.to_owned(),
        }
    }

    fn select(&self, listings: reqwest::Result<Vec<Listing>>) -> Outcome {
        let Ok(listings) = listings else {
            return Outcome::Failed;
        };
        let name = normalize_circle_key(self.title.unwrap_or(self.album));
        let album = normalize_circle_key(self.album);
        let credits = [self.circle, self.artist]
            .into_iter()
            .flatten()
            .map(normalize_circle_key)
            .filter(|credit| !credit.is_empty() && credit != "variousartists")
            .collect::<Vec<_>>();
        let mut best = None;
        for item in listings {
            let exact_title = normalize_circle_key(&item.title) == name;
            let exact_album = normalize_circle_key(&item.album) == album;
            // Digital releases sometimes append an album subtitle.
            let album_name = item.album.split_once(" (").map(|(title, _)| title);
            let same_album =
                exact_album || album_name.is_some_and(|title| normalize_circle_key(title) == album);
            let same_credit = credits.contains(&normalize_circle_key(&item.artist));
            // Same-name works are common. Require a second identifying field.
            if !same_credit && !(self.title.is_some() && same_album && credits.is_empty()) {
                continue;
            }
            let title_matches = if self.title.is_some() {
                exact_title || normalize_circle_key(without_feature(&item.title)) == name
            } else {
                same_album
            };
            if name.is_empty() || !title_matches {
                continue;
            }
            let rank = (exact_album, same_album, exact_title);
            if best.as_ref().is_some_and(|(score, _)| rank <= *score) {
                continue;
            }
            best = Some((rank, item));
        }
        best.map_or(Outcome::NotFound, |(_, item)| Outcome::Matched(item))
    }

    fn apple(&self, client: &Client, term: &str) -> reqwest::Result<Vec<Listing>> {
        let entity = if self.title.is_some() {
            "song"
        } else {
            "album"
        };
        let response: AppleResponse = client
            .get("https://itunes.apple.com/search")
            .query(&[
                ("term", term),
                ("country", "JP"),
                ("entity", entity),
                ("limit", RESULT_LIMIT),
            ])
            .send()?
            .error_for_status()?
            .json()?;
        Ok(response
            .results
            .into_iter()
            .filter_map(|row| row.listing(self))
            .collect())
    }

    fn deezer(&self, client: &Client, term: &str) -> reqwest::Result<Vec<Listing>> {
        let kind = if self.title.is_some() {
            "track"
        } else {
            "album"
        };
        let response: DeezerResponse = client
            .get(format!("https://api.deezer.com/search/{kind}"))
            .query(&[("q", term), ("limit", RESULT_LIMIT)])
            .send()?
            .error_for_status()?
            .json()?;
        Ok(response
            .data
            .into_iter()
            .filter_map(|row| row.listing(kind))
            .collect())
    }
}

fn without_feature(title: &str) -> &str {
    // Keep version qualifiers such as "(Remix)" and "(Live)" intact.
    let lower = title.to_ascii_lowercase();
    let Some(index) = lower.find("feat.") else {
        return title;
    };
    let prefix = &title[..index];
    if prefix.ends_with(" (")
        && title.ends_with(')')
        && !title[index..title.len() - 1].contains(')')
    {
        return prefix.trim_end_matches(" (");
    }
    let suffix = &lower[index..];
    if prefix.ends_with(' ')
        && !suffix.contains(['(', '['])
        && !suffix.contains(" - ")
        && !suffix.ends_with(" remix")
    {
        return prefix.trim_end();
    }
    title
}

#[derive(Deserialize)]
struct AppleResponse {
    results: Vec<AppleRow>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppleRow {
    artist_name: String,
    collection_name: Option<String>,
    collection_id: Option<u64>,
    track_id: Option<u64>,
    track_name: Option<String>,
    is_streamable: Option<bool>,
}

impl AppleRow {
    fn listing(self, search: &Search<'_>) -> Option<Listing> {
        let album = self.collection_name?;
        let mut url = format!("https://music.apple.com/jp/album/{}", self.collection_id?);
        let title = if search.title.is_some() {
            if self.is_streamable != Some(true) {
                return None;
            }
            url.push_str(&format!("?i={}", self.track_id?));
            self.track_name?
        } else {
            album.clone()
        };
        Some(Listing {
            title,
            artist: self.artist_name,
            album,
            url,
        })
    }
}

#[derive(Deserialize)]
struct DeezerResponse {
    data: Vec<DeezerRow>,
}

#[derive(Deserialize)]
struct DeezerArtist {
    name: String,
}

#[derive(Deserialize)]
struct DeezerAlbum {
    title: String,
}

#[derive(Deserialize)]
struct DeezerRow {
    id: u64,
    title: String,
    artist: DeezerArtist,
    album: Option<DeezerAlbum>,
    readable: Option<bool>,
}

impl DeezerRow {
    fn listing(self, kind: &str) -> Option<Listing> {
        let album = if kind == "track" {
            if self.readable != Some(true) {
                return None;
            }
            self.album?.title
        } else {
            self.title.clone()
        };
        Some(Listing {
            title: self.title,
            artist: self.artist.name,
            album,
            url: format!("https://www.deezer.com/{kind}/{}", self.id),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn track_search() -> Search<'static> {
        Search {
            album: "風の庭",
            title: Some("Ｂｌｕｅ"),
            artist: Some("Yuki feat. Rei"),
            circle: Some("Spring Records"),
        }
    }

    #[test]
    fn prefers_album_with_digital_subtitle_over_another_release() {
        let request = track_search();
        let rows: AppleResponse = serde_json::from_value(json!({
            "results": [
                {
                    "artistName":"Spring Records", "trackName":"Blue",
                    "collectionName":"Anniversary", "collectionId":1,
                    "trackId":2, "isStreamable":true
                },
                {
                    "artistName":"Spring Records", "trackName":"Blue (feat. Rei)",
                    "collectionName":"風の庭 (Selection)", "collectionId":3,
                    "trackId":4, "isStreamable":true
                }
            ]
        }))
        .unwrap();
        let listings = rows
            .results
            .into_iter()
            .filter_map(|row| row.listing(&request))
            .collect();
        let Outcome::Matched(item) = request.select(Ok(listings)) else {
            panic!("expected the original release");
        };
        assert_eq!(item.url, "https://music.apple.com/jp/album/3?i=4");
    }

    #[test]
    fn rejects_other_versions_and_unrelated_artists() {
        let request = track_search();
        for (title, artist) in [
            ("Blue (Live)", "Spring Records"),
            ("Blue feat. Rei (Remix)", "Spring Records"),
            ("Blue feat. Rei - Live", "Spring Records"),
            ("Blue (feat. Rei) (Instrumental)", "Spring Records"),
            ("Blue", "A different circle"),
        ] {
            let item = Listing {
                title: title.into(),
                artist: artist.into(),
                album: request.album.into(),
                url: "https://www.deezer.com/track/7".into(),
            };
            assert!(
                matches!(request.select(Ok(vec![item])), Outcome::NotFound),
                "{title}"
            );
        }
    }

    #[test]
    fn requires_explicit_streamability_for_tracks_but_not_album_links() {
        let request = track_search();
        let album = Search {
            title: None,
            ..track_search()
        };
        let apple: AppleRow = serde_json::from_value(json!({
            "artistName":"Spring Records", "trackName":"Blue", "collectionName":"風の庭",
            "collectionId":1, "trackId":2, "isStreamable":false
        }))
        .unwrap();
        assert!(apple.listing(&request).is_none());
        let deezer: DeezerRow = serde_json::from_value(json!({
            "artist":{"name":"Spring Records"}, "title":"Blue",
            "album":{"title":"風の庭"}, "id":7
        }))
        .unwrap();
        assert!(deezer.listing("track").is_none());
        let row: DeezerRow = serde_json::from_value(json!({
            "artist":{"name":"Spring Records"}, "title":"風の庭", "id":8
        }))
        .unwrap();
        let item = row.listing("album").unwrap();
        assert_eq!(item.url, "https://www.deezer.com/album/8");
        assert!(matches!(album.select(Ok(vec![item])), Outcome::Matched(_)));
    }

    #[test]
    fn platform_errors_are_distinct_from_empty_results() {
        let error = Client::new().get("invalid URL").build().unwrap_err();
        let request = track_search();
        assert!(matches!(request.select(Err(error)), Outcome::Failed));
        assert!(matches!(request.select(Ok(vec![])), Outcome::NotFound));
        assert!(serde_json::from_str::<DeezerResponse>(r#"{"error":{"code":4}}"#).is_err());
    }

    #[test]
    fn blank_or_oversized_metadata_cannot_start_a_lookup() {
        let mut query = HashMap::from([("album".to_owned(), " ".to_owned())]);
        assert!(Search::from_query(&query).is_err());
        query.insert("album".to_owned(), "曲".repeat(MAX_FIELD_CHARS));
        assert!(Search::from_query(&query).is_ok());
        query.insert("artist".to_owned(), "音".repeat(MAX_FIELD_CHARS + 1));
        assert!(Search::from_query(&query).is_err());
    }
}
