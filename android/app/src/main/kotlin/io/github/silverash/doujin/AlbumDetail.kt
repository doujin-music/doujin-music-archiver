package io.github.silverash.doujin

import android.widget.Toast
import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withLink
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull

internal data class DetailActions(
    val onFavorite: () -> Unit,
    val onRetry: () -> Unit,
    val onRetryReleases: () -> Unit,
    val onCircle: (String) -> Unit,
    val onArtist: (String) -> Unit,
    val onOriginal: (String) -> Unit,
    val onCredit: (Credit) -> Unit,
    val onLyrics: (Track) -> Unit,
)

/** 网易云音乐风格的专辑详情页：黑胶头部 + 浅灰分区带 + 无卡片平铺曲目列表。 */
@Composable
internal fun AlbumDetail(
    panel: AlbumPanel,
    album: Album,
    tracks: List<Track>?,
    error: String?,
    favorite: Boolean,
    actions: DetailActions,
) {
    val colors = MaterialTheme.colorScheme
    val list = rememberLazyListState()
    val scope = rememberCoroutineScope()
    val match = album.searchMatch?.track
    val matchIndex = remember(tracks, match) {
        if (match == null) null else tracks?.indexOfFirst {
            it.discNumber == match.discNumber && it.trackNumber == match.trackNumber
        }?.takeIf { it >= 0 }
    }
    LazyColumn(
        state = list,
        modifier = Modifier.fillMaxSize().background(colors.surface).navigationBarsPadding(),
        contentPadding = PaddingValues(bottom = 28.dp),
    ) {
        item(key = "header") {
            AlbumHeader(panel, album, favorite, actions)
            Spacer(
                Modifier
                    .fillMaxWidth()
                    .height(6.dp)
                    .background(colors.surfaceContainer),
            )
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    "曲目列表",
                    Modifier.semantics { heading() },
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                )
                Text(
                    "(${tracks?.size ?: album.trackCount})",
                    Modifier.weight(1f),
                    style = MaterialTheme.typography.labelMedium,
                    color = colors.onSurfaceVariant,
                )
                if (matchIndex != null) {
                    TextButton(
                        onClick = { scope.launch { list.animateScrollToItem(matchIndex + 1) } },
                        contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
                    ) {
                        Text("定位匹配曲目", style = MaterialTheme.typography.labelMedium)
                        Glyph(AppIcon.ChevronRight, modifier = Modifier.size(14.dp))
                    }
                }
            }
            HorizontalDivider(thickness = 0.5.dp, color = colors.outlineVariant)
        }
        when {
            error != null -> item {
                Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(error, color = colors.error, style = MaterialTheme.typography.bodyMedium)
                    TextButton(onClick = actions.onRetry) { Text("重试") }
                }
            }
            tracks == null -> item {
                LinearProgressIndicator(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
                    color = colors.onSurface,
                    trackColor = colors.surfaceContainer,
                )
            }
            tracks.isEmpty() -> item {
                Text(
                    "暂无曲目资料",
                    Modifier.padding(16.dp),
                    color = colors.onSurfaceVariant,
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
            else -> itemsIndexed(tracks) { index, track ->
                val multipleDiscs = tracks.first().discNumber != tracks.last().discNumber
                if (multipleDiscs && tracks.getOrNull(index - 1)?.discNumber != track.discNumber) {
                    Text(
                        "Disc ${track.discNumber}",
                        Modifier
                            .fillMaxWidth()
                            .background(colors.surfaceContainer)
                            .padding(horizontal = 16.dp, vertical = 6.dp)
                            .semantics { heading() },
                        color = colors.onSurfaceVariant,
                        style = MaterialTheme.typography.labelMedium,
                        fontWeight = FontWeight.SemiBold,
                    )
                }
                TrackRow(track, matched = index == matchIndex, actions = actions)
            }
        }
    }
}

