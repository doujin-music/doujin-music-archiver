use crate::cache::{normalize_circle_key, MetadataCache};
use crate::models::{AlbumMetadata, ProviderKind};
use crate::providers::{ProviderClient, SearchQuery};

pub const MIN_ACCEPT_CONFIDENCE: f64 = 0.45;

#[derive(Debug, Clone)]
pub struct ResolutionOutcome {
    pub matched: Option<AlbumMetadata>,
    pub warnings: Vec<String>,
}

/// Query local SQLite catalog first, then configured online providers in priority order,
/// score candidates against local hints, reject low-confidence false positives,
/// and enrich missing fields from corroborating matches.
pub fn resolve_album_metadata(
    providers: &[ProviderKind],
    query: &SearchQuery,
    client: &mut ProviderClient,
    cache: &MetadataCache,
) -> ResolutionOutcome {
    resolve_album_metadata_inner(providers, query, Some(client), cache)
}

/// Resolve album metadata strictly from the local SQLite `catalog_*` tables without
/// making any outbound HTTP requests.
pub fn resolve_album_metadata_offline(
    providers: &[ProviderKind],
    query: &SearchQuery,
    cache: &MetadataCache,
) -> ResolutionOutcome {
    resolve_album_metadata_inner(providers, query, None, cache)
}

