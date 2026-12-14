//! Interactive catalog search, separate from automatic metadata resolution.

mod index;

use super::{normalize_circle_key, CatalogAlbumFilters, CatalogAlbumRow, MetadataCache};
use anyhow::{Context, Result};
use index::{compact_number, normalize};
use rusqlite::{params, Connection, Row};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;

// With detail=none each phrase must fit in a single trigram. MATCH
// can admit false positives, which evaluate() checks against the text.
fn trigrams(text: &str) -> Option<String> {
    let chars = text.chars().collect::<Vec<_>>();
    let mut tokens = String::new();
    for gram in chars.windows(3) {
        tokens.push('"');
        for &ch in gram {
            if ch == '"' {
                tokens.push('"');
            }
            tokens.push(ch);
        }
        tokens.push_str("\" ");
    }
    (!tokens.is_empty()).then_some(tokens)
}

// Keep number suffixes with their names. "Concert 1" must not find
// every concert album that happens to contain a "Track 1".
fn split_terms(raw: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for word in raw.split_whitespace() {
        if let Some(last) = words
            .last_mut()
            .filter(|_| word.chars().all(char::is_numeric))
        {
            last.push(' ');
            last.push_str(word);
        } else {
            words.push(word.to_owned());
        }
    }
    words
}

/// Field responsible for the best match in an album.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SearchField {
    Title,
    CatalogNumber,
    Circle,
    AlbumArtist,
    Event,
    Track,
    Artist,
    OriginalTitle,
    OriginalArtist,
    OriginalWork,
}

/// Original spelling and position of the best matching track.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchedTrack {
    pub disc_number: u32,
    pub track_number: u32,
    pub title: String,
}

/// Evidence displayed next to a catalog result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogSearchMatch {
    pub field: SearchField,
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<MatchedTrack>,
    pub track_count: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Number,
    Album,
    Track,
    Credit,
    Prefix,
    Contains,
    Alias,
}

impl SearchField {
    fn exact_rank(self) -> Rank {
        match self {
            Self::CatalogNumber => Rank::Number,
            Self::Title => Rank::Album,
            Self::Track | Self::OriginalTitle => Rank::Track,
            _ => Rank::Credit,
        }
    }

    fn column(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::CatalogNumber => "catalog_number",
            Self::Circle => "circle",
            Self::AlbumArtist => "album_artist",
            Self::Event => "event_name",
            Self::Track => "track_title",
            Self::Artist => "artist",
            Self::OriginalTitle => "original_title",
            Self::OriginalArtist => "original_artist",
            Self::OriginalWork => "original_work",
        }
    }
}

struct Term {
    text: String,
    number: String,
    alias: Option<String>,
}

impl Term {
    fn new(raw: &str) -> Self {
        let text = normalize(raw);
        let number = compact_number(&text);
        Self {
            text,
            number,
            alias: None,
        }
    }

    fn matches_circle(&self, circle: &str) -> bool {
        circle.contains(&self.text) || self.alias.as_deref() == Some(circle)
    }

    fn posting_query(&self) -> Option<String> {
        let mut alternatives = trigrams(&self.text)?;
        if !self.number.is_empty() && self.number != self.text {
            alternatives.push_str(" OR ");
            alternatives.push_str(&trigrams(&self.number)?);
        }
        Some(format!("({alternatives})"))
    }

    fn best(&self, fields: &[(SearchField, &str)]) -> Option<(Rank, SearchField)> {
        if self.text.is_empty() {
            return None;
        }
        fields
            .iter()
            .filter_map(|&(field, value)| {
                let rank = if field == SearchField::CatalogNumber
                    && !self.number.is_empty()
                    && value.split('/').any(|part| part == self.number)
                {
                    Rank::Number
                } else if value == self.text {
                    field.exact_rank()
                } else if value.starts_with(&self.text) {
                    Rank::Prefix
                } else if value.contains(&self.text)
                    || (field == SearchField::CatalogNumber
                        && !self.number.is_empty()
                        && value.contains(&self.number))
                {
                    Rank::Contains
                } else if field == SearchField::Circle && self.alias.as_deref() == Some(value) {
                    Rank::Alias
                } else {
                    return None;
                };
                Some((rank, field))
            })
            .min_by_key(|hit| hit.0)
    }
}

struct Query {
    phrase: Term,
    terms: Vec<Term>,
    circle: Term,
    artist: String,
}

