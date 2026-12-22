//! Read line-synchronized LRC without changing the submitted text.

use anyhow::{ensure, Context, Result};
use serde::Serialize;

// Each time tag duplicates its line in the JSON response.
const MAX_LINES: usize = 20_000;
const MAX_EXPANDED_BYTES: usize = 4 * 1024 * 1024;

/// A display cue. Empty text clears the preceding line.
#[derive(Debug, Serialize)]
pub struct LyricLine {
    /// Milliseconds from the beginning of the track, including offset.
    pub time_ms: u64,
    /// Text following the time tags.
    pub text: String,
}

fn parse_timestamp(tag: &str) -> Result<u64> {
    let (minutes, rest) = tag.split_once(':').context("expected [mm:ss.xx]")?;
    let (seconds, fraction) = match rest.split_once(['.', ':']) {
        Some((seconds, fraction)) => {
            ensure!(
                (1..=3).contains(&fraction.len()) && fraction.bytes().all(|b| b.is_ascii_digit()),
                "expected 1–3 fractional digits"
            );
            let scale = match fraction.len() {
                1 => 100,
                2 => 10,
                _ => 1,
            };
            (seconds, fraction.parse::<u64>()? * scale)
        }
        None => (rest, 0),
    };
    ensure!(
        minutes.bytes().all(|b| b.is_ascii_digit())
            && seconds.len() == 2
            && seconds.bytes().all(|b| b.is_ascii_digit()),
        "expected [mm:ss.xx]"
    );
    let minutes = minutes.parse::<u32>()?;
    let seconds = seconds.parse::<u64>()?;
    ensure!(seconds < 60, "LRC seconds must be in 00–59");
    Ok((u64::from(minutes) * 60 + seconds) * 1000 + fraction)
}

pub(super) fn parse_lrc(body: &str) -> Result<Vec<LyricLine>> {
    let mut offset = None;
    let mut lines = Vec::new();
    let mut expanded_bytes = 0usize;
    for (index, raw) in body.trim_start_matches('\u{feff}').lines().enumerate() {
        let number = index + 1;
        let mut text = raw.trim();
        if text.is_empty() {
            continue;
        }
        if let Some((key, value)) = metadata_tag(text) {
            if key.eq_ignore_ascii_case("offset") {
                ensure!(offset.is_none(), "duplicate LRC offset on line {number}");
                offset = Some(value.trim().parse::<i32>().with_context(|| {
                    format!("expected an offset in milliseconds on LRC line {number}")
                })?);
            }
            continue;
        }
        let mut times = Vec::new();
        while let Some(rest) = text.strip_prefix('[') {
            if !times.is_empty() && !rest.starts_with(|c: char| c.is_ascii_digit()) {
                break;
            }
            let (tag, remaining) = rest
                .split_once(']')
                .with_context(|| format!("unterminated time tag on LRC line {number}"))?;
            let time_ms = parse_timestamp(tag)
                .with_context(|| format!("invalid time tag on LRC line {number}"))?;
            ensure!(times.len() + lines.len() < MAX_LINES, "too many LRC cues");
            times.push(time_ms);
            text = remaining.trim_start();
        }
        ensure!(!times.is_empty(), "missing time tag on LRC line {number}");
        expanded_bytes = expanded_bytes.saturating_add(times.len().saturating_mul(text.len()));
        ensure!(
            expanded_bytes <= MAX_EXPANDED_BYTES,
            "expanded LRC is too large"
        );
        lines.extend(times.into_iter().map(|time_ms| LyricLine {
            time_ms,
            text: text.to_owned(),
        }));
    }
    ensure!(
        lines.iter().any(|line| !line.text.is_empty()),
        "LRC must include at least one nonempty timed line"
    );
    // A positive LRC offset advances the display, even when declared
    // after the final cue. Sort before clamping at the track start.
    lines.sort_by_key(|line| line.time_ms);
    if let Some(offset) = offset {
        for line in &mut lines {
            line.time_ms = line.time_ms.saturating_add_signed(-i64::from(offset));
        }
    }
    Ok(lines)
}

fn metadata_tag(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.strip_prefix('[')?.strip_suffix(']')?.split_once(':')?;
    if !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphabetic()) && !value.contains(']') {
        Some((key, value))
    } else {
        None
    }
}
