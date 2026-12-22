package io.github.silverash.doujin

/** 未连接服务器时的独立示例。示例编号不会发给线上接口。 */
internal object SampleCatalog {
    private data class Release(val album: Album, val tracks: List<Track>, val author: Artist)

    private const val LAKE = "月影の湖"
    private const val DAWN = "薄明"
    private val rin = Artist(
        "sample", "1", "深月 凛", "Producer",
        description = "来自夜航レコード的唱作人，用钢琴和人声记录夜色。",
    )
    private val dawnLyrics = listOf(
        Lyrics("ja", "original", "示例曲库", "湖に朝を浮かべて\n小舟に星を返そう", emptyList()),
        Lyrics("zh", "translation", "示例曲库", "让晨光浮上湖面\n把星星还给小舟", emptyList()),
        Lyrics(
            "ja", "timeline", "示例曲库",
            "[00:03.50]湖に朝を浮かべて\n[00:09.25]小舟に星を返そう",
            listOf(LyricLine(3_500, "湖に朝を浮かべて"), LyricLine(9_250, "小舟に星を返そう")),
        ),
    )

    private fun release(
        title: String,
        circle: String,
        author: Artist,
        date: String,
        songs: List<Pair<String, Int>>,
    ): Release {
        val composer = Credit(author.name, "composer", author.artistId)
        val album = Album(
            provider = "sample",
            albumId = title,
            title = title,
            trackCount = songs.size,
            circle = circle,
            albumArtist = author.name,
            releaseDate = date,
            eventName = "自主发行",
            durationSeconds = songs.sumOf { it.second },
            discCount = 1,
            albumType = "EP",
            credits = listOf(composer),
        )
        val tracks = songs.mapIndexed { index, (name, duration) ->
            val hasLyrics = title == LAKE && name == DAWN
            val credits = if (hasLyrics) {
                listOf(composer, composer.copy(role = "lyricist"), composer.copy(role = "vocalist"))
            } else {
                listOf(composer)
            }
            Track(
                1, index + 1, name, author.name, duration,
                credits = credits, hasLyrics = hasLyrics,
            )
        }
        return Release(album, tracks, author)
    }

    private val releases = listOf(
        release(
            LAKE, "夜航レコード", rin, "2025-12-28",
            listOf(DAWN to 86, "星を渡る舟" to 218, LAKE to 255, "静かな夜明け" to 179),
        ),
        release(
            "終電と夕焼け", "夕映え工房", Artist("sample", "2", "青井 透"), "2025-10-26",
            listOf("あの夏の駅" to 207, "終電と夕焼け" to 242, "帰り道" to 153),
        ),
        release(
            "深海通信", "水色音楽室", Artist("sample", "3", "凪"), "2025-08-17",
            listOf("海の底から" to 186, "夜光虫" to 223, "深海通信" to 256, "波紋" to 237, "浮上" to 97),
        ),
        release(
            "桜の手紙", "春待ち文庫", Artist("sample", "4", "小春"), "2025-04-27",
            listOf("桜の手紙" to 201, "風のしおり" to 189, "また春に" to 241),
        ),
        release(
            "Afterglow", "夜航レコード", rin, "2025-02-14",
            listOf("Afterglow" to 244, "夜の窓辺" to 227, "灯火" to 143),
        ),
    )

    fun artIndex(album: Album): Int? {
        if (album.provider != "sample") return null
        return releases.indexOfFirst { it.album.key == album.key }.takeIf { it in 0..3 }
    }

    fun tracks(album: Album): List<Track> = releases.first { it.album.key == album.key }.tracks

    /** 离线示例只演示同一盘号的两个版本，不把虚构专辑链接到真实商店。 */
    fun physicalReleases(album: Album): ReleasePage {
        if (album.albumId != LAKE) return ReleasePage(emptyList(), emptyList())
        val standard = PhysicalRelease(
            releaseId = 1,
            edition = "standard",
            catalogNumber = "SAMPLE-001",
            mediaType = "CD",
            releaseDate = album.releaseDate,
        )
        return ReleasePage(
            releases = listOf(standard, standard.copy(releaseId = 2, edition = "special")),
            searchLinks = emptyList(),
        )
    }

    fun lyrics(album: Album, track: Track): List<Lyrics> =
        if (album.albumId == LAKE && track.hasLyrics) dawnLyrics else emptyList()

    fun artist(query: ArtistQuery): ArtistPage {
        val works = releases.filter {
            it.author.provider == query.provider && it.author.artistId == query.artistId
        }
        val roles = works.associate { (album, tracks) ->
            val credits = album.credits + tracks.flatMap(Track::credits)
            album to credits.filter { it.artistId == query.artistId }.map(Credit::role).toSet()
        }
        val counts = roles.values.flatten().groupingBy { it }.eachCount()
        val matches = roles.filterValues { query.role == null || query.role in it }.keys.toList()
            .sortedForDisplay(query.sort)
        return ArtistPage(
            artist = works.first().author,
            roles = counts.map { (role, count) -> ArtistRole(role, count) },
            total = matches.size,
            limit = query.limit,
            offset = query.offset,
            items = matches.drop(query.offset).take(query.limit),
        )
    }

    fun albums(query: CatalogQuery): AlbumPage {
        val terms = query.keyword.trim().split(Regex("\\s+")).filter(String::isNotEmpty)
        val matches = releases.mapNotNull { (album, tracks) ->
            if (query.provider.isNotEmpty() && query.provider != album.provider) return@mapNotNull null
            if (!album.circle.orEmpty().contains(query.circle, ignoreCase = true)) return@mapNotNull null
            if (!album.albumArtist.orEmpty().contains(query.artist, ignoreCase = true)) return@mapNotNull null
            val fields = listOfNotNull(album.title, album.circle, album.albumArtist)
            val missing = terms.filterNot { term -> fields.any { it.contains(term, ignoreCase = true) } }
            if (missing.isEmpty()) return@mapNotNull album
            val hit = tracks.firstOrNull { track ->
                missing.all { track.title.contains(it, ignoreCase = true) }
            } ?: return@mapNotNull null
            val match = MatchedTrack(hit.discNumber, hit.trackNumber, hit.title)
            album.copy(searchMatch = SearchMatch("track", hit.title, match))
        }
        val items = matches.sortedForDisplay(query.sort).drop(query.offset).take(query.limit)
        return AlbumPage(matches.size, query.limit, query.offset, items)
    }
}
