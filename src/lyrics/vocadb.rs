//! Convert a VocaDB-family song response into attributed versions.

use super::{language_tag, Kind, Record, MAX_RECORD_BYTES};
use crate::cache::MetadataCache;
use anyhow::{ensure, Context, Result};
use serde::Deserialize;

#[derive(Deserialize)]
struct Song {
    id: u64,
    // Missing fields usually mean the caller did not request Lyrics.
    lyrics: Vec<Version>,
}

#[derive(Deserialize, PartialEq)]
enum TranslationType {
    Original,
    Translation,
    Romanized,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Version {
    id: u64,
    culture_codes: Option<Vec<String>>,
    translation_type: TranslationType,
    source: Option<String>,
    url: Option<String>,
    value: Option<String>,
}

fn romanized_language(versions: &[Version]) -> String {
    // Older exports use a placeholder code for transliterations.
    // Infer the language only when the originals agree.
    let mut languages = versions
        .iter()
        .filter(|version| version.translation_type == TranslationType::Original)
        .flat_map(|version| version.culture_codes.iter().flatten())
        .filter_map(|code| code.split('-').next());
    if let Some(first) = languages.next() {
        if languages.all(|other| other.eq_ignore_ascii_case(first)) {
            return format!("{first}-Latn");
        }
    }
    "und-Latn".to_owned()
}

fn language(codes: Option<&[String]>, source: &mut String) -> Result<String> {
    match codes {
        None | Some([]) => Ok("und".to_owned()),
        Some([code]) => Ok(code.to_owned()),
        Some(codes) => {
            // One multilingual body must not become several separate
            // translations. Keep the precise codes with its attribution.
            for code in codes {
                language_tag(code)?;
            }
            source.push_str(&format!(" · {}", codes.join(", ")));
            Ok("mul".to_owned())
        }
    }
}

impl Version {
    fn into_record(self, provider: &str, song_id: &str, romanized: &str) -> Result<Option<Record>> {
        // Upstream may link to a lyric page without supplying text.
        let Some(body) = self.value.filter(|value| !value.trim().is_empty()) else {
            return Ok(None);
        };
        ensure!(
            u64::try_from(body.len())? <= MAX_RECORD_BYTES,
            "lyrics entry {} exceeds {MAX_RECORD_BYTES} bytes",
            self.id
        );
        ensure!(self.id > 0, "invalid lyrics ID");
        let mut source = format!("{provider} song {song_id} · lyrics {}", self.id);
        let codes = self.culture_codes.as_deref();
        let (kind, language) = match self.translation_type {
            TranslationType::Original => (Kind::Original, language(codes, &mut source)?),
            TranslationType::Translation => (Kind::Translation, language(codes, &mut source)?),
            TranslationType::Romanized => {
                source.push_str(" · Romanized");
                (Kind::Original, romanized.to_owned())
            }
        };
        for detail in [self.source, self.url].into_iter().flatten() {
            let detail = detail.trim();
            if !detail.is_empty() {
                source.push_str(" · ");
                source.push_str(detail);
            }
        }
        Ok(Some(Record {
            provider: provider.to_owned(),
            song_id: Some(song_id.to_owned()),
            album_id: None,
            disc_number: None,
            track_number: None,
            language,
            kind,
            source,
            body,
        }))
    }
}

/// Import one song's `fields=Lyrics` response and count changed versions
/// across all matching tracks. A mismatched ID or invalid version fails
/// the whole song. Empty lists may reflect restricted viewing permissions
/// and therefore never remove stored versions.
pub fn import_song_lyrics(
    cache: &MetadataCache,
    provider: &str,
    song_id: &str,
    raw: &str,
) -> Result<usize> {
    ensure!(
        matches!(provider, "touhoudb" | "vocadb" | "utaitedb"),
        "expected a VocaDB-family provider"
    );
    let song: Song =
        serde_json::from_str(raw).context("expected a song response with fields=Lyrics")?;
    ensure!(
        song.id > 0 && song.id.to_string() == song_id,
        "requested song {song_id} but received {}",
        song.id
    );
    let romanized = romanized_language(&song.lyrics);
    let tx = cache.conn.unchecked_transaction()?;
    let mut changed = 0;
    for version in song.lyrics {
        let id = version.id;
        if let Some(record) = version.into_record(provider, song_id, &romanized)? {
            changed += record
                .write(&tx)
                .with_context(|| format!("cannot import lyrics entry {id}"))?;
        }
    }
    tx.commit()?;
    Ok(changed)
}
