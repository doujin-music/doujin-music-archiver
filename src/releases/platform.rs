//! Read-only shop destinations. A product URL alone is not proof of a CD.

use crate::providers::url_encode_component;
use regex::Regex;
use reqwest::Url;
use std::collections::HashSet;
use std::sync::LazyLock;

/// A storefront item keyed by its platform and product ID.
/// Physical format and stock require independent evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Product {
    pub platform: &'static str,
    pub product_id: String,
    pub url: String,
}

impl Product {
    fn new(platform: &'static str, id: &str, url: String) -> Self {
        Self {
            platform,
            product_id: id.to_owned(),
            url,
        }
    }
}

fn number(id: &str) -> bool {
    id.bytes().all(|b| b.is_ascii_digit()) && id.bytes().any(|b| b != b'0')
}

fn slug(value: &str) -> bool {
    value.bytes().any(|b| b.is_ascii_alphanumeric())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn parameter(url: &Url, key: &str) -> Option<String> {
    let mut values = url.query_pairs().filter(|(name, _)| name == key);
    let (_, value) = values.next()?;
    values.next().is_none().then(|| value.into_owned())
}

// DIVERSE DIRECT also uses Japanese circle names in the first segment.
// Validate the decoded slug, but preserve the escaped path for browsers.
fn circle_slug(encoded: &str) -> bool {
    let mut decoded = Vec::new();
    let mut bytes = encoded.bytes();
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            decoded.push(byte);
            continue;
        }
        let (Some(high), Some(low)) = (bytes.next(), bytes.next()) else {
            return false;
        };
        let mut value = [0_u8];
        if hex::decode_to_slice([high, low], &mut value).is_err() || value[0].is_ascii() {
            return false;
        }
        decoded.push(value[0]);
    }
    let Ok(name) = std::str::from_utf8(&decoded) else {
        return false;
    };
    name.chars().any(char::is_alphanumeric)
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
}

fn diverse(circle: &str, item: &str) -> Option<Product> {
    let circle = circle.to_ascii_lowercase();
    if matches!(
        circle.as_str(),
        "category"
            | "tag"
            | "page"
            | "search"
            | "author"
            | "cart"
            | "checkout"
            | "download"
            | "downloads"
            | "digital"
            | "wp-includes"
            | "wp-admin"
            | "wp-content"
            | "wp-json"
            | "product-category"
    ) || !circle_slug(&circle)
        || !slug(item)
    {
        return None;
    }
    let path = format!("{circle}/{item}").to_ascii_lowercase();
    Some(Product::new(
        "diverse_direct",
        &path,
        format!("https://www.diverse.direct/{path}/"),
    ))
}

fn doujin(url: &Url, host: &str, parts: &[&str]) -> Option<Product> {
    match (host, parts) {
        ("booth.pm", ["ja" | "en" | "ko" | "zh-cn" | "zh-tw", "items", id])
        | (_, ["items", id])
            if number(id)
                && (host == "booth.pm" || host.strip_suffix(".booth.pm").is_some_and(slug)) =>
        {
            Some(Product::new(
                "booth",
                id,
                format!("https://booth.pm/ja/items/{id}"),
            ))
        }
        ("www.melonbooks.co.jp" | "melonbooks.co.jp", ["detail", "detail.php"]) => {
            let id = parameter(url, "product_id")?;
            number(&id).then(|| {
                Product::new(
                    "melonbooks",
                    &id,
                    format!("https://www.melonbooks.co.jp/detail/detail.php?product_id={id}"),
                )
            })
        }
        (
            "ec.toranoana.jp" | "ecs.toranoana.jp",
            [shop @ ("tora" | "tora_r" | "joshi" | "joshi_r"), "ec", "item", id],
        ) if number(id) => Some(Product::new(
            "toranoana",
            id,
            format!("https://{host}/{shop}/ec/item/{id}/"),
        )),
        ("diverse.direct" | "www.diverse.direct", [circle, item]) => diverse(circle, item),
        ("shop.akbh.jp", ["products", id]) if number(id) => Some(Product::new(
            "akiba_hobby",
            id,
            format!("https://shop.akbh.jp/products/{id}"),
        )),
        _ => None,
    }
}

