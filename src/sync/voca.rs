//! Shared contracts for VocaDB-family pages, activity edits and replay.

use super::split_csv_names;
use crate::cache::{
    AlbumDetails, ArtistProfile, CatalogAlbumInput, CatalogSongInput, CatalogTrackInput,
    CreditInput, TrackDetails,
};
use crate::releases::{edition, media, ReleaseEvidence, SourceLink};
use anyhow::{ensure, Context};
use serde::Deserialize;

pub(crate) const ARTIST_FIELDS: &str = "AdditionalNames,MainPicture,Description";
pub(crate) const ALBUM_FIELDS: &str = concat!(
    "Artists,Tracks,Names,MainPicture,ReleaseEvent,Description,Discs,WebLinks,Identifiers",
    "&songFields=Artists,Names",
);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VocaArtistEntry {
    pub(crate) id: u64,
    pub(crate) name: String,
    pub(crate) additional_names: Option<String>,
    pub(crate) artist_type: Option<String>,
    main_picture: Option<VocaPicture>,
    description: Option<String>,
}

impl VocaArtistEntry {
    pub(crate) fn profile(&self, base: &str) -> ArtistProfile {
        ArtistProfile {
            artist_id: self.id.to_string(),
            name: self.name.clone(),
            artist_type: self.artist_type.clone(),
            image_url: self.main_picture.as_ref().and_then(VocaPicture::url),
            description: self.description.clone().and_then(nonblank),
            source_url: Some(format!("{base}/Ar/{}", self.id)),
        }
    }

