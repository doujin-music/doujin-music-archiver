use doujin_music_archiver::cache::{
    CatalogAlbumFilters, CatalogAlbumInput, CatalogTrackInput, MetadataCache,
};

fn album(provider: &str, id: &str, circle: &str, artists: &[&str]) -> CatalogAlbumInput {
    let tracks = artists
        .iter()
        .zip(1..)
        .map(|(artist, track_number)| CatalogTrackInput {
            disc_number: 1,
            track_number,
            title: format!("Track {track_number}"),
            artist: Some((*artist).into()),
            duration_seconds: None,
            song_id: None,
            original_song_id: None,
            original_title: Some("Moon".into()),
            original_artist: Some("Composer".into()),
            original_work: None,
            original_url: None,
        })
        .collect();
    CatalogAlbumInput {
        provider: provider.into(),
        album_id: id.into(),
        title: format!("Concert {id}"),
        circle: Some(circle.into()),
        circle_aliases: Vec::new(),
        album_artist: None,
        catalog_number: None,
        event_name: None,
        release_date: None,
        cover_url: None,
        source_url: None,
        tracks,
    }
}

#[test]
fn singer_matches_album_or_tracks_once_per_album_before_pagination() -> anyhow::Result<()> {
    let cache = MetadataCache::open_in_memory()?;
    let mut solo = album("vocadb", "1", "海", &[]);
    solo.album_artist = Some("Yuki".into());
    cache.upsert_catalog_albums_batch(&[
        solo,
        album("vocadb", "2", "波", &["feat. YUKI", "Yuki & Rei"]),
        album("vocadb", "3", "雪", &["Rei"]),
    ])?;
    cache.upsert_catalog_albums_batch(&[album("bangumi", "2", "氷", &["Sora"])])?;

    let filters = CatalogAlbumFilters {
        artist: Some(" yUk "),
        ..Default::default()
    };
    for (offset, expected) in ["2", "1"].into_iter().enumerate() {
        let (total, page) = cache.query_filtered_catalog_albums(filters, 1, offset)?;
        assert_eq!(total, 2);
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].provider, "vocadb");
        assert_eq!(page[0].album_id, expected);
    }
    for (limit, offset) in [(1, 2), (0, 0)] {
        let (total, page) = cache.query_filtered_catalog_albums(filters, limit, offset)?;
        assert_eq!(total, 2);
        assert!(page.is_empty());
    }
    let composer = CatalogAlbumFilters {
        artist: Some("Composer"),
        ..Default::default()
    };
    assert_eq!(cache.query_filtered_catalog_albums(composer, 5, 0)?.0, 0);
    Ok(())
}

#[test]
fn filters_intersect_and_treat_like_metacharacters_as_text() -> anyhow::Result<()> {
    let cache = MetadataCache::open_in_memory()?;
    cache.upsert_catalog_albums_batch(&[
        album("vocadb", "1", "Sea_海", &["A!%"]),
        album("vocadb", "2", "Sea_海", &["A!X"]),
        album("vocadb", "3", "SeaX海", &["A!%"]),
        album("vocadb", "4", "Sea_海", &["A!%"]),
    ])?;
    cache.upsert_catalog_albums_batch(&[album("bangumi", "1", "Sea_海", &["A!%"])])?;
    let filters = CatalogAlbumFilters {
        provider: Some(" vocadb "),
        keyword: Some("CONCERT 1"),
        circle: Some(" sea_ "),
        artist: Some("a!%"),
    };
    let (total, page) = cache.query_filtered_catalog_albums(filters, 10, 0)?;
    assert_eq!(total, 1);
    assert_eq!(page[0].provider, "vocadb");
    assert_eq!(page[0].album_id, "1");
    let literal = CatalogAlbumFilters {
        keyword: None,
        ..filters
    };
    assert_eq!(cache.query_filtered_catalog_albums(literal, 10, 0)?.0, 2);
    let blank = CatalogAlbumFilters {
        circle: Some(" "),
        artist: Some(""),
        ..literal
    };
    assert_eq!(cache.query_filtered_catalog_albums(blank, 10, 0)?.0, 4);
    Ok(())
}

#[test]
fn keyword_ranks_exact_matches_before_paging_and_keeps_browse_order() -> anyhow::Result<()> {
    let cache = MetadataCache::open_in_memory()?;
    let mut items: Vec<_> = ["Other", "Dream", "Night", "Music", "Dream Live", "A Dream"]
        .iter()
        .zip(1..)
        .map(|(title, id)| {
            let mut item = album("vocadb", &id.to_string(), "Circle", &[]);
            item.title = title.to_string();
            item
        })
        .collect();
    items[0].catalog_number = Some("DREAM".into());
    items[2].tracks = album("vocadb", "3", "Circle", &["Singer"]).tracks;
    items[2].tracks[0].title = "Dream".into();
    items[3].circle = Some("Dream".into());
    cache.upsert_catalog_albums_batch(&items)?;
    for offset in 0..6 {
        let (total, page) = cache.query_catalog_albums(None, Some("dReAm"), 1, offset)?;
        assert_eq!(total, 6);
        assert_eq!(page[0].album_id, (offset + 1).to_string());
    }
    let (_, page) = cache.query_catalog_albums(None, None, 1, 0)?;
    assert_eq!(page[0].album_id, "6");
    Ok(())
}

