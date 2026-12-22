package io.github.silverash.doujin

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class CatalogFiltersTest {
    @Test
    fun authorOptionsIncludeStructuredAlbumCreditsWithoutSplittingSingleNames() {
        val credit = Credit("Artist, Jr.", "composer", "123")
        val album = Album(
            provider = "vocadb",
            albumId = "42",
            title = "春",
            trackCount = 2,
            albumArtist = "旧署名",
            credits = listOf(credit, credit.copy(role = "lyricist")),
            searchMatch = SearchMatch("album_artist", credit.name),
        )
        val page = AlbumPage(1, 24, 0, listOf(album))
        assertEquals(listOf("旧署名", credit.name), page.creditOptions(CatalogFilter.Artist, ""))
        assertEquals(listOf(credit.name), page.creditOptions(CatalogFilter.Artist, "Jr."))
    }

    @Test
    fun changingOneFilterKeepsOtherCriteriaAndResetsPagination() {
        val page = CatalogQuery(keyword = "灯火", provider = "sample", offset = 48)
        val circle = CatalogFilter.Circle.applyTo(page, " 夜航 ")
        val both = CatalogFilter.Artist.applyTo(circle, "深月")
        assertEquals(page.copy(circle = "夜航", artist = "深月", offset = 0), both)
        assertEquals("Afterglow", SampleCatalog.albums(both).items.single().title)
        assertEquals(circle, CatalogFilter.Artist.applyTo(both, ""))
        assertTrue(SampleCatalog.albums(CatalogFilter.Circle.applyTo(both, "春待ち")).items.isEmpty())
    }

    @Test
    fun authorOptionsIncludeTrackOnlyCreditsAndKeepSpacesWithinNames() {
        val album = Album(
            provider = "vocadb",
            albumId = "42",
            title = "春",
            trackCount = 2,
            circle = "春待ち",
            albumArtist = "青井 透、凪 feat. 小春",
        )
        val track = album.copy(albumId = "43", searchMatch = SearchMatch("artist", "深月 凛, 凪"))
        val page = AlbumPage(2, 24, 0, listOf(album, track))
        assertEquals(listOf("春待ち"), page.creditOptions(CatalogFilter.Circle, ""))
        assertEquals(listOf("青井 透", "凪", "小春", "深月 凛"), page.creditOptions(CatalogFilter.Artist, ""))
        assertEquals(listOf("深月 凛"), page.creditOptions(CatalogFilter.Artist, "深月"))
        assertTrue(page.copy(items = emptyList()).creditOptions(CatalogFilter.Artist, "").isEmpty())
    }
}
