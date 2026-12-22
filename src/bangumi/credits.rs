//! Keep explicit person links ahead of ambiguous free-text credits.

use super::{duration_seconds, AlbumDetails, ArtistProfile, Link, Track};
use crate::cache::CreditInput;
use regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

const MAX_DESCRIPTION_NAME: usize = 80;

// Keep in sync with data_enrichment/bangumi.py and Bangumi's
// subject_staffs.yml. In particular, 3001 does not imply singing.
fn position_role(position: u32) -> &'static str {
    match position {
        3001 => "artist",
        3002 => "producer",
        3003 => "composer",
        3004 => "label",
        3005 => "original_work",
        3006 => "lyricist",
        3007 => "recording",
        3008 => "arranger",
        3009 => "illustrator",
        3010 => "script",
        3011 => "publisher",
        3012 => "mastering",
        3013 => "mixing",
        3014 => "instrumentalist",
        3015 => "vocalist",
        3016 => "narration",
        3017 => "vocal_editing",
        3018 => "vocal_direction",
        3019 => "guest",
        3020 => "sound_director",
        3021 => "choir",
        3022 => "backing_vocals",
        3023 => "designer",
        _ => "other",
    }
}

fn text_role(label: &str) -> Option<&'static str> {
    Some(match label.trim().to_ascii_lowercase().as_str() {
        "作词" | "作詞" | "作詩" | "作詞者" | "歌詞作者" | "词" | "詞" | "填词" | "lyrics"
        | "lyricist" | "lyric" => "lyricist",
        "作曲" | "作曲者" | "曲" | "composition" | "composer" | "music" => "composer",
        "编曲" | "編曲" | "編曲者" | "arrangement" | "arranger" | "arrange" => "arranger",
        "主唱" | "演唱" | "歌" | "歌手" | "歌唱" | "声乐" | "vocal" | "vocals" | "singer" => {
            "vocalist"
        }
        "艺术家" | "表演者" | "artist" => "artist",
        "厂牌" | "label" => "label",
        "发行方" | "发行商" | "出版者" | "出版方" | "publisher" => "publisher",
        "社团" | "サークル" | "circle" => "circle",
        "录音" => "recording",
        "插图" | "插画" | "illustration" => "illustrator",
        "制作人" | "producer" => "producer",
        "母带制作" | "mastering" => "mastering",
        "混音" | "mix" | "mixing" => "mixing",
        "乐器" => "instrumentalist",
        "设计" | "design" => "designer",
        "声优" | "声優" | "cv" => "voice_actor",
        "remix" => "remixer",
        _ => return None,
    })
}

fn applies_to(spec: &str, (disc, track): (u32, u32), max_disc: u32) -> bool {
    spec.split([',', '，', '、']).any(|part| {
        let range = match part.trim().split_once('.') {
            Some((number, range)) if number.parse::<u32>() == Ok(disc) => range,
            None if max_disc == 1 => part.trim(),
            _ => return false,
        };
        let (first, last) = range.split_once(['-', '~']).unwrap_or((range, range));
        match (first.parse::<u32>(), last.parse::<u32>()) {
            (Ok(first), Ok(last)) if first > 0 => (first..=last).contains(&track),
            _ => false,
        }
    })
}

fn linked_credits<'a>(
    links: impl Iterator<Item = &'a Link>,
    people: &HashMap<u64, ArtistProfile>,
) -> Vec<CreditInput> {
    let mut credits = Vec::new();
    for link in links {
        let Some(person) = people.get(&link.person_id) else {
            continue;
        };
        let role = position_role(link.position);
        if credits.iter().any(|credit: &CreditInput| {
            credit.role == role
                && credit
                    .artist
                    .as_ref()
                    .is_some_and(|artist| artist.artist_id == person.artist_id)
        }) {
            continue;
        }
        credits.push(CreditInput {
            name: person.name.clone(),
            artist: Some(person.clone()),
            role: role.to_owned(),
            raw_role: Some(link.position.to_string()),
            source: "subject-persons".to_owned(),
        });
    }
    credits
}

