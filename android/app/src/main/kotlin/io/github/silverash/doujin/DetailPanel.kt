package io.github.silverash.doujin

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.util.UUID
import kotlinx.coroutines.Job

/** 每次进入详情都保留独立状态，返回时恢复上一页的内容和位置。 */
internal sealed class DetailPanel(val title: String) {
    val stateKey: String = UUID.randomUUID().toString()
    var request: Job? = null
    var error by mutableStateOf<String?>(null)

    open fun cancel() {
        request?.cancel()
    }
}

/** 分轨和购买渠道独立加载、重试，离开专辑时同时取消。 */
internal class AlbumPanel(val album: Album) : DetailPanel("专辑详情") {
    var tracks by mutableStateOf<List<Track>?>(null)
    var releases by mutableStateOf<ReleasePage?>(null)
    var releaseError by mutableStateOf<String?>(null)
    var releaseRequest: Job? = null

    override fun cancel() {
        super.cancel()
        releaseRequest?.cancel()
    }
}

/** 档案与作品使用同一份查询，保留来源站点的署名。 */
internal class ArtistPanel(query: ArtistQuery, val creditedName: String) : DetailPanel("作者主页") {
    var query by mutableStateOf(query)
        private set
    var page by mutableStateOf<ArtistPage?>(null)

    fun select(value: ArtistQuery) {
        query = value
        page = null
    }
}

/** 各语种和时间轴按分轨一次加载。 */
internal class LyricsPanel(val album: Album, val track: Track) : DetailPanel("歌词") {
    var versions by mutableStateOf<List<Lyrics>?>(null)
}
