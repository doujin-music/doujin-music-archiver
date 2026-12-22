package io.github.silverash.doujin

import android.app.Application
import android.content.Context
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.edit
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import java.io.IOException
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json

internal enum class Section(val title: String, val icon: AppIcon) {
    Discover("发现", AppIcon.Compass),
    Library("曲库", AppIcon.Library),
    Saved("收藏", AppIcon.Heart),
    Settings("设置", AppIcon.Settings),
}

internal enum class Appearance(val title: String, val icon: AppIcon) {
    System("跟随系统", AppIcon.System),
    Light("浅色", AppIcon.Sun),
    Dark("深色", AppIcon.Moon),
}

internal sealed interface Albums {
    data object Loading : Albums
    data class Ready(val page: AlbumPage) : Albums
    data class Failed(val reason: String) : Albums
}

internal val providers = mapOf(
    "touhoudb" to "TouhouDB",
    "vocadb" to "VocaDB",
    "utaitedb" to "UtaiteDB",
    "bangumi" to "Bangumi",
)

internal fun providerLabel(provider: String): String = when (provider) {
    "sample" -> "示例曲库"
    "" -> "全部来源"
    else -> providers[provider] ?: provider
}

private const val SERVER_KEY = "server"
private const val APPEARANCE_KEY = "appearance"

/** 首项是默认曲库，其余为旧入口。未配置或主动选择示例时离线。 */
internal fun catalogServer(saved: String?, servers: List<String>): String? = when {
    saved == null || saved in servers -> servers.firstOrNull()
    saved.isEmpty() -> null
    else -> saved
}

/** 发现和曲库保留各自的请求与滚动位置，切换地址时隔离收藏。 */
internal class CatalogModel(application: Application) : AndroidViewModel(application) {
    private val preferences = application.getSharedPreferences("music", Context.MODE_PRIVATE)
    private val api = CatalogApi()
    private var discoveryJob: Job? = null
    private var searchJob: Job? = null
    private var connectionJob: Job? = null

    private val servers = application.resources.getStringArray(R.array.catalog_servers).map(::normalizeServer)
    val defaultServer = servers.firstOrNull()
    var server by mutableStateOf(catalogServer(preferences.getString(SERVER_KEY, null), servers))
        private set
    var appearance by mutableStateOf(
        Appearance.entries.firstOrNull { it.name == preferences.getString(APPEARANCE_KEY, null) } ?: Appearance.System,
    )
        private set
    var section by mutableStateOf(Section.Discover)
        private set
    var discovery by mutableStateOf<Albums>(Albums.Loading)
        private set
    var library by mutableStateOf<Albums>(Albums.Loading)
        private set
    var query by mutableStateOf(CatalogQuery())
        private set
    var draftKeyword by mutableStateOf("")
    var panels by mutableStateOf<List<DetailPanel>>(emptyList())
        private set
    var favorites by mutableStateOf(readFavorites())
        private set
    var checking by mutableStateOf(false)
        private set
    var connectionError by mutableStateOf<String?>(null)
        private set

    init {
        refresh()
    }

    fun select(target: Section) {
        if (target != section) cancelConnection()
        clearDetails()
        section = target
        if (target == Section.Library && library == Albums.Loading && searchJob?.isActive != true) {
            browse(query)
        }
    }

    fun changeAppearance(value: Appearance) {
        appearance = value
        preferences.edit { putString(APPEARANCE_KEY, value.name) }
    }

    fun refresh() {
        discoveryJob?.cancel()
        discovery = Albums.Loading
        discoveryJob = viewModelScope.launch {
            discovery = fetchPage(CatalogQuery())
            if (query == CatalogQuery() && searchJob?.isActive != true) library = discovery
        }
    }

    /** 选择器独立读取候选，关闭时由调用方取消，保留当前曲库结果。 */
    suspend fun fetchPage(filters: CatalogQuery): Albums {
        val address = server
        return try {
            val page = if (address == null) SampleCatalog.albums(filters) else api.albums(address, filters)
            Albums.Ready(page)
        } catch (error: IOException) {
            Albums.Failed(error.message.orEmpty())
        }
    }

    fun browse(filters: CatalogQuery) {
        clearDetails()
        section = Section.Library
        searchJob?.cancel()
        query = filters
        draftKeyword = filters.keyword
        library = Albums.Loading
        searchJob = viewModelScope.launch { library = fetchPage(filters) }
    }

    fun filterFromDetail(filter: CatalogFilter, name: String) {
        val base = if (section == Section.Library) query else CatalogQuery()
        browse(filter.applyTo(base, name))
    }

