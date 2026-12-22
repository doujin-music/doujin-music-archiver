//! Match product pages conservatively. Neither a shop URL nor a
//! catalog number alone proves that a particular recording is on CD.

use super::platform::{product, products_from_html, Product};
use super::{album, edition, save_candidate, save_package, Album, Package, UNSPECIFIED};
use crate::cache::MetadataCache;
use crate::providers::DEFAULT_USER_AGENT;
use anyhow::{ensure, Context, Result};
use regex::Regex;
use reqwest::{blocking::Client, redirect::Policy, Url};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use std::fs::File;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;
use unicode_normalization::UnicodeNormalization;

static HIDDEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?is)<!--.*?-->|<script\b[^>]*>.*?</script\s*>|<style\b[^>]*>.*?</style\s*>",
        r"|<nav\b[^>]*>.*?</nav\s*>|<aside\b[^>]*>.*?</aside\s*>|<footer\b[^>]*>.*?</footer\s*>",
        r"|<select\b[^>]*>.*?</select\s*>|<template\b[^>]*>.*?</template\s*>"
    ))
    .expect("static hidden element pattern")
});
static CONTENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<main\b[^>]*>(.*?)</main\s*>|<section\b[^>]*\bid=["']single["'][^>]*>(.*?)</section\s*>"#)
        .expect("static item area pattern")
});
static TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<title\b[^>]*>(.*?)</title\s*>").expect("static title pattern")
});
static HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<(h1|h2)\b[^>]*>(.*?)</(?:h1|h2)\s*>").expect("static heading pattern")
});
static LINKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<a\b[^>]*>.*?</a\s*>|<header\b[^>]*>.*?</header\s*>")
        .expect("static navigation link pattern")
});
static EDITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)通常[盤版]|普通版|特装[盤版]|豪華版|特别版|初回(?:生産)?(?:限定)?[盤版]?|初版|限定[盤版]",
        r"|\b(?:regular|standard|limited|special|deluxe) edition\b|\bfirst press\b|\((?:le|re)\)"
    ))
    .expect("static package edition pattern")
});
static TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<[^>]+>").expect("static tag pattern"));
static MODEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:model number|品番|規格品番|型番)\s*[:：]?\s*([a-z0-9][a-z0-9._-]{3,})\b")
        .expect("static catalog number pattern")
});
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:release date|発売日|発行日)\s*[:：]?\s*(\d{4})[-/年](\d{1,2})[-/月](\d{1,2})",
    )
    .expect("static release date pattern")
});
static CD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:cd|compact disc)\b").expect("static CD pattern"));
static CD_FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?im)(?:^|(?:format|media|medium|メディア|形態|媒体|仕様)\s*[:：]?\s*)",
        r"\s*(?:[1-9][0-9]?\s*[x×]?\s*)?(?:audio\s+)?(?:cd|compact disc)\s*$"
    ))
    .expect("static physical format field pattern")
});
static TRACK_ROW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<tr>\s*<td>\s*\d{1,3}\s*</td>").expect("static track row pattern")
});