fn amazon(parts: &[&str]) -> Option<Product> {
    let parts = parts.strip_prefix(&["-", "en"]).unwrap_or(parts);
    let (id, tail) = match parts {
        ["dp", id, tail @ ..] | ["gp", "product", id, tail @ ..] | [_, "dp", id, tail @ ..] => {
            (id, tail)
        }
        _ => return None,
    };
    if !tail.is_empty() && !matches!(tail, [reference] if reference.starts_with("ref=")) {
        return None;
    }
    if id.len() != 10 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let id = id.to_ascii_uppercase();
    Some(Product::new(
        "amazon_jp",
        &id,
        format!("https://www.amazon.co.jp/dp/{id}"),
    ))
}

fn retail(url: &Url, host: &str, parts: &[&str]) -> Option<Product> {
    match (host, parts) {
        ("www.amazon.co.jp" | "amazon.co.jp", _) => amazon(parts),
        ("www.sonymusicshop.jp", ["m", "item", "itemShw.php"]) => {
            if url
                .query_pairs()
                .any(|(key, value)| key == "site" && value != "S")
            {
                return None;
            }
            let cd = parameter(url, "cd")?.to_ascii_uppercase();
            if !slug(&cd) || cd.contains('_') || !cd.bytes().any(|b| b.is_ascii_digit()) {
                return None;
            }
            Some(Product::new(
                "sony_music_shop",
                &cd,
                format!("https://www.sonymusicshop.jp/m/item/itemShw.php?site=S&cd={cd}"),
            ))
        }
        ("www.suruga-ya.jp", ["product", "detail", id]) if number(id) => Some(Product::new(
            "surugaya",
            id,
            format!("https://www.suruga-ya.jp/product/detail/{id}"),
        )),
        ("www.cdjapan.co.jp", ["product", _] | ["detailview.html"]) => {
            let id = match parts {
                ["product", id] => id.to_string(),
                _ => parameter(url, "KEY")?,
            };
            if !slug(&id) || !id.bytes().any(|b| b.is_ascii_digit()) {
                return None;
            }
            Some(Product::new(
                "cdjapan",
                &id,
                format!("https://www.cdjapan.co.jp/product/{id}"),
            ))
        }
        ("tower.jp", ["item", id] | ["item", id, _]) if number(id) => Some(Product::new(
            "tower_records",
            id,
            format!("https://tower.jp/item/{id}"),
        )),
        ("www.hmv.co.jp", [artist, item] | ["en", artist, item])
            if artist.strip_prefix("artist_").is_some_and(slug) =>
        {
            let (title, id) = item.strip_prefix("item_")?.rsplit_once('_')?;
            (slug(title) && number(id)).then(|| {
                Product::new(
                    "hmv",
                    id,
                    format!("https://www.hmv.co.jp{}", url.path().trim_end_matches('/')),
                )
            })
        }
        _ => None,
    }
}

// URL parsers normalize credentials, controls and dot segments before
// the caller sees them. Reject ambiguous input before that step.
fn web_url(raw: &str) -> Option<Url> {
    if raw.contains('\\') || raw.chars().any(char::is_control) {
        return None;
    }
    let (_, rest) = raw.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "https" | "http") || !authority.eq_ignore_ascii_case(url.host_str()?)
    {
        return None;
    }
    let path = rest.split(['?', '#']).next()?;
    if path.split('/').any(|part| matches!(part, "." | ".."))
        || path.to_ascii_lowercase().contains("%2e")
    {
        return None;
    }
    Some(url)
}

/// Accept only recognized item routes. Rebuild from the item identity
/// instead of forwarding tracking, redirect or cart query parameters.
pub(crate) fn product(raw: &str) -> Option<Product> {
    let url = web_url(raw.trim())?;
    let host = url.host_str()?;
    let path = url.path().strip_prefix('/')?;
    let parts: Vec<_> = path.strip_suffix('/').unwrap_or(path).split('/').collect();
    doujin(&url, host, &parts).or_else(|| retail(&url, host, &parts))
}

static TAGS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?is)<!--.*?-->|<script\b[^>]*>.*?</script\s*>|<style\b[^>]*>.*?</style\s*>",
        r"|<a\s+([^<>]*)>((?:<(?:img|span|strong|b)\b[^<>]*>)*[^<>]*)"
    ))
    .expect("static anchor expression is valid")
});
static ATTRS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)([^\s=/"'<>]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'<>]+))"#)
        .expect("static attribute expression is valid")
});

