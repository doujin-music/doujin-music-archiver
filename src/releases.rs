//! Physical release evidence, scoped to provider, album and edition.

pub(crate) mod media;
mod platform;
mod shops;
mod sync;

pub use shops::match_release;
pub use sync::{sync_releases, ReleaseSync, SyncReport};

use crate::cache::MetadataCache;
use anyhow::Result;
use platform::Product;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::collections::BTreeMap;
use unicode_normalization::UnicodeNormalization;

const UNSPECIFIED: &str = "unspecified";

#[derive(Debug, Clone, Default)]
pub(crate) struct ReleaseEvidence {
    pub catalog_number: Option<String>,
    pub barcode: Option<String>,
    pub media_type: Option<String>,
    pub edition: Option<String>,
    pub variants: Vec<Variant>,
    pub links: Vec<SourceLink>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Variant {
    pub edition: String,
    pub catalog_number: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SourceLink {
    pub url: String,
    pub description: String,
    pub official: bool,
}

/// Distinct packages, with searches deliberately outside product lists.
#[derive(Debug, Serialize)]
pub struct AlbumReleases {
    releases: Vec<Release>,
    search_links: Vec<SearchLink>,
}

#[derive(Debug, Serialize)]
struct SearchLink {
    platform: &'static str,
    url: String,
}

#[derive(Debug, Serialize)]
struct Release {
    release_id: i64,
    edition: String,
    catalog_number: Option<String>,
    barcode: Option<String>,
    media_type: Option<String>,
    release_date: Option<String>,
    links: Vec<PurchaseLink>,
}

#[derive(Debug, Serialize)]
struct PurchaseLink {
    platform: String,
    product_id: String,
    url: String,
    condition: String,
    price: Option<i64>,
    currency: Option<String>,
    availability: String,
    match_confidence: String,
    source: String,
    last_checked_at: Option<i64>,
}

pub(crate) fn edition(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    let contains = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    if contains(&[
        "通常盤",
        "通常盘",
        "通常版",
        "普通版",
        "regular edition",
        "standard edition",
        "(re)",
    ]) {
        Some("standard")
    } else if contains(&[
        "特装版",
        "特装盤",
        "特装盘",
        "豪華版",
        "特别版",
        "special edition",
        "deluxe edition",
    ]) {
        Some("special")
    } else if contains(&["初回", "初版", "first press"]) {
        Some("first")
    } else if contains(&["限定", "limited edition", "(le)"]) {
        Some("limited")
    } else {
        None
    }
}

// Preserve leading zeroes. A store SKU is not a GTIN, even if numeric.
fn barcode(value: &str) -> Option<String> {
    let digits: String = value
        .nfkc()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    if !matches!(digits.len(), 8 | 12 | 13 | 14)
        || !digits.bytes().all(|c| c.is_ascii_digit())
        || digits.bytes().all(|c| c == b'0')
    {
        return None;
    }
    let sum: u32 = digits
        .bytes()
        .rev()
        .enumerate()
        .map(|(index, digit)| u32::from(digit - b'0') * if index % 2 == 0 { 1 } else { 3 })
        .sum();
    sum.is_multiple_of(10).then_some(digits)
}

struct Album<'a> {
    provider: &'a str,
    id: &'a str,
    title: String,
    number: Option<String>,
    date: Option<String>,
    circle: Option<String>,
    tracks: u32,
    album_type: Option<String>,
}

fn album<'a>(conn: &Connection, provider: &'a str, id: &'a str) -> Result<Option<Album<'a>>> {
    Ok(conn
        .prepare_cached(
            "SELECT title, NULLIF(trim(catalog_number),''), release_date, circle, track_count,album_type
         FROM catalog_albums WHERE provider=?1 AND album_id=?2",
        )?
        .query_row(params![provider, id], |r| {
            Ok(Album {
                provider,
                id,
                title: r.get(0)?,
                number: r.get::<_, Option<String>>(1)?.filter(|n| single_number(n)),
                date: r.get(2)?,
                circle: r.get(3)?,
                tracks: r.get(4)?,
                album_type: r.get(5)?,
            })
        })
        .optional()?)
}

struct Package<'a> {
    edition: &'a str,
    number: Option<&'a str>,
    barcode: Option<&'a str>,
    media: Option<&'a str>,
}