#[test]
fn keywords_share_album_fields_but_must_match_the_same_track() -> anyhow::Result<()> {
    let cache = MetadataCache::open_in_memory()?;
    let mut record = album("touhoudb", "82", "凋叶棕", &["ayame", "nomico", "nomico"]);
    record.catalog_number = Some("ARCD-0018 / SRCD-2001".into());
    record.event_name = Some("Comiket 74".into());
    record.tracks[0].title = "Rain".into();
    record.tracks[1].title = "Bad Apple!! feat.nomico".into();
    record.tracks[1].original_title = Some("Bad Apple!!".into());
    record.tracks[1].original_work = Some("東方幻想郷".into());
    record.tracks[2].title = "Bad Apple!! (Live)".into();
    cache.upsert_catalog_albums_batch(&[record])?;
    for keyword in [
        "nomico 凋葉棕",
        "Ｃｏｍｉｋｅｔ　74",
        "arcd0018",
        "ＳＲＣＤ 2001",
        "nomico Bad Apple!!",
        "幻想乡",
        "東方",
        "Composer",
    ] {
        let (total, _) = cache.query_catalog_albums(None, Some(keyword), 10, 0)?;
        assert_eq!(total, 1, "{keyword}");
    }
    for keyword in ["ayame Apple", "Rain nomico", "Rain Apple", "Bad Apple!!!"] {
        assert_eq!(
            cache.query_catalog_albums(None, Some(keyword), 10, 0)?.0,
            0,
            "{keyword}"
        );
    }
    let filters = CatalogAlbumFilters {
        keyword: Some("Rain"),
        artist: Some("nomico"),
        ..Default::default()
    };
    assert_eq!(cache.query_filtered_catalog_albums(filters, 10, 0)?.0, 0);
    let (_, page) = cache.query_catalog_albums(None, Some("Bad Apple!!"), 1, 0)?;
    let item = serde_json::to_value(&page[0])?;
    let hit = &item["search_match"];
    assert_eq!(hit["field"], "original_title");
    assert_eq!(hit["value"], "Bad Apple!!");
    assert_eq!(hit["track_count"], 2);
    assert_eq!(hit["track"]["disc_number"], 1);
    assert_eq!(hit["track"]["track_number"], 2);
    assert_eq!(hit["track"]["title"], "Bad Apple!! feat.nomico");
    Ok(())
}

#[test]
fn han_variants_reuse_existing_postings_and_preserve_credit_spelling() -> anyhow::Result<()> {
    let cache = MetadataCache::open_in_memory()?;
    let mut first = album("musicbrainz", "1", "東京音楽", &["亜咲花", "沢野弘之"]);
    first.title = "進撃の巨人".into();
    let mut second = album("musicbrainz", "2", "東京音楽", &["亞咲花"]);
    second.title = "広島の風".into();
    cache.upsert_catalog_albums_batch(&[
        first,
        second,
        album("musicbrainz", "3", "海", &["亚咲花"]),
        album("musicbrainz", "4", "波", &["白咲花"]),
    ])?;
    cache.refresh_search_index()?;
    for name in ["亚咲花", "亜咲花", "亞咲花"] {
        let (total, page) = cache.query_catalog_albums(None, Some(name), 10, 0)?;
        assert_eq!(total, 3, "{name}");
        assert_eq!(page[0].search_match.as_ref().unwrap().value, name);
        assert!(page
            .iter()
            .all(|row| !row.search_match.as_ref().unwrap().approximate));
        assert!(page.iter().all(|row| row.album_id != "4"));
    }
    for keyword in [
        "进击の巨人",
        "進击の巨人",
        "泽野弘之",
        "澤野弘之",
        "广岛の风",
    ] {
        assert_eq!(
            cache.query_catalog_albums(None, Some(keyword), 10, 0)?.0,
            1,
            "{keyword}"
        );
    }
    let filters = CatalogAlbumFilters {
        provider: Some("musicbrainz"),
        keyword: Some("进击 亚咲花"),
        circle: Some("东京音乐"),
        artist: Some("亞咲花"),
    };
    let (total, page) = cache.query_filtered_catalog_albums(filters, 10, 0)?;
    assert_eq!(total, 1);
    assert_eq!(page[0].search_match.as_ref().unwrap().value, "亜咲花");
    assert_eq!(cache.query_catalog_albums(None, Some("亚咲"), 1, 2)?.0, 3);
    assert_eq!(
        cache
            .query_catalog_albums(None, Some("亚咲花 泽野弘之"), 10, 0)?
            .0,
        0
    );
    Ok(())
}