#[derive(Clone, Copy)]
struct Hit {
    rank: Rank,
    field: SearchField,
    position: Option<(u32, u32)>,
    count: usize,
}

fn document_fields<const N: usize>(line: &str) -> Result<[&str; N]> {
    let mut values = line.split('\t');
    let mut fields = [""; N];
    for field in &mut fields {
        *field = values
            .next()
            .context("incomplete catalog search document")?;
    }
    Ok(fields)
}

impl Query {
    fn new(conn: &Connection, filters: CatalogAlbumFilters<'_>) -> Result<Self> {
        let raw = filters.keyword.unwrap_or_default().trim();
        let circle = filters.circle.unwrap_or_default();
        let words = split_terms(raw);
        let inputs = [raw, circle]
            .into_iter()
            .chain(words.iter().map(String::as_str));
        let mut terms: Vec<_> = inputs.clone().map(Term::new).collect();
        let keys: Vec<_> = inputs
            .zip(&terms)
            .map(|(input, term)| {
                let hiragana = normalize_circle_key(&term.text);
                let katakana = index::katakana(&hiragana);
                (normalize_circle_key(input), &term.text, hiragana, katakana)
            })
            .collect();
        // Automatic imports can assign a real circle to the publisher
        // of a compilation. Manual mappings remain explicit additions.
        let mut aliases = conn.prepare(
            "SELECT k.key, a.canonical_name
             FROM json_each(?1) AS k
             INNER JOIN circle_aliases AS a ON a.alias_norm IN (
                 json_extract(k.value, '$[0]'), json_extract(k.value, '$[2]'), json_extract(k.value, '$[3]')
             )
             WHERE a.source_provider = 'manual' OR NOT EXISTS (
                 SELECT 1 FROM catalog_search WHERE circle = json_extract(k.value, '$[1]')
             )
             ORDER BY a.source_provider = 'manual' DESC, a.alias_norm = json_extract(k.value, '$[0]') DESC",
        )?;
        let mut rows = aliases.query([serde_json::to_string(&keys)?])?;
        while let Some(row) = rows.next()? {
            let term = &mut terms[row.get::<_, usize>(0)?];
            let name = normalize(row.get_ref(1)?.as_str()?);
            if term.alias.is_none() && !name.is_empty() && name != term.text {
                term.alias = Some(name);
            }
        }
        Ok(Self {
            phrase: terms.remove(0),
            circle: terms.remove(0),
            terms,
            artist: normalize(filters.artist.unwrap_or_default()),
        })
    }

    fn posting_query(&self) -> Option<String> {
        let mut groups = Vec::new();
        if let Some(filter) = self.circle.posting_query() {
            groups.push(filter);
        }
        if let Some(artist) = trigrams(&self.artist) {
            groups.push(artist);
        }
        groups.extend(self.terms.iter().filter_map(Term::posting_query));
        (!groups.is_empty()).then(|| groups.join(" AND "))
    }

    fn evaluate(&self, body: &str) -> Result<Option<Hit>> {
        use SearchField::*;
        let mut lines = body.lines();
        let header = lines.next().context("missing search document header")?;
        let [title, circle, artist, number, event, compact] = document_fields(header)?;
        if !self.circle.matches_circle(circle) {
            return Ok(None);
        }
        let album = [
            (Title, title),
            (Circle, circle),
            (AlbumArtist, artist),
            (CatalogNumber, number),
            (Event, event),
            (CatalogNumber, compact),
        ];
        let full = self.phrase.best(&album);
        let mut remaining = Vec::new();
        let mut album_hit = full;
        if full.is_none() {
            for term in &self.terms {
                if let Some(hit) = term.best(&album) {
                    album_hit.get_or_insert((Rank::Contains, hit.1));
                } else {
                    remaining.push(term);
                }
            }
        }
        let needs_artist = !artist.contains(&self.artist);
        let needs_track = needs_artist || !remaining.is_empty();
        let mut best = None;
        if !needs_track {
            let (rank, field) = album_hit.unwrap_or_else(|| {
                let field = if self.artist.is_empty() {
                    Circle
                } else {
                    AlbumArtist
                };
                (Rank::Contains, field)
            });
            best = Some(Hit {
                rank,
                field,
                position: None,
                count: 0,
            });
            if self.phrase.text.is_empty() || rank <= Rank::Album {
                return Ok(best);
            }
        }

        let mut count = 0;
        for line in lines {
            let [name, singer, original, composer, work, disc, track] = document_fields(line)?;
            if needs_artist && !singer.contains(&self.artist) {
                continue;
            }
            let track_fields = [
                (Track, name),
                (Artist, singer),
                (OriginalTitle, original),
                (OriginalArtist, composer),
                (OriginalWork, work),
            ];
            let Some((rank, field)) = self.track_hit(&track_fields, &remaining, needs_artist)
            else {
                continue;
            };
            count += 1;
            if best.is_some_and(|hit| hit.rank <= rank) {
                continue;
            }
            best = Some(Hit {
                rank,
                field,
                position: Some((disc.parse()?, track.parse()?)),
                count: 0,
            });
        }
        if let Some(hit) = &mut best {
            if hit.position.is_some() {
                hit.count = count;
                // A track-only artist filter must not demote an exact
                // title or catalog number to a substring match.
                if let Some((rank, _)) = full {
                    hit.rank = hit.rank.min(rank);
                }
            }
        }
        Ok(best)
    }

