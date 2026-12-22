package io.github.silverash.doujin

import java.io.IOException
import kotlinx.coroutines.Job
import kotlinx.coroutines.test.runTest
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PhysicalReleaseTest {
    private val album = Album("bangumi", "A +/日", "Chronologue", 13)

    @Test
    fun sameCatalogNumberKeepsBothEditionsAndOnlyCountsVerifiedProducts() = runTest {
        MockWebServer().use { server ->
            val body = """
                {
                  "releases": [
                    {"release_id":1,"edition":"standard","media_type":"CD","catalog_number":"LAPR-0004",
                     "barcode":null,"release_date":"2022-08-13","links":[
                      {"platform":"booth","url":"https://booth.pm/ja/items/12","match_confidence":"candidate"},
                      {"platform":"diverse_direct","product_id":"lapr-0004","condition":"unknown",
                       "url":"https://www.diverse.direct/la-priere/lapr-0004/","match_confidence":"verified",
                       "source":"shop","last_checked_at":null,"price":null,"currency":null,"availability":"unknown"}
                    ]},
                    {"release_id":2,"edition":"special","catalog_number":"LAPR-0004","links":[
                      {"platform":"booth","url":"https://shop.example.org/ja/items/3","match_confidence":"verified"}
                    ]}
                  ],
                  "search_links": [
                    {"platform":"booth","url":"https://booth.pm/ja/search/LAPR-0004"},
                    {"platform":"booth","url":"https://booth.pm/ja/items/2"}
                  ]
                }
            """.trimIndent()
            server.enqueue(MockResponse().setBody(body))
            val page = CatalogApi().releases(server.url("/library/").toString(), album)
            val url = requireNotNull(server.takeRequest().requestUrl)
            assertEquals("/library/api/catalog/releases", url.encodedPath)
            assertEquals(album.provider, url.queryParameter("provider"))
            assertEquals(album.albumId, url.queryParameter("album_id"))
            assertEquals(listOf("通常版", "特装版"), page.releases.map { it.editionLabel })
            assertEquals(listOf("LAPR-0004", "LAPR-0004"), page.releases.map { it.catalogNumber })
            assertEquals(listOf("DIVERSE DIRECT", "BOOTH"), page.releases.first().links.map { it.shopName })
            assertTrue(page.releases.last().links.isEmpty())
            assertEquals("BOOTH", page.searchLinks.single().shopName)
            assertEquals("已核验 1 个商品", releaseSummary(page))
            assertEquals(1, server.requestCount)
        }
    }

    @Test
    fun unsupportedEndpointHidesReleaseEntryAndDoesNotChangeOtherRequests() = runTest {
        MockWebServer().use { server ->
            val base = server.url("/").toString()
            val api = CatalogApi()
            server.enqueue(MockResponse().setResponseCode(404))
            assertTrue(api.releases(base, album).empty)
            server.enqueue(MockResponse().setResponseCode(404))
            expectFailure { api.tracks(base, album) }
            server.enqueue(MockResponse().setResponseCode(503))
            expectFailure { api.releases(base, album) }
            server.enqueue(MockResponse().setBody("""[{"disc_number":1,"track_number":1,"title":"Track"}]"""))
            assertEquals("Track", api.tracks(base, album).single().title)
        }
    }

    @Test
    fun rejectsInvalidAndDuplicateReleaseIdsBeforeTheyBecomeLazyListKeys() = runTest {
        MockWebServer().use { server ->
            val base = server.url("/").toString()
            val api = CatalogApi()
            for (rows in listOf("""{"release_id":0}""", """{"release_id":1},{"release_id":1}""")) {
                server.enqueue(MockResponse().setBody("""{"releases":[$rows],"search_links":[]}"""))
                expectFailure { api.releases(base, album) }
            }
        }
    }

    @Test
    fun unverifiedProductsAndSearchesStaySeparate() {
        val product = ShopLink("booth", "https://booth.pm/ja/items/9", confidence = "candidate")
        val search = ShopLink("booth", "https://booth.pm/ja/search/cd")
        val release = PhysicalRelease(1, links = listOf(product, product, search))
        val page = ReleasePage(listOf(release), listOf(product, search)).validated()
        assertEquals(listOf(product), page.releases.single().links)
        assertEquals(listOf(search), page.searchLinks)
        assertEquals("1 个商品待核实", releaseSummary(page))
        assertEquals("前往商店搜索", releaseSummary(page.copy(releases = emptyList())))
        assertFalse(product.copy(confidence = "pending").isProduct())
    }

    @Test
    fun rejectsPlaintextUnknownShopsAndMisleadingUrls() {
        for (bad in listOf(
            "http://booth.pm/ja/items/1",
            "javascript:alert(1)",
            "https://user:password@booth.pm/ja/items/1",
            "https://booth.pm:9443/ja/items/1",
            "https://booth.pm@other.example/ja/items/1",
            "https://booth.pm.example/ja/items/1",
            "https://booth.pm\\@other.example/ja/items/1",
            "https://booth.pm/ja/items/1?redirect=https://other.example",
            "https://booth.pm/foo/../ja/items/1",
            "https://booth.pm/ja/items/1#bad",
            "https://booth.pm/ja/items/000",
            "https://booth.pm/ja/search/demo",
            "https://booth.pm/ja/items/1\n",
            "https://www.amazon.co.jp/dp/B001OFB6LC",
        )) {
            assertFalse(bad, ShopLink("booth", bad, confidence = "verified").isProduct())
        }
        val spotify = ShopLink("spotify", "https://open.spotify.com/album/1", confidence = "verified")
        assertFalse(spotify.isProduct())
        for (slug in listOf("category", "cart", "downloads", "wp-admin", "%2F%2Fother")) {
            val url = "https://www.diverse.direct/$slug/a/"
            assertFalse(ShopLink("diverse_direct", url, confidence = "verified").isProduct())
        }
        assertFalse(ShopLink("booth", "https://booth.pm/redirect?to=other.example").isSearch())
        assertFalse(ShopLink("cdjapan", "https://www.cdjapan.co.jp/searchuni?q=cd&next=other.example").isSearch())
    }

    @Test
    fun canonicalProductAndSearchUrlsAreSupported() {
        val products = mapOf(
            "booth" to "https://booth.pm/ja/items/123",
            "melonbooks" to "https://www.melonbooks.co.jp/detail/detail.php?product_id=773532",
            "toranoana" to "https://ecs.toranoana.jp/tora/ec/item/040030534862/",
            "diverse_direct" to "https://www.diverse.direct/%E9%9B%AA/code-1/",
            "akiba_hobby" to "https://shop.akbh.jp/products/2100000094776",
            "sony_music_shop" to "https://www.sonymusicshop.jp/m/item/itemShw.php?site=S&cd=MHCL-1496",
            "amazon_jp" to "https://www.amazon.co.jp/dp/B001OFB6LC",
            "surugaya" to "https://www.suruga-ya.jp/product/detail/120037678",
            "cdjapan" to "https://www.cdjapan.co.jp/product/MHCL-1496",
            "hmv" to "https://www.hmv.co.jp/en/artist_kradness_000000000541598/item_KRAD-VORTEX_5548259",
            "tower_records" to "https://tower.jp/item/12",
        )
        for ((platform, url) in products) {
            val link = ShopLink(platform, url, confidence = "verified")
            assertTrue(platform, link.isProduct())
            assertFalse(platform, link.isSearch())
        }
        val alternate = "https://ec.toranoana.jp/joshi/ec/item/040030534862/"
        assertTrue(ShopLink("toranoana", alternate, confidence = "candidate").isProduct())
        assertTrue(ShopLink("booth", "https://booth.pm/ja/search/Bad%20Apple%21").isSearch())
        assertTrue(ShopLink("cdjapan", "https://www.cdjapan.co.jp/searchuni?q=MHCL-1496").isSearch())
        assertTrue(ShopLink("surugaya", "https://www.suruga-ya.jp/search?category=&search_word=A%2BB").isSearch())
    }

    @Test
    fun albumPanelCancelsTracksAndReleasesTogetherWhenClosed() {
        val panel = AlbumPanel(album)
        val tracks = Job()
        val releases = Job()
        panel.request = tracks
        panel.releaseRequest = releases
        panel.cancel()
        assertTrue(tracks.isCancelled)
        assertTrue(releases.isCancelled)
    }

    @Test
    fun sampleHasTwoEditionsWithNoStoreTargets() {
        val demo = SampleCatalog.albums(CatalogQuery(keyword = "薄明")).items.single()
        val page = SampleCatalog.physicalReleases(demo)
        assertEquals("2 个版本", releaseSummary(page))
        assertTrue(page.releases.all { it.links.isEmpty() })
        assertTrue(page.searchLinks.isEmpty())
    }

    private suspend fun expectFailure(request: suspend () -> Unit) {
        try {
            request()
            throw AssertionError("Expected request failure")
        } catch (failure: IOException) {
            assertTrue(!failure.message.isNullOrBlank())
        }
    }
}