#[test]
fn fuzzy_search_corrects_words_across_fields_without_relaxing_filters() -> anyhow::Result<()> {
    let cache = MetadataCache::open_in_memory()?;
    let mut first = album(
        "musicbrainz",
        "1",
        "上海アリス幻樂団",
        &["亜咲花", "植松伸夫"],
    );
    first.title = "Unfinished Melody".into();
    first.tracks[0].title = "進撃の巨人".into();
    first.tracks[1].title = "Overture".into();
    first.catalog_number = Some("GNCA-1568".into());
    cache.upsert_catalog_albums_batch(&[first])?;
    for (word, expected) in [
        ("亚咲华", "亜咲花"),
        ("进击的巨人", "進撃の巨人"),
        ("上海アリス幻想団", "上海アリス幻樂団"),
        ("Unfinised", "Unfinished Melody"),
        ("Unfinisshed", "Unfinished Melody"),
        ("Melodyy", "Unfinished Melody"),
        ("Meoldy", "Unfinished Melody"),
        ("Unfinished 进击的巨人", "進撃の巨人"),
    ] {
        let (total, page) = cache.query_catalog_albums(None, Some(word), 5, 0)?;
        assert_eq!(total, 1, "{word}");
        let hit = page[0].search_match.as_ref().unwrap();
        assert!(hit.approximate, "{word}");
        assert_eq!(hit.value, expected);
    }
    let filters = CatalogAlbumFilters {
        provider: Some("musicbrainz"),
        artist: Some("亚咲华"),
        circle: Some("上海アリス幻楽団"),
        keyword: Some("进击の巨人"),
    };
    assert_eq!(cache.query_filtered_catalog_albums(filters, 5, 0)?.0, 1);
    for negative in [
        CatalogAlbumFilters {
            provider: Some("bangumi"),
            ..filters
        },
        CatalogAlbumFilters {
            keyword: Some("Overture"),
            ..filters
        },
        CatalogAlbumFilters {
            artist: Some("植松伸父"),
            ..filters
        },
    ] {
        assert_eq!(cache.query_filtered_catalog_albums(negative, 5, 0)?.0, 0);
    }
    for invalid in ["GNCA-1569", "亚华", "Mxl", "曲目完全无关"] {
        assert_eq!(cache.query_catalog_albums(None, Some(invalid), 5, 0)?.0, 0);
    }
    Ok(())
}

#[test]
fn normalized_aliases_expand_search_without_discarding_literal_matches() -> anyhow::Result<()> {
    let cache = MetadataCache::open_in_memory()?;
    let mut item = album("vocadb", "1", "Snow Records", &["初音ミク"]);
    item.title = "千本桜".into();
    item.circle_aliases = vec!["スノー".into(), "White Snow".into()];
    cache.upsert_catalog_albums_batch(&[item])?;
    for keyword in [
        "千本樱",
        "千本櫻",
        "初音みく",
        "ﾐｸ",
        "スノー",
        "すのー",
        "White Snow",
        "スノー みく",
    ] {
        assert_eq!(
            cache.query_catalog_albums(None, Some(keyword), 10, 0)?.0,
            1,
            "{keyword}"
        );
    }
    let filters = CatalogAlbumFilters {
        circle: Some("ｽﾉｰ"),
        ..Default::default()
    };
    assert_eq!(cache.query_filtered_catalog_albums(filters, 10, 0)?.0, 1);
    cache.register_circle_aliases("Snow Records", &["Star".into()], "manual", None)?;
    cache.upsert_catalog_albums_batch(&[album("vocadb", "2", "Star", &[])])?;
    let (total, page) = cache.query_catalog_albums(None, Some("Star"), 10, 0)?;
    assert_eq!(total, 2);
    assert_eq!(page[0].circle.as_deref(), Some("Star"));
    Ok(())
}

#[test]
fn inverted_index_respects_literal_text_and_rechecks_same_track() -> anyhow::Result<()> {
    let cache = MetadataCache::open_in_memory()?;
    let mut item = album("vocadb", "1", "Soda", &["夏", "Singer"]);
    item.title = "半角\"quote\" 100%_! AND 冬".into();
    item.tracks[0].title = "abc".into();
    item.tracks[1].title = "bcd".into();
    cache.upsert_catalog_albums_batch(&[item])?;
    for word in ["半角\"quote\"", "100%_!", "AND", "夏", "夏 abc", "冬"] {
        assert_eq!(
            cache.query_catalog_albums(None, Some(word), 10, 0)?.0,
            1,
            "{word}"
        );
    }
    for word in ["100__!", "abcd", "abc bcd", "夏 bcd"] {
        assert_eq!(
            cache.query_catalog_albums(None, Some(word), 10, 0)?.0,
            0,
            "{word}"
        );
    }
    Ok(())
}

