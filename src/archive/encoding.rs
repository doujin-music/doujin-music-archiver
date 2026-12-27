use chardetng::EncodingDetector;
use encoding_rs::{Encoding, EUC_JP, GB18030, SHIFT_JIS, UTF_16BE, UTF_16LE, UTF_8, WINDOWS_1252};
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedText {
    pub text: String,
    pub encoding: String,
    pub had_errors: bool,
}

/// Decode raw text bytes (e.g. `.cue` or `.txt` files) with BOM handling and
/// linguistic scoring so Shift-JIS / EUC-JP / GB18030 / UTF-8 are distinguished accurately.
pub fn decode_text_bytes(bytes: &[u8]) -> DecodedText {
    if bytes.is_empty() {
        return DecodedText {
            text: String::new(),
            encoding: "UTF-8".to_string(),
            had_errors: false,
        };
    }

    if let Some(stripped) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        let (cow, _, had_errors) = UTF_8.decode(stripped);
        return DecodedText {
            text: cow.into_owned(),
            encoding: "UTF-8-BOM".to_string(),
            had_errors,
        };
    }

    if let Some(stripped) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let (cow, _, had_errors) = UTF_16LE.decode(stripped);
        return DecodedText {
            text: cow.into_owned(),
            encoding: "UTF-16LE".to_string(),
            had_errors,
        };
    }

    if let Some(stripped) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let (cow, _, had_errors) = UTF_16BE.decode(stripped);
        return DecodedText {
            text: cow.into_owned(),
            encoding: "UTF-16BE".to_string(),
            had_errors,
        };
    }

    if let Ok(valid_utf8) = std::str::from_utf8(bytes) {
        return DecodedText {
            text: valid_utf8.to_string(),
            encoding: "UTF-8".to_string(),
            had_errors: false,
        };
    }

    let mut detector = EncodingDetector::new();
    detector.feed(bytes, true);
    let guessed = detector.guess(None, true);

    let candidates: [&'static Encoding; 5] = [SHIFT_JIS, EUC_JP, GB18030, guessed, WINDOWS_1252];
    let mut best: Option<(i64, DecodedText)> = None;

    for enc in candidates {
        let (cow, _, had_errors) = enc.decode(bytes);
        let text = cow.into_owned();
        let mut score = score_cjk_jp_text(&text);
        if had_errors {
            score -= 500;
        }
        if enc == SHIFT_JIS {
            // Slight tie-breaker preference for Shift_JIS on Japanese doujin rips
            score += 3;
        }
        let candidate = DecodedText {
            text,
            encoding: enc.name().to_string(),
            had_errors,
        };
        match &best {
            None => best = Some((score, candidate)),
            Some((best_score, _)) if score > *best_score => best = Some((score, candidate)),
            _ => {}
        }
    }

    best.map(|(_, d)| d).unwrap_or_else(|| {
        let (cow, _, had_errors) = UTF_8.decode(bytes);
        DecodedText {
            text: cow.into_owned(),
            encoding: "UTF-8".to_string(),
            had_errors,
        }
    })
}

/// Recover strings whose raw Shift-JIS or UTF-8 bytes were previously misdecoded as
/// GBK/GB18030 (common when extracting Japanese ZIPs on Chinese Windows),
/// Windows-1252/Latin-1, or Shift-JIS.
/// Returns `(recovered_string, was_repaired)`.
pub fn recover_mojibake_str(input: &str) -> (String, bool) {
    if input.is_empty() || input.is_ascii() {
        return (input.to_string(), false);
    }

    let baseline_score = score_cjk_jp_text(input);
    let mut best_text = input.to_string();
    let mut best_score = baseline_score;

    // Pairings: (wrong_decoder_used_earlier, actual_original_encoding)
    let recovery_routes: [(&'static Encoding, &'static Encoding); 4] = [
        (GB18030, SHIFT_JIS),
        (WINDOWS_1252, SHIFT_JIS),
        (SHIFT_JIS, UTF_8),
        (GB18030, UTF_8),
    ];

    for (wrong_enc, target_enc) in recovery_routes {
        let (raw_bytes, _, encode_had_unmappable) = wrong_enc.encode(input);
        if encode_had_unmappable {
            continue;
        }
        let (decoded_cow, _, decode_had_errors) = target_enc.decode(&raw_bytes);
        if decode_had_errors {
            continue;
        }
        let candidate = decoded_cow.into_owned();
        if candidate == input || candidate.contains('\u{FFFD}') {
            continue;
        }
        let candidate_score = score_cjk_jp_text(&candidate);
        // Require a clear linguistic improvement margin to avoid false positives on valid CJK names
        if candidate_score >= best_score + 12 {
            best_score = candidate_score;
            best_text = candidate;
        }
    }

    // Also test pure Latin-1 (ISO-8859-1 byte-for-codepoint U+0000..=U+00FF) -> Shift_JIS / UTF-8
    if input.chars().all(|c| (c as u32) <= 0xFF) {
        let raw_bytes: Vec<u8> = input.chars().map(|c| c as u8).collect();
        for target_enc in [SHIFT_JIS, UTF_8] {
            let (decoded_cow, _, decode_had_errors) = target_enc.decode(&raw_bytes);
            if !decode_had_errors {
                let candidate = decoded_cow.into_owned();
                let candidate_score = score_cjk_jp_text(&candidate);
                if candidate_score >= best_score + 12 {
                    best_score = candidate_score;
                    best_text = candidate;
                }
            }
        }
    }

    let repaired = best_text != input;
    (best_text, repaired)
}