fn text(html: &str) -> String {
    TAG.replace_all(html, " ")
        .replace("&amp;", "&")
        .replace("&nbsp;", " ")
        .replace("&#039;", "'")
        .replace("&quot;", "\"")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn key(value: &str) -> String {
    value
        .nfkc()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn contains_number(value: &str, number: &str) -> bool {
    let number = key(number);
    number.len() >= 4
        && value
            .split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
            .any(|token| key(token) == number)
}

fn content(html: &str) -> &str {
    CONTENT
        .captures(html)
        .and_then(|m| m.get(1).or_else(|| m.get(2)))
        .map_or(html, |m| m.as_str())
}

fn primary_heading(html: &str) -> Option<String> {
    let mut secondary = None;
    for found in HEADING.captures_iter(html) {
        if found[1].eq_ignore_ascii_case("h1") {
            return Some(text(&found[2]));
        }
        secondary.get_or_insert_with(|| text(&found[2]));
    }
    secondary
}

fn marked_edition(title: &str) -> Result<Option<&'static str>> {
    let mut version = None;
    for label in EDITION.find_iter(title) {
        let current = edition(label.as_str());
        ensure!(
            version.is_none() || version == current,
            "conflicting edition labels"
        );
        version = current;
    }
    Ok(version)
}

struct Page {
    heading: String,
    title: String,
    body: String,
    tracks: usize,
    cd_field: bool,
}

impl Page {
    fn parse(html: &str) -> Self {
        let clean = HIDDEN.replace_all(html, " ");
        let area = content(&clean);
        let title = TITLE
            .captures(&clean)
            .map(|m| text(&m[1]))
            .unwrap_or_default();
        let heading = primary_heading(area)
            .or_else(|| primary_heading(&clean))
            .unwrap_or_else(|| title.clone());
        // Exclude other products and store-wide links from format proof.
        let details = LINKS.replace_all(area, " ");
        let details = TITLE.replace_all(&details, " ");
        let details = HEADING.replace_all(&details, " ");
        let fields = TAG.replace_all(&details, "\n");
        Self {
            heading: heading.nfkc().collect(),
            title: title.nfkc().collect(),
            body: text(area).nfkc().collect(),
            tracks: TRACK_ROW.find_iter(area).count(),
            cd_field: CD_FIELD.is_match(&fields.nfkc().collect::<String>()),
        }
    }

    fn heading(&self, album: &Album<'_>) -> Result<&'static str> {
        let source: String = album.title.nfkc().collect();
        let title = key(&EDITION.replace_all(&source, " "));
        ensure!(!title.is_empty(), "missing album title");
        let version = marked_edition(&self.heading)?;
        for other in [&source, &self.title] {
            if let Some(expected) = marked_edition(other)? {
                ensure!(Some(expected) == version, "product edition differs");
            }
        }

        // Match the whole title after removing only known decorations.
        // In particular, volume 1 must never be matched to volume 11.
        let plain = EDITION.replace_all(&self.heading, " ");
        let name = key(&plain);
        let without_cd = key(&CD.replace_all(&plain, " "));
        let matches = |candidate: &str| {
            candidate == title
                || [album.number.as_deref(), album.circle.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|decoration| {
                        let label = key(decoration);
                        candidate.strip_prefix(&label) == Some(&title)
                            || candidate.strip_suffix(&label) == Some(&title)
                    })
        };
        ensure!(
            matches(&name) || matches(&without_cd),
            "no album title in page heading"
        );
        Ok(version.unwrap_or(UNSPECIFIED))
    }

    fn matching_date(&self, album: &Album<'_>) -> Result<bool> {
        let Some(date) = album.date.as_deref().filter(|v| v.len() == 10) else {
            return Ok(false);
        };
        let mut found = false;
        for parts in DATE.captures_iter(&self.body) {
            let parsed = format!("{}-{:0>2}-{:0>2}", &parts[1], &parts[2], &parts[3]);
            ensure!(
                parsed == date,
                "shop date {parsed} does not match album date {date}"
            );
            found = true;
        }
        Ok(found)
    }

    fn matches_number(&self, number: Option<&str>) -> Result<bool> {
        let Some(number) = number else {
            return Ok(false);
        };
        let mut found = false;
        for model in MODEL.captures_iter(&self.body) {
            ensure!(
                key(&model[1]) == key(number),
                "shop catalog number differs from {number}"
            );
            found = true;
        }
        Ok(found || contains_number(&self.heading, number))
    }

    fn confirms_cd(&self, platform: &str, album: &Album<'_>) -> bool {
        let lower = format!("{} {}", self.heading, self.body).to_lowercase();
        if [
            "ダウンロード",
            "デジタル版",
            "download only",
            "digital only",
            "dl版",
            "配信限定",
            "dl販売",
            "cd-rom",
            "video cd",
            "dvd only",
            "blu-ray only",
            "vinyl",
            "アナログ盤",
            "カセット",
        ]
        .iter()
        .any(|token| lower.contains(token))
        {
            return false;
        }
        let packaging = [
            "特殊装丁",
            "special package",
            "ジュエルケース",
            "紙ジャケット",
            "digipak",
        ]
        .iter()
        .any(|token| lower.contains(token));
        let physical = [
            "物販商品",
            "自宅から発送",
            "倉庫から発送",
            "physical (direct)",
            "physical (ship",
        ]
        .iter()
        .any(|token| lower.contains(token));
        let disc =
            lower.contains("disc 1") || lower.contains("disc01") || lower.contains("disc 01");
        if platform == "booth" && !physical {
            return false;
        }
        let disc_listing = platform == "diverse_direct"
            && disc
            && self.tracks > 0
            && (packaging || album.album_type.as_deref().is_some_and(|s| CD.is_match(s)));
        let format_label = CD.is_match(&self.heading) && !CD.is_match(&album.title);
        disc_listing || (physical && disc) || self.cd_field || format_label
    }
}

// A source can assign a different number to each edition. Never
// overwrite an edition's catalog number with a shared album number.
fn edition_number(conn: &Connection, album: &Album<'_>, version: &str) -> Result<Option<String>> {
    let saved: Option<String> = conn
        .query_row(
            "SELECT catalog_number FROM catalog_releases
             WHERE provider=?1 AND album_id=?2 AND edition=?3 AND catalog_number IS NOT NULL",
            params![album.provider, album.id, version],
            |r| r.get(0),
        )
        .optional()?;
    Ok(saved
        .or_else(|| album.number.clone())
        .filter(|n| !n.contains(['/', '／'])))
}

fn verify(conn: &Connection, album: &Album<'_>, item: &Product, page: &Page) -> Result<()> {
    let version = page.heading(album)?;
    let number = edition_number(conn, album, version)?;
    let by_number = page.matches_number(number.as_deref())?;
    let by_date = page.matching_date(album)?;
    let by_circle = album
        .circle
        .as_deref()
        .is_some_and(|c| !c.is_empty() && key(&page.body).contains(&key(c)));
    ensure!(
        by_number || (by_circle && by_date),
        "insufficient product identity evidence"
    );
    if item.platform == "diverse_direct" && page.tracks > 0 && album.tracks > 0 {
        ensure!(
            page.tracks == usize::try_from(album.tracks)?,
            "shop track count differs"
        );
    }
    ensure!(
        page.confirms_cd(item.platform, album),
        "no unambiguous physical CD evidence"
    );
    let conflict: bool = conn.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM catalog_releases AS r
            INNER JOIN catalog_purchase_links AS p USING(release_id)
            WHERE r.provider=?1 AND r.album_id=?2 AND p.platform=?3 AND p.product_id=?4
                AND r.edition<>?5 AND (r.edition<>?6 OR p.match_confidence='verified')
        )",
        params![
            album.provider,
            album.id,
            item.platform,
            item.product_id,
            version,
            UNSPECIFIED
        ],
        |r| r.get(0),
    )?;
    ensure!(!conflict, "shop item already assigned to another edition");
    let package = Package {
        edition: version,
        number: number.as_deref(),
        barcode: None,
        media: Some("CD"),
    };
    let release = save_package(conn, album, &package)?;
    // Promote a vague upstream link to its confirmed edition without
    // collapsing other editions that happen to share a catalog number.
    conn.execute(
        "DELETE FROM catalog_purchase_links WHERE platform=?1 AND product_id=?2
         AND match_confidence='candidate' AND release_id<>?3
         AND release_id IN (SELECT release_id FROM catalog_releases WHERE provider=?4 AND album_id=?5)",
        params![item.platform,item.product_id,release,album.provider,album.id],
    )?;
    conn.execute(
        "INSERT INTO catalog_purchase_links
            (release_id,platform,product_id,url,match_confidence,source,last_checked_at)
         VALUES (?1,?2,?3,?4,'verified','shop',unixepoch())
         ON CONFLICT(release_id,platform,product_id) DO UPDATE SET
            url=excluded.url,match_confidence='verified',source='shop',last_checked_at=excluded.last_checked_at
         WHERE match_confidence<>'verified' OR url<>excluded.url",
        params![release,item.platform,item.product_id,item.url],
    )?;
    Ok(())
}

