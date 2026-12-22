package io.github.silverash.doujin

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SampleCatalogTest {
    @Test
    fun combinedSearchKeepsMatchingTrackAndRejectsOtherCircles() {
        val filters = CatalogQuery(keyword = "afterglow 灯火", circle = "夜航", artist = "深月")
        val album = SampleCatalog.albums(filters).items.single()
        val match = requireNotNull(album.searchMatch?.track)
        val track = SampleCatalog.tracks(album).single { it.title == "灯火" }

        assertEquals(track.trackNumber, match.trackNumber)
        assertEquals(track.discNumber, match.discNumber)
        assertTrue(SampleCatalog.albums(filters.copy(circle = "春待ち")).items.isEmpty())
    }

    @Test
    fun authorCountsEachAlbumOnceAndIncludesTrackOnlyRoles() {
        val album = SampleCatalog.albums(CatalogQuery(keyword = "薄明")).items.single()
        val artistId = requireNotNull(album.credits.single().artistId)
        val query = ArtistQuery(album.provider, artistId, limit = 1)
        val first = SampleCatalog.artist(query)
        assertEquals(2, first.total)
        assertEquals(2, first.roles.single { it.role == "composer" }.albumCount)
        assertEquals(1, first.roles.single { it.role == "vocalist" }.albumCount)
        assertEquals(album.key, first.items.single().key)
        val secondPage = query.copy(offset = 1)
        assertEquals("Afterglow", SampleCatalog.artist(secondPage).items.single().title)
        val role = SampleCatalog.artist(secondPage.selectRole("lyricist"))
        assertEquals(0, role.offset)
        assertEquals(1, role.total)
        assertEquals(first.roles, role.roles)
        assertEquals(album.key, role.items.single().key)
    }

    @Test
    fun lyricsShowPlainTextsAndSeparateTimestampedLines() {
        val album = SampleCatalog.albums(CatalogQuery(keyword = "薄明")).items.single()
        val tracks = SampleCatalog.tracks(album)
        val song = tracks.single(Track::hasLyrics)
        val versions = SampleCatalog.lyrics(album, song)
        assertEquals(listOf("原文 · 日语", "翻译 · 中文", "时间轴 · 日语"), lyricLabels(versions))
        assertEquals(versions.first().body.lines(), versions.last().lines.map(LyricLine::text))
        assertEquals("00:00.000", formatTimestamp(0))
        assertEquals("120:01.020", formatTimestamp(7_201_020))
        assertTrue(SampleCatalog.lyrics(album, tracks.last()).isEmpty())
    }

    @Test
    fun variantsKeepAttributionOutOfCompactTabLabels() {
        val romanized = Lyrics("ja-Latn", "original", "source · Romanized", "hoshi", emptyList())
        val first = Lyrics("zh-Hans", "translation", "first", "星", emptyList())
        val second = first.copy(source = "other · https://example.org/lyrics", body = "星星")
        val multilingual = first.copy(language = "mul")
        assertEquals(
            listOf("罗马字", "翻译 · 简中 1", "翻译 · 简中 2", "翻译 · 多语"),
            lyricLabels(listOf(romanized, first, second, multilingual)),
        )
    }
}