const COMMON_GBK_81_HANZI: &[char] = &[
    '下', '上', '丈', '三', '不', '与', '世', '丘', '丙', '業', '叢', '東', '丝', '丢', '两', '严',
    '丧', '个', '中', '丰', '串', '临', '丸', '丹', '为', '主', '丽', '举', '乃', '久', '么', '义',
    '之', '乌', '乍', '乎', '乏', '乐', '乒', '乓', '乔', '乖', '乘', '乙', '九', '乞', '也', '习',
    '乡', '书',
];

const COMMON_GBK_83_HANZI: &[char] = &[
    '傲', '傳', '債', '傷', '傾', '僅', '働', '像', '僑', '僕', '僖', '僚', '僞', '僧', '價', '儀',
    '億', '儉', '儒', '償', '優', '儲', '允', '元', '兄', '充', '兆', '兇', '先', '光', '克', '免',
    '兎', '児', '兑', '兒', '兔',
];

const SJIS_KATAKANA_AS_GBK: &[char] = &[
    '傾', '儖', '僗', '僩', '儘', '儊', '儕', '儗', '僆', '乕', '僘', '僯', '僇', '僠', '儞', '僼',
    '傽', '僀', '儔',
];

const CP1252_MOJIBAKE_PUNCT: &[char] = &[
    'ƒ', '‚', '„', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', 'Ž', '™', 'š', 'œ', 'ž', 'Ÿ',
];

/// Score naturalness of Japanese / Chinese / English music metadata text,
/// rewarding valid Kana & common CJK while penalizing classic mojibake codepoint clusters.
pub fn score_cjk_jp_text(s: &str) -> i64 {
    let mut score: i64 = 0;

    for ch in s.chars() {
        let u = ch as u32;
        if ch == '\u{FFFD}' {
            score -= 200;
        } else if ch.is_control() && !matches!(ch, '\r' | '\n' | '\t') {
            score -= 100;
        } else if ch.is_ascii_alphanumeric()
            || matches!(
                ch,
                ' ' | '-'
                    | '_'
                    | '.'
                    | '!'
                    | '?'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '\''
                    | '"'
                    | '&'
                    | '/'
                    | ':'
                    | '~'
            )
        {
            score += 2;
        } else if (0x3040..=0x309F).contains(&u) || (0x30A0..=0x30FF).contains(&u) {
            // Hiragana & Fullwidth Katakana
            score += 7;
        } else if (0x3000..=0x303F).contains(&u)
            || matches!(
                ch,
                '～' | '〜' | '・' | '「' | '」' | '『' | '』' | '（' | '）' | '！' | '？'
            )
        {
            score += 4;
        } else if (0xFF61..=0xFF9F).contains(&u) {
            // Halfwidth Katakana: frequently produced when UTF-8 or GBK is misread as Shift-JIS
            score -= 9;
        } else if matches!(
            ch,
            '繧' | '繝' | '縺' | '譛' | '譁' | '蜿' | '蜷' | '蛻' | '｡'
        ) {
            // Signature UTF-8-as-Shift-JIS mojibake kanji
            score -= 14;
        } else if (0x4E02..=0x4E5A).contains(&u) && !COMMON_GBK_81_HANZI.contains(&ch) {
            // Rare GBK 0x81 lead-byte ideographs produced by Shift-JIS symbols/hiragana
            score -= 14;
        } else if SJIS_KATAKANA_AS_GBK.contains(&ch) {
            // High-frequency Shift-JIS Katakana bytes misdecoded as GBK (`傾儖僗僩儘儊儕...`)
            score -= 14;
        } else if (0x50B0..=0x513F).contains(&u) && !COMMON_GBK_83_HANZI.contains(&ch) {
            // GBK 0x83 lead-byte rare ideographs mapped from Shift-JIS Katakana
            score -= 15;
        } else if (0x0080..=0x00FF).contains(&u) || CP1252_MOJIBAKE_PUNCT.contains(&ch) {
            // Windows-1252 / Latin-1 high-byte mojibake
            score -= 10;
        } else if (0x4E00..=0x9FFF).contains(&u) {
            // Standard CJK Unified Ideographs
            score += 3;
        } else if (0xFF01..=0xFF5E).contains(&u) {
            score += 2;
        }
    }

    score
}

/// Sanitize a single path component (folder name or file name) for cross-platform safety
/// on Windows, macOS, and Linux while preserving Unicode Japanese/Chinese characters.
pub fn sanitize_filename_component(name: &str) -> String {
    let normalized: String = name.nfkc().collect();
    let mut out = String::with_capacity(normalized.len());
    for ch in normalized.chars() {
        match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => out.push('_'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    let trimmed = out.trim().trim_end_matches('.').trim();
    if trimmed.is_empty() {
        "untitled".to_string()
    } else {
        trimmed.to_string()
    }
}
