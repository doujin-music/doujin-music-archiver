use anyhow::Result;
use doujin_music_archiver::cache::MetadataCache;
use doujin_music_archiver::lyrics::{get_lyrics, import_lyrics, import_song_lyrics};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

fn seed(path: &Path) -> Result<(MetadataCache, Connection)> {
    let cache = MetadataCache::open(path)?;
    let db = Connection::open(path)?;
    db.execute_batch(
        "INSERT INTO catalog_albums(provider, album_id, title, track_count, updated_at)
         VALUES ('vocadb','7','First',2,1), ('vocadb','8','Second',1,1),
                ('touhoudb','7','Other',1,1), ('bangumi','4','Local',1,1);
         INSERT INTO catalog_tracks(provider, album_id, disc_number, track_number,
                                    title, song_id, original_song_id, source_track_id)
         VALUES ('vocadb','7',1,1,'First mix','99','12','17'),
                ('vocadb','7',1,2,'Another mix','12','99',NULL),
                ('vocadb','8',2,3,'Second mix','99',NULL,'18'),
                ('touhoudb','7',1,1,'Different song','99',NULL,NULL),
                ('bangumi','4',1,1,'Local song',NULL,NULL,'100');",
    )?;
    Ok((cache, db))
}

fn original() -> Value {
    json!({
        "provider":"vocadb", "song_id":"99", "language":"ja",
        "source":"booklet", "kind":"original", "body":"文\n\n字"
    })
}

fn timeline(body: &str) -> Value {
    json!({
        "provider":"bangumi", "album_id":"4", "disc_number":1, "track_number":1,
        "language":"zh-hans-cn", "kind":"timeline", "source":"manual", "body":body
    })
}

#[test]
fn jsonl_resolves_only_the_selected_recordings_and_replaces_one_version() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (cache, db) = seed(&temp.path().join("cache.db"))?;
    let path = temp.path().join("lyrics.jsonl");
    let mut translation = json!({
        "provider":"vocadb", "album_id":"8", "disc_number":2, "track_number":3, "song_id":"99",
        "language":"es-419", "source":"translator", "kind":"translation", "body":"Texto"
    });
    fs::write(
        &path,
        format!("\u{feff}{}\r\n\r\n{translation}", original()),
    )?;
    assert_eq!(import_lyrics(&cache, &path)?, 3);
    assert_eq!(import_lyrics(&cache, &path)?, 0);
    assert!(!cache.has_catalog_song("vocadb", "99")?);
    assert!(get_lyrics(&cache, "touhoudb", "7", 1, 1)?.is_empty());
    assert!(get_lyrics(&cache, "vocadb", "7", 1, 2)?.is_empty());
    let first = get_lyrics(&cache, "vocadb", "7", 1, 1)?;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].body, "文\n\n字");
    assert!(first[0].lines.is_empty());
    translation["body"] = json!("Otro texto");
    fs::write(&path, translation.to_string())?;
    assert_eq!(import_lyrics(&cache, &path)?, 1);
    let second = get_lyrics(&cache, "vocadb", "8", 2, 3)?;
    assert_eq!(second.len(), 2);
    assert_eq!(second[1].kind, "translation");
    assert_eq!(second[1].body, "Otro texto");
    assert_eq!(second[1].language, "es-419");
    let tracks = cache.get_catalog_album_tracks("vocadb", "7")?;
    assert!(tracks[0].has_lyrics);
    assert!(!tracks[1].has_lyrics);
    db.execute(
        "UPDATE catalog_tracks SET song_id = '100'
         WHERE provider = 'vocadb' AND album_id = '8'",
        [],
    )?;
    assert!(get_lyrics(&cache, "vocadb", "8", 2, 3)?.is_empty());
    Ok(())
}

#[test]
fn lrc_orders_repeated_tags_offsets_and_empty_cues_without_changing_body() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (cache, db) = seed(&temp.path().join("cache.db"))?;
    let path = temp.path().join("lyrics.jsonl");
    let body = "[ti:测试]\r\n[01:00.123][00:01.25]甲\r\n\r\n[00:01.25]乙\n[00:02]\n[00:00.1]丙\n[offset:+200]";
    fs::write(&path, timeline(body).to_string())?;
    assert_eq!(import_lyrics(&cache, &path)?, 1);
    let lyrics = get_lyrics(&cache, "bangumi", "4", 1, 1)?;
    assert_eq!(lyrics[0].language, "zh-Hans-CN");
    assert_eq!(lyrics[0].body, body);
    assert_eq!(
        serde_json::to_value(&lyrics[0].lines)?,
        json!([
            {"time_ms":0,"text":"丙"},
            {"time_ms":1050,"text":"甲"},
            {"time_ms":1050,"text":"乙"},
            {"time_ms":1800,"text":""},
            {"time_ms":59923,"text":"甲"}
        ])
    );
    fs::write(&path, timeline("[offset:-350]\n[00:00.05]甲").to_string())?;
    import_lyrics(&cache, &path)?;
    let corrected = get_lyrics(&cache, "bangumi", "4", 1, 1)?;
    assert_eq!(corrected[0].lines[0].time_ms, 400);
    db.execute(
        "UPDATE catalog_tracks SET source_track_id = '101' WHERE provider = 'bangumi'",
        [],
    )?;
    assert!(get_lyrics(&cache, "bangumi", "4", 1, 1)?.is_empty());
    Ok(())
}

