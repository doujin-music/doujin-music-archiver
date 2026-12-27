//! Equivalent CJK spellings for interactive search only.

use std::collections::HashMap;
use std::sync::LazyLock;

const GROUPS: &str = include_str!("../../../shared/han-variants.txt");

static VARIANTS: LazyLock<HashMap<char, &'static str>> = LazyLock::new(|| {
    GROUPS
        .lines()
        .filter(|line| !line.starts_with('#'))
        .flat_map(|group| group.chars().map(move |ch| (ch, group)))
        .collect()
});

fn group(ch: char) -> Option<&'static str> {
    if ch < '一' {
        return None;
    }
    VARIANTS.get(&ch).copied()
}

pub(super) fn has_variants(text: &str) -> bool {
    text.chars().any(|ch| group(ch).is_some())
}

pub(super) fn fold(text: &str) -> String {
    text.chars()
        .map(|ch| group(ch).and_then(|s| s.chars().next()).unwrap_or(ch))
        .collect()
}

// Only expand an indexed trigram or a shorter literal. A whole phrase
// could have exponentially many mixed-script spellings.
pub(super) fn spellings(chars: &[char]) -> Vec<String> {
    debug_assert!(chars.len() <= 3);
    let mut words = vec![String::new()];
    for &ch in chars {
        if let Some(variants) = group(ch) {
            words = words
                .iter()
                .flat_map(|prefix| variants.chars().map(move |v| format!("{prefix}{v}")))
                .collect();
        } else {
            for word in &mut words {
                word.push(ch);
            }
        }
    }
    words
}

pub(super) fn alternatives(text: &str) -> Vec<String> {
    let chars: Vec<_> = text.chars().take(3).collect();
    if chars.len() >= 3 || !has_variants(text) {
        return Vec::new();
    }
    let mut words = spellings(&chars);
    words.retain(|word| word != text);
    words
}

pub(super) fn expansion_count(chars: &[char]) -> usize {
    chars
        .iter()
        .map(|&c| group(c).map_or(1, |s| s.chars().count()))
        .product()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn groups_are_disjoint_and_trigram_expansion_is_bounded() {
        let mut seen = HashSet::new();
        for group in GROUPS.lines().filter(|s| !s.starts_with('#')) {
            assert!((2..=4).contains(&group.chars().count()));
            for ch in group.chars() {
                assert!(ch >= '一' && seen.insert(ch), "{group}");
            }
        }
        assert_eq!(fold("亚咲花"), fold("亜咲花"));
        assert_ne!(fold("白咲花"), fold("亜咲花"));
    }
}
