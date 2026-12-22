package io.github.silverash.doujin

import java.io.IOException
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DetailApiTest {
    @Test
    fun profileTypeKeepsEngineNamesAndDistinguishesPeopleFromRoles() {
        assertEquals("动画师", artistTypeLabel("Animator"))
        assertEquals("作词人", artistTypeLabel("Lyricist"))
        assertEquals("唱见", artistTypeLabel("Utaite"))
        assertEquals("演奏者", artistTypeLabel("Instrumentalist"))
        assertEquals("Synthesizer V 音源", artistTypeLabel("SynthesizerV"))
        assertEquals("UTAU 音源", artistTypeLabel("UTAU"))
        assertEquals("Studio", artistTypeLabel("Studio"))
    }

    @Test
    fun extraRolesKeepDistinctLabelsWhenGroupedOnArtistAndTrackPages() {
        val roles = listOf("animator", "band", "chorus", "distributor", "encoder", "session")
        assertEquals(
            listOf("动画制作", "乐队", "伴唱", "分销商", "编码", "session"),
            roles.map(::roleLabel),
        )
    }

    @Test
    fun structuredCreditsKeepIndependentAlbumAndTrackRolesAndOriginalWork() = runTest {
        MockWebServer().use { server ->
            val base = server.url("/").toString()
            val api = CatalogApi()
            val page = """
                {"total":1,"offset":0,"limit":24,"items":[{
                  "provider":"touhoudb","album_id":"9","title":"Night","title_cn":"星夜",
                  "track_count":1,"album_artist":"Alias","circle":"Moon",
                  "duration_seconds":3723,"duration_raw":"62m","disc_count":2,
                  "album_type":"Album","label":"A","publisher":"B","description":"Note",
                  "credits":[{"name":"Alias","role":"composer","artist_id":"15","sort_order":1}]
                }]}
            """.trimIndent()
            val tracks = """
                [{"disc_number":2,"track_number":3,"title":"星","title_en":"Star",
                  "artist":"A feat. B","track_type":"Cover","duration_seconds":123,
                  "original_artist":"Original","original_work":"Collection","has_lyrics":true,
                  "credits":[{"name":"A","role":"arranger","artist_id":"2"},
                    {"name":"B","role":"vocalist","artist_id":null,"raw_role":"Vocal"},
                    {"name":"A","role":"lyricist","artist_id":"2"}]}]
            """.trimIndent()
            server.enqueue(MockResponse().setBody(page))
            server.enqueue(MockResponse().setBody(tracks))
            val album = api.albums(base, CatalogQuery()).items.single()
            assertEquals("星夜", album.titleCn)
            assertEquals("Album", album.albumType)
            assertEquals("1:02:03", formatDuration(requireNotNull(album.durationSeconds)))
            assertEquals(listOf("Moon", "A", "B"), listOf(album.circle, album.label, album.publisher))
            assertEquals(Credit("Alias", "composer", "15"), album.credits.single())
            val track = api.tracks(base, album).single()
            assertEquals("Star", track.titleEn)
            assertEquals("A feat. B", track.artist)
            assertEquals("Original", track.originalArtist)
            assertEquals(listOf("编曲", "演唱", "作词"), track.credits.map { roleLabel(it.role) })
            assertEquals(listOf("2", null, "2"), track.credits.map(Credit::artistId))
            assertTrue(track.hasLyrics)
            assertEquals(2, server.requestCount)
        }
    }

    @Test
    fun oldFavoritesAndTracksNeedNoProfileOrLyricFields() {
        val album = Json.decodeFromString<Album>(
            """{"provider":"bangumi","album_id":"23","title":"Sun","track_count":1}""",
        )
        val track = Json.decodeFromString<Track>(
            """{"disc_number":1,"track_number":1,"title":"Sun","artist":"A"}""",
        )
        assertTrue(album.credits.isEmpty())
        assertTrue(track.credits.isEmpty())
        assertEquals("A", track.artist)
        assertFalse(track.hasLyrics)
    }

    @Test
    fun artistIdIsEncodedAndRoleAndOffsetStayWithinThatArtist() = runTest {
        MockWebServer().use { server ->
            val base = server.url("/music/").toString()
            val api = CatalogApi()
            val query = ArtistQuery("touhoudb", "9 +/男", role = "composer", offset = 24)
            val body = """
                {"artist":{"provider":"touhoudb","artist_id":"9 +/男","name":"Canonical",
                    "image_url":"https://images.example.org/p.png","artist_type":"Producer"},
                 "roles":[{"role":"composer","album_count":25},{"role":"arranger","album_count":4}],
                 "total":25,"limit":24,"offset":24,"items":[
                     {"provider":"touhoudb","album_id":"9","title":"Sun","track_count":1}]}
            """.trimIndent()
            server.enqueue(MockResponse().setBody(body))
            val profile = api.artist(base, query)
            val url = requireNotNull(server.takeRequest().requestUrl)
            assertEquals("/music/api/catalog/artist", url.encodedPath)
            assertEquals(query.artistId, url.queryParameter("artist_id"))
            assertEquals(query.provider, url.queryParameter("provider"))
            assertEquals(query.role, url.queryParameter("role"))
            assertEquals("24", url.queryParameter("offset"))
            assertEquals("24", url.queryParameter("limit"))
            assertEquals("Canonical", profile.artist.name)
            assertEquals(ArtistRole("arranger", 4), profile.roles.last())
            assertEquals("9", profile.works.items.single().albumId)
            assertEquals(25, profile.works.total)

            server.enqueue(MockResponse().setBody(body.replace("\"offset\":24", "\"offset\":0")))
            api.artist(base, query.selectRole(null))
            val all = requireNotNull(server.takeRequest().requestUrl)
            assertNull(all.queryParameter("role"))
            assertEquals("0", all.queryParameter("offset"))
        }
    }

    @Test
    fun rejectsOtherProvidersNamesakesAndMismatchedPage() = runTest {
        MockWebServer().use { server ->
            val base = server.url("/").toString()
            val api = CatalogApi()
            val body = """
                {"artist":{"provider":"vocadb","artist_id":"21","name":"A"},"roles":[],
                 "total":0,"limit":24,"offset":0,"items":[]}
            """.trimIndent()
            val expected = ArtistQuery("vocadb", "21")
            for (query in listOf(
                expected.copy(provider = "bangumi"),
                expected.copy(artistId = "22"),
                expected.copy(offset = 24),
            )) {
                server.enqueue(MockResponse().setBody(body))
                expectBadResponse { api.artist(base, query) }
            }
        }
    }

    @Test
    fun lyricsUseActualDiscAndTrackWithoutSongIdAndKeepMilliseconds() = runTest {
        MockWebServer().use { server ->
            val base = server.url("/library/").toString()
            val api = CatalogApi()
            val album = Album("vocadb", "A+B/1", "Album", 5)
            val track = Track(2, 5, "Song", hasLyrics = true)
            val body = """
                [
                 {"language":"ja","kind":"original","source":"a","body":"星","lines":[]},
                 {"language":"zh","kind":"translation","source":"b","body":"群星","lines":[]},
                 {"language":"ja","kind":"timeline","source":"c","body":"[01:02.015]星",
                  "lines":[{"time_ms":62015,"text":"星"}]}
                ]
            """.trimIndent()
            server.enqueue(MockResponse().setBody(body))
            val versions = api.lyrics(base, album, track)
            val url = requireNotNull(server.takeRequest().requestUrl)
            assertEquals("/library/api/catalog/lyrics", url.encodedPath)
            assertEquals("vocadb", url.queryParameter("provider"))
            assertEquals("A+B/1", url.queryParameter("album_id"))
            assertEquals("2", url.queryParameter("disc_number"))
            assertEquals("5", url.queryParameter("track_number"))
            assertEquals("群星", versions[1].body)
            assertEquals("01:02.015", formatTimestamp(versions.last().lines.single().timeMs))
            server.enqueue(MockResponse().setBody(body.replace("62015", "-1")))
            expectBadResponse { api.lyrics(base, album, track) }
            server.enqueue(MockResponse().setBody("[]"))
            assertTrue(api.lyrics(base, album, track).isEmpty())
        }
    }

    private suspend fun expectBadResponse(request: suspend () -> Unit) {
        try {
            request()
            throw AssertionError("异常数据应触发 IOException")
        } catch (error: IOException) {
            // 协程恢复调用栈时可能会再包一层同类型的异常。
            assertTrue(generateSequence<Throwable>(error) { it.cause }.last() is IllegalArgumentException)
            assertEquals("曲库数据格式异常，请检查服务地址和版本", error.message)
        }
    }
}
