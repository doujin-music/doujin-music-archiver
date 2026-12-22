package io.github.silverash.doujin

import java.io.IOException
import kotlinx.coroutines.test.runTest
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class CatalogApiTest {
    @Test
    fun unconfiguredBuildStartsOfflineAndKeepsSavedServers() {
        assertNull(catalogServer(null, emptyList()))
        assertNull(catalogServer("", emptyList()))
        val custom = "https://music.example.com/library"
        assertEquals(custom, catalogServer(custom, emptyList()))
    }

    @Test
    fun configuredDefaultMigratesOldServersWithoutChangingExplicitChoices() {
        val current = "http://catalog.example.com:8787"
        val previous = "https://catalog.example.com"
        val legacy = "https://legacy.example.com"
        val servers = listOf(current, previous, legacy)
        assertEquals(current, catalogServer(null, servers))
        assertEquals(current, catalogServer(previous, servers))
        assertEquals(current, catalogServer(legacy, servers))
        assertNull(catalogServer("", servers))
        val custom = "https://music.example.com/library"
        assertEquals(custom, catalogServer(custom, servers))
        val customHttp = "http://music.example.com:8787/library"
        assertEquals(customHttp, catalogServer(customHttp, servers))
    }

    @Test
    fun portraitsAndCoversOnlyAcceptHttpsWithoutCredentials() {
        assertEquals("https://host/image.png", imageAddress("https://host/image.png"))
        assertNull(imageAddress("http://host/image.png"))
        assertNull(imageAddress("https://user:pass@host/image.png"))
        assertNull(imageAddress("file:///data/private/photo.png"))
    }

    @Test
    fun normalizeKeepsCustomHttpAndHttpsHostsPortsAndBasePaths() {
        val addresses = listOf(
            "http://catalog.example.com:8787",
            "http://10.0.2.2:8787",
            "http://192.0.2.1:8787",
            "http://192.0.2.1:8888/other",
            "http://192.0.2.2:8888",
            "http://192.0.2.25:8787/music",
            "http://[2001:db8::1]:8787",
            "http://example.com",
            "http://music.example.com:8787/dma",
            "https://music.example.com/dma",
        )
        for (address in addresses) {
            assertEquals(address, normalizeServer(" $address/ "))
        }
    }

    @Test
    fun normalizeRejectsInvalidSchemesCredentialsQueriesAndFragments() {
        val invalidAddresses = listOf(
            "music.example.com:8787",
            "ftp://music.example.com",
            "http://",
            "http://host:65536",
            "http://user:pass@host",
            "http://192.0.2.1:8787?token=x",
            "http://host/#x",
            "https://user@example.com",
            "https://host/?key=x",
            "https://host/#x",
        )
        for (invalid in invalidAddresses) {
            assertThrows(IllegalArgumentException::class.java) { normalizeServer(invalid) }
        }
    }

    @Test
    fun catalogAndTracksPreserveEncodedFiltersAndTrackMatch() = runTest {
        MockWebServer().use { server ->
            val base = server.url("/music/").toString()
            val api = CatalogApi()
            val pageJson = """
                {"total":25,"limit":24,"offset":24,"items":[{
                  "provider":"touhoudb","album_id":"A+B/1","title":"東方","track_count":1,
                  "search_match":{"field":"track","value":"春","track_count":1,
                    "track":{"disc_number":1,"track_number":2,"title":"春"}}
                }]}
            """.trimIndent()
            val tracksJson = """
                [{"disc_number":1,"track_number":2,"title":"春","artist":null,"original_title":"春の湊に"}]
            """.trimIndent()
            server.enqueue(MockResponse().setBody(pageJson))
            server.enqueue(MockResponse().setBody(tracksJson))
            val query = CatalogQuery("東方 + 春", "touhoudb", "A&B", "凋叶棕", offset = 24)
            val album = api.albums(base, query).items.single()
            val catalogUrl = requireNotNull(server.takeRequest().requestUrl)
            assertEquals("/music/api/catalog", catalogUrl.encodedPath)
            assertEquals(query.keyword, catalogUrl.queryParameter("q"))
            assertEquals(query.circle, catalogUrl.queryParameter("circle"))
            assertEquals(query.artist, catalogUrl.queryParameter("artist"))
            assertEquals("24", catalogUrl.queryParameter("offset"))
            assertEquals(2, album.searchMatch?.track?.trackNumber)

            assertEquals("春の湊に", api.tracks(base, album).single().originalTitle)
            val tracksUrl = requireNotNull(server.takeRequest().requestUrl)
            assertEquals("/music/api/catalog/tracks", tracksUrl.encodedPath)
            assertEquals("A+B/1", tracksUrl.queryParameter("album_id"))
            assertEquals("touhoudb", tracksUrl.queryParameter("provider"))
        }
    }

    @Test
    fun catalogDoesNotFollowHttpRedirects() = runTest {
        MockWebServer().use { server ->
            val address = server.url("/music/").toString()
            server.enqueue(MockResponse().setResponseCode(302).setHeader("Location", "/other"))
            server.enqueue(MockResponse().setResponseCode(404))

            try {
                CatalogApi().albums(address, CatalogQuery())
                throw AssertionError("曲库重定向应当被拒绝")
            } catch (error: IOException) {
                assertTrue("302" in error.message.orEmpty())
            }
            assertEquals(1, server.requestCount)
        }
    }

    @Test
    fun invalidAndFailedResponsesDoNotExposeServerContent() = runTest {
        MockWebServer().use { server ->
            val base = server.url("/").toString()
            val api = CatalogApi()
            server.enqueue(MockResponse().setResponseCode(500).setBody("private-content"))
            server.enqueue(MockResponse().setBody("private-content"))
            repeat(2) {
                try {
                    api.albums(base, CatalogQuery())
                    throw AssertionError("异常响应应触发 IOException")
                } catch (error: IOException) {
                    assertTrue("private-content" !in error.message.orEmpty())
                }
            }
        }
    }
}
