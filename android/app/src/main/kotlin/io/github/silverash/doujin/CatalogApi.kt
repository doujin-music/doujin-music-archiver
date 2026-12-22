package io.github.silverash.doujin

import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import okhttp3.Call
import okhttp3.Callback
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response

private const val PAGE_SIZE = 24
private const val CONNECT_SECONDS = 10L

// 首次按关键词或署名搜索时，服务端可能需要建立全文索引。
private const val REQUEST_SECONDS = 120L
private val catalogJson = Json { ignoreUnknownKeys = true }

private class CatalogHttpError(val status: Int) :
    IOException("曲库请求失败（HTTP $status），请检查服务地址和查询条件")

/** 专辑编号只在同一数据源内唯一。 */
@Serializable
internal data class Album(
    val provider: String,
    @SerialName("album_id") val albumId: String,
    val title: String,
    @SerialName("track_count") val trackCount: Int,
    val circle: String? = null,
    @SerialName("album_artist") val albumArtist: String? = null,
    @SerialName("catalog_number") val catalogNumber: String? = null,
    @SerialName("event_name") val eventName: String? = null,
    @SerialName("release_date") val releaseDate: String? = null,
    @SerialName("cover_url") val coverUrl: String? = null,
    @SerialName("source_url") val sourceUrl: String? = null,
    @SerialName("search_match") val searchMatch: SearchMatch? = null,
    @SerialName("title_cn") val titleCn: String? = null,
    @SerialName("title_en") val titleEn: String? = null,
    val description: String? = null,
    @SerialName("album_type") val albumType: String? = null,
    @SerialName("disc_count") val discCount: Int? = null,
    @SerialName("duration_seconds") val durationSeconds: Int? = null,
    @SerialName("duration_raw") val durationRaw: String? = null,
    val label: String? = null,
    val publisher: String? = null,
    val credits: List<Credit> = emptyList(),
) {
    val key: String get() = "$provider:$albumId"
}

@Serializable
internal data class SearchMatch(
    val field: String,
    val value: String,
    val track: MatchedTrack? = null,
)

@Serializable
internal data class MatchedTrack(
    @SerialName("disc_number") val discNumber: Int,
    @SerialName("track_number") val trackNumber: Int,
    val title: String,
)

@Serializable
internal data class Track(
    @SerialName("disc_number") val discNumber: Int,
    @SerialName("track_number") val trackNumber: Int,
    val title: String,
    val artist: String? = null,
    @SerialName("duration_seconds") val durationSeconds: Int? = null,
    @SerialName("original_title") val originalTitle: String? = null,
    @SerialName("original_artist") val originalArtist: String? = null,
    @SerialName("original_work") val originalWork: String? = null,
    @SerialName("original_url") val originalUrl: String? = null,
    @SerialName("title_cn") val titleCn: String? = null,
    @SerialName("title_en") val titleEn: String? = null,
    @SerialName("track_type") val trackType: String? = null,
    val description: String? = null,
    @SerialName("source_url") val sourceUrl: String? = null,
    val credits: List<Credit> = emptyList(),
    @SerialName("has_lyrics") val hasLyrics: Boolean = false,
)

/** 署名按来源顺序保留，同名不同编号也能分别打开档案。 */
@Serializable
internal data class Credit(
    val name: String,
    val role: String,
    @SerialName("artist_id") val artistId: String? = null,
    @SerialName("raw_role") val rawRole: String? = null,
)

/** 默认顺序沿用各自的数据源，显式按发行日排序时由服务端先排序再分页。 */
@Serializable
internal enum class AlbumSort(val label: String, val parameter: String?) {
    Default("默认排序", null),
    Newest("最新发行", "release_desc"),
    Oldest("最早发行", "release_asc"),
}

/** 身份由来源和编号确定，切换职务或排序时回到该作者的第一页。 */
internal data class ArtistQuery(
    val provider: String,
    val artistId: String,
    val role: String? = null,
    val offset: Int = 0,
    val limit: Int = PAGE_SIZE,
    val sort: AlbumSort = AlbumSort.Newest,
) {
    fun selectRole(value: String?): ArtistQuery = copy(role = value, offset = 0)

    fun selectSort(value: AlbumSort): ArtistQuery = copy(sort = value, offset = 0)
}