    fn track_hit(
        &self,
        fields: &[(SearchField, &str)],
        remaining: &[&Term],
        needs_artist: bool,
    ) -> Option<(Rank, SearchField)> {
        if let Some(hit) = self.phrase.best(fields) {
            return Some(hit);
        }
        let mut field = needs_artist.then_some(SearchField::Artist);
        for term in remaining {
            let hit = term.best(fields)?;
            if field.is_none() || hit.1 == SearchField::Track {
                field = Some(hit.1);
            }
        }
        field.map(|field| (Rank::Contains, field))
    }
}

struct Candidate {
    id: i64,
    updated: i64,
    provider: String,
    album_id: String,
    hit: Hit,
}

fn candidates(conn: &Connection, provider: Option<&str>, query: &Query) -> Result<Vec<Candidate>> {
    // Short Japanese names often have no trigram. For those, scan the
    // compact documents using a necessary literal (including aliases).
    let term = query
        .terms
        .iter()
        .max_by_key(|term| term.text.len())
        .unwrap_or(&query.circle);
    let literal = if term.text.is_empty() {
        &query.artist
    } else {
        &term.text
    };
    let compact = (!term.number.is_empty() && term.number != *literal).then_some(&term.number);
    let posting_query = query.posting_query();
    let mut select = if posting_query.is_some() {
        conn.prepare(
            "SELECT id, provider, album_id, updated_at, body FROM catalog_search
             WHERE (?1 IS NULL OR provider = ?1) AND id IN (
                 SELECT rowid FROM catalog_search_fts(?2)
                 UNION ALL
                 SELECT id FROM catalog_search WHERE circle IN (SELECT value FROM json_each(?3))
             )",
        )?
    } else {
        conn.prepare(
            "SELECT id, provider, album_id, updated_at, body FROM catalog_search
             WHERE (?1 IS NULL OR provider = ?1)
               AND (instr(body, ?2) OR instr(body, ?3) OR circle IN (?4, ?5))",
        )?
    };
    let mut rows = if let Some(postings) = posting_query {
        // An exact alias target can be shorter than three characters.
        // Look it up separately instead of scanning every document.
        let aliases = [&query.circle, &query.phrase]
            .into_iter()
            .chain(query.terms.iter())
            .filter_map(|term| term.alias.as_deref())
            .collect::<Vec<_>>();
        select.query(params![
            provider,
            postings,
            serde_json::to_string(&aliases)?
        ])?
    } else {
        select.query(params![
            provider,
            literal,
            compact,
            term.alias,
            query.phrase.alias
        ])?
    };
    let mut results = Vec::new();
    while let Some(row) = rows.next()? {
        if let Some(hit) = query.evaluate(row.get_ref(4)?.as_str()?)? {
            results.push(Candidate {
                id: row.get(0)?,
                provider: row.get(1)?,
                album_id: row.get(2)?,
                updated: row.get(3)?,
                hit,
            });
        }
    }
    results.sort_unstable_by(|a, b| {
        let key = |item: &Candidate| (item.hit.rank, Reverse(item.updated));
        key(a)
            .cmp(&key(b))
            .then_with(|| b.album_id.cmp(&a.album_id))
            .then_with(|| a.provider.cmp(&b.provider))
    });
    Ok(results)
}

