//! A single spelling error in a word, checked after literal search misses.

use super::{han, trigrams};
use regex::Regex;

const MIN_CJK: usize = 3;
const MIN_OTHER: usize = 4;
const MAX_LENGTH: usize = 48;

#[derive(Clone)]
pub(super) struct Pattern {
    letters: Vec<char>,
    minimum: usize,
}

impl Pattern {
    pub(super) fn new(text: &str) -> Option<Self> {
        if !text.chars().all(|ch| ch.is_alphabetic() || ch == ' ') {
            return None;
        }
        let minimum = if text
            .chars()
            .any(|c| matches!(c, 'ぁ'..='ヿ' | '㐀'..='鿿' | '豈'..='﫿'))
        {
            MIN_CJK
        } else {
            MIN_OTHER
        };
        let letters: Vec<_> = text.chars().collect();
        (letters.len() <= MAX_LENGTH && letters.iter().filter(|&&c| c != ' ').count() >= minimum)
            .then_some(Self { letters, minimum })
    }

    pub(super) fn len(&self) -> usize {
        self.letters.len()
    }

    // One edit, including swapping neighbors, cannot touch both ends
    // when the two trigrams are separated by at least one character.
    pub(super) fn postings(&self) -> Option<String> {
        let n = self.len();
        if n < 7 {
            return None;
        }
        let left = trigrams(&self.letters[..3].iter().collect::<String>())?;
        let right = trigrams(&self.letters[n - 3..].iter().collect::<String>())?;
        Some(format!("({left} OR {right})"))
    }

    // A short miss may have no intact trigram. Reject documents before
    // decoding their fields. ABC retains AB, BC, or A followed by C
    // with at most one intervening character. ABCD can also become ACBD.
    pub(super) fn prefilter(&self) -> Result<Regex, regex::Error> {
        let letters = &self.letters;
        let n = self.len();
        let group = |ch| {
            let variants = han::spellings(&[ch]).join("");
            format!("[{variants}]")
        };
        let left = format!("{}{}", group(letters[0]), group(letters[1]));
        let right = format!("{}{}", group(letters[n - 2]), group(letters[n - 1]));
        let expression = match n {
            3 => format!(
                "{left}|{right}|{}.?{}",
                group(letters[0]),
                group(letters[2])
            ),
            4 => format!("{left}|{right}|{}{}", group(letters[0]), group(letters[2])),
            _ => format!("{left}|{right}"),
        };
        Regex::new(&expression)
    }

    pub(super) fn matches(&self, value: &str) -> bool {
        let separator = |ch: char| !ch.is_alphanumeric();
        let trimmed = value.trim_matches(separator);
        self.matches_word(trimmed)
            || (trimmed.contains(separator)
                && trimmed.split(separator).any(|s| self.matches_word(s)))
    }

    fn matches_word(&self, word: &str) -> bool {
        if word.len() < self.minimum || word.len() > (self.len() + 1) * 4 {
            return false;
        }
        let length = word.chars().count();
        if length < self.minimum
            || length > MAX_LENGTH
            || length.abs_diff(self.len()) > 1
            || !word.chars().all(|ch| ch.is_alphabetic() || ch == ' ')
            || word.chars().filter(|&ch| ch != ' ').count() < self.minimum
        {
            return false;
        }
        let mut actual = word.chars();
        let mut edited = false;
        let mut expected = self.letters.iter().copied();
        loop {
            match (expected.next(), actual.next()) {
                (None, None) => return true,
                (Some(a), Some(b)) if a == b => continue,
                _ if edited => return false,
                (None, _) | (_, None) => return true,
                (Some(a), Some(b)) => {
                    edited = true;
                    if self.len() > length {
                        return expected.next() == Some(b) && expected.eq(actual);
                    }
                    if self.len() < length {
                        return actual.next() == Some(a) && expected.eq(actual);
                    }
                    if expected.clone().next() == Some(b) && actual.clone().next() == Some(a) {
                        expected.next();
                        actual.next();
                    }
                }
            }
        }
    }
}
