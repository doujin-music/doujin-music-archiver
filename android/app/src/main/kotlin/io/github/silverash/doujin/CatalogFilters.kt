package io.github.silverash.doujin

import java.text.Normalizer

internal val creditSeparator = Regex(""",\s+|、|\s+feat\.\s*""", RegexOption.IGNORE_CASE)

internal enum class CatalogFilter(val label: String) {
    Circle("社团"),
    Artist("作者"),
    Provider("来源");

    fun selection(query: CatalogQuery): String = when (this) {
        Circle -> query.circle
        Artist -> query.artist
        Provider -> query.provider
    }

    /** 每种条件可选一个，切换条件后保留其余筛选并回到首页。 */
    fun applyTo(query: CatalogQuery, value: String): CatalogQuery {
        val name = value.trim()
        return when (this) {
            Circle -> query.copy(circle = name, offset = 0)
            Artist -> query.copy(artist = name, offset = 0)
            Provider -> query.copy(provider = name, offset = 0)
        }
    }
}

private fun normalizedName(name: String): String =
    Normalizer.normalize(name, Normalizer.Form.NFKC).lowercase()

/** 只展示接口真实返回的署名，分轨命中时优先采用对应分轨的作者。 */
internal fun AlbumPage.creditOptions(filter: CatalogFilter, input: String): List<String> {
    val term = normalizedName(input.trim())
    return items.flatMap { album ->
        when (filter) {
            CatalogFilter.Circle -> listOfNotNull(album.circle)
            CatalogFilter.Artist -> {
                val match = album.searchMatch?.takeIf { it.field == "artist" }
                val names = if (match != null) {
                    match.value.split(creditSeparator)
                } else {
                    // 结构化署名中的标点是名字的一部分。
                    album.albumArtist.orEmpty().split(creditSeparator) + album.credits.map(Credit::name)
                }
                val hits = names.filter { normalizedName(it).contains(term) }
                // 服务端还支持假名和异体字匹配，保留命中但字形不同的署名。
                hits.ifEmpty { if (album.searchMatch != null) names else emptyList() }
            }
            CatalogFilter.Provider -> emptyList()
        }
    }.map(String::trim).filter(String::isNotEmpty).distinctBy(::normalizedName)
}
