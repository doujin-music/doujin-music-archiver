package io.github.silverash.doujin

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull

/** 盘号可能由多个版本共用，按曲库的发行编号保留每个版本。 */
@Serializable
internal data class PhysicalRelease(
    @SerialName("release_id") val releaseId: Long,
    val edition: String? = null,
    @SerialName("catalog_number") val catalogNumber: String? = null,
    val barcode: String? = null,
    @SerialName("media_type") val mediaType: String? = null,
    @SerialName("release_date") val releaseDate: String? = null,
    val links: List<ShopLink> = emptyList(),
) {
    val editionLabel: String
        get() = when (edition) {
            null, "", "unspecified" -> "版本未标明"
            "standard" -> "通常版"
            "limited" -> "限定版"
            "special" -> "特装版"
            "first" -> "初回版"
            else -> edition
        }
}

/** 店内搜索和商品共用平台标识，但只有商品有匹配依据。 */
@Serializable
internal data class ShopLink(
    val platform: String,
    val url: String,
    @SerialName("product_id") val productId: String? = null,
    @SerialName("match_confidence") val confidence: String? = null,
    val condition: String? = null,
) {
    val verified: Boolean get() = confidence == "verified"
    val shopName: String get() = shops.getValue(platform).name

    fun isProduct(): Boolean {
        if (confidence != "verified" && confidence != "candidate") return false
        val target = shopUrl() ?: return false
        val path = if (platform == "diverse_direct") {
            val segments = target.pathSegments
            if (segments.size != 3 || segments.first().lowercase() in reservedSlugs) return false
            segments.joinToString("/", prefix = "/")
        } else {
            target.encodedPath
        }
        if (!shops.getValue(platform).productPath.matches(path)) return false
        return when (platform) {
            "melonbooks" -> target.querySize == 1 && target.queryParameter("product_id")?.matches(number) == true
            "sony_music_shop" -> target.querySize == 2 && target.queryParameter("site") == "S" &&
                target.queryParameter("cd")?.matches(sonyCode) == true
            else -> target.query == null
        }
    }

    fun isSearch(): Boolean {
        if (confidence != null || productId != null) return false
        val target = shopUrl() ?: return false
        return when (platform) {
            "booth" -> target.query == null && target.encodedPath.startsWith("/ja/search/") &&
                target.pathSegments.size == 3 && target.pathSegments.last().isNotBlank()
            "surugaya" -> target.encodedPath == "/search" && target.querySize == 2 &&
                target.queryParameter("category") == "" && !target.queryParameter("search_word").isNullOrBlank()
            "cdjapan" -> target.encodedPath == "/searchuni" && target.querySize == 1 &&
                !target.queryParameter("q").isNullOrBlank()
            else -> false
        }
    }

    // 曲库可能使用明文 HTTP。只接受后端规范化的商店地址，阻止
    // 伪造域名、用户信息、跳转路径及不同 URI 解析器间的差异。
    private fun shopUrl(): HttpUrl? {
        val shop = shops[platform] ?: return null
        if ('\\' in url || url.any(Char::isISOControl)) return null
        val parsed = url.toHttpUrlOrNull() ?: return null
        if (parsed.host !in shop.hosts || !url.startsWith("https://${parsed.host}/")) return null
        return parsed.takeIf { it.fragment == null && it.toString() == url }
    }
}

/** 仅在解码时过滤不受信任的商店地址，不丢弃其他有效链接或发行版本。 */
@Serializable
internal data class ReleasePage(
    val releases: List<PhysicalRelease>,
    @SerialName("search_links") val searchLinks: List<ShopLink>,
) {
    val empty: Boolean get() = releases.isEmpty() && searchLinks.isEmpty()

    fun validated(): ReleasePage {
        require(releases.all { it.releaseId > 0 })
        require(releases.distinctBy(PhysicalRelease::releaseId).size == releases.size)
        return copy(
            releases = releases.map { release ->
                val links = release.links.filter(ShopLink::isProduct)
                    .sortedByDescending(ShopLink::verified).distinctBy(ShopLink::url)
                release.copy(links = links)
            },
            searchLinks = searchLinks.filter(ShopLink::isSearch).distinctBy(ShopLink::url),
        )
    }
}

private class Shop(val name: String, path: String, vararg val hosts: String) {
    val productPath = Regex(path)
}

private const val ITEM_NUMBER = "0*[1-9][0-9]*"
private val number = Regex(ITEM_NUMBER)
private val sonyCode = Regex("[A-Z-]*[0-9][A-Z0-9-]*")
private val reservedSlugs = setOf(
    "category", "tag", "author", "page", "search", "cart", "checkout", "download", "downloads",
    "digital", "wp-includes", "wp-admin", "wp-content", "wp-json", "product-category",
)
private val shops = mapOf(
    "booth" to Shop("BOOTH", "/ja/items/$ITEM_NUMBER", "booth.pm"),
    "melonbooks" to Shop("Melonbooks", "/detail/detail\\.php", "www.melonbooks.co.jp"),
    "toranoana" to Shop(
        "虎之穴", "/(tora|joshi)(_r)?/ec/item/$ITEM_NUMBER/", "ecs.toranoana.jp", "ec.toranoana.jp",
    ),
    "diverse_direct" to Shop(
        "DIVERSE DIRECT", "/[\\p{L}\\p{N}_-]+/[a-zA-Z0-9_-]+/", "www.diverse.direct",
    ),
    "akiba_hobby" to Shop("AKIBA-HOBBY", "/products/$ITEM_NUMBER", "shop.akbh.jp"),
    "sony_music_shop" to Shop("Sony Music Shop", "/m/item/itemShw\\.php", "www.sonymusicshop.jp"),
    "amazon_jp" to Shop("Amazon 日本", "/dp/[A-Z0-9]{10}", "www.amazon.co.jp"),
    "surugaya" to Shop("骏河屋", "/product/detail/$ITEM_NUMBER", "www.suruga-ya.jp"),
    "cdjapan" to Shop("CDJapan", "/product/[a-zA-Z_-]*[0-9][a-zA-Z0-9_-]*", "www.cdjapan.co.jp"),
    "hmv" to Shop("HMV", "/(en/)?artist_[A-Za-z0-9_-]+/item_[A-Za-z0-9_-]+_$ITEM_NUMBER", "www.hmv.co.jp"),
    "tower_records" to Shop("Tower Records", "/item/$ITEM_NUMBER", "tower.jp"),
)