#[test]
fn invalid_line_rolls_back_entire_jsonl_and_reports_line_number() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (cache, _) = seed(&temp.path().join("cache.db"))?;
    let path = temp.path().join("lyrics.jsonl");
    let mut bad_records = vec!["{".to_owned()];
    for body in [
        "untimed",
        "[00:60]invalid",
        "[00:11.1234]invalid",
        "[00:00]",
        "[12:23]line\nmalformed",
        "[offset:bad]\n[00:00]invalid",
        "[00:00][02:62]invalid",
        "[9999999999999999999:00]invalid",
    ] {
        bad_records.push(timeline(body).to_string());
    }
    for (field, invalid) in [
        ("language", json!("ja_XX")),
        ("language", json!("日本語")),
        ("language", json!("en-US-GB")),
        ("kind", json!("translated")),
        ("source", json!(" ")),
        ("body", json!("\n")),
        ("track_number", json!(0)),
        ("disc_number", json!(null)),
        ("album_id", json!("5")),
        ("song_id", json!("99")),
        ("typo", json!(true)),
    ] {
        let mut record = timeline("[00:01.22]text");
        record[field] = invalid;
        bad_records.push(record.to_string());
    }
    for bad in bad_records {
        fs::write(&path, format!("{}\n{bad}", original()))?;
        let error = import_lyrics(&cache, &path).unwrap_err();
        assert!(error.to_string().contains("line 2"), "{error:#}");
        assert!(get_lyrics(&cache, "vocadb", "7", 1, 1)?.is_empty());
    }
    Ok(())
}

#[test]
fn limits_jsonl_input_and_lrc_expansion_before_storing_a_version() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (cache, _) = seed(&temp.path().join("cache.db"))?;
    let path = temp.path().join("lyrics.jsonl");
    for (body, reason) in [
        ("[00:01]".repeat(20_001) + "x", "too many LRC cues"),
        (
            "[00:01]".repeat(4097) + &"x".repeat(1024),
            "expanded LRC is too large",
        ),
        ("[00:01]".to_owned() + &"x".repeat(1024 * 1024), "exceeds"),
    ] {
        fs::write(&path, timeline(&body).to_string())?;
        let error = import_lyrics(&cache, &path).unwrap_err();
        assert!(format!("{error:#}").contains(reason), "{error:#}");
        assert!(get_lyrics(&cache, "bangumi", "4", 1, 1)?.is_empty());
    }
    Ok(())
}

#[test]
fn song_import_keeps_multiple_translations_romanization_and_attribution() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (cache, _) = seed(&temp.path().join("cache.db"))?;
    let import =
        |response: &Value| import_song_lyrics(&cache, "vocadb", "99", &response.to_string());
    let mut response = json!({
        "id":99, "lyrics":[
            {"id":1,"translationType":"Original","cultureCodes":["ja"],"value":"文字"},
            {"id":2,"translationType":"Romanized","cultureCodes":["ha"],"value":"moji"},
            {"id":3,"translationType":"Translation","cultureCodes":["en"],"value":"text",
             "source":"Editor","url":"https://example.com/reference"},
            {"id":4,"translationType":"Translation","cultureCodes":["en"],"value":"letters"},
            {"id":5,"translationType":"Translation","cultureCodes":["fr"],"url":"https://example.com/"},
            {"id":6,"translationType":"Translation","cultureCodes":["ja","ko"],"value":"二語"},
            {"id":7,"translationType":"Translation","cultureCodes":[],"value":"?"}
        ]
    });
    assert_eq!(import(&response)?, 12);
    assert_eq!(import(&response)?, 0);
    assert!(get_lyrics(&cache, "touhoudb", "7", 1, 1)?.is_empty());
    assert_eq!(import(&json!({"id":99,"lyrics":[]}))?, 0);
    let lyrics = get_lyrics(&cache, "vocadb", "8", 2, 3)?;
    assert_eq!(lyrics.len(), 6);
    assert_eq!(lyrics[0].language, "ja");
    assert_eq!(lyrics[1].language, "ja-Latn");
    assert!(lyrics[1].source.contains("Romanized"));
    assert_eq!(lyrics[2].body, "text");
    assert!(lyrics[2].source.contains("Editor"));
    assert!(lyrics[2].source.contains("https://example.com/reference"));
    assert_eq!(lyrics[3].body, "letters");
    assert_eq!(lyrics[4].language, "mul");
    assert_eq!(lyrics[5].language, "und");
    assert!(lyrics.iter().all(|version| version.lines.is_empty()));
    for invalid in [
        json!({"id":99}),
        json!({"id":99,"lyrics":null}),
        json!({"id":1,"lyrics":[]}),
        json!({"lyrics":[]}),
    ] {
        assert!(import(&invalid).is_err());
    }
    response["lyrics"][0]["value"] = json!("corrected");
    response["lyrics"][3]["cultureCodes"] = json!(["bad_code"]);
    assert!(import(&response).is_err());
    assert_eq!(get_lyrics(&cache, "vocadb", "7", 1, 1)?[0].body, "文字");
    Ok(())
}
