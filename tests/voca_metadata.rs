use doujin_music_archiver::cache::MetadataCache;
use doujin_music_archiver::incremental::run_incremental_catalog_sync;
use doujin_music_archiver::models::ProviderKind;
use doujin_music_archiver::providers::{ProviderClient, ProviderEndpoints, SearchQuery};
use doujin_music_archiver::sync::{run_full_catalog_sync, SyncOptions};
use doujin_music_archiver::vocadb_import::import_vocadb_bundle;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;
use tempfile::TempDir;

fn mock_response(path: &str) -> Value {
    let label = json!({"id":8, "name":"Label Inc", "artistType":"Label"});
    if path.starts_with("/api/albums?start=") {
        assert!(path.contains("Discs,WebLinks,Identifiers"));
    }
    match path.split('?').next().unwrap() {
        "/api/artists" => json!({"totalCount":1, "items":[label]}),
        "/api/songs" => json!({"totalCount":0, "items":[]}),
        "/api/albums" => json!({"totalCount":1, "items":[{
            "id":10, "name":"Record", "discType":"EP",
            "discs":[{"discNumber":1,"name":"CD"}],
            "webLinks":[{"category":"Commercial","url":"https://shop.booth.pm/items/7252"}],
            "identifiers":[{"value":"4582290350318"}],
            "names":[{"language":"English","value":"Record EN"}],
            "artists":[
                {"artist":label, "roles":"Default", "categories":"Label"},
                {"name":"Publishing Co", "roles":"Publisher", "categories":"Circle"}
            ],
            "tracks":[{"trackNumber":1,"name":"Edit","id":35,"song":{
                "id":9,"version":1,"songType":"Arrangement","lengthSeconds":257,
                "artistString":"A feat. B","artists":[
                    {"name":"A","artist":{"id":1,"name":"Real name","artistType":"Producer"},
                     "roles":"Default","effectiveRoles":"Lyricist, Arranger","categories":"Producer"},
                    {"name":"B","roles":"Default","categories":"Vocalist"}
                ]
            }}]
        }]}),
        "/api/activityEntries" => json!({"items":[{
            "createDate":"2026-12-01T01:00:00Z","editEvent":"Updated",
            "entry":{"id":9,"entryType":"Song","songType":"Arrangement"}
        }]}),
        "/api/songs/9" => json!({"id":9,"version":2,"name":"Edit","songType":"Arrangement",
            "artists":[{"name":"C","roles":"Default","categories":"Producer"}]}),
        _ => panic!("Unexpected mock URL {path}"),
    }
}

#[test]
fn full_sync_separates_labels_and_activity_updates_arrangement_credits() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        for incoming in listener.incoming() {
            let mut stream = incoming.unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut lines = BufReader::new(&stream).lines();
            let Some(request) = lines.next() else { break };
            let request = request.unwrap();
            for line in lines {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            let body = mock_response(request.split_whitespace().nth(1).unwrap()).to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let dir = TempDir::new().unwrap();
    let opts = SyncOptions {
        cache_db: dir.path().join("catalog.db"),
        providers: vec![ProviderKind::UtaiteDb],
        endpoints: ProviderEndpoints {
            utaitedb_base: format!("http://{addr}"),
            ..Default::default()
        },
        bangumi_token: None,
        bangumi_mirror_prefix: String::new(),
        page_delay_ms: 0,
        max_pages_per_task: Some(1),
    };
    run_full_catalog_sync(&opts).unwrap();
    let cache = MetadataCache::open(&opts.cache_db).unwrap();
    let (_, albums) = cache.query_catalog_albums(None, None, 1, 0).unwrap();
    let before = cache.get_catalog_album_tracks("utaitedb", "10").unwrap();
    let result = serde_json::to_value(cache.album_releases("utaitedb", "10").unwrap()).unwrap();
    let package = &result["releases"][0];
    assert_eq!(package["media_type"], "CD");
    assert_eq!(package["barcode"], "4582290350318");
    assert_eq!(package["links"][0]["product_id"], "7252");
    run_incremental_catalog_sync(&opts).unwrap();
    let mut client = ProviderClient::new(opts.endpoints.clone(), None).unwrap();
    let query = SearchQuery {
        catalog_number: None,
        circle: None,
        title: "Record".to_owned(),
        expected_tracks: 1,
    };
    let online = client
        .search_provider(ProviderKind::UtaiteDb, &query, &cache)
        .unwrap();
    drop(TcpStream::connect(addr).unwrap());
    server.join().unwrap();

    assert!(albums[0].circle.is_none());
    assert!(online[0].circle.is_none());
    assert!(cache.list_circle_aliases().unwrap().is_empty());
    let album = serde_json::to_value(&albums[0]).unwrap();
    assert_eq!(album["label"], "Label Inc");
    assert_eq!(album["publisher"], "Publishing Co");
    assert_eq!(album["album_type"], "EP");
    assert_eq!(album["title_en"], "Record EN");
    let track = serde_json::to_value(&before[0]).unwrap();
    assert_eq!(track["source_track_id"], "35");
    assert_eq!(track["duration_source"], "song.lengthSeconds");
    assert_eq!(track["artist"], "A feat. B");
    assert_eq!(track["credits"][0]["name"], "A");
    assert_eq!(track["credits"][0]["artist_id"], "1");
    assert_eq!(track["credits"][0]["role"], "lyricist");
    assert_eq!(track["credits"][1]["role"], "arranger");
    assert_eq!(track["credits"][2]["role"], "vocalist");
    let after = cache.get_catalog_album_tracks("utaitedb", "10").unwrap();
    let updated = serde_json::to_value(&after[0]).unwrap();
    assert_eq!(updated["credits"].as_array().unwrap().len(), 1);
    assert_eq!(updated["credits"][0]["role"], "producer");
    assert_eq!(updated["credits"][0]["name"], "C");
    assert!(!cache.has_catalog_song("utaitedb", "9").unwrap());
}

#[test]
fn compact_bundle_keeps_artist_names_out_of_the_circle_dictionary() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("bundle.jsonl");
    let db = dir.path().join("bundle.db");
    let cache = MetadataCache::open(&db).unwrap();
    std::fs::write(
        &path,
        concat!(
            r#"{"k":"artist","id":"5","name":"A","aliases":["aka"]}"#,
            "\n",
            r#"{"k":"album","id":"2","title":"Number","circle":"Group","aliases":["G"],"#,
            r#""tracks":[{"t":"Track","sid":"42","dur":42},{"t":"Unlinked","n":2,"dur":0}]}"#,
            "\n",
        ),
    )
    .unwrap();
    import_vocadb_bundle(&cache, &path).unwrap();
    assert_eq!(cache.resolve_canonical_circle("aka").unwrap(), None);
    assert_eq!(
        cache.resolve_canonical_circle("G").unwrap().as_deref(),
        Some("Group")
    );
    let name: String = Connection::open(db)
        .unwrap()
        .query_row(
            "SELECT name FROM catalog_artists WHERE provider='vocadb' AND artist_id='5'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(name, "A");
    let tracks = cache.get_catalog_album_tracks("vocadb", "2").unwrap();
    assert_eq!(tracks[0].duration_seconds, Some(42));
    assert_eq!(tracks[0].duration_source.as_deref(), Some("bundle.dur"));
    assert_eq!(
        tracks[0].source_url.as_deref(),
        Some("https://vocadb.net/S/42")
    );
    assert!(tracks[0].credits.is_empty());
    assert!(tracks[1].duration_seconds.is_none());
    assert!(tracks[1].duration_source.is_none());
    assert!(tracks[1].source_url.is_none());
}
