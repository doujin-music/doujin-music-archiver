//! Extract album-level release evidence from Bangumi Archive and REST.

use super::{read_member, MetadataCache, Subject, BATCH_SIZE, MUSIC, PROVIDER};
use crate::releases::{edition, ingest, media, ReleaseEvidence, SourceLink, Variant};
use anyhow::{Context, Result};
use regex::Regex;
use rusqlite::{Transaction, TransactionBehavior};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

/// Replay just the subjects, independently of the metadata cursor.
/// Returns changed rows. ZIP, JSON and database errors are propagated.
pub fn backfill_bangumi_releases(cache: &MetadataCache, archive: &Path) -> Result<usize> {
    let archive = archive
        .canonicalize()
        .with_context(|| format!("cannot locate Bangumi Archive {}", archive.display()))?;
    let mut batch = Vec::with_capacity(BATCH_SIZE);
    let mut changed = 0;
    read_member(&archive, "subject.jsonlines", |subject: Subject| {
        if subject.kind != MUSIC {
            return Ok(());
        }
        // Hold the final batch until unzip confirms the member CRC.
        if batch.len() == BATCH_SIZE {
            changed += commit(cache, &batch)?;
            batch.clear();
        }
        let evidence = archive_release(&subject);
        batch.push((subject.id.to_string(), subject.into_title(), evidence));
        Ok(())
    })?;
    Ok(changed + commit(cache, &batch)?)
}

fn commit(cache: &MetadataCache, batch: &[(String, String, ReleaseEvidence)]) -> Result<usize> {
    let transaction = Transaction::new_unchecked(&cache.conn, TransactionBehavior::Immediate)?;
    let mut changed = 0;
    for (id, title, evidence) in batch {
        changed += ingest(&transaction, PROVIDER, id, title, evidence)?;
    }
    transaction.commit()?;
    Ok(changed)
}

#[derive(Default)]
struct Fields<'a> {
    media: Vec<&'a str>,
    editions: Vec<&'static str>,
    numbers: Vec<&'a str>,
    barcodes: Vec<&'a str>,
    variants: BTreeMap<&'static str, Vec<&'a str>>,
    links: Vec<SourceLink>,
}

// Multiple numbers may identify different discs or editions. Never
// assign a concatenated list or the first number to every package.
fn unique(values: &[&str]) -> Option<String> {
    let (first, rest) = values.split_first()?;
    rest.iter()
        .all(|value| value == first)
        .then(|| first.to_string())
}