fn single_number(value: &str) -> bool {
    !value.contains(['/', '／', '、', ',', '，', ';', '；', '|', '='])
}

fn save_package(conn: &Connection, album: &Album<'_>, package: &Package<'_>) -> Result<i64> {
    let values = params![
        album.provider,
        album.id,
        package.edition,
        package.number,
        package.barcode,
        package.media,
        album.date
    ];
    let saved = conn.prepare_cached(
        "INSERT INTO catalog_releases
            (provider,album_id,edition,catalog_number,barcode,media_type,release_date)
         VALUES (?1,?2,?3,?4,?5,?6,?7)
         ON CONFLICT(provider,album_id,edition) DO UPDATE SET
            catalog_number=COALESCE(excluded.catalog_number,catalog_number),
            barcode=COALESCE(excluded.barcode,barcode),
            media_type=COALESCE(media_type,excluded.media_type),
            release_date=COALESCE(excluded.release_date,release_date)
         WHERE (excluded.catalog_number IS NOT NULL AND catalog_number IS NOT excluded.catalog_number)
            OR (excluded.barcode IS NOT NULL AND barcode IS NOT excluded.barcode)
            OR (excluded.media_type IS NOT NULL AND media_type IS NULL)
            OR (excluded.release_date IS NOT NULL AND release_date IS NOT excluded.release_date)
         RETURNING release_id",
    )?.query_row(values, |r| r.get(0)).optional()?;
    match saved {
        Some(id) => Ok(id),
        None => Ok(conn.prepare_cached(
            "SELECT release_id FROM catalog_releases WHERE provider=?1 AND album_id=?2 AND edition=?3",
        )?.query_row(params![album.provider,album.id,package.edition], |r| r.get(0))?),
    }
}

fn save_candidate(conn: &Connection, release: i64, product: &Product, source: &str) -> Result<()> {
    // A later source replay must not demote a verified product or add
    // a duplicate for an unqualified edition.
    conn.prepare_cached(
        "INSERT INTO catalog_purchase_links
            (release_id,platform,product_id,url,match_confidence,source)
         SELECT ?1,?2,?3,?4,'candidate',?5 WHERE NOT EXISTS (
            SELECT 1 FROM catalog_releases AS target
            INNER JOIN catalog_releases AS other USING(provider,album_id)
            INNER JOIN catalog_purchase_links AS p ON p.release_id=other.release_id
            WHERE target.release_id=?1 AND p.platform=?2 AND p.product_id=?3
              AND p.match_confidence='verified'
         ) ON CONFLICT DO NOTHING",
    )?
    .execute(params![
        release,
        product.platform,
        product.product_id,
        product.url,
        source
    ])?;
    Ok(())
}

fn candidate(link: &SourceLink) -> Option<Product> {
    let description = link.description.to_lowercase();
    if [
        "download",
        "digital",
        "streaming",
        "mp3",
        "ダウンロード",
        "配信限定",
        "dl版",
        "(dvd)",
        "blu-ray only",
    ]
    .iter()
    .any(|term| description.contains(term))
    {
        return None;
    }
    platform::product(&link.url)
}