fn add_text(credits: &mut Vec<CreditInput>, raw: &str, name: &str, source: &str) {
    let labels = match raw {
        "作編曲" | "作编曲" => "作曲/編曲",
        _ => raw,
    };
    for role in labels
        .split(['&', '＆', '・', '･', '／', '/', '、'])
        .filter_map(text_role)
    {
        if credits
            .iter()
            .any(|credit| credit.role == role && (credit.artist.is_some() || credit.name == name))
        {
            continue;
        }
        credits.push(CreditInput {
            artist: None,
            name: name.to_owned(),
            role: role.to_owned(),
            raw_role: Some(raw.to_owned()),
            source: source.to_owned(),
        });
    }
}

fn unique_name(credits: &[CreditInput], role: &str) -> Option<String> {
    let mut entries = credits.iter().filter(|credit| credit.role == role);
    let first = entries.next()?;
    entries.next().is_none().then(|| first.name.clone())
}

pub(super) fn fill_album(
    details: &mut AlbumDetails,
    infobox: &str,
    links: &[Link],
    people: &HashMap<u64, ArtistProfile>,
) {
    let mut credits = linked_credits(links.iter(), people);
    for line in infobox.lines() {
        let Some((key, value)) = line.trim().trim_start_matches('|').split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        if value.is_empty() || value.starts_with('{') {
            continue;
        }
        match key {
            "中文名" if details.title_cn.is_none() => details.title_cn = Some(value.to_owned()),
            "英文名" => details.title_en = Some(value.to_owned()),
            "版本特性" => details.album_type = Some(value.to_owned()),
            "碟片数量" => details.disc_count = value.parse().ok().filter(|n| *n > 0),
            "播放时长" | "时长" => {
                details.duration_raw = Some(value.to_owned());
                details.duration_seconds = duration_seconds(value);
            }
            "厂牌" => details.label = Some(value.to_owned()),
            "发行方" | "发行商" | "出版者" | "出版方" => {
                details.publisher = Some(value.to_owned())
            }
            "艺术家" | "歌手" if details.album_artist.is_none() => {
                details.album_artist = Some(value.to_owned())
            }
            _ => {}
        }
        add_text(&mut credits, key, value, "subject.infobox");
    }
    details.label = details
        .label
        .take()
        .or_else(|| unique_name(&credits, "label"));
    details.publisher = details
        .publisher
        .take()
        .or_else(|| unique_name(&credits, "publisher"));
    details.circle = unique_name(&credits, "circle");
    details.credits = (!credits.is_empty()).then_some(credits);
}

pub(super) fn track_credits(
    track: &Track,
    max_disc: u32,
    links: &[Link],
    people: &HashMap<u64, ArtistProfile>,
) -> Option<Vec<CreditInput>> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:^|[\s、,，／/;；])(\p{L}+(?:\s*[&＆・･／/、]\s*\p{L}+)*)\s*[:：]\s*")
            .expect("valid description credit pattern")
    });
    static INVALID: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[:：。；;\t<>{}]|作曲|編曲|编曲|作词|作詞|原曲|演唱|主唱")
            .expect("valid credit exclusion pattern")
    });
    let matched = links.iter().filter(|link| {
        !link.appear_eps.is_empty() && applies_to(&link.appear_eps, track.key, max_disc)
    });
    let mut credits = linked_credits(matched, people);
    for line in track.description.lines() {
        let mut tags = TAG.captures_iter(line).peekable();
        while let Some(tag) = tags.next() {
            let end = tags
                .peek()
                .map_or(line.len(), |next| next.get(0).expect("full match").start());
            let raw = &tag[1];
            let name = line[tag.get(0).expect("full match").end()..end]
                .trim_matches([' ', '/', '／', '、', '，', ',', ';', '；', '\t', '　']);
            if name.is_empty()
                || name.chars().count() > MAX_DESCRIPTION_NAME
                || INVALID.is_match(name)
            {
                continue;
            }
            add_text(&mut credits, raw, name, "episode.description");
        }
    }
    (!credits.is_empty()).then_some(credits)
}
