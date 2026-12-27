//! Interactive catalog search, separate from automatic metadata resolution.

mod fuzzy;
mod han;
mod index;

use super::{
    normalize_circle_key, AlbumPageRequest, AlbumSort, CatalogAlbumFilters, CatalogAlbumRow,
    MetadataCache,
};
use anyhow::{Context, Result};
use index::{compact_number, normalize};
use rusqlite::{params, Connection, Row};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::str::Split;

// With detail=none each phrase must fit in a single trigram. MATCH
// can admit false positives, which evaluate() checks against the text.
fn trigrams(text: &str) -> Option<String> {
    let chars = text.chars().collect::<Vec<_>>();
    let mut tokens = String::new();
    let mut anchor = None;
    let mut smallest = usize::MAX;
    for gram in chars.windows(3) {
        let count = han::expansion_count(gram);
        if count > 1 {
            if count < smallest {
                smallest = count;
                anchor = Some(gram);
            }
            continue;
        }
        tokens.push('"');
        for &ch in gram {
            if ch == '"' {
                tokens.push('"');
            }
            tokens.push(ch);
        }
        tokens.push_str("\" ");
    }
    // Keep all literal postings and one selective group of variants.
    // The field-level comparison below still checks every character.
    if let Some(gram) = anchor {
        let alternatives = han::spellings(gram)
            .into_iter()
            .map(|s| format!("\"{}\"", s.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" OR ");
        if !tokens.is_empty() {
            tokens.push_str("AND ");
        }
        tokens.push_str(&format!("({alternatives})"));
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
    /// True only for the fallback after ordinary and variant matches miss.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub approximate: bool,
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
    Approximate,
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

// Preserve the public search field names while retrieving the exact
// spelling that matched, including credits without a linked artist.
#[derive(Clone, Copy)]
enum IndexedField {
    Base(SearchField),
    AlbumCn,
    AlbumEn,
    TrackCn,
    TrackEn,
    AlbumCredit(u32),
    TrackCredit(u32),
}

impl IndexedField {
    fn result(self) -> (SearchField, &'static str) {
        match self {
            Self::Base(field) => (field, field.column()),
            Self::AlbumCn => (SearchField::Title, "title_cn"),
            Self::AlbumEn => (SearchField::Title, "title_en"),
            Self::TrackCn => (SearchField::Track, "track_cn"),
            Self::TrackEn => (SearchField::Track, "track_en"),
            Self::AlbumCredit(_) => (SearchField::AlbumArtist, "album_credit"),
            Self::TrackCredit(_) => (SearchField::Artist, "track_credit"),
        }
    }

    fn credit_order(self) -> Option<u32> {
        match self {
            Self::AlbumCredit(order) | Self::TrackCredit(order) => Some(order),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct Term {
    text: String,
    number: String,
    alias: Option<String>,
    near: Option<fuzzy::Pattern>,
}

impl Term {
    fn new(raw: &str) -> Self {
        let text = normalize(raw);
        let number = compact_number(&text);
        Self {
            text,
            number,
            alias: None,
            near: None,
        }
    }

    fn matches(&self, value: &str) -> bool {
        value.contains(&self.text)
            || self
                .near
                .as_ref()
                .is_some_and(|pattern| pattern.matches(value))
    }

    fn matches_circle(&self, circle: &str) -> bool {
        self.matches(circle) || self.alias.as_deref() == Some(circle)
    }

    fn posting_query(&self) -> Option<String> {
        if let Some(pattern) = &self.near {
            return pattern.postings();
        }
        let mut alternatives = trigrams(&self.text)?;
        if !self.number.is_empty() && self.number != self.text {
            alternatives.push_str(" OR ");
            alternatives.push_str(&trigrams(&self.number)?);
        }
        Some(format!("({alternatives})"))
    }

    fn best(&self, fields: &[(IndexedField, &str)]) -> Option<(Rank, IndexedField)> {
        if self.text.is_empty() {
            return None;
        }
        fields
            .iter()
            .filter_map(|&(source, value)| {
                let (field, _) = source.result();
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
                } else if field != SearchField::CatalogNumber
                    && self
                        .near
                        .as_ref()
                        .is_some_and(|pattern| pattern.matches(value))
                {
                    Rank::Approximate
                } else {
                    return None;
                };
                Some((rank, source))
            })
            .min_by_key(|hit| hit.0)
    }
}

#[derive(Clone)]
struct Query {
    phrase: Term,
    terms: Vec<Term>,
    circle: Term,
    artist: Term,
    role: String,
}

#[derive(Clone, Copy)]
struct Hit {
    rank: Rank,
    field: IndexedField,
    position: Option<(u32, u32)>,
    count: usize,
}

fn document_fields<'a, const N: usize>(values: &mut Split<'a, char>) -> Result<[&'a str; N]> {
    let mut fields = [""; N];
    for field in &mut fields {
        *field = values
            .next()
            .context("incomplete catalog search document")?;
    }
    Ok(fields)
}

impl Query {
    fn folded(&self) -> Option<Self> {
        if ![&self.phrase, &self.circle, &self.artist]
            .into_iter()
            .chain(&self.terms)
            .any(|term| han::has_variants(&term.text))
        {
            return None;
        }
        let mut query = self.clone();
        for term in [&mut query.phrase, &mut query.circle, &mut query.artist]
            .into_iter()
            .chain(&mut query.terms)
        {
            term.text = han::fold(&term.text);
            term.number = compact_number(&term.text);
            term.alias = term.alias.as_deref().map(han::fold);
        }
        Some(query)
    }

    fn approximate(&self) -> Option<Self> {
        let mut query = self.folded().unwrap_or_else(|| self.clone());
        for term in [&mut query.circle, &mut query.artist]
            .into_iter()
            .chain(&mut query.terms)
        {
            term.near = fuzzy::Pattern::new(&term.text);
        }
        if query.terms.len() == 1 {
            query.phrase.near.clone_from(&query.terms[0].near);
        }
        query.anchor()?;
        Some(query)
    }

    fn anchor(&self) -> Option<&fuzzy::Pattern> {
        [&self.circle, &self.artist]
            .into_iter()
            .chain(&self.terms)
            .filter_map(|term| term.near.as_ref())
            .max_by_key(|pattern| pattern.len())
    }

    fn new(
        conn: &Connection,
        filters: CatalogAlbumFilters<'_>,
        role: Option<&str>,
    ) -> Result<Self> {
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
            artist: Term::new(filters.artist.unwrap_or_default()),
            role: normalize(role.unwrap_or_default()),
        })
    }

    fn posting_query(&self) -> Option<String> {
        let mut groups = Vec::new();
        if let Some(filter) = self.circle.posting_query() {
            groups.push(filter);
        }
        if let Some(artist) = self.artist.posting_query() {
            groups.push(artist);
        }
        if let Some(role) = trigrams(&self.role) {
            groups.push(role);
        }
        groups.extend(self.terms.iter().filter_map(Term::posting_query));
        (!groups.is_empty()).then(|| groups.join(" AND "))
    }

    // A role and name must match one credit. The unstructured artist
    // string remains eligible only when no role is requested.
    fn match_artist<'a>(
        &self,
        fields: &mut Vec<(IndexedField, &'a str)>,
        mut credits: Split<'a, char>,
        artist: (SearchField, &str),
        credit_field: fn(u32) -> IndexedField,
    ) -> Result<Option<IndexedField>> {
        let mut matched = (self.role.is_empty() && self.artist.matches(artist.1))
            .then_some(IndexedField::Base(artist.0));
        while let Some(order) = credits.next() {
            let [role, name] = document_fields(&mut credits)?;
            let field = credit_field(order.parse()?);
            fields.push((field, name));
            if (self.role.is_empty() || role == self.role) && self.artist.matches(name) {
                matched.get_or_insert(field);
            }
        }
        Ok(matched)
    }

    fn evaluate(&self, body: &str) -> Result<Option<Hit>> {
        use IndexedField::*;
        use SearchField::*;
        let mut lines = body.lines();
        let mut header = lines
            .next()
            .context("missing search document header")?
            .split('\t');
        let [title, circle, artist, number, event, cn, en, compact] = document_fields(&mut header)?;
        if !self.circle.matches_circle(circle) {
            return Ok(None);
        }
        let mut fields = vec![
            (Base(Title), title),
            (Base(Circle), circle),
            (Base(AlbumArtist), artist),
            (Base(CatalogNumber), number),
            (Base(Event), event),
            (Base(CatalogNumber), compact),
            (AlbumCn, cn),
            (AlbumEn, en),
        ];
        let album_artist =
            self.match_artist(&mut fields, header, (AlbumArtist, artist), AlbumCredit)?;
        let full = self.phrase.best(&fields);
        let mut remaining = Vec::new();
        let mut album_hit = full;
        if full.is_none() {
            for term in &self.terms {
                if let Some(hit) = term.best(&fields) {
                    album_hit.get_or_insert((Rank::Contains, hit.1));
                } else {
                    remaining.push(term);
                }
            }
        }
        let mut best = None;
        if let Some(matched) = album_artist.filter(|_| remaining.is_empty()) {
            let reason = if self.artist.text.is_empty() && self.role.is_empty() {
                Base(Circle)
            } else {
                matched
            };
            let (rank, field) = album_hit.unwrap_or((Rank::Contains, reason));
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
            let mut values = line.split('\t');
            let [name, singer, original, composer, work, cn, en, disc, track] =
                document_fields(&mut values)?;
            fields.clear();
            fields.extend([
                (Base(Track), name),
                (Base(Artist), singer),
                (Base(OriginalTitle), original),
                (Base(OriginalArtist), composer),
                (Base(OriginalWork), work),
                (TrackCn, cn),
                (TrackEn, en),
            ]);
            let credit = self.match_artist(&mut fields, values, (Artist, singer), TrackCredit)?;
            if album_artist.is_none() && credit.is_none() {
                continue;
            }
            let Some((rank, field)) = self.track_hit(
                &fields,
                &remaining,
                credit.filter(|_| album_artist.is_none()),
            ) else {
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
        fields: &[(IndexedField, &str)],
        remaining: &[&Term],
        mut field: Option<IndexedField>,
    ) -> Option<(Rank, IndexedField)> {
        if let Some(hit) = self.phrase.best(fields) {
            return Some(hit);
        }
        for term in remaining {
            let hit = term.best(fields)?;
            if field.is_none() || hit.1.result().0 == SearchField::Track {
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
    variant: bool,
    release_key: Option<String>,
}

fn candidates(
    conn: &Connection,
    provider: Option<&str>,
    query: &Query,
    sort: AlbumSort,
) -> Result<Vec<Candidate>> {
    // Short Japanese names often have no trigram. For those, scan the
    // compact documents using a necessary literal (including aliases).
    let term = query
        .terms
        .iter()
        .max_by_key(|term| term.text.len())
        .unwrap_or(&query.circle);
    let literal = if term.text.is_empty() && query.artist.text.is_empty() {
        &query.role
    } else if term.text.is_empty() {
        &query.artist.text
    } else {
        &term.text
    };
    let compact = (!term.number.is_empty() && term.number != *literal).then_some(&term.number);
    let posting_query = query.posting_query();
    let anchor = query.anchor();
    let prefilter = if posting_query.is_none() {
        anchor.map(fuzzy::Pattern::prefilter).transpose()?
    } else {
        None
    };
    let mut select = if posting_query.is_some() {
        conn.prepare(
            "SELECT s.id, provider, album_id, s.updated_at, s.body, a.release_key
             FROM catalog_search AS s INNER JOIN catalog_albums AS a USING (provider, album_id)
             WHERE (?1 IS NULL OR provider = ?1) AND id IN (
                 SELECT rowid FROM catalog_search_fts(?2)
                 UNION ALL
                 SELECT id FROM catalog_search WHERE circle IN (SELECT value FROM json_each(?3))
             )",
        )?
    } else if prefilter.is_some() && sort == AlbumSort::Default {
        conn.prepare(
            "SELECT id, provider, album_id, updated_at, body, NULL
             FROM catalog_search WHERE ?1 IS NULL OR provider = ?1",
        )?
    } else if prefilter.is_some() {
        // Keep short fuzzy misses off the much larger track/credit tables.
        conn.prepare(
            "SELECT s.id, s.provider, s.album_id, s.updated_at, s.body, a.release_key
             FROM catalog_search AS s INNER JOIN catalog_albums AS a USING (provider, album_id)
             WHERE ?1 IS NULL OR s.provider = ?1",
        )?
    } else {
        conn.prepare(
            "SELECT s.id, provider, album_id, s.updated_at, s.body, a.release_key
             FROM catalog_search AS s INNER JOIN catalog_albums AS a USING (provider, album_id)
             WHERE (?1 IS NULL OR provider = ?1)
               AND (instr(body, ?2) OR instr(body, ?3) OR s.circle IN (?4, ?5)
                    OR (?6 IS NOT NULL AND EXISTS (
                        SELECT 1 FROM json_each(?6) AS v WHERE instr(s.body, v.value)
                    )))",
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
    } else if prefilter.is_some() {
        select.query([provider])?
    } else {
        let mut additional = han::alternatives(literal);
        if let Some(number) = compact {
            additional.extend(han::alternatives(number));
        }
        select.query(params![
            provider,
            literal,
            compact,
            term.alias,
            query.phrase.alias,
            (!additional.is_empty())
                .then(|| serde_json::to_string(&additional))
                .transpose()?
        ])?
    };
    let folded = if anchor.is_none() {
        query.folded()
    } else {
        None
    };
    let mut results = Vec::new();
    while let Some(row) = rows.next()? {
        let body = row.get_ref(4)?.as_str()?;
        if prefilter
            .as_ref()
            .is_some_and(|pattern| !pattern.is_match(body))
        {
            continue;
        }
        let exact = if anchor.is_some() {
            query.evaluate(&han::fold(body))?
        } else {
            query.evaluate(body)?
        };
        let hit = match (&folded, exact) {
            (Some(alternate), None) => alternate.evaluate(&han::fold(body))?,
            _ => exact,
        };
        if let Some(hit) = hit {
            results.push(Candidate {
                id: row.get(0)?,
                provider: row.get(1)?,
                album_id: row.get(2)?,
                updated: row.get(3)?,
                release_key: row.get(5)?,
                hit,
                variant: exact.is_none(),
            });
        }
    }
    results.sort_unstable_by(|a, b| {
        let primary = match sort {
            AlbumSort::Default => a
                .hit
                .rank
                .cmp(&b.hit.rank)
                .then_with(|| a.variant.cmp(&b.variant)),
            AlbumSort::ReleaseDesc => b.release_key.cmp(&a.release_key),
            AlbumSort::ReleaseAsc => match (&a.release_key, &b.release_key) {
                (Some(left), Some(right)) => left.cmp(right),
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (None, None) => Ordering::Equal,
            },
        };
        primary
            .then_with(|| b.updated.cmp(&a.updated))
            .then_with(|| b.album_id.cmp(&a.album_id))
            .then_with(|| a.provider.cmp(&b.provider))
    });
    Ok(results)
}

fn load_page(
    conn: &Connection,
    page: &[Candidate],
    approximate: bool,
) -> Result<Vec<CatalogAlbumRow>> {
    // Fetch original spellings for this page in one batch.
    let keys = page
        .iter()
        .map(|item| (item.id, item.hit.position, item.hit.field.credit_order()))
        .collect::<Vec<_>>();
    let mut select = conn.prepare(
        "SELECT a.provider, a.album_id, a.title, a.circle, a.album_artist, a.catalog_number,
                a.event_name, a.release_date, a.cover_url, a.track_count, a.source_url,
                a.title_cn, a.title_en, a.description, a.album_type, a.disc_count, a.duration_seconds,
                a.duration_raw, a.label, a.publisher,
                t.title AS track_title, t.artist, t.original_title, t.original_artist, t.original_work,
                t.title_cn AS track_cn, t.title_en AS track_en,
                ac.credited_name AS album_credit, tc.credited_name AS track_credit
         FROM json_each(?1) AS k
         INNER JOIN catalog_search AS s ON s.id = json_extract(k.value, '$[0]')
         INNER JOIN catalog_albums AS a USING (provider, album_id)
         LEFT JOIN catalog_tracks AS t ON t.provider = a.provider AND t.album_id = a.album_id
            AND t.disc_number = json_extract(k.value, '$[1][0]')
            AND t.track_number = json_extract(k.value, '$[1][1]')
         LEFT JOIN catalog_album_credits AS ac ON ac.provider = a.provider AND ac.album_id = a.album_id
            AND json_extract(k.value, '$[1]') IS NULL AND ac.sort_order = json_extract(k.value, '$[2]')
         LEFT JOIN catalog_track_credits AS tc ON tc.provider = t.provider AND tc.album_id = t.album_id
            AND tc.disc_number = t.disc_number AND tc.track_number = t.track_number
            AND tc.sort_order = json_extract(k.value, '$[2]')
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
        let (field, column) = hit.field.result();
        album.search_match = Some(CatalogSearchMatch {
            field,
            value: row.get(column)?,
            track,
            track_count: hit.count,
            approximate,
        });
        results.push(album);
    }
    Ok(results)
}

pub(super) fn album_row(row: &Row<'_>) -> rusqlite::Result<CatalogAlbumRow> {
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
        title_cn: row.get("title_cn")?,
        title_en: row.get("title_en")?,
        description: row.get("description")?,
        album_type: row.get("album_type")?,
        disc_count: row.get("disc_count")?,
        duration_seconds: row.get("duration_seconds")?,
        duration_raw: row.get("duration_raw")?,
        label: row.get("label")?,
        publisher: row.get("publisher")?,
        credits: Vec::new(),
        search_match: None,
    })
}

fn browse(
    conn: &Connection,
    provider: Option<&str>,
    page: AlbumPageRequest,
) -> Result<(u64, Vec<CatalogAlbumRow>)> {
    let total = conn.query_row(
        "SELECT count(*) FROM catalog_albums WHERE ?1 IS NULL OR provider = ?1",
        [provider],
        |row| row.get(0),
    )?;
    let mut select = conn.prepare(&format!(
        "SELECT provider, album_id, title, circle, album_artist, catalog_number, event_name,
                release_date, cover_url, track_count, source_url,
                title_cn, title_en, description, album_type, disc_count,
                duration_seconds, duration_raw, label, publisher
         FROM catalog_albums AS a WHERE ?1 IS NULL OR provider = ?1
         ORDER BY {} LIMIT ?2 OFFSET ?3",
        page.sort.order_by()
    ))?;
    let rows = select.query_map(params![provider, page.limit, page.offset], album_row)?;
    Ok((total, rows.collect::<rusqlite::Result<_>>()?))
}

impl MetadataCache {
    /// Build any pending search documents without running a query.
    pub fn refresh_search_index(&self) -> Result<()> {
        index::snapshot(&self.conn)?.commit()?;
        Ok(())
    }

    /// Return a page of distinct albums, ranked before pagination.
    pub fn query_filtered_catalog_albums(
        &self,
        filters: CatalogAlbumFilters<'_>,
        limit: usize,
        offset: usize,
    ) -> Result<(u64, Vec<CatalogAlbumRow>)> {
        self.query_catalog_albums_by_role(filters, None, limit, offset)
    }

    /// Apply an optional exact role to the album or track artist filter.
    /// Blank roles retain legacy free-text artist matching.
    pub fn query_catalog_albums_by_role(
        &self,
        filters: CatalogAlbumFilters<'_>,
        role: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<(u64, Vec<CatalogAlbumRow>)> {
        self.catalog_page(
            filters,
            role,
            AlbumPageRequest {
                sort: AlbumSort::Default,
                limit,
                offset,
            },
        )
    }

    pub(crate) fn catalog_page(
        &self,
        filters: CatalogAlbumFilters<'_>,
        role: Option<&str>,
        mut page: AlbumPageRequest,
    ) -> Result<(u64, Vec<CatalogAlbumRow>)> {
        let provider = filters.provider.map(str::trim).filter(|s| !s.is_empty());
        page.limit = page.limit.min(200);
        if [filters.keyword, filters.circle, filters.artist, role]
            .into_iter()
            .flatten()
            .all(|s| s.trim().is_empty())
        {
            let snapshot = self.conn.unchecked_transaction()?;
            let (total, mut page) = browse(&snapshot, provider, page)?;
            super::load_album_credits(&snapshot, &mut page)?;
            return Ok((total, page));
        }
        let snapshot = index::snapshot(&self.conn)?;
        let query = Query::new(&snapshot, filters, role)?;
        let mut results = candidates(&snapshot, provider, &query, page.sort)?;
        let approximate = results.is_empty();
        if approximate {
            if let Some(near) = query.approximate() {
                results = candidates(&snapshot, provider, &near, page.sort)?;
            }
        }
        let total = results.len();
        let AlbumPageRequest { limit, offset, .. } = page;
        let page = &results[offset.min(total)..offset.saturating_add(limit).min(total)];
        let mut albums = load_page(&snapshot, page, approximate)?;
        super::load_album_credits(&snapshot, &mut albums)?;
        Ok((u64::try_from(total)?, albums))
    }
}