/** 作者主页的基础资料。 */
@Serializable
internal data class Artist(
    val provider: String,
    @SerialName("artist_id") val artistId: String,
    val name: String,
    @SerialName("artist_type") val artistType: String? = null,
    @SerialName("image_url") val imageUrl: String? = null,
    val description: String? = null,
    @SerialName("source_url") val sourceUrl: String? = null,
)

/** 每种职务按专辑去重统计。 */
@Serializable
internal data class ArtistRole(val role: String, @SerialName("album_count") val albumCount: Int)

/** 作品受当前职务筛选，职务列表始终覆盖作者的全部作品。 */
@Serializable
internal data class ArtistPage(
    val artist: Artist,
    val roles: List<ArtistRole>,
    val total: Int,
    val limit: Int,
    val offset: Int,
    val items: List<Album>,
) {
    val works: AlbumPage get() = AlbumPage(total, limit, offset, items)
}

/** 一种语言、类别和来源对应一份歌词。 */
@Serializable
internal data class Lyrics(
    val language: String,
    val kind: String,
    val source: String,
    val body: String,
    val lines: List<LyricLine>,
)

/** 时间值相对于本分轨的起点。 */
@Serializable
internal data class LyricLine(
    @SerialName("time_ms") val timeMs: Long,
    val text: String,
)

@Serializable
internal data class CatalogQuery(
    val keyword: String = "",
    val provider: String = "",
    val circle: String = "",
    val artist: String = "",
    val offset: Int = 0,
    val limit: Int = PAGE_SIZE,
    val sort: AlbumSort = AlbumSort.Default,
) {
    fun selectSort(value: AlbumSort): CatalogQuery = copy(sort = value, offset = 0)
}

@Serializable
internal data class AlbumPage(
    val total: Int,
    val limit: Int,
    val offset: Int,
    val items: List<Album>,
)

/** 返回保留反向代理路径前缀的服务地址，输入无效时抛出 IllegalArgumentException。 */
internal fun normalizeServer(input: String): String = serverUrl(input).toString().removeSuffix("/")

private fun serverUrl(input: String): HttpUrl {
    val url = requireNotNull(input.trim().trimEnd('/').toHttpUrlOrNull()) {
        "请输入完整的 HTTP 或 HTTPS 地址，例如 https://music.example.com"
    }
    require(url.username.isEmpty() && url.password.isEmpty() && url.query == null && url.fragment == null) {
        "服务器地址不能包含账号、密码、查询参数或片段"
    }
    return url
}

/** 只访问曲库查询接口。网络错误、非成功状态和异常数据均以 IOException 返回。 */
internal class CatalogApi {
    private val client = OkHttpClient.Builder()
        .connectTimeout(CONNECT_SECONDS, TimeUnit.SECONDS)
        .readTimeout(REQUEST_SECONDS, TimeUnit.SECONDS)
        .callTimeout(REQUEST_SECONDS, TimeUnit.SECONDS)
        .followRedirects(false)
        .build()

    /** 保留服务端排序，按专辑分页读取搜索结果。 */
    suspend fun albums(server: String, query: CatalogQuery): AlbumPage {
        val request = serverUrl(server).newBuilder()
            .addPathSegments("api/catalog")
            .addQueryParameter("q", query.keyword.trim())
            .addQueryParameter("provider", query.provider)
            .addQueryParameter("circle", query.circle.trim())
            .addQueryParameter("artist", query.artist.trim())
            .addQueryParameter("limit", query.limit.toString())
            .addQueryParameter("offset", query.offset.toString())
        query.sort.parameter?.let { request.addQueryParameter("sort", it) }
        return fetch(request.build()) { body ->
            val page = catalogJson.decodeFromString<AlbumPage>(body)
            page.validate(query.offset)
            page
        }
    }

    private fun AlbumPage.validate(expectedOffset: Int) {
        require(total >= 0 && limit > 0 && offset == expectedOffset)
        require(items.size <= limit && items.size <= total)
        require(items.all { it.provider.isNotBlank() && it.albumId.isNotBlank() && it.trackCount >= 0 })
        require(items.distinctBy(Album::key).size == items.size)
    }