// A shop may sell both formats. Ignore explicit download buttons,
// without excluding artist names containing the word "digital".
static DIGITAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)ダウンロード|配信限定|デジタル版|DL版|DL販売|下载|下載|数字版|",
        r"\b(?:download|digital (?:only|edition)|mp3)\b"
    ))
    .expect("static download label expression is valid")
});

fn anchor(page: &Url, attrs: &str, label: &str) -> Option<Product> {
    if DIGITAL.is_match(label)
        || attrs.split_ascii_whitespace().any(|key| {
            key.split('=')
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case("download"))
        })
    {
        return None;
    }
    let attr = ATTRS
        .captures_iter(attrs)
        .find(|m| m[1].eq_ignore_ascii_case("href"))?;
    let href = attr
        .iter()
        .skip(2)
        .flatten()
        .next()?
        .as_str()
        .trim()
        .replace("&amp;", "&")
        .replace("&#38;", "&")
        .replace("&#x26;", "&");
    if href.contains("://") {
        return product(&href);
    }
    if href.is_empty()
        || href.starts_with(['#', '?'])
        || href.contains('\\')
        || href.chars().any(char::is_control)
    {
        return None;
    }
    if href.starts_with("//") {
        return product(&format!("https:{href}"));
    }
    product(page.join(&href).ok()?.as_str())
}

/// Extract distinct direct product anchors in document order. No
/// scripts, storefront navigation or HTTP requests are executed.
pub(crate) fn products_from_html(page_url: &str, html: &str) -> Vec<Product> {
    let Some(page) = web_url(page_url) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    TAGS.captures_iter(html)
        .filter_map(|m| anchor(&page, m.get(1)?.as_str(), m.get(2)?.as_str()))
        .filter(|p| seen.insert((p.platform, p.product_id.clone())))
        .collect()
}