fn load_page(conn: &Connection, page: &[Candidate]) -> Result<Vec<CatalogAlbumRow>> {
    // Fetch original spellings for this page in one batch.
    let keys = page
        .iter()
        .map(|item| (item.id, item.hit.position))
        .collect::<Vec<_>>();
    let mut select = conn.prepare(
        "SELECT a.provider, a.album_id, a.title, a.circle, a.album_artist, a.catalog_number,
                a.event_name, a.release_date, a.cover_url, a.track_count, a.source_url,
                t.title AS track_title, t.artist, t.original_title, t.original_artist, t.original_work
         FROM json_each(?1) AS k
         INNER JOIN catalog_search AS s ON s.id = json_extract(k.value, '$[0]')
         INNER JOIN catalog_albums AS a USING (provider, album_id)
         LEFT JOIN catalog_tracks AS t ON t.provider = a.provider AND t.album_id = a.album_id
            AND t.disc_number = json_extract(k.value, '$[1][0]')
            AND t.track_number = json_extract(k.value, '$[1][1]')
         ORDER BY k.key",
    )?;
    let mut rows = select.query([serde_json::to_string(&keys)?])?;
    let mut results = Vec::with_capacity(page.len());
    for item in page {
        let row = rows.next()?.context("missing catalog search result")?;
        let mut album = album_row(row)?;
        let hit = item.hit;
        let track = if let Some((disc_number, track_number)) = hit.position {
            Some(MatchedTrack {
                disc_number,
                track_number,
                title: row.get("track_title")?,
            })
        } else {
            None
        };
        album.search_match = Some(CatalogSearchMatch {
            field: hit.field,
            value: row.get(hit.field.column())?,
            track,
            track_count: hit.count,
        });
        results.push(album);
    }
    Ok(results)
}

fn album_row(row: &Row<'_>) -> rusqlite::Result<CatalogAlbumRow> {
    Ok(CatalogAlbumRow {
        provider: row.get(0)?,
        album_id: row.get(1)?,
        title: row.get(2)?,
        circle: row.get(3)?,
        album_artist: row.get(4)?,
        catalog_number: row.get(5)?,
        event_name: row.get(6)?,
        release_date: row.get(7)?,
        cover_url: row.get(8)?,
        track_count: row.get(9)?,
        source_url: row.get(10)?,
        search_match: None,
    })
}

fn browse(
    conn: &Connection,
    provider: Option<&str>,
    limit: usize,
    offset: usize,
) -> Result<(u64, Vec<CatalogAlbumRow>)> {
    let total = conn.query_row(
        "SELECT count(*) FROM catalog_albums WHERE ?1 IS NULL OR provider = ?1",
        [provider],
        |row| row.get(0),
    )?;
    let mut select = conn.prepare(
        "SELECT provider, album_id, title, circle, album_artist, catalog_number, event_name,
                release_date, cover_url, track_count, source_url
         FROM catalog_albums WHERE ?1 IS NULL OR provider = ?1
         ORDER BY updated_at DESC, album_id DESC, provider LIMIT ?2 OFFSET ?3",
    )?;
    let rows = select.query_map(params![provider, limit, offset], album_row)?;
    Ok((total, rows.collect::<rusqlite::Result<_>>()?))
}

impl MetadataCache {
    /// Return a page of distinct albums, ranked before pagination.
    pub fn query_filtered_catalog_albums(
        &self,
        filters: CatalogAlbumFilters<'_>,
        limit: usize,
        offset: usize,
    ) -> Result<(u64, Vec<CatalogAlbumRow>)> {
        let provider = filters.provider.map(str::trim).filter(|s| !s.is_empty());
        let limit = limit.min(200);
        if [filters.keyword, filters.circle, filters.artist]
            .into_iter()
            .flatten()
            .all(|s| s.trim().is_empty())
        {
            let snapshot = self.conn.unchecked_transaction()?;
            return browse(&snapshot, provider, limit, offset);
        }
        let snapshot = index::snapshot(&self.conn)?;
        let query = Query::new(&snapshot, filters)?;
        let results = candidates(&snapshot, provider, &query)?;
        let total = results.len();
        let page = &results[offset.min(total)..offset.saturating_add(limit).min(total)];
        Ok((u64::try_from(total)?, load_page(&snapshot, page)?))
    }
}