    /** 查询明确关联到作者编号的专辑与分轨署名。 */
    suspend fun artist(server: String, query: ArtistQuery): ArtistPage {
        val request = serverUrl(server).newBuilder()
            .addPathSegments("api/catalog/artist")
            .addQueryParameter("provider", query.provider)
            .addQueryParameter("artist_id", query.artistId)
            .addQueryParameter("limit", query.limit.toString())
            .addQueryParameter("offset", query.offset.toString())
        if (query.role != null) request.addQueryParameter("role", query.role)
        // 作者页默认按最新发行排列，省略参数保留旧版请求格式。
        if (query.sort != AlbumSort.Newest) {
            query.sort.parameter?.let { request.addQueryParameter("sort", it) }
        }
        return fetch(request.build()) { body ->
            val page = catalogJson.decodeFromString<ArtistPage>(body)
            require(page.artist.provider == query.provider && page.artist.artistId == query.artistId)
            require(page.artist.name.isNotBlank())
            require(page.roles.all { it.role.isNotBlank() && it.albumCount >= 0 })
            require(page.items.all { it.provider == query.provider })
            page.works.validate(query.offset)
            page
        }
    }

    /** 仅在打开歌词时按实际碟号和曲序查询，无需关联独立歌曲。 */
    suspend fun lyrics(server: String, album: Album, track: Track): List<Lyrics> {
        val url = serverUrl(server).newBuilder()
            .addPathSegments("api/catalog/lyrics")
            .addQueryParameter("provider", album.provider)
            .addQueryParameter("album_id", album.albumId)
            .addQueryParameter("disc_number", track.discNumber.toString())
            .addQueryParameter("track_number", track.trackNumber.toString())
            .build()
        return fetch(url) { body ->
            val versions = catalogJson.decodeFromString<List<Lyrics>>(body)
            for (version in versions) {
                require(version.source.isNotBlank() && version.body.isNotBlank())
                require(version.kind != "timeline" || version.lines.isNotEmpty())
                require(version.lines.all { it.timeMs >= 0 })
            }
            versions
        }
    }

    /** 按数据源和专辑编号读取分轨与原曲信息。 */
    suspend fun tracks(server: String, album: Album): List<Track> {
        val url = serverUrl(server).newBuilder()
            .addPathSegments("api/catalog/tracks")
            .addQueryParameter("provider", album.provider)
            .addQueryParameter("album_id", album.albumId)
            .build()
        return fetch(url) { catalogJson.decodeFromString<List<Track>>(it) }
    }

    /** 按专辑读取实体版本和购买渠道。旧服务未开放接口时跳过此区块。 */
    suspend fun releases(server: String, album: Album): ReleasePage {
        val url = serverUrl(server).newBuilder()
            .addPathSegments("api/catalog/releases")
            .addQueryParameter("provider", album.provider)
            .addQueryParameter("album_id", album.albumId)
            .build()
        return try {
            fetch(url) { catalogJson.decodeFromString<ReleasePage>(it).validated() }
        } catch (error: CatalogHttpError) {
            if (error.status != 404) throw error
            ReleasePage(emptyList(), emptyList())
        }
    }

    // 在 OkHttp 的回调线程上完成读取和解析，取消搜索时同步释放网络连接。
    private suspend fun <T> fetch(url: HttpUrl, decode: (String) -> T): T =
        suspendCancellableCoroutine { continuation ->
            val call = client.newCall(Request.Builder().url(url).build())
            continuation.invokeOnCancellation { call.cancel() }
            call.enqueue(object : Callback {
                override fun onFailure(call: Call, e: IOException) {
                    continuation.resumeWithException(IOException("无法连接曲库，请检查服务地址和网络", e))
                }

                override fun onResponse(call: Call, response: Response) {
                    val result = try {
                        response.use { readResponse(it, decode) }
                    } catch (error: IOException) {
                        continuation.resumeWithException(error)
                        return
                    }
                    continuation.resume(result)
                }
            })
        }

    private fun <T> readResponse(response: Response, decode: (String) -> T): T {
        if (!response.isSuccessful) {
            throw CatalogHttpError(response.code)
        }
        val text = try {
            response.body?.string()
        } catch (error: IOException) {
            throw IOException("曲库响应读取失败，请检查网络后重试", error)
        } ?: throw IOException("曲库没有返回数据，请检查服务地址")
        return try {
            decode(text)
        } catch (error: IllegalArgumentException) {
            throw IOException("曲库数据格式异常，请检查服务地址和版本", error)
        }
    }
}