#[test]
fn artist_filter_keeps_exact_album_rank_and_points_to_the_matching_track() -> anyhow::Result<()> {
    let cache = MetadataCache::open_in_memory()?;
    let mut exact = album("vocadb", "1", "Sea", &["Luna"]);
    exact.title = "Dream".into();
    let mut prefix = album("vocadb", "2", "Sea", &[]);
    prefix.title = "Dream Live".into();
    prefix.album_artist = Some("Luna".into());
    cache.upsert_catalog_albums_batch(&[exact, prefix])?;
    let filters = CatalogAlbumFilters {
        keyword: Some("Dream"),
        artist: Some("Luna"),
        ..Default::default()
    };
    let (total, page) = cache.query_filtered_catalog_albums(filters, 1, 0)?;
    assert_eq!(total, 2);
    assert_eq!(page[0].album_id, "1");
    let hit = page[0].search_match.as_ref().unwrap();
    assert_eq!(hit.track.as_ref().unwrap().title, "Track 1");
    Ok(())
}

#[test]
fn whitespace_and_automatic_alias_conflicts_do_not_hide_real_names() -> anyhow::Result<()> {
    let cache = MetadataCache::open_in_memory()?;
    let mut exact = album("touhoudb", "1", "凋叶棕", &[]);
    exact.title = "Knights of Round  2".into();
    let mut compilation = album("touhoudb", "2", "Melonbooks Records", &[]);
    compilation.circle_aliases = vec!["凋叶棕".into()];
    cache.upsert_catalog_albums_batch(&[exact, compilation])?;
    for keyword in ["Knights of Round  2", "Knights of Round 2", "凋葉棕"] {
        let (total, page) = cache.query_catalog_albums(None, Some(keyword), 10, 0)?;
        assert_eq!(total, 1, "{keyword}");
        assert_eq!(page[0].album_id, "1");
    }
    Ok(())
}

#[test]
fn searches_follow_edits_track_only_sync_and_original_song_backfill() -> anyhow::Result<()> {
    use doujin_music_archiver::cache::CatalogSongInput;
    let tmp = tempfile::TempDir::new()?;
    let path = tmp.path().join("cache.db");
    let cache = MetadataCache::open(&path)?;
    let mut item = album("vocadb", "7", "Wave", &["Rei"]);
    item.tracks[0].original_title = None;
    item.tracks[0].original_song_id = Some("88".into());
    cache.upsert_catalog_albums_batch(&[item.clone()])?;
    assert_eq!(
        cache.query_catalog_albums(None, Some("Concert"), 10, 0)?.0,
        1
    );
    let writer = MetadataCache::open(&path)?;
    item.title = "Symphony".into();
    writer.upsert_catalog_albums_batch(&[item.clone()])?;
    assert_eq!(
        cache.query_catalog_albums(None, Some("Concert"), 10, 0)?.0,
        0
    );
    assert_eq!(
        cache.query_catalog_albums(None, Some("Symphony"), 10, 0)?.0,
        1
    );

    let mut cursor = writer.get_sync_cursor("vocadb:incremental")?.unwrap();
    let mut track = item.tracks[0].clone();
    track.title = "Sunrise".into();
    writer.commit_tracks_only_page(&mut cursor, &[(item.album_id, track)], 1)?;
    assert_eq!(
        cache.query_catalog_albums(None, Some("Sunrise"), 10, 0)?.0,
        1
    );
    assert_eq!(
        cache.query_catalog_albums(None, Some("Track 1"), 10, 0)?.0,
        0
    );

    let mut song = CatalogSongInput {
        provider: "vocadb".into(),
        song_id: "88".into(),
        title: "Dawn".into(),
        artist: Some("ZUN".into()),
        song_type: None,
        original_song_id: None,
        source_work: None,
        length_seconds: None,
        publish_date: None,
        source_url: None,
    };
    writer.commit_songs_page(&mut cursor, &[song.clone()], 2)?;
    assert_eq!(writer.backfill_all_missing_lineages()?, 1);
    assert_eq!(cache.query_catalog_albums(None, Some("Dawn"), 10, 0)?.0, 1);
    song.title = "Sunset".into();
    assert_eq!(writer.upsert_catalog_song_and_backfill(&song)?, 1);
    assert_eq!(cache.query_catalog_albums(None, Some("Dawn"), 10, 0)?.0, 0);
    let reopened = MetadataCache::open(&path)?;
    assert_eq!(
        reopened
            .query_catalog_albums(None, Some("Sunset"), 10, 0)?
            .0,
        1
    );
    Ok(())
}