/// Called inside the caller's album or archive batch transaction.
pub(crate) fn ingest(
    conn: &Connection,
    provider: &str,
    album_id: &str,
    title: &str,
    evidence: &ReleaseEvidence,
) -> Result<usize> {
    let gtin = evidence.barcode.as_deref().and_then(barcode);
    let mut variants = BTreeMap::new();
    let default = evidence.edition.as_deref().unwrap_or(UNSPECIFIED);
    for variant in &evidence.variants {
        variants
            .entry(variant.edition.as_str())
            .or_insert_with(Vec::new);
    }
    for link in &evidence.links {
        if let Some(product) = candidate(link) {
            let edition = edition(&link.description).unwrap_or(default);
            let source = if link.official { "official" } else { provider };
            variants.entry(edition).or_default().push((product, source));
        }
    }
    // A catalog number alone does not distinguish CDs from downloads.
    if variants.is_empty() {
        if gtin.is_none() && evidence.media_type.is_none() {
            return Ok(0);
        }
        variants.insert(default, Vec::new());
    }
    let Some(album) = album(conn, provider, album_id)? else {
        return Ok(0);
    };
    if album.title.trim() != title.trim() {
        return Ok(0);
    }
    let before = conn.total_changes();
    let common_number = evidence
        .catalog_number
        .as_deref()
        .or(album.number.as_deref())
        .filter(|v| single_number(v));
    let single = variants.len() == 1;
    let combined = evidence
        .media_type
        .as_ref()
        .is_some_and(|v| v.contains('+'));
    if !single && (gtin.is_some() || combined) {
        variants.entry(UNSPECIFIED).or_default();
    }
    for (edition, links) in variants {
        let specific = evidence.variants.iter().find(|v| v.edition == edition);
        let number = specific
            .map(|v| v.catalog_number.as_str())
            .or(common_number);
        let package = Package {
            edition,
            number,
            barcode: if single || edition == UNSPECIFIED {
                gtin.as_deref()
            } else {
                None
            },
            media: evidence
                .media_type
                .as_deref()
                .filter(|_| single || edition == UNSPECIFIED || !combined),
        };
        let id = save_package(conn, &album, &package)?;
        for (product, source) in links {
            save_candidate(conn, id, &product, source)?;
        }
    }
    Ok(usize::try_from(conn.total_changes() - before)?)
}

impl MetadataCache {
    /// Read one album's releases and distinct shop search shortcuts.
    /// Unknown albums return None. This lookup never accesses the web.
    pub fn album_releases(&self, provider: &str, id: &str) -> Result<Option<AlbumReleases>> {
        let snapshot = self.conn.unchecked_transaction()?;
        let Some(album) = album(&snapshot, provider, id)? else {
            return Ok(None);
        };
        let mut query = snapshot.prepare(
            "SELECT r.release_id,r.edition,r.catalog_number,r.barcode,r.media_type,r.release_date,
                    p.platform,p.product_id,p.url,p.condition,p.price,p.currency,p.availability,
                    p.match_confidence,p.source,p.last_checked_at
             FROM catalog_releases AS r
             LEFT JOIN catalog_purchase_links AS p ON p.release_id=r.release_id
             WHERE r.provider=?1 AND r.album_id=?2
             ORDER BY r.edition='unspecified',r.edition,r.release_id,
                      p.match_confidence DESC,p.platform,p.product_id",
        )?;
        let mut rows = query.query(params![provider, id])?;
        let mut releases = Vec::<Release>::new();
        while let Some(r) = rows.next()? {
            let release_id = r.get(0)?;
            if releases.last().map(|row| row.release_id) != Some(release_id) {
                releases.push(Release {
                    release_id,
                    edition: r.get(1)?,
                    catalog_number: r.get(2)?,
                    barcode: r.get(3)?,
                    media_type: r.get(4)?,
                    release_date: r.get(5)?,
                    links: Vec::new(),
                });
            }
            if let Some(platform) = r.get::<_, Option<String>>(6)? {
                let link = PurchaseLink {
                    platform,
                    product_id: r.get(7)?,
                    url: r.get(8)?,
                    condition: r.get(9)?,
                    price: r.get(10)?,
                    currency: r.get(11)?,
                    availability: r.get(12)?,
                    match_confidence: r.get(13)?,
                    source: r.get(14)?,
                    last_checked_at: r.get(15)?,
                };
                releases
                    .last_mut()
                    .expect("a product row has a parent release")
                    .links
                    .push(link);
            }
        }
        let keyword = album.number.as_deref().unwrap_or(&album.title);
        let search_links = platform::searches(keyword)
            .into_iter()
            .map(|(platform, url)| SearchLink { platform, url })
            .collect();
        Ok(Some(AlbumReleases {
            releases,
            search_links,
        }))
    }
}