fn resolve_album_metadata_inner(
    providers: &[ProviderKind],
    query: &SearchQuery,
    client: Option<&mut ProviderClient>,
    cache: &MetadataCache,
) -> ResolutionOutcome {
    let mut warnings = Vec::new();
    let mut scored_candidates: Vec<AlbumMetadata> = Vec::new();

    match cache.search_catalog_candidates(
        query.catalog_number.as_deref(),
        &query.title,
        providers,
        12,
    ) {
        Ok(local_candidates) => {
            for mut cand in local_candidates {
                cand.confidence = score_candidate_with_cache(&cand, query, Some(cache));
                if cand.confidence >= MIN_ACCEPT_CONFIDENCE {
                    scored_candidates.push(cand);
                }
            }
        }
        Err(err) => {
            warnings.push(format!("local catalog lookup skipped: {err}"));
        }
    }

    let has_strong_local = scored_candidates.iter().any(|c| {
        c.confidence >= 0.85
            && !c.tracks.is_empty()
            && c.tracks.iter().any(|t| t.original.is_some())
    });

    if !has_strong_local {
        if let Some(http_client) = client {
            for &provider in providers {
                match http_client.search_provider(provider, query, cache) {
                    Ok(candidates) => {
                        for mut cand in candidates {
                            cand.confidence = score_candidate_with_cache(&cand, query, Some(cache));
                            if cand.confidence >= MIN_ACCEPT_CONFIDENCE {
                                scored_candidates.push(cand);
                            }
                        }
                        // Early stop once a high-confidence match (>= 0.85) includes lineage
                        if scored_candidates.iter().any(|c| {
                            c.confidence >= 0.85 && c.tracks.iter().any(|t| t.original.is_some())
                        }) {
                            break;
                        }
                    }
                    Err(err) => {
                        warnings.push(format!("provider {provider} skipped: {err}"));
                    }
                }
            }
        }
    }

    if scored_candidates.is_empty() {
        return ResolutionOutcome {
            matched: None,
            warnings,
        };
    }

    scored_candidates.sort_by(|a, b| {
        b.confidence
            .partial_cmp(&a.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut primary = scored_candidates.remove(0);

    // Enrich missing fields (None only) from corroborating candidates that match the same release
    for secondary in &scored_candidates {
        if !is_corroborating_release(&primary, secondary) {
            continue;
        }
        if primary.catalog_number.is_none() {
            primary.catalog_number = secondary.catalog_number.clone();
        }
        if primary.event_name.is_none() {
            primary.event_name = secondary.event_name.clone();
        }
        if primary.release_date.is_none() {
            primary.release_date = secondary.release_date.clone();
        }
        if primary.cover_url.is_none() {
            primary.cover_url = secondary.cover_url.clone();
        }
        if primary.circle.is_none() {
            primary.circle = secondary.circle.clone();
        }
        for sec_trk in &secondary.tracks {
            if let Some(pri_trk) = primary.tracks.iter_mut().find(|t| {
                t.disc_number == sec_trk.disc_number && t.track_number == sec_trk.track_number
            }) {
                if pri_trk.original.is_none() && sec_trk.original.is_some() {
                    pri_trk.original = sec_trk.original.clone();
                }
                if pri_trk.artist.is_none() && sec_trk.artist.is_some() {
                    pri_trk.artist = sec_trk.artist.clone();
                }
            }
        }
    }

    ResolutionOutcome {
        matched: Some(primary),
        warnings,
    }
}

pub fn score_candidate(cand: &AlbumMetadata, query: &SearchQuery) -> f64 {
    score_candidate_with_cache(cand, query, None)
}

fn score_candidate_with_cache(
    cand: &AlbumMetadata,
    query: &SearchQuery,
    cache: Option<&MetadataCache>,
) -> f64 {
    let mut points: f64 = 0.0;

    // 1. Catalog number match (strongest identifier: up to 0.50)
    if let (Some(q_cat), Some(c_cat)) = (&query.catalog_number, &cand.catalog_number) {
        let q_norm = normalize_catalog(q_cat);
        let c_norm = normalize_catalog(c_cat);
        if !q_norm.is_empty() && q_norm == c_norm {
            points += 0.50;
        }
    }

    // 2. Title similarity (up to 0.35)
    let title_sim = string_similarity(&query.title, &cand.title);
    points += 0.35 * title_sim;

    // 3. Track count alignment (up to 0.20)
    if query.expected_tracks > 0 && !cand.tracks.is_empty() {
        let diff = (cand.tracks.len() as isize - query.expected_tracks as isize).unsigned_abs();
        if diff == 0 {
            points += 0.20;
        } else if diff == 1 {
            points += 0.08;
        } else if diff >= 4 {
            points -= 0.15;
        }
    }

    // 4. Circle / artist alias match (up to 0.15)
    if let Some(q_circle) = &query.circle {
        let q_norm = normalize_circle_key(q_circle);
        let q_canon_norm = cache
            .and_then(|db| db.resolve_canonical_circle(q_circle).ok().flatten())
            .map(|c| normalize_circle_key(&c));
        if !q_norm.is_empty() {
            let matches_key = |val: &str| -> bool {
                let vn = normalize_circle_key(val);
                vn == q_norm || q_canon_norm.as_deref() == Some(vn.as_str())
            };
            let matched_circle = cand.circle.as_deref().map(matches_key).unwrap_or(false)
                || cand.circle_aliases.iter().any(|a| matches_key(a))
                || cand
                    .album_artist
                    .as_deref()
                    .map(|a| {
                        let an = normalize_circle_key(a);
                        an.contains(&q_norm)
                            || q_canon_norm
                                .as_deref()
                                .map(|qc| !qc.is_empty() && an.contains(qc))
                                .unwrap_or(false)
                    })
                    .unwrap_or(false);
            if matched_circle {
                points += 0.15;
            }
        }
    }

    // 5. Small bonus if original song lineage is populated (+0.05)
    if cand.tracks.iter().any(|t| t.original.is_some()) {
        points += 0.05;
    }

    (points.clamp(0.0, 1.0) * 1000.0).round() / 1000.0
}

fn is_corroborating_release(a: &AlbumMetadata, b: &AlbumMetadata) -> bool {
    if let (Some(ca), Some(cb)) = (&a.catalog_number, &b.catalog_number) {
        let na = normalize_catalog(ca);
        let nb = normalize_catalog(cb);
        if !na.is_empty() && na == nb {
            return true;
        }
    }
    string_similarity(&a.title, &b.title) >= 0.80
        && (a.tracks.is_empty() || b.tracks.is_empty() || a.tracks.len() == b.tracks.len())
}

pub fn normalize_catalog(cat: &str) -> String {
    cat.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

fn string_similarity(a: &str, b: &str) -> f64 {
    let na = normalize_circle_key(a);
    let nb = normalize_circle_key(b);
    if na.is_empty() || nb.is_empty() {
        return 0.0;
    }
    if na == nb {
        return 1.0;
    }
    if na.contains(&nb) || nb.contains(&na) {
        let shorter = na.chars().count().min(nb.chars().count()) as f64;
        let longer = na.chars().count().max(nb.chars().count()) as f64;
        return (0.75 + 0.25 * (shorter / longer)).min(0.98);
    }

    // Character bigram Dice coefficient
    let bg_a = char_bigrams(&na);
    let bg_b = char_bigrams(&nb);
    if bg_a.is_empty() || bg_b.is_empty() {
        return 0.0;
    }
    let mut inter = 0usize;
    let mut used = vec![false; bg_b.len()];
    for x in &bg_a {
        if let Some((idx, _)) = bg_b.iter().enumerate().find(|(i, y)| !used[*i] && *y == x) {
            used[idx] = true;
            inter += 1;
        }
    }
    (2.0 * inter as f64) / ((bg_a.len() + bg_b.len()) as f64)
}

fn char_bigrams(s: &str) -> Vec<(char, char)> {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() < 2 {
        return chars.into_iter().map(|c| (c, '_')).collect();
    }
    chars.windows(2).map(|w| (w[0], w[1])).collect()
}