@Composable
private fun AlbumHeader(
    panel: AlbumPanel,
    album: Album,
    favorite: Boolean,
    actions: DetailActions,
) {
    val colors = MaterialTheme.colorScheme
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 16.dp)) {
        Row(
            horizontalArrangement = Arrangement.spacedBy(16.dp),
            verticalAlignment = Alignment.Top,
        ) {
            VinylAlbumCover(album = album, coverSize = 108.dp, peekWidth = 14.dp)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    album.title,
                    Modifier.semantics { heading() },
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.Bold,
                    maxLines = 3,
                    overflow = TextOverflow.Ellipsis,
                )
                AlternateTitles(album.title, album.titleCn, album.titleEn)
                album.circle?.takeIf(String::isNotBlank)?.let { circle ->
                    Row(
                        modifier = Modifier
                            .clip(RoundedCornerShape(4.dp))
                            .clickable(role = Role.Button) { actions.onCircle(circle) }
                            .padding(vertical = 2.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        Text(
                            "社团: $circle",
                            style = MaterialTheme.typography.bodySmall,
                            fontWeight = FontWeight.Medium,
                            color = colors.onSurface,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Glyph(
                            AppIcon.ChevronRight,
                            Modifier.size(13.dp),
                            tint = colors.onSurfaceVariant,
                        )
                    }
                }
                val summary = listOfNotNull(
                    album.releaseDate?.takeIf(String::isNotBlank)?.let { "发行 $it" },
                    album.eventName?.takeIf(String::isNotBlank),
                    album.albumType?.takeIf(String::isNotBlank),
                ).joinToString(" · ")
                if (summary.isNotEmpty()) {
                    Text(
                        summary,
                        style = MaterialTheme.typography.labelSmall,
                        color = colors.onSurfaceVariant,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
        Description(album.description)
        Row(
            modifier = Modifier.fillMaxWidth().padding(top = 14.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            FavoriteButton(favorite = favorite, onClick = actions.onFavorite)
            SourceActionButton(album.sourceUrl, providerLabel(album.provider))
        }
        ReleaseEntry(panel, actions.onRetryReleases)
        val metaItems = buildList {
            album.catalogNumber?.takeIf(String::isNotBlank)?.let { add("盘号: $it") }
            album.discCount?.takeIf { it > 1 }?.let { add("${it}碟") }
            val duration = album.durationSeconds?.takeIf { it > 0 }?.let(::formatDuration)
                ?: album.durationRaw
            duration?.takeIf(String::isNotBlank)?.let { add("总时长 $it") }
            if (album.credits.none { it.role == "label" && it.name == album.label }) {
                album.label?.takeIf(String::isNotBlank)?.let { add("厂牌: $it") }
            }
            if (album.credits.none { it.role == "publisher" && it.name == album.publisher }) {
                album.publisher?.takeIf(String::isNotBlank)?.let { add("发行商: $it") }
            }
        }
        if (metaItems.isNotEmpty()) {
            Text(
                metaItems.joinToString(" · "),
                Modifier.padding(top = 12.dp),
                style = MaterialTheme.typography.labelSmall,
                color = colors.onSurfaceVariant,
            )
        }
        val artists = remember(album) {
            val names = album.credits.mapTo(hashSetOf(), Credit::name)
            album.albumArtist.orEmpty().split(creditSeparator).map(String::trim)
                .filter { it.isNotEmpty() && it !in names }.distinct()
        }
        if (artists.isNotEmpty()) {
            FlowRow(
                modifier = Modifier.fillMaxWidth().padding(top = 10.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                artists.forEachIndexed { index, artist ->
                    CatalogFilter.Artist.CreditChip(artist, index) { actions.onArtist(artist) }
                }
            }
        }
        if (album.credits.isNotEmpty()) {
            HorizontalDivider(
                Modifier.padding(top = 14.dp, bottom = 8.dp),
                thickness = 0.5.dp,
                color = colors.outlineVariant,
            )
            CreditRows(album.credits, actions.onCredit)
        }
    }
}

@Composable
private fun FavoriteButton(favorite: Boolean, onClick: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val haptic = LocalHapticFeedback.current
    val fill by animateColorAsState(
        if (favorite) colors.onSurface else colors.surface,
        label = "收藏背景",
    )
    val tint by animateColorAsState(
        if (favorite) colors.surface else colors.onSurface,
        label = "收藏文字",
    )
    val borderColor by animateColorAsState(
        if (favorite) colors.onSurface else colors.outline,
        label = "收藏边框",
    )
    Row(
        modifier = Modifier
            .favoritePulse(favorite)
            .clip(CircleShape)
            .background(fill)
            .border(1.dp, borderColor, CircleShape)
            .pressScale(targetScale = 0.94f) {
                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                onClick()
            }
            .padding(horizontal = 16.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        val icon = if (favorite) AppIcon.HeartFilled else AppIcon.Heart
        Glyph(icon, modifier = Modifier.size(16.dp), tint = tint)
        Text(
            if (favorite) "已收藏" else "收藏专辑",
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.Medium,
            color = tint,
        )
    }
}

@Composable
internal fun openWebLink(url: String): () -> Unit {
    val handler = LocalUriHandler.current
    val context = LocalContext.current
    return {
        try {
            handler.openUri(url)
        } catch (_: IllegalArgumentException) {
            Toast.makeText(context, "未找到可打开此链接的应用", Toast.LENGTH_SHORT).show()
        }
    }
}

@Composable
private fun SourceActionButton(url: String?, label: String) {
    val link = url?.toHttpUrlOrNull()?.takeIf { it.username.isEmpty() && it.password.isEmpty() }
    val colors = MaterialTheme.colorScheme
    if (link == null) return
    Row(
        Modifier
            .clip(CircleShape)
            .background(colors.surface)
            .border(1.dp, colors.outline, CircleShape)
            .pressScale(targetScale = 0.94f, onClick = openWebLink(link.toString()))
            .padding(horizontal = 14.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        Text(label, color = colors.onSurface, style = MaterialTheme.typography.labelLarge)
        Glyph(AppIcon.External, Modifier.size(14.dp), "查看来源", colors.onSurfaceVariant)
    }
}

@Composable
private fun ArtistCredits(credits: String?, onArtist: (String) -> Unit) {
    if (credits.isNullOrBlank()) return
    val colors = MaterialTheme.colorScheme
    val names = buildAnnotatedString {
        var start = 0
        fun appendArtist(end: Int) {
            val name = credits.substring(start, end).trim()
            if (name.isNotEmpty()) {
                withLink(LinkAnnotation.Clickable(name) { onArtist(name) }) { append(name) }
            }
        }
        for (separator in creditSeparator.findAll(credits)) {
            appendArtist(separator.range.first)
            append(separator.value)
            start = separator.range.last + 1
        }
        appendArtist(credits.length)
    }
    Text(names, style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
}

/** 网易云音乐式无卡片紧凑曲目行，左侧阿拉伯序号，右侧极简「词」方框按钮。 */
@Composable
private fun TrackRow(track: Track, matched: Boolean, actions: DetailActions) {
    val colors = MaterialTheme.colorScheme
    val rowBackground = if (matched) colors.surfaceContainer else colors.surface
    Column(Modifier.fillMaxWidth().background(rowBackground).semantics { selected = matched }) {
        Row(
            Modifier
                .fillMaxWidth()
                .height(IntrinsicSize.Min)
                .padding(end = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (matched) {
                Box(Modifier.width(3.dp).fillMaxHeight().background(colors.onSurface))
            } else {
                Spacer(Modifier.width(3.dp))
            }
            Text(
                track.trackNumber.toString(),
                modifier = Modifier.width(38.dp).padding(vertical = 12.dp),
                textAlign = TextAlign.Center,
                color = if (matched) colors.onSurface else colors.onSurfaceVariant,
                fontWeight = if (matched) FontWeight.Bold else FontWeight.Normal,
                style = MaterialTheme.typography.bodyMedium,
            )
            Column(
                Modifier.weight(1f).padding(vertical = 11.dp),
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        track.title,
                        Modifier.weight(1f, fill = false),
                        style = MaterialTheme.typography.bodyLarge,
                        fontWeight = if (matched) FontWeight.SemiBold else FontWeight.Normal,
                        color = colors.onSurface,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    track.trackType?.takeIf(String::isNotBlank)?.let { type ->
                        Text(
                            type,
                            Modifier
                                .border(0.7.dp, colors.outline, RoundedCornerShape(3.dp))
                                .padding(horizontal = 4.dp, vertical = 1.dp),
                            style = MaterialTheme.typography.labelSmall,
                            color = colors.onSurfaceVariant,
                            maxLines = 1,
                        )
                    }
                }
                AlternateTitles(track.title, track.titleCn, track.titleEn)
                if (track.credits.none { it.name == track.artist }) {
                    ArtistCredits(track.artist, actions.onArtist)
                }
                if (track.credits.isNotEmpty()) {
                    CompactTrackCredits(track.credits, actions.onCredit)
                }
                track.originalTitle?.takeIf(String::isNotBlank)?.let { original ->
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Text(
                            "原曲: $original",
                            Modifier
                                .weight(1f, fill = false)
                                .clickable(role = Role.Button) { actions.onOriginal(original) },
                            color = colors.onSurfaceVariant,
                            style = MaterialTheme.typography.labelSmall,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        if (!track.originalUrl.isNullOrBlank()) {
                            SourceLink(track.originalUrl)
                        }
                    }
                }
                val origin = listOfNotNull(track.originalArtist, track.originalWork)
                    .filter(String::isNotBlank)
                if (origin.isNotEmpty()) {
                    Text(
                        origin.joinToString(" · "),
                        style = MaterialTheme.typography.labelSmall,
                        color = colors.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Description(track.description)
            }
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                track.durationSeconds?.takeIf { it > 0 }?.let { seconds ->
                    Text(
                        formatDuration(seconds),
                        style = MaterialTheme.typography.labelSmall,
                        color = colors.onSurfaceVariant,
                    )
                }
                if (track.hasLyrics) {
                    Box(
                        modifier = Modifier
                            .size(36.dp)
                            .clip(CircleShape)
                            .pressScale(targetScale = 0.86f) { actions.onLyrics(track) },
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            "词",
                            Modifier
                                .border(1.dp, colors.onSurface, RoundedCornerShape(4.dp))
                                .padding(horizontal = 4.dp, vertical = 1.dp),
                            style = MaterialTheme.typography.labelSmall,
                            fontWeight = FontWeight.SemiBold,
                            color = colors.onSurface,
                        )
                    }
                }
                if (!track.sourceUrl.isNullOrBlank()) {
                    SourceLink(track.sourceUrl)
                }
            }
        }
        HorizontalDivider(
            modifier = Modifier.padding(start = 41.dp),
            thickness = 0.5.dp,
            color = colors.outlineVariant,
        )
    }
}

@Composable
private fun CompactTrackCredits(credits: List<Credit>, onCredit: (Credit) -> Unit) {
    val colors = MaterialTheme.colorScheme
    FlowRow(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        credits.forEach { credit ->
            val role = if (credit.role == "other" && !credit.rawRole.isNullOrBlank()) {
                credit.rawRole
            } else {
                roleLabel(credit.role)
            }
            Text(
                "$role: ${credit.name}",
                Modifier.clickable(role = Role.Button) { onCredit(credit) },
                style = MaterialTheme.typography.labelSmall,
                color = if (credit.artistId.isNullOrBlank()) colors.onSurfaceVariant else colors.onSurface,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
internal fun SourceLink(url: String?, label: String? = null) {
    val link = url?.toHttpUrlOrNull()?.takeIf { it.username.isEmpty() && it.password.isEmpty() }
    val colors = MaterialTheme.colorScheme
    if (link == null) {
        if (label != null) {
            Text(
                label,
                color = colors.onSurfaceVariant,
                style = MaterialTheme.typography.labelSmall,
            )
        }
        return
    }
    val handler = LocalUriHandler.current
    val context = LocalContext.current
    Row(
        Modifier
            .clip(CircleShape)
            .clickable(role = Role.Button) {
                try {
                    handler.openUri(link.toString())
                } catch (_: IllegalArgumentException) {
                    Toast.makeText(context, "未找到可打开此链接的应用", Toast.LENGTH_SHORT).show()
                }
            }
            .padding(horizontal = if (label != null) 2.dp else 6.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        if (label != null) {
            Text(label, color = colors.onSurfaceVariant, style = MaterialTheme.typography.labelSmall)
        }
        val description = if (label == null) "打开原曲来源" else "查看来源"
        Glyph(AppIcon.External, Modifier.size(13.dp), description, colors.onSurfaceVariant)
    }
}
