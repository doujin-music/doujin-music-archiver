use anyhow::Result;
use doujin_music_archiver::cache::MetadataCache;
use doujin_music_archiver::lyric_sync::sync_lyrics;
use doujin_music_archiver::models::ProviderKind;
use doujin_music_archiver::providers::ProviderEndpoints;
use rusqlite::Connection;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::thread;

const PROVIDER: ProviderKind = ProviderKind::TouhouDb;

fn mock_song(status: &str, body: &str) -> Result<ProviderEndpoints> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let base = format!("http://{}", listener.local_addr()?);
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = BufReader::new(&stream).lines();
        assert_eq!(
            request.next().unwrap().unwrap(),
            "GET /api/songs/42?fields=Lyrics HTTP/1.1"
        );
        for line in request {
            if line.unwrap().is_empty() {
                break;
            }
        }
        stream.write_all(response.as_bytes()).unwrap();
    });
    Ok(ProviderEndpoints {
        touhoudb_base: base,
        ..ProviderEndpoints::default()
    })
}

#[test]
fn lyric_sync_retries_failures_and_invalidates_replaced_tracks() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("cache.db");
    let cache = MetadataCache::open(&path)?;
    let db = Connection::open(&path)?;
    db.execute_batch(
        "INSERT INTO catalog_albums(provider,album_id,title,updated_at)
         VALUES ('touhoudb','1','Album',0);
         INSERT INTO catalog_tracks(provider,album_id,disc_number,track_number,title,song_id)
         VALUES ('touhoudb','1',1,1,'One','42'),('touhoudb','1',1,2,'Two','42');",
    )?;
    let fail = mock_song("429 Too Many Requests", "")?;
    assert!(sync_lyrics(&cache, &fail, PROVIDER, None, 1).is_err());
    let ok = mock_song(
        "200 OK",
        r#"{"id":42,"lyrics":[{"id":7,"cultureCodes":["ja"],"translationType":"Original","value":"Test"}]}"#,
    )?;
    let report = sync_lyrics(&cache, &ok, PROVIDER, None, 2)?;
    assert_eq!((report.checked, report.changed), (1, 2));
    assert_eq!(sync_lyrics(&cache, &ok, PROVIDER, None, 2)?.checked, 0);
    let missing = mock_song("404 Not Found", "")?;
    assert_eq!(
        sync_lyrics(&cache, &missing, PROVIDER, Some(42), 1)?.unavailable,
        1
    );
    db.execute(
        "UPDATE catalog_tracks SET song_id='43' WHERE track_number=1",
        [],
    )?;
    let tracks = cache.get_catalog_album_tracks("touhoudb", "1")?;
    assert!(!tracks[0].has_lyrics);
    assert!(tracks[1].has_lyrics);
    db.execute(
        "UPDATE catalog_tracks SET song_id='42' WHERE track_number=1",
        [],
    )?;
    let empty = mock_song("200 OK", r#"{"id":42,"lyrics":[]}"#)?;
    assert_eq!(sync_lyrics(&cache, &empty, PROVIDER, None, 1)?.checked, 1);
    assert!(cache.get_catalog_album_tracks("touhoudb", "1")?[1].has_lyrics);
    assert!(sync_lyrics(&cache, &ok, PROVIDER, Some(99), 1).is_err());
    assert!(sync_lyrics(&cache, &ok, ProviderKind::Bangumi, None, 1).is_err());
    Ok(())
}