    pub(crate) fn is_circle(&self) -> bool {
        self.artist_type.as_deref() == Some("Circle")
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VocaSongEntry {
    pub(crate) id: u64,
    pub(crate) song_type: Option<String>,
    name: Option<String>,
    default_name: Option<String>,
    artist_string: Option<String>,
    original_version_id: Option<u64>,
    length_seconds: Option<u32>,
    publish_date: Option<String>,
    version: Option<u32>,
    names: Option<Vec<LocalizedName>>,
    artists: Option<Vec<VocaCredit>>,
    albums: Option<Vec<VocaAlbumBrief>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaAlbumBrief {
    name: String,
    disc_type: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VocaAlbumEntry {
    pub(crate) id: u64,
    name: String,
    artist_string: Option<String>,
    catalog_number: Option<String>,
    barcode: Option<String>,
    identifiers: Option<Vec<AlbumIdentifier>>,
    web_links: Option<Vec<WebLink>>,
    deleted: Option<bool>,
    merged_to: Option<u64>,
    release_event: Option<VocaNamedObj>,
    release_date: Option<VocaOptDate>,
    main_picture: Option<VocaPicture>,
    version: Option<u32>,
    disc_type: Option<String>,
    description: Option<String>,
    discs: Option<Vec<VocaDisc>>,
    names: Option<Vec<LocalizedName>>,
    artists: Option<Vec<VocaCredit>>,
    tracks: Option<Vec<VocaTrack>>,
}

#[derive(Debug, Deserialize)]
struct VocaNamedObj {
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct VocaOptDate {
    year: Option<u32>,
    month: Option<u32>,
    day: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaDisc {
    disc_number: u32,
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AlbumIdentifier {
    value: String,
}

#[derive(Debug, Deserialize)]
struct WebLink {
    category: Option<String>,
    description: Option<String>,
    disabled: Option<bool>,
    url: String,
}

impl WebLink {
    fn into_link(self) -> Option<SourceLink> {
        if self.disabled == Some(true) || self.url.trim().is_empty() {
            return None;
        }
        // The "Official" category also includes stores and playlists.
        let description = self.description.unwrap_or_default();
        let official = self.category.as_deref() == Some("Official")
            && matches!(
                description.trim().to_ascii_lowercase().as_str(),
                "website"
                    | "official website"
                    | "official site"
                    | "album website"
                    | "special site"
                    | "特設サイト"
                    | "公式サイト"
            );
        Some(SourceLink {
            url: self.url,
            description,
            official,
        })
    }
}

impl VocaAlbumEntry {
    // Untitled placeholders and retired entries in list responses
    // still count towards the upstream page offset.
    pub(crate) fn is_release_placeholder(&self) -> bool {
        self.name.trim().is_empty() || self.retired()
    }

    /// Validate one item before marking a release-only request complete.
    pub(crate) fn into_release(mut self) -> anyhow::Result<(String, ReleaseEvidence)> {
        ensure!(
            !self.retired() && self.id > 0,
            "album {} is missing or merged",
            self.id
        );
        ensure!(
            !self.name.trim().is_empty(),
            "album {} has no title",
            self.id
        );
        ensure!(
            self.web_links.is_some(),
            "album {} omitted WebLinks",
            self.id
        );
        let release = self.take_release();
        Ok((self.name, release))
    }

    fn retired(&self) -> bool {
        self.deleted == Some(true) || self.merged_to.is_some_and(|id| id > 0)
    }

    fn take_release(&mut self) -> ReleaseEvidence {
        if self.retired() {
            return ReleaseEvidence::default();
        }
        let mut barcodes = self
            .barcode
            .take()
            .into_iter()
            .chain(
                self.identifiers
                    .take()
                    .into_iter()
                    .flatten()
                    .map(|entry| entry.value),
            )
            .filter_map(nonblank);
        // Several editions can share an album entry. Keep ambiguous
        // identifiers on the source album, not on a particular edition.
        let barcode = barcodes
            .next()
            .filter(|first| barcodes.all(|other| other == *first));
        let catalog_number = self
            .catalog_number
            .as_ref()
            .filter(|value| !value.trim().is_empty() && !value.contains(" / "))
            .cloned();
        let labels = self
            .discs
            .iter()
            .flatten()
            .filter_map(|disc| disc.name.as_deref());
        ReleaseEvidence {
            catalog_number,
            barcode,
            media_type: media::from_labels(labels),
            edition: edition(&self.name).map(str::to_owned),
            links: self
                .web_links
                .take()
                .into_iter()
                .flatten()
                .filter_map(WebLink::into_link)
                .collect(),
            ..Default::default()
        }
    }
}

/// Parse a requested album without changing its tracks or sync cursors.
/// A partial or redirected response must not complete the release job.
pub(crate) fn parse_album_release(
    raw: &str,
    expected_id: &str,
) -> anyhow::Result<(String, ReleaseEvidence)> {
    let album: VocaAlbumEntry = serde_json::from_str(raw).context("invalid album response")?;
    ensure!(
        album.id.to_string() == expected_id,
        "requested album {expected_id} returned unrelated album {}",
        album.id
    );
    album.into_release()
}

#[derive(Debug, Deserialize)]
struct LocalizedName {
    language: String,
    value: String,
}

fn localized(names: Option<&[LocalizedName]>, language: &str) -> Option<String> {
    names?
        .iter()
        .find(|name| name.language == language && !name.value.trim().is_empty())
        .map(|name| name.value.clone())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaPicture {
    url_original: Option<String>,
    url_thumb: Option<String>,
}

impl VocaPicture {
    fn url(&self) -> Option<String> {
        self.url_original
            .as_ref()
            .or(self.url_thumb.as_ref())
            .cloned()
            .and_then(nonblank)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaTrack {
    id: Option<u64>,
    disc_number: Option<u32>,
    track_number: u32,
    name: String,
    song: Option<VocaSongEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArtistRef {
    name: Option<String>,
    artist: Option<VocaArtistEntry>,
    categories: Option<String>,
    roles: Option<String>,
    effective_roles: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(try_from = "ArtistRef")]
struct VocaCredit {
    name: String,
    artist: Option<VocaArtistEntry>,
    raw_role: Option<String>,
    roles: Vec<String>,
}

fn nonblank(text: String) -> Option<String> {
    (!text.trim().is_empty()).then_some(text)
}

impl TryFrom<ArtistRef> for VocaCredit {
    type Error = &'static str;

    fn try_from(input: ArtistRef) -> Result<Self, Self::Error> {
        let artist = input.artist;
        let linked = artist.as_ref();
        let name = input
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| linked.map(|a| a.name.trim()).filter(|s| !s.is_empty()))
            .ok_or("artist credit requires a name")?;
        // Default is a category, never evidence that a producer composed
        // the song or that a depicted character performed it.
        let raw_role = input.roles.or_else(|| input.effective_roles.clone());
        let explicit = input.effective_roles.as_deref().or(raw_role.as_deref());
        let categories = input.categories.as_deref().filter(|s| !s.trim().is_empty());
        let kind = linked.and_then(|a| a.artist_type.as_deref());
        let roles = match explicit {
            Some("Default") | None => categories
                .or_else(|| kind.filter(|kind| matches!(*kind, "Circle" | "Label")))
                .unwrap_or("Artist"),
            Some(roles) => roles,
        };
        let mut normalized = Vec::new();
        for role in roles.split(',').map(str::trim) {
            let role = match role {
                "" => return Err("artist credit contains an empty role"),
                "Circle" if kind == Some("Label") => "label".to_owned(),
                "Mixer" => "mixing".to_owned(),
                "VoiceActor" => "voice_actor".to_owned(),
                "VoiceManipulator" => "voice_manipulator".to_owned(),
                "RecordingEngineer" => "recording_engineer".to_owned(),
                "VocalDataProvider" => "vocal_data_provider".to_owned(),
                _ => role.to_ascii_lowercase(),
            };
            if !normalized.contains(&role) {
                normalized.push(role);
            }
        }
        Ok(Self {
            name: name.to_owned(),
            artist,
            raw_role,
            roles: normalized,
        })
    }
}

impl VocaCredit {
    fn canonical_name(&self) -> &str {
        self.artist.as_ref().map_or(&self.name, |a| &a.name)
    }

    fn has_role(&self, role: &str) -> bool {
        self.roles.iter().any(|name| name == role)
    }
}

fn credits(base: &str, artists: Option<&[VocaCredit]>, source: &str) -> Option<Vec<CreditInput>> {
    let mut result = Vec::new();
    for credit in artists? {
        for role in &credit.roles {
            result.push(CreditInput {
                name: credit.name.clone(),
                artist: credit.artist.as_ref().map(|a| a.profile(base)),
                role: role.clone(),
                raw_role: credit.raw_role.clone(),
                source: source.to_owned(),
            });
        }
    }
    Some(result)
}

pub(crate) fn voca_song_details(base: &str, song: &VocaSongEntry) -> TrackDetails {
    let duration_seconds = song.length_seconds.filter(|&seconds| seconds > 0);
    TrackDetails {
        title: song.name.clone().or_else(|| song.default_name.clone()),
        title_cn: localized(song.names.as_deref(), "Chinese"),
        title_en: localized(song.names.as_deref(), "English"),
        song_id: Some(song.id.to_string()),
        source_url: Some(format!("{base}/S/{}", song.id)),
        version: song.version,
        artist: song.artist_string.clone().and_then(nonblank),
        track_type: song.song_type.clone(),
        duration_seconds,
        duration_source: duration_seconds.map(|_| "song.lengthSeconds".to_owned()),
        credits: credits(base, song.artists.as_deref(), "song.artists"),
        ..Default::default()
    }
}

pub(crate) fn convert_voca_song_entry(
    provider: &str,
    base: &str,
    song: VocaSongEntry,
) -> (CatalogSongInput, TrackDetails) {
    let details = voca_song_details(base, &song);
    let source_work = song.albums.as_deref().and_then(|albums| {
        albums
            .iter()
            .find(|album| {
                matches!(
                    album.disc_type.as_deref(),
                    Some("Album" | "OriginalAlbum" | "VideoGame" | "Game")
                )
            })
            .or_else(|| albums.first())
            .map(|album| album.name.clone())
    });
    let input = CatalogSongInput {
        provider: provider.to_string(),
        song_id: song.id.to_string(),
        title: song
            .default_name
            .or(song.name)
            .unwrap_or_else(|| format!("Song #{}", song.id)),
        artist: song.artist_string.and_then(nonblank),
        song_type: song.song_type,
        original_song_id: song
            .original_version_id
            .filter(|&id| id > 0)
            .map(|id| id.to_string()),
        source_work,
        length_seconds: details.duration_seconds,
        publish_date: song
            .publish_date
            .map(|date| date.chars().take(10).collect()),
        source_url: details.source_url.clone(),
    };
    (input, details)
}

fn convert_track(base: &str, track: VocaTrack) -> (CatalogTrackInput, TrackDetails) {
    let song = track.song.as_ref().filter(|song| song.id > 0);
    let original = song
        .and_then(|s| s.original_version_id)
        .filter(|&id| id > 0);
    let details = TrackDetails {
        title: Some(track.name.clone()),
        disc_number: track.disc_number.unwrap_or(1).max(1),
        track_number: track.track_number,
        source_track_id: track.id.filter(|&id| id > 0).map(|id| id.to_string()),
        ..song.map(|s| voca_song_details(base, s)).unwrap_or_default()
    };
    let input = CatalogTrackInput {
        disc_number: details.disc_number,
        track_number: details.track_number,
        title: track.name,
        artist: details.artist.clone(),
        duration_seconds: details.duration_seconds,
        song_id: details.song_id.clone(),
        original_song_id: original.map(|id| id.to_string()),
        original_title: None,
        original_artist: None,
        original_work: None,
        original_url: original.map(|id| format!("{base}/S/{id}")),
    };
    (input, details)
}

pub(crate) fn convert_voca_album_entry(
    provider: &str,
    base: &str,
    mut item: VocaAlbumEntry,
) -> (CatalogAlbumInput, AlbumDetails) {
    let release = item.take_release();
    let artists = item.artists.as_deref().unwrap_or_default();
    let primary = artists.iter().find(|credit| {
        credit.has_role("circle")
            || credit
                .artist
                .as_ref()
                .is_some_and(VocaArtistEntry::is_circle)
    });
    let circle = primary.map(|a| a.canonical_name().to_owned());
    // Two different circles on one album are not aliases.
    let aliases = primary
        .and_then(|credit| credit.artist.as_ref())
        .and_then(|artist| artist.additional_names.as_deref());
    let label = artists.iter().find(|a| {
        a.has_role("label")
            || a.artist.as_ref().and_then(|a| a.artist_type.as_deref()) == Some("Label")
    });
    let publisher = artists.iter().find(|a| a.has_role("publisher"));
    let (tracks, entries): (Vec<_>, Vec<_>) = item
        .tracks
        .unwrap_or_default()
        .into_iter()
        .map(|track| convert_track(base, track))
        .unzip();
    let disc_count = tracks
        .iter()
        .map(|track| track.disc_number)
        .chain(
            item.discs
                .into_iter()
                .flatten()
                .map(|disc| disc.disc_number),
        )
        .max()
        .filter(|&n| n > 0);
    let details = AlbumDetails {
        release,
        circle: circle.clone(),
        album_artist: item.artist_string.and_then(nonblank).or(circle),
        title_cn: localized(item.names.as_deref(), "Chinese"),
        title_en: localized(item.names.as_deref(), "English"),
        description: item.description.and_then(nonblank),
        album_type: item.disc_type,
        disc_count,
        label: label.map(|a| a.canonical_name().to_owned()),
        publisher: publisher.map(|a| a.canonical_name().to_owned()),
        version: item.version,
        credits: credits(base, item.artists.as_deref(), "album.artists"),
        tracks: entries,
        ..Default::default()
    };
    let release_date = item
        .release_date
        .and_then(|date| match (date.year, date.month, date.day) {
            (Some(y), Some(m), Some(d)) => Some(format!("{y:04}-{m:02}-{d:02}")),
            (Some(y), Some(m), None) => Some(format!("{y:04}-{m:02}")),
            (Some(y), None, None) => Some(format!("{y:04}")),
            _ => None,
        });
    let input = CatalogAlbumInput {
        provider: provider.to_string(),
        album_id: item.id.to_string(),
        title: item.name,
        circle: details.circle.clone(),
        circle_aliases: split_csv_names(aliases),
        album_artist: details.album_artist.clone(),
        catalog_number: item.catalog_number.and_then(nonblank),
        event_name: item
            .release_event
            .and_then(|event| event.name)
            .and_then(nonblank),
        release_date,
        cover_url: item.main_picture.as_ref().and_then(VocaPicture::url),
        source_url: Some(format!("{base}/Al/{}", item.id)),
        tracks,
    };
    (input, details)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn album_release_uses_explicit_disc_names_and_enabled_web_links() -> anyhow::Result<()> {
        let album = json!({
            "id":47, "name":"Record (初回限定盤)", "catalogNumber":"A-1234",
            "identifiers":[{"value":"4582290350318"}],
            "discs":[{"discNumber":1,"name":"CD","mediaType":"Audio"},
                     {"discNumber":2,"name":"DVD","mediaType":"Video"}],
            "webLinks":[
                {"category":"Official","description":"Website","url":"https://example.org"},
                {"category":"Official","description":"BOOTH","url":"https://shop.booth.pm/items/9"},
                {"disabled":true,"url":"https://shop.booth.pm/items/5"}
            ]
        });
        let (title, release) = parse_album_release(&album.to_string(), "47")?;
        assert_eq!(title, "Record (初回限定盤)");
        assert_eq!(release.catalog_number.as_deref(), Some("A-1234"));
        assert_eq!(release.barcode.as_deref(), Some("4582290350318"));
        assert_eq!(release.media_type.as_deref(), Some("CD+DVD"));
        assert_eq!(release.edition.as_deref(), Some("first"));
        assert_eq!(release.links.len(), 2);
        assert!(release.links[0].official);
        assert!(!release.links[1].official);
        assert_eq!(release.links[1].description, "BOOTH");
        Ok(())
    }

    #[test]
    fn release_only_import_rejects_wrong_retired_and_incomplete_entries() -> anyhow::Result<()> {
        for item in [
            json!({"id":2,"name":"Record","webLinks":[]}),
            json!({"id":1,"name":"Record","webLinks":[],"deleted":true}),
            json!({"id":1,"name":"Record","webLinks":[],"mergedTo":3}),
            json!({"id":1,"name":"Record","webLinks":null}),
            json!({"id":1,"name":"Record"}),
        ] {
            assert!(parse_album_release(&item.to_string(), "1").is_err());
        }
        let raw = json!({
            "id":1, "name":"Record", "webLinks":[], "catalogNumber":"A-1 / A-2",
            "discs":[{"discNumber":1,"mediaType":"Audio"}],
            "identifiers":[{"value":"4582290350318"},{"value":"0000000000123"}]
        });
        let (_, release) = parse_album_release(&raw.to_string(), "1")?;
        assert!(release.catalog_number.is_none());
        assert!(release.media_type.is_none());
        assert!(release.barcode.is_none());
        Ok(())
    }

    #[test]
    fn linked_organization_types_disambiguate_multi_role_credits() {
        let album = serde_json::from_value(json!({
            "id":1, "name":"Record", "artists":[
                {"artist":{"id":2,"name":"Label Inc","artistType":"Label"},
                 "roles":"Default","categories":"Circle"},
                {"name":"Alias","artist":{"id":3,"name":"Group","artistType":"Circle",
                 "additionalNames":"G, Group JP"},"roles":"Composer, Mixer","categories":"Circle"},
                {"name":"Second group","roles":"Default","categories":"Circle"}
            ],
            "tracks":[{"name":"One", "trackNumber":1}]
        }))
        .unwrap();
        let (input, details) = convert_voca_album_entry("vocadb", "https://vocadb.net", album);
        assert_eq!(input.circle.as_deref(), Some("Group"));
        assert_eq!(input.circle_aliases, ["G", "Group JP"]);
        assert_eq!(details.label.as_deref(), Some("Label Inc"));
        let credits = details.credits.unwrap();
        assert_eq!(credits[0].role, "label");
        assert_eq!(credits[1].role, "composer");
        assert_eq!(credits[1].name, "Alias");
        assert_eq!(credits[2].role, "mixing");
        assert_eq!(credits[2].raw_role.as_deref(), Some("Composer, Mixer"));
        assert!(details.tracks[0].credits.is_none());
    }

    #[test]
    fn omitted_or_null_credits_differ_from_empty_and_malformed_lists() {
        let parse = |row| {
            let song = serde_json::from_value(row).unwrap();
            voca_song_details("https://vocadb.net", &song).credits
        };
        assert!(parse(json!({"id":1})).is_none());
        assert!(parse(json!({"id":1,"artists":null})).is_none());
        assert!(parse(json!({"id":1,"artists":[]})).unwrap().is_empty());
        assert!(serde_json::from_value::<VocaSongEntry>(json!({
            "id":1, "artists":[{"roles":"Composer"}]
        }))
        .is_err());
        let credits = parse(json!({"id":1,"artists":[
            {"name":"ZUN","roles":"Default","categories":"Subject"}
        ]}))
        .unwrap();
        assert_eq!(credits[0].role, "subject");
        assert!(credits[0].artist.is_none());
    }
}