/// Search shortcuts are independent of product matches and stock.
pub(crate) fn searches(term: &str) -> Vec<(&'static str, String)> {
    let term = term.trim();
    if matches!(term, "" | "." | "..") || term.chars().any(char::is_control) {
        return Vec::new();
    }
    let encoded = url_encode_component(term);
    vec![
        ("booth", format!("https://booth.pm/ja/search/{encoded}")),
        (
            "surugaya",
            format!("https://www.suruga-ya.jp/search?category=&search_word={encoded}"),
        ),
        (
            "cdjapan",
            format!("https://www.cdjapan.co.jp/searchuni?q={encoded}"),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shop_identity_survives_locale_tracking_and_legacy_urls() {
        for (raw, platform, id) in [
            (
                "http://alr.booth.pm/items/1980952?utm_source=x",
                "booth",
                "1980952",
            ),
            ("https://booth.pm/zh-cn/items/1980952", "booth", "1980952"),
            (
                "https://www.melonbooks.co.jp/detail/detail.php?foo=1&product_id=392470",
                "melonbooks",
                "392470",
            ),
            (
                "https://ecs.toranoana.jp/tora/ec/item/040030534862/",
                "toranoana",
                "040030534862",
            ),
            (
                "https://ec.toranoana.jp/tora_r/ec/item/040030655985/",
                "toranoana",
                "040030655985",
            ),
            (
                "https://diverse.direct/la-priere/lapr-0004-sp/",
                "diverse_direct",
                "la-priere/lapr-0004-sp",
            ),
            (
                "https://shop.akbh.jp/products/2100000094776#photos",
                "akiba_hobby",
                "2100000094776",
            ),
            (
                "https://www.sonymusicshop.jp/m/item/itemShw.php?site=S&ima=3632&cd=MHCL000001496",
                "sony_music_shop",
                "MHCL000001496",
            ),
            (
                "https://www.amazon.co.jp/-/en/dp/B001OFB6LC/ref=abc",
                "amazon_jp",
                "B001OFB6LC",
            ),
            (
                "https://www.suruga-ya.jp/product/detail/120037677",
                "surugaya",
                "120037677",
            ),
            (
                "http://www.cdjapan.co.jp/detailview.html?KEY=VICL-64088",
                "cdjapan",
                "VICL-64088",
            ),
            (
                "http://www.hmv.co.jp/en/artist_kradness_000000000541598/item_KRAD-VORTEX_5548259",
                "hmv",
                "5548259",
            ),
            ("https://tower.jp/item/2645996", "tower_records", "2645996"),
        ] {
            let item = product(raw).unwrap_or_else(|| panic!("missing {raw}"));
            assert_eq!((item.platform, item.product_id.as_str()), (platform, id));
            assert!(item.url.starts_with("https://"));
            assert_eq!(product(&item.url), Some(item));
        }
        let jp = product("https://www.diverse.direct/秋葉原重工/ahial05/").unwrap();
        assert_eq!(product(&jp.url), Some(jp));
        assert_ne!(
            product("https://www.diverse.direct/la-priere/lapr-0004/"),
            product("https://www.diverse.direct/la-priere/lapr-0004-sp/")
        );
    }

    #[test]
    fn spoofed_destinations_digital_services_and_index_pages_are_not_products() {
        for raw in [
            "javascript:https://booth.pm/items/1",
            "https://alr.booth.pm.attacker.invalid/items/1",
            "https://user:pw@booth.pm/items/1",
            "https://@booth.pm/items/1",
            "https://booth.pm:8443/items/1",
            "https://booth.pm/ja/items/0",
            "https://x.booth.pm/../items/1",
            "https://booth.pm/%2e%2e/items/1",
            "https://www.melonbooks.co.jp/circle/index.php?circle_id=911",
            "https://www.melonbooks.co.jp/detail/detail.php?product_id=1&product_id=2",
            "https://www.melonbooks.co.jp/detail/detail.php?product_id=1%26return_url",
            "https://ecs.toranoana.jp/tora/ec/app/catalog/list",
            "https://www.diverse.direct/category/alstroemeria-records/",
            "https://www.diverse.direct/tag/2022-11-01/",
            "https://www.diverse.direct/a%2fb/product-01/",
            "https://www.diverse.direct/circle/product-01.zip",
            "https://music.amazon.co.jp/albums/B001OFB6LC",
            "https://www.amazon.co.jp/dp/B001OFB6LC/download",
            "https://music.apple.com/jp/album/12345",
            "https://open.spotify.com/album/abc",
            "https://shop.akbh.jp/products/not-a-cd",
        ] {
            assert_eq!(product(raw), None, "{raw}");
        }
    }

    #[test]
    fn extract_only_real_product_anchors_once_and_keep_required_parameters() {
        let html = r#"
            <script>const test="<a href='https://booth.pm/items/6'>";</script>
            <!-- <a href="https://booth.pm/items/8"> -->
            <a data-href="https://booth.pm/items/7" href="/circle/index.php?circle_id=1">
            <a title=" href='https://booth.pm/items/9'" href="//alr.booth.pm/items/1980952">
            <A HREF = 'https://booth.pm/ja/items/1980952?tracking=1'></A>
            <a href=/detail/detail.php?utm_source=x&amp;product_id=392470>
        "#;
        let products = products_from_html("https://www.melonbooks.co.jp/", html);
        assert_eq!(products.len(), 2);
        assert_eq!(products[0].url, "https://booth.pm/ja/items/1980952");
        assert_eq!(
            products[1].url,
            "https://www.melonbooks.co.jp/detail/detail.php?product_id=392470"
        );
    }

    #[test]
    fn ignore_explicit_download_links_even_on_mixed_storefronts() {
        let html = r#"
            <a href="https://booth.pm/ja/items/123">DL版</a>
            <a href="https://booth.pm/ja/items/234"><span>ダウンロード版</span></a>
            <a href="https://booth.pm/ja/items/345"><img alt="Digital only"></a>
            <a download href="https://booth.pm/ja/items/456">Album</a>
            <a href="https://booth.pm/ja/items/567">DiGiTAL WiNG CD</a>
        "#;
        let products = products_from_html("https://example.org/", html);
        assert_eq!(products.len(), 1);
        assert_eq!(products[0].product_id, "567");
    }

    #[test]
    fn search_terms_are_escaped_and_cannot_create_product_or_redirect_routes() {
        for term in ["  ", "..", "abc\nxyz"] {
            assert!(searches(term).is_empty());
        }
        let links = searches("東方 / Love+&?x=#");
        assert_eq!(links.len(), 3);
        for (_, url) in links {
            assert!(url.ends_with("%E6%9D%B1%E6%96%B9%20%2F%20Love%2B%26%3Fx%3D%23"));
            assert!(product(&url).is_none());
        }
    }
}
