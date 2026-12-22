use anyhow::Result;
use doujin_music_archiver::cache::MetadataCache;
use rusqlite::Connection;
use tempfile::TempDir;

fn catalog(dir: &TempDir) -> Result<MetadataCache> {
    let path = dir.path().join("catalog.db");
    let cache = MetadataCache::open(&path)?;
    Connection::open(path)?.execute_batch(
        "INSERT INTO catalog_artists (
            provider, artist_id, name, artist_type, image_url, description, source_url
         ) VALUES ('touhoudb', '1', 'A', 'Producer', 'https://example.org/a.png',
                   'Profile', 'https://example.org/artist/1'),
                  ('touhoudb', '2', 'A', NULL, NULL, NULL, NULL),
                  ('touhoudb', '3', 'B', NULL, NULL, NULL, NULL),
                  ('vocadb', '1', 'A', NULL, NULL, NULL, NULL);
         INSERT INTO catalog_albums (
            provider, album_id, title, release_date, updated_at
         ) VALUES ('touhoudb', '11', 'New', '2025-01-01', 1),
                  ('touhoudb', '12', 'Old', '2021', 3),
                  ('touhoudb', '13', 'No date', NULL, 4),
                  ('touhoudb', '14', 'Namesake', '2026', 1),
                  ('vocadb', '11', 'Different provider', '2026', 1);
         INSERT INTO catalog_tracks (
            provider, album_id, disc_number, track_number, title, original_artist
         ) VALUES ('touhoudb', '11', 1, 1, 'Spring', NULL),
                  ('touhoudb', '11', 1, 2, 'Winter', NULL),
                  ('touhoudb', '12', 2, 1, 'Autumn', NULL),
                  ('touhoudb', '14', 1, 1, 'Summer', 'A');
         INSERT INTO catalog_album_credits (
            provider, album_id, artist_id, credited_name, role, sort_order, source
         ) VALUES ('touhoudb', '11', '1', 'Alias', 'composer', 0, 'album'),
                  ('touhoudb', '11', '2', 'A', 'vocalist', 1, 'album'),
                  ('touhoudb', '13', '1', 'A', 'designer', 0, 'album'),
                  ('touhoudb', '14', '2', 'A', 'composer', 0, 'album'),
                  ('vocadb', '11', '1', 'A', 'illustrator', 0, 'album');
         INSERT INTO catalog_track_credits (
            provider, album_id, disc_number, track_number, artist_id,
            credited_name, role, sort_order, source
         ) VALUES ('touhoudb', '11', 1, 1, '1', 'Alias', 'composer', 0, 'song'),
                  ('touhoudb', '11', 1, 1, '1', 'Alias', 'arranger', 1, 'song'),
                  ('touhoudb', '11', 1, 2, '1', 'A', 'composer', 0, 'song'),
                  ('touhoudb', '12', 2, 1, '1', 'Alias', 'composer', 0, 'song'),
                  ('touhoudb', '14', 1, 1, NULL, 'A', 'composer', 0, 'song')",
    )?;
    Ok(cache)
}

#[test]
fn artist_identity_is_scoped_to_provider_and_linked_id() -> Result<()> {
    let dir = TempDir::new()?;
    let cache = catalog(&dir)?;
    let page = cache.catalog_artist("touhoudb", "1", None, 20, 0)?.unwrap();
    assert_eq!(page.artist.provider, "touhoudb");
    assert_eq!(page.artist.artist_id, "1");
    assert_eq!(page.artist.name, "A");
    assert_eq!(page.artist.artist_type.as_deref(), Some("Producer"));
    assert_eq!(page.artist.description.as_deref(), Some("Profile"));
    assert_eq!(
        page.artist.image_url.as_deref(),
        Some("https://example.org/a.png")
    );
    assert_eq!(
        page.artist.source_url.as_deref(),
        Some("https://example.org/artist/1")
    );
    assert_eq!(page.total, 3);
    let ids: Vec<_> = page
        .items
        .iter()
        .map(|album| album.album_id.as_str())
        .collect();
    assert_eq!(ids, ["11", "12", "13"]);
    assert_eq!(page.items[0].credits.len(), 2);
    assert_eq!(page.items[0].credits[0].name, "Alias");
    assert!(page.items[1].credits.is_empty());

    let other = cache.catalog_artist("vocadb", "1", None, 20, 0)?.unwrap();
    assert_eq!(other.total, 1);
    assert_eq!(other.items[0].title, "Different provider");
    assert!(cache.catalog_artist("vocadb", "2", None, 20, 0)?.is_none());
    assert!(cache
        .catalog_artist("touhoudb", "A", None, 20, 0)?
        .is_none());
    Ok(())
}

#[test]
fn role_counts_deduplicate_albums_before_paging_and_ignore_active_role() -> Result<()> {
    let dir = TempDir::new()?;
    let cache = catalog(&dir)?;
    let selected = cache
        .catalog_artist("touhoudb", "1", Some(" Composer "), 1, 1)?
        .unwrap();
    assert_eq!(selected.total, 2);
    assert_eq!((selected.limit, selected.offset), (1, 1));
    assert_eq!(selected.items.len(), 1);
    assert_eq!(selected.items[0].album_id, "12");
    let roles: Vec<_> = selected
        .roles
        .iter()
        .map(|r| (r.role.as_str(), r.album_count))
        .collect();
    assert_eq!(roles, [("composer", 2), ("arranger", 1), ("designer", 1)]);

    for role in ["vocalist", "comp", "%", "' OR 1=1 --"] {
        let page = cache
            .catalog_artist("touhoudb", "1", Some(role), 20, 0)?
            .unwrap();
        assert_eq!(page.roles, selected.roles);
        assert_eq!(page.total, 0);
        assert!(page.items.is_empty());
    }
    Ok(())
}

#[test]
fn empty_profile_and_out_of_range_pages_retain_metadata() -> Result<()> {
    let dir = TempDir::new()?;
    let cache = catalog(&dir)?;
    let empty = cache.catalog_artist("touhoudb", "3", None, 20, 0)?.unwrap();
    assert_eq!(empty.artist.name, "B");
    assert!(empty.roles.is_empty());
    assert_eq!(empty.total, 0);
    assert!(empty.items.is_empty());

    for (limit, offset) in [(0, 0), (200, 3), (usize::MAX, usize::MAX)] {
        let page = cache
            .catalog_artist("touhoudb", "1", Some("  "), limit, offset)?
            .unwrap();
        assert_eq!(page.limit, limit.min(200));
        assert_eq!(page.total, 3);
        assert!(page.items.is_empty());
        assert_eq!(page.roles.len(), 3);
    }
    Ok(())
}
