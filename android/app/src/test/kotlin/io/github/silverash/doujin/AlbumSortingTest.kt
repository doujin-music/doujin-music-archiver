package io.github.silverash.doujin

import kotlinx.coroutines.test.runTest
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class AlbumSortingTest {
    @Test
    fun localSortingPreservesPartialDatesAndPutsUnknownDatesLastBothWays() {
        val dates = listOf(null, "2025-02-29", "2024-02", "2024-02-29", "2024", "2024-02", "2023-12-31")
        val albums = dates.mapIndexed { index, date ->
            Album("sample", index.toString(), "Album", 1, releaseDate = date)
        }
        val oldest = albums.sortedForDisplay(AlbumSort.Oldest)
        val newest = albums.sortedForDisplay(AlbumSort.Newest)
        assertEquals(listOf("6", "4", "2", "5", "3", "0", "1"), oldest.map(Album::albumId))
        assertEquals(listOf("3", "2", "5", "4", "6", "0", "1"), newest.map(Album::albumId))
        assertEquals(dates, albums.sortedForDisplay(AlbumSort.Default).map(Album::releaseDate))
        assertEquals("2024", albums[4].releaseDateLabel())
        for (valid in listOf("0000", "0000-02", "0000-02-29")) {
            assertEquals(valid, albums.first().copy(releaseDate = valid).releaseDateLabel())
        }
        for (unknown in listOf("2023-13", "2025-01-00", "2020-1-8", " 2024 ", "C97", "")) {
            assertNull(albums.first().copy(releaseDate = unknown).releaseDateLabel())
        }
    }

    @Test
    fun samplePagesSortAllFilteredAlbumsBeforeSlicingAndKeepRoleCounts() {
        val query = CatalogQuery(provider = "sample", circle = "夜航", artist = "深月", offset = 1, limit = 1)
        val first = query.selectSort(AlbumSort.Oldest)
        assertEquals(query.copy(sort = AlbumSort.Oldest, offset = 0), first)
        assertEquals(2, SampleCatalog.albums(first).total)
        assertEquals("Afterglow", SampleCatalog.albums(first).items.single().title)
        assertEquals("月影の湖", SampleCatalog.albums(first.copy(offset = 1)).items.single().title)
        assertEquals(AlbumSort.Oldest, CatalogFilter.Circle.applyTo(first, "").sort)

        val author = ArtistQuery("sample", "1", role = "composer", offset = 1, limit = 1)
        val oldest = author.selectSort(AlbumSort.Oldest)
        assertEquals(author.copy(sort = AlbumSort.Oldest, offset = 0), oldest)
        val works = SampleCatalog.artist(oldest)
        assertEquals("Afterglow", works.items.single().title)
        assertEquals("月影の湖", SampleCatalog.artist(oldest.copy(offset = 1)).items.single().title)
        assertEquals(SampleCatalog.artist(author).roles, works.roles)
        assertEquals(AlbumSort.Oldest, oldest.selectRole("vocalist").sort)
    }

    @Test
    fun catalogSortIsOptionalAndPreservedInFilteredPageRequests() = runTest {
        MockWebServer().use { server ->
            val base = server.url("/").toString()
            val api = CatalogApi()
            val query = CatalogQuery(keyword = "春", provider = "vocadb", artist = "A", offset = 24)
            for ((sort, expected) in listOf(
                AlbumSort.Default to null,
                AlbumSort.Newest to "release_desc",
                AlbumSort.Oldest to "release_asc",
            )) {
                server.enqueue(MockResponse().setBody("""{"total":24,"offset":24,"limit":24,"items":[]}"""))
                api.albums(base, query.copy(sort = sort))
                val url = requireNotNull(server.takeRequest().requestUrl)
                assertEquals(expected, url.queryParameter("sort"))
                assertEquals("春", url.queryParameter("q"))
                assertEquals("vocadb", url.queryParameter("provider"))
                assertEquals("A", url.queryParameter("artist"))
                assertEquals("24", url.queryParameter("offset"))
            }
        }
    }

    @Test
    fun artistKeepsIdentityAndRoleWhenChangingFromDefaultToEarliest() = runTest {
        MockWebServer().use { server ->
            val base = server.url("/").toString()
            val api = CatalogApi()
            val query = ArtistQuery("vocadb", "164", role = "vocalist")
            val body = """
                {"artist":{"provider":"vocadb","artist_id":"164","name":"A"},
                 "roles":[],"total":0,"offset":0,"limit":24,"items":[]}
            """.trimIndent()
            for (request in listOf(query, query.selectSort(AlbumSort.Oldest))) {
                server.enqueue(MockResponse().setBody(body))
                api.artist(base, request)
                val url = requireNotNull(server.takeRequest().requestUrl)
                assertEquals(if (request == query) null else "release_asc", url.queryParameter("sort"))
                assertEquals("vocalist", url.queryParameter("role"))
                assertEquals("164", url.queryParameter("artist_id"))
                assertEquals("vocadb", url.queryParameter("provider"))
            }
        }
    }
}