impl<'a> Fields<'a> {
    fn add_number(&mut self, label: &str, value: &'a str) {
        // Some entries annotate the number inline, e.g.
        // "KDSD-00749 (通常盤) | KDSD-00750 (初回生産限定盤)".
        static ANNOTATED: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^([A-Za-z][A-Za-z0-9._~-]*[0-9][A-Za-z0-9._~-]*)\s*[(（＜](.+)[)）＞]$")
                .expect("valid annotated catalog number pattern")
        });
        if value.contains(['(', '（', '＜']) {
            for part in value.split(['|', '、', '；', ';', '/', '／']) {
                if let Some(captures) = ANNOTATED.captures(part.trim()) {
                    let (_, [number, hint]) = captures.extract();
                    if let Some(kind) = edition(hint) {
                        self.variants.entry(kind).or_default().push(number);
                    }
                }
            }
        } else if !value.contains(['/', '／', '、', ',', '，', ';', '；', '|', '=']) {
            if let Some(kind) = edition(label) {
                self.variants.entry(kind).or_default().push(value);
            } else {
                self.numbers.push(value);
            }
        }
    }

    fn add(&mut self, key: &str, label: &str, value: &'a str) {
        let value = value.trim();
        if value.is_empty() {
            return;
        }
        // Both 品番 → [通常版|ABC-1] and 版本:通常版 → [品番|ABC-1]
        // appear in the archive.
        let (key, label) = match key.split_once([':', '：']) {
            Some(("版本", version)) => (label, version),
            _ => (key, label),
        };
        let key = key.trim().to_ascii_lowercase();
        match key.as_str() {
            "介质" | "媒介" | "媒体" | "版本特性" | "media" | "format" => {
                self.media.push(value);
                if key == "版本特性" {
                    self.editions.extend(
                        value
                            .split(['+', '＋', '/', '／', ',', '，', '、'])
                            .filter(|part| !part.contains("配信限定"))
                            .filter_map(edition),
                    );
                }
            }
            "条形码" | "条型码" | "条码" | "jan" | "jan码" | "janコード" | "ean" | "upc"
            | "barcode" => self.barcodes.push(value),
            "品番" | "编号" | "商品编号" | "商品番号" | "規格品番" | "规格品番" | "目录编号"
            | "产品编号" | "规格产品编号" | "盘号" | "型番" | "番号" | "唱片编号" | "catalog"
            | "catalog number" => self.add_number(label, value),
            "asin" if value.len() == 10 && value.bytes().all(|c| c.is_ascii_alphanumeric()) => {
                self.links.push(SourceLink {
                    url: format!("https://www.amazon.co.jp/dp/{value}"),
                    description: format!("ASIN {label}"),
                    official: false,
                });
            }
            _ if value.contains("://") => {
                let official = matches!(
                    key.as_str(),
                    "官方网站"
                        | "官网"
                        | "官网页面"
                        | "特设"
                        | "特设网站"
                        | "特設サイト"
                        | "公式サイト"
                        | "official website"
                        | "website"
                );
                self.add_urls(value, &format!("{key} {label}"), official);
            }
            _ => {}
        }
    }

    fn add_urls(&mut self, line: &str, heading: &str, official: bool) {
        static URL: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?i)https?://[^\s<>"'|{}\[\]，；。、【】]+"#)
                .expect("valid album URL token pattern")
        });
        let mut offset = 0;
        for found in URL.find_iter(line) {
            let url = found
                .as_str()
                .trim_end_matches(['.', ',', ';', ')', '）', '」']);
            let prefix = line[offset..found.start()].trim();
            self.links.push(SourceLink {
                url: url.replace("&amp;", "&"),
                description: format!("{heading} {prefix}").trim().to_owned(),
                official,
            });
            offset = found.end();
        }
    }

    fn finish(mut self, title: &str, summary: &str) -> ReleaseEvidence {
        // Some shops appear in consecutive lines under a short header,
        // e.g. 【特装版】, 【通常版】 or 【DL版】.
        if summary.contains("://") {
            let mut heading = "";
            for line in summary.lines().map(str::trim) {
                if line.contains("://") {
                    self.add_urls(line, heading, false);
                } else if line.is_empty()
                    || line.starts_with(['【', '['])
                    || matches!(
                        line.to_ascii_lowercase().as_str(),
                        "download" | "digital" | "ダウンロード" | "dl版"
                    )
                {
                    heading = line;
                }
            }
        }
        let mut edition = edition(title).map(str::to_owned);
        if edition.is_none() && self.variants.is_empty() {
            edition = unique(&self.editions);
        }
        // A and B pressings can both say 初回限定盤. Only keep a
        // variant number if the source is unambiguous for that group.
        let variants = self
            .variants
            .into_iter()
            .filter_map(|(kind, numbers)| {
                Some(Variant {
                    edition: kind.to_owned(),
                    catalog_number: unique(&numbers)?,
                })
            })
            .collect();
        ReleaseEvidence {
            catalog_number: unique(&self.numbers),
            barcode: unique(&self.barcodes),
            media_type: media::from_labels(self.media),
            edition,
            variants,
            links: self.links,
        }
    }
}

pub(super) fn archive_release(subject: &Subject) -> ReleaseEvidence {
    let mut fields = Fields::default();
    let mut group = None;
    for line in subject.infobox.lines().map(str::trim) {
        if let Some((key, value)) = line.strip_prefix('|').and_then(|row| row.split_once('=')) {
            group = (value.trim() == "{").then_some(key.trim());
            if group.is_none() {
                fields.add(key.trim(), "", value);
            }
        } else if line == "}" {
            group = None;
        } else if let (Some(key), Some(row)) = (
            group,
            line.strip_prefix('[').and_then(|s| s.strip_suffix(']')),
        ) {
            let (label, value) = row.split_once('|').unwrap_or(("", row));
            fields.add(key, label.trim(), value);
        }
    }
    fields.finish(&subject.name, &subject.summary)
}

/// REST represents the same fields as strings or lists of k/v pairs.
pub(crate) fn rest_release(item: &Value) -> ReleaseEvidence {
    let mut fields = Fields::default();
    for field in item["infobox"].as_array().into_iter().flatten() {
        let Some(key) = field["key"].as_str() else {
            continue;
        };
        if let Some(value) = field["value"].as_str() {
            fields.add(key, "", value);
        }
        for row in field["value"].as_array().into_iter().flatten() {
            if let Some(value) = row["v"].as_str() {
                fields.add(key, row["k"].as_str().unwrap_or_default(), value);
            }
        }
    }
    fields.finish(
        item["name"].as_str().unwrap_or_default(),
        item["summary"].as_str().unwrap_or_default(),
    )
}
