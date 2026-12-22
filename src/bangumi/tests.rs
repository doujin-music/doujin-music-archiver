use super::{
    backfill_bangumi, backfill_bangumi_releases, duration_seconds, rest_release, MetadataCache,
    BATCH_SIZE, PROVIDER,
};
use anyhow::{ensure, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn archive(root: &Path, records: [&str; 4]) -> Result<PathBuf> {
    let path = root.join("archive.zip");
    let members = [
        "subject.jsonlines",
        "episode.jsonlines",
        "person.jsonlines",
        "subject-persons.jsonlines",
    ];
    for (member, contents) in members.iter().zip(records) {
        fs::write(root.join(member), contents)?;
    }
    let status = Command::new("zip")
        .current_dir(root)
        .arg("-q")
        .arg(&path)
        .args(members)
        .status()?;
    ensure!(status.success(), "cannot create test archive");
    Ok(path)
}

#[test]
fn release_replay_reads_only_music_subjects_and_separates_editions() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let subjects = r#"{"id":1,"type":3,"name":"Album","infobox":"|介质=CD, Digital\n|品番={\n[通常版|A-001]\n[特装盤|A-002]\n}","summary":"【特装版】\nメロンブックス：https://www.melonbooks.co.jp/detail/detail.php?product_id=1550552\nDiverse Direct：https://www.diverse.direct/la-priere/lapr-0004-sp/\n【通常版】\nメロンブックス：https://www.melonbooks.co.jp/detail/detail.php?product_id=1571470\n【DL版】\nhttps://shop.booth.pm/items/99999"}
{"id":2,"type":3,"name":"Changed title","infobox":"|介质=CD"}
{"id":3,"type":2,"name":"Film","infobox":"|介质=CD"}"#;
    let path = archive(temp.path(), [subjects, "invalid", "invalid", "invalid"])?;
    let cache = MetadataCache::open_in_memory()?;
    cache.conn.execute_batch(
        "INSERT INTO catalog_albums(provider, album_id, title, updated_at)
         VALUES ('bangumi','1','Album',1), ('bangumi','2','Old title',1), ('bangumi','3','Film',1);",
    )?;
    assert_eq!(backfill_bangumi_releases(&cache, &path)?, 5);
    assert_eq!(backfill_bangumi_releases(&cache, &path)?, 0);
    assert!(cache.list_sync_cursors()?.is_empty());
    let result = serde_json::to_value(cache.album_releases(PROVIDER, "1")?)?;
    let releases = result["releases"].as_array().unwrap();
    assert_eq!(releases.len(), 2);
    assert_eq!(releases[0]["edition"], "special");
    assert_eq!(releases[0]["catalog_number"], "A-002");
    assert_eq!(releases[0]["links"].as_array().unwrap().len(), 2);
    assert_eq!(releases[1]["edition"], "standard");
    assert_eq!(releases[1]["catalog_number"], "A-001");
    assert_eq!(releases[1]["media_type"], "CD");
    assert_eq!(releases[1]["links"][0]["product_id"], "1571470");
    Ok(())
}