    fun open(album: Album) {
        val panel = AlbumPanel(album)
        openPanel(panel)
        loadReleases(panel)
    }

    /** 购买入口失败时仍允许查看分轨和歌词。 */
    fun loadReleases(panel: AlbumPanel) {
        panel.releaseRequest?.cancel()
        panel.releaseError = null
        val address = server
        panel.releaseRequest = viewModelScope.launch {
            try {
                panel.releases = if (address == null) {
                    SampleCatalog.physicalReleases(panel.album)
                } else {
                    api.releases(address, panel.album)
                }
            } catch (error: IOException) {
                panel.releaseError = error.message ?: "发行资料暂时不可用"
            }
        }
    }

    /** 缺少关联编号的自由署名只用于检索，不推断身份。 */
    fun openCredit(provider: String, credit: Credit) {
        val id = credit.artistId
        if (id.isNullOrBlank()) {
            filterFromDetail(CatalogFilter.Artist, credit.name)
        } else {
            openPanel(ArtistPanel(ArtistQuery(provider, id), credit.name))
        }
    }

    fun openLyrics(album: Album, track: Track) {
        openPanel(LyricsPanel(album, track))
    }

    private fun openPanel(panel: DetailPanel) {
        panels = panels + panel
        loadPanel(panel)
    }

    /** 翻页、切换职务和重试复用当前页面，不增加返回层级。 */
    fun loadPanel(panel: DetailPanel) {
        panel.request?.cancel()
        panel.error = null
        val address = server
        panel.request = viewModelScope.launch {
            try {
                when (panel) {
                    is AlbumPanel -> panel.tracks = if (address == null) {
                        SampleCatalog.tracks(panel.album)
                    } else {
                        api.tracks(address, panel.album)
                    }
                    is ArtistPanel -> panel.page = if (address == null) {
                        SampleCatalog.artist(panel.query)
                    } else {
                        api.artist(address, panel.query)
                    }
                    is LyricsPanel -> panel.versions = if (address == null) {
                        SampleCatalog.lyrics(panel.album, panel.track)
                    } else {
                        api.lyrics(address, panel.album, panel.track)
                    }
                }
            } catch (error: IOException) {
                panel.error = error.message ?: "曲库读取失败，请检查网络"
            }
        }
    }

    fun closeDetail() {
        panels.lastOrNull()?.cancel()
        panels = panels.dropLast(1)
    }

    private fun clearDetails() {
        panels.forEach(DetailPanel::cancel)
        panels = emptyList()
    }

    private val favoritesKey: String get() = "saved:" + server.orEmpty()

    private fun readFavorites(): List<Album> {
        val saved = preferences.getString(favoritesKey, null) ?: run {
            if (server == null || server != defaultServer) return emptyList()
            servers.drop(1).firstNotNullOfOrNull { preferences.getString("saved:$it", null) }
                ?: return emptyList()
        }
        return try {
            Json.decodeFromString<List<Album>>(saved)
        } catch (_: SerializationException) {
            Log.w("CatalogModel", "无法读取本地收藏，数据格式不兼容")
            emptyList()
        }
    }

    fun toggle(album: Album) {
        favorites = if (favorites.any { it.key == album.key }) {
            favorites.filterNot { it.key == album.key }
        } else {
            listOf(album.copy(searchMatch = null)) + favorites
        }
        preferences.edit { putString(favoritesKey, Json.encodeToString(favorites)) }
    }

    fun cancelConnection() {
        connectionJob?.cancel()
        checking = false
        connectionError = null
    }

    fun connect(input: String) {
        cancelConnection()
        val address = try {
            normalizeServer(input)
        } catch (error: IllegalArgumentException) {
            connectionError = error.message
            return
        }
        checking = true
        connectionJob = viewModelScope.launch {
            try {
                // 验证真实曲库接口，避免把登录页或其他服务当作可用曲库。
                val firstPage = api.albums(address, CatalogQuery())
                switchCatalog(address, firstPage)
            } catch (error: IOException) {
                connectionError = error.message
            } finally {
                checking = false
            }
        }
    }

    fun showSample() {
        cancelConnection()
        switchCatalog(null, SampleCatalog.albums(CatalogQuery()))
    }

    private fun switchCatalog(address: String?, firstPage: AlbumPage) {
        discoveryJob?.cancel()
        searchJob?.cancel()
        clearDetails()
        preferences.edit { putString(SERVER_KEY, address.orEmpty()) }
        server = address
        favorites = readFavorites()
        query = CatalogQuery()
        draftKeyword = ""
        discovery = Albums.Ready(firstPage)
        library = discovery
        section = Section.Discover
    }
}
