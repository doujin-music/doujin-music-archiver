//! Interpret explicit medium labels, never disc counts or album titles.

use unicode_normalization::UnicodeNormalization;

/// Combine labels across discs, including bonus video discs. A video
/// disc alone or several unrelated physical formats is ambiguous.
pub(crate) fn from_labels<'a>(labels: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut cd = false;
    let mut cdr = false;
    let mut vinyl = false;
    let mut cassette = false;
    let mut dvd = false;
    let mut bluray = false;
    for label in labels {
        let value: String = label.nfkc().flat_map(char::to_lowercase).collect();
        let value = value
            .replace(['‐', '‑', '−', 'ー'], "-")
            .replace("cd-rom", "data")
            .replace("video cd", "vcd")
            .replace("compact disc", "cd")
            .replace("cd-r", "cdr")
            .replace("blu-ray", "bluray");
        vinyl |= value.contains("黑胶") || value.contains("黑膠") || value.contains("アナログ盤");
        cassette |= value.contains("磁带") || value.contains("カセット");
        // Numeric prefixes such as 2CD and suffixes such as CD1 are
        // common, but SACD, VCD and strings like ABCD aren't CD labels.
        for token in value.split(|c: char| !c.is_ascii_alphabetic()) {
            match token {
                "cd" | "xcd" => cd = true,
                "cdr" => cdr = true,
                "vinyl" | "lp" => vinyl = true,
                "cassette" => cassette = true,
                "dvd" => dvd = true,
                "bluray" | "bd" => bluray = true,
                _ => {}
            }
        }
    }
    let format = match (cd, cdr, vinyl, cassette) {
        (true, false, false, false) if bluray && !dvd => "CD+Blu-ray",
        (true, false, false, false) if dvd && !bluray => "CD+DVD",
        (true, false, false, false) => "CD",
        (false, true, false, false) => "CD-R",
        (false, false, true, false) => "Vinyl",
        (false, false, false, true) => "Cassette",
        _ => return None,
    };
    Some(format.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_explicit_media_from_generic_audio_and_video() {
        for (label, expected) in [
            ("CD, Digital", "CD"),
            ("2ＣＤ＋ＢＤ", "CD+Blu-ray"),
            ("CD-R", "CD-R"),
            ("VINYL", "Vinyl"),
            ("磁带", "Cassette"),
        ] {
            assert_eq!(from_labels([label]).as_deref(), Some(expected));
        }
        assert_eq!(
            from_labels(["CD1", "CD2", "DVD"]).as_deref(),
            Some("CD+DVD")
        );
        for label in [
            "Audio", "DVD", "Blu-ray", "CD-ROM", "Digital", "VCD", "ABCD",
        ] {
            assert_eq!(from_labels([label]), None, "{label}");
        }
        assert_eq!(from_labels(["Vinyl", "CD"]), None);
    }
}