#[test]
fn changed_archive_updates_release_during_regular_sync_only_once() -> Result<()> {
    use crate::sync::{sync_bangumi_official_archive, SyncOptions};
    let temp = tempfile::tempdir()?;
    let cache = MetadataCache::open_in_memory()?;
    let options = SyncOptions {
        cache_db: temp.path().join("catalog.db"),
        providers: vec![crate::models::ProviderKind::Bangumi],
        endpoints: Default::default(),
        bangumi_token: None,
        bangumi_mirror_prefix: String::new(),
        page_delay_ms: 0,
        max_pages_per_task: None,
    };
    let http = reqwest::blocking::Client::new();
    let install = |subject: &str| -> Result<()> {
        let zip = archive(temp.path(), [subject, "", "", ""])?;
        fs::rename(zip, temp.path().join("bangumi_archive_latest.zip"))?;
        // The incremental synchronizer marks these cursors pending
        // when the upstream asset changes.
        for mut cursor in cache.list_sync_cursors()? {
            cursor.status = "pending".to_string();
            cursor.next_offset = 0;
            cache.upsert_sync_cursor(&cursor)?;
        }
        sync_bangumi_official_archive(&http, &cache, &options)
    };
    install(r#"{"id":1,"type":3,"name":"Album","infobox":"|版本特性=Album"}"#)?;
    let before = serde_json::to_value(cache.album_releases(PROVIDER, "1")?)?;
    assert!(before["releases"].as_array().unwrap().is_empty());
    install(
        r#"{"id":1,"type":3,"name":"Album","infobox":"|版本特性=CD\n|链接={\n[BOOTH|https://shop.booth.pm/items/8325]\n}"}"#,
    )?;
    let after = serde_json::to_value(cache.album_releases(PROVIDER, "1")?)?;
    assert_eq!(after["releases"][0]["media_type"], "CD");
    assert_eq!(after["releases"][0]["links"][0]["product_id"], "8325");
    let previous_changes = cache.conn.total_changes();
    sync_bangumi_official_archive(&http, &cache, &options)?;
    assert_eq!(cache.conn.total_changes(), previous_changes);
    Ok(())
}

#[test]
fn rest_fields_separate_official_pages_from_products_and_disc_counts() {
    let release = rest_release(&serde_json::json!({
        "name":"Record", "infobox":[
            {"key":"版本特性","value":"Album"},
            {"key":"碟片数量","value":"2"},
            {"key":"品番","value":[{"v":"LAPR-0004"}]},
            {"key":"JAN","value":"4582290350318"},
            {"key":"官方网站","value":"https://example.org/album/"},
            {"key":"链接","value":[{"k":"Booth","v":"https://shop.booth.pm/items/123"}]}
        ]
    }));
    assert!(release.media_type.is_none());
    assert_eq!(release.catalog_number.as_deref(), Some("LAPR-0004"));
    assert_eq!(release.barcode.as_deref(), Some("4582290350318"));
    assert_eq!(release.links.len(), 2);
    assert!(release.links[0].official);
    assert!(!release.links[1].official);
    assert!(release.links[1].description.contains("Booth"));
}

#[test]
fn release_numbers_are_scoped_to_unambiguous_editions() -> Result<()> {
    let subject = serde_json::from_value(serde_json::json!({
        "id":1,"type":3,"name":"Record",
        "infobox":concat!(
            "|版本特性= 初回限定盤+通常盤\n",
            "|版本:初回限定盤A={\n[品番|KDSD-00751]\n}\n",
            "|品番= KDSD-00749 (通常盤) | KDSD-00750 (初回生産限定盤)\n"
        )
    }))?;
    let release = super::releases::archive_release(&subject);
    assert!(release.catalog_number.is_none());
    assert!(release.edition.is_none());
    assert_eq!(release.variants.len(), 1);
    assert_eq!(release.variants[0].edition, "standard");
    assert_eq!(release.variants[0].catalog_number, "KDSD-00749");
    let edition = rest_release(&serde_json::json!({
        "name":"Album", "infobox":[{"key":"版本特性","value":"CD+DVD / Limited Edition"}]
    }));
    assert_eq!(edition.media_type.as_deref(), Some("CD+DVD"));
    assert_eq!(edition.edition.as_deref(), Some("limited"));
    Ok(())
}

#[test]
fn album_duration_accepts_explicit_units_and_rejects_ambiguous_values() {
    for (raw, expected) in [
        ("21m", 1260),
        ("43 m", 2580),
        ("1h 2m 3s", 3723),
        ("77分37秒", 4657),
        ("15 秒", 15),
        ("1：12：34", 4354),
        ("88:03", 5283),
    ] {
        assert_eq!(duration_seconds(raw), Some(expected), "{raw}");
    }
    for raw in ["", "0:00", "1:62", "21", "3m + 6m", "4294967295m"] {
        assert_eq!(duration_seconds(raw), None, "{raw}");
    }
}

#[test]
fn archive_distinguishes_album_credits_tracks_and_disc_ranges() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = archive(
        temp.path(),
        [
            r#"{"id":1,"type":3,"name":"Album","name_cn":"专辑","summary":"Intro","infobox":"|版本特性=EP\n|播放时长=21m\n|厂牌=Label\n|社团=Circle\n|发行方=Publisher\n|作曲=Album Only"}"#,
            r#"{"id":11,"type":0,"subject_id":1,"sort":1,"name":"A","name_cn":"甲","description":"作詞：Author　作編曲：Composer　歌：Other","duration":"1:13"}
{"id":21,"type":0,"subject_id":1,"disc":2,"sort":1,"name":"B"}
{"id":22,"type":0,"subject_id":1,"disc":2,"sort":2,"name":"C"}
{"id":23,"type":0,"subject_id":1,"disc":2,"sort":3,"name":"D"}
{"id":24,"type":1,"subject_id":1,"disc":2,"sort":3.2,"name":"Special"}
{"id":25,"type":0,"subject_id":1,"disc":2,"sort":4,"name":"Old title"}"#,
            r#"{"id":7,"name":"Solo","type":1,"summary":"Biography"}
{"id":8,"name":"Solo","type":1}"#,
            r#"{"person_id":7,"subject_id":1,"position":3001,"appear_eps":"1"}
{"person_id":7,"subject_id":1,"position":3015,"appear_eps":"1.1,2.1-2"}
{"person_id":7,"subject_id":1,"position":3008,"appear_eps":"2.1、2.3"}
{"person_id":8,"subject_id":1,"position":3015,"appear_eps":"2.1"}
{"person_id":8,"subject_id":1,"position":3006,"appear_eps":""}"#,
        ],
    )?;
    let cache = MetadataCache::open_in_memory()?;
    cache.conn.execute_batch(
        "INSERT INTO catalog_albums(provider, album_id, title, circle, updated_at)
            VALUES ('bangumi', '1', 'Album', 'Label', 1);
         INSERT INTO catalog_tracks(provider, album_id, disc_number, track_number, title)
            VALUES ('bangumi','1',1,1,'A'), ('bangumi','1',2,1,'B'),
                   ('bangumi','1',2,2,'C'), ('bangumi','1',2,3,'D'),
                   ('bangumi','1',2,4,'New title');",
    )?;
    assert_eq!(backfill_bangumi(&cache, &path)?, 1);
    assert_eq!(backfill_bangumi(&cache, &path)?, 0);
    assert!(cache.list_sync_cursors()?.is_empty());
    let (_, albums) = cache.query_catalog_albums(Some(PROVIDER), None, 5, 0)?;
    let album = &albums[0];
    assert_eq!(album.title_cn.as_deref(), Some("专辑"));
    assert_eq!(album.album_type.as_deref(), Some("EP"));
    assert_eq!(album.description.as_deref(), Some("Intro"));
    assert_eq!(album.label.as_deref(), Some("Label"));
    assert_eq!(album.circle.as_deref(), Some("Circle"));
    assert_eq!(album.publisher.as_deref(), Some("Publisher"));
    assert_eq!(album.duration_raw.as_deref(), Some("21m"));
    assert_eq!(album.duration_seconds, Some(1260));
    assert_eq!(album.disc_count, Some(2));
    assert!(album
        .credits
        .iter()
        .any(|c| c.name == "Album Only" && c.role == "composer"));
    let biography: String = cache.conn.query_row(
        "SELECT description FROM catalog_artists WHERE provider=?1 AND artist_id='7'",
        [PROVIDER],
        |row| row.get(0),
    )?;
    assert_eq!(biography, "Biography");
    let tracks = cache.get_catalog_album_tracks(PROVIDER, "1")?;
    assert_eq!(tracks[0].title_cn.as_deref(), Some("甲"));
    assert_eq!(tracks[0].duration_seconds, Some(73));
    assert_eq!(
        tracks[0].duration_source.as_deref(),
        Some("episode.duration")
    );
    assert_eq!(tracks[0].source_track_id.as_deref(), Some("11"));
    let first: Vec<_> = tracks[0]
        .credits
        .iter()
        .map(|c| (c.name.as_str(), c.role.as_str()))
        .collect();
    assert_eq!(
        first,
        [
            ("Solo", "vocalist"),
            ("Author", "lyricist"),
            ("Composer", "composer"),
            ("Composer", "arranger"),
        ]
    );
    assert_eq!(tracks[1].duration_seconds, None);
    assert_eq!(tracks[1].credits.len(), 3);
    assert_eq!(tracks[1].credits[0].artist_id.as_deref(), Some("7"));
    assert_eq!(tracks[1].credits[2].artist_id.as_deref(), Some("8"));
    assert_eq!(tracks[2].credits.len(), 1);
    assert_eq!(tracks[2].credits[0].role, "vocalist");
    for track in &tracks[3..] {
        assert!(track.credits.is_empty());
        assert!(track.source_track_id.is_none());
    }
    // New matches must be reconsidered even if the track count is
    // unchanged and the archive itself is still the same.
    cache.conn.execute(
        "UPDATE catalog_tracks SET title='Old title'
         WHERE provider='bangumi' AND album_id='1' AND disc_number=2 AND track_number=4",
        [],
    )?;
    assert_eq!(backfill_bangumi(&cache, &path)?, 1);
    let updated = cache.get_catalog_album_tracks(PROVIDER, "1")?;
    assert_eq!(updated[4].source_track_id.as_deref(), Some("25"));
    Ok(())
}