fn import_site(
    conn: &Connection,
    album: &Album<'_>,
    url: &str,
    html: &str,
    page: &Page,
) -> Result<()> {
    let site = Url::parse(url)?;
    ensure!(
        site.scheme() == "https"
            && site.domain().is_some()
            && site.username().is_empty()
            && site.password().is_none()
            && site.port().is_none(),
        "expected an HTTPS album website"
    );
    let version = page.heading(album)?;
    let number = edition_number(conn, album, version)?;
    let by_number = page.matches_number(number.as_deref())?;
    let by_date = page.matching_date(album)?;
    ensure!(
        by_number || by_date,
        "album website is missing a matching catalog number or date"
    );
    let items = products_from_html(url, content(&HIDDEN.replace_all(html, " ")));
    if items.is_empty() {
        return Ok(());
    }
    let package = Package {
        edition: version,
        number: number.as_deref(),
        barcode: None,
        media: None,
    };
    let release = save_package(conn, album, &package)?;
    for item in items {
        save_candidate(conn, release, &item, "official")?;
    }
    Ok(())
}

/// Check one shop product or import links from an operator-supplied
/// circle website snapshot. Only supported product URLs can be fetched.
/// Ambiguous or mismatched pages fail without changing the album.
pub fn match_release(
    cache: &MetadataCache,
    provider: &str,
    id: &str,
    url: &str,
    html: Option<&Path>,
) -> Result<usize> {
    let item = product(url);
    let raw = if let Some(path) = html {
        super::sync::read_limited(File::open(path)?)?
    } else {
        let product = item
            .as_ref()
            .context("supply --html for an album website or unsupported store")?;
        let response = Client::builder()
            .user_agent(DEFAULT_USER_AGENT)
            .redirect(Policy::none())
            .timeout(Duration::from_secs(20))
            .build()?
            .get(&product.url)
            .send()?
            .error_for_status()?;
        ensure!(
            response.status().is_success(),
            "product URL redirects, verify its new address"
        );
        super::sync::read_limited(response)?
    };
    let page = Page::parse(&raw);
    let tx = Transaction::new_unchecked(&cache.conn, TransactionBehavior::Immediate)?;
    let album = album(&tx, provider, id)?.context("unknown local album")?;
    let before = tx.total_changes();
    if let Some(product) = item {
        verify(&tx, &album, &product, &page)?;
    } else {
        import_site(&tx, &album, url, &raw, &page)?;
    }
    let changes = usize::try_from(tx.total_changes() - before)?;
    tx.commit()?;
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Result<(MetadataCache, Album<'static>, Product)> {
        let cache = MetadataCache::open_in_memory()?;
        cache.conn.execute(
            "INSERT INTO catalog_albums
             (provider,album_id,title,catalog_number,release_date,track_count,updated_at)
             VALUES ('bangumi','1','Sunlight','XY-123','2022-08-13',1,0)",
            [],
        )?;
        let record = album(&cache.conn, "bangumi", "1")?.unwrap();
        let item = product("https://www.diverse.direct/circle/xy-123/").unwrap();
        Ok((cache, record, item))
    }

    #[test]
    fn title_must_identify_the_product_not_a_series_or_related_item() -> Result<()> {
        let (_, record, _) = sample()?;
        for html in [
            "<h1>Sunlight 2</h1>",
            "<h1>AfterSunlight</h1>",
            "<h1>Sunlight Remix</h1>",
            "<title>Sunlight</title><main><h1>Moon</h1></main>",
            "<h1>Moon</h1><aside><h2>Sunlight</h2></aside>",
        ] {
            assert!(Page::parse(html).heading(&record).is_err(), "{html}");
        }
        Ok(())
    }

    #[test]
    fn cd_navigation_and_video_or_download_labels_cannot_confirm_a_cd() -> Result<()> {
        let (cache, record, item) = sample()?;
        for extra in [
            "<nav>CD</nav>",
            "<footer><a>CD</a></footer>",
            "<aside>Format: CD</aside>",
            "<a href='/cd/'>CD</a>",
            "<p>CD-ROM</p>",
            "<p>Format: CD 配信限定</p>",
        ] {
            let page = Page::parse(&format!("<h1>Sunlight</h1>品番 XY-123 {extra}"));
            assert!(
                verify(&cache.conn, &record, &item, &page).is_err(),
                "{extra}"
            );
        }
        let page = Page::parse("<h1>Sunlight 通常盤 CD</h1><p>品番 XY-123 物販商品</p>");
        let booth = product("https://alr.booth.pm/items/123").unwrap();
        verify(&cache.conn, &record, &booth, &page)?;
        Ok(())
    }

    #[test]
    fn conflicting_editions_do_not_move_a_candidate_or_overwrite_its_number() -> Result<()> {
        let (cache, record, item) = sample()?;
        let package = Package {
            edition: "standard",
            number: Some("XY-123"),
            barcode: None,
            media: Some("CD"),
        };
        let release = save_package(&cache.conn, &record, &package)?;
        save_candidate(&cache.conn, release, &item, "bangumi")?;
        let before = cache.conn.total_changes();
        for title in [
            "Sunlight【特装版】",
            "Sunlight【通常盤】【限定盤】",
            "Sunlight",
        ] {
            let page = Page::parse(&format!("<h1>{title}</h1>品番 XY-123 <p>CD</p>"));
            assert!(
                verify(&cache.conn, &record, &item, &page).is_err(),
                "{title}"
            );
        }
        assert_eq!(cache.conn.total_changes(), before);
        let matching = Page::parse("<h1>Sunlight【通常版】</h1>品番 XY-123 <p>CD</p>");
        verify(&cache.conn, &record, &item, &matching)?;
        Ok(())
    }

    #[test]
    fn matching_catalog_number_cannot_override_a_conflicting_date() -> Result<()> {
        let (cache, record, item) = sample()?;
        let html = "<h1>Sunlight</h1>品番 XY-123 発売日 2022/8/18 <p>CD</p>";
        let page = Page::parse(html);
        assert!(verify(&cache.conn, &record, &item, &page).is_err());
        assert!(import_site(&cache.conn, &record, "https://example.org/", html, &page).is_err());
        Ok(())
    }
}