#[test]
fn interrupted_import_resumes_after_last_committed_batch() -> Result<()> {
    let cache = MetadataCache::open_in_memory()?;
    let temp = tempfile::tempdir()?;
    let mut subjects = Vec::new();
    for id in 1..=BATCH_SIZE + 1 {
        subjects.push(format!(
            r#"{{"id":{id},"type":3,"name":"Album","summary":"New"}}"#
        ));
        cache.conn.execute(
            "INSERT INTO catalog_albums(provider, album_id, title, updated_at)
             VALUES ('bangumi', ?1, 'Album', 1)",
            [id.to_string()],
        )?;
    }
    let path = archive(temp.path(), [&subjects.join("\n"), "", "", ""])?;
    cache.conn.execute_batch(
        "CREATE TEMP TRIGGER stop_import BEFORE UPDATE ON catalog_albums
            WHEN old.album_id = (SELECT CAST(COUNT(*) AS TEXT) FROM catalog_albums)
            BEGIN SELECT RAISE(ABORT, 'interrupted'); END;",
    )?;
    let error = backfill_bangumi(&cache, &path).unwrap_err();
    assert!(format!("{error:#}").contains("interrupted"));
    cache.conn.execute_batch("DROP TRIGGER stop_import;")?;
    assert_eq!(backfill_bangumi(&cache, &path)?, 1);
    assert_eq!(backfill_bangumi(&cache, &path)?, 0);
    Ok(())
}

#[test]
fn malformed_member_reports_line_and_does_not_mark_complete() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = archive(temp.path(), ["", "", "invalid", ""])?;
    let cache = MetadataCache::open_in_memory()?;
    cache.conn.execute(
        "INSERT INTO catalog_albums(provider, album_id, title, updated_at)
         VALUES ('bangumi', '1', 'Album', 1)",
        [],
    )?;
    for _ in 0..2 {
        let error = backfill_bangumi(&cache, &path).unwrap_err();
        assert!(error.to_string().contains("person.jsonlines at line 1"));
    }
    Ok(())
}
