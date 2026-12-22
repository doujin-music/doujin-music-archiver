package io.github.silverash.doujin

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridScope
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.itemsIndexed as listItemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

private const val DISCOVERY_SIZE = 12
private const val INDEX_HINT_DELAY = 1_500L

@Composable
internal fun Discovery(model: CatalogModel) {
    when (val state = model.discovery) {
        Albums.Loading -> Loading()
        is Albums.Failed -> Message(state.reason, "重新加载", model::refresh)
        is Albums.Ready -> {
            val page = state.page
            val spotlight = page.items.firstOrNull()
            if (spotlight == null) {
                Message("曲库中还没有专辑", "刷新", model::refresh)
                return
            }
            AlbumGrid(model, page.items.drop(1).take(DISCOVERY_SIZE)) {
                item(span = { GridItemSpan(maxLineSpan) }) {
                    Column {
                        FeaturedAlbumBanner(spotlight) { model.open(spotlight) }
                        Spacer(Modifier.height(14.dp))
                        SectionTitle("推荐专辑") {
                            TextButton(
                                onClick = { model.browse(CatalogQuery()) },
                                contentPadding = PaddingValues(horizontal = 4.dp, vertical = 0.dp),
                            ) {
                                Text(
                                    "全部",
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    style = MaterialTheme.typography.labelLarge,
                                )
                                Glyph(
                                    AppIcon.ChevronRight,
                                    modifier = Modifier.size(15.dp),
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                        FilterControls(model, CatalogQuery(), page)
                    }
                }
            }
        }
    }
}

@Composable
internal fun SectionTitle(title: String, actions: @Composable () -> Unit = {}) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(
            title,
            Modifier.weight(1f).semantics { heading() },
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.Bold,
        )
        actions()
    }
}

@Composable
private fun FeaturedAlbumBanner(album: Album, onClick: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val shape = RoundedCornerShape(12.dp)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(colors.surface)
            .border(1.dp, colors.outlineVariant, shape)
            .pressScale(onClick = onClick)
            .padding(14.dp),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        VinylAlbumCover(album = album, coverSize = 84.dp, peekWidth = 12.dp)
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            Text(
                "精选推荐",
                color = colors.onSurfaceVariant,
                style = MaterialTheme.typography.labelSmall,
            )
            Text(
                album.title,
                color = colors.onSurface,
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.Bold,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                "${album.credit} · ${album.trackCount}首",
                color = colors.onSurfaceVariant,
                style = MaterialTheme.typography.bodySmall,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Glyph(
            AppIcon.ChevronRight,
            modifier = Modifier.size(18.dp),
            tint = colors.onSurfaceVariant,
        )
    }
}

internal val Album.credit: String
    get() = circle?.takeIf(String::isNotBlank)
        ?: albumArtist?.takeIf(String::isNotBlank)
        ?: providerLabel(provider)

@Composable
internal fun Favorites(model: CatalogModel) {
    if (model.favorites.isEmpty()) {
        Message("还没有收藏的专辑", "去曲库逛逛", { model.select(Section.Library) }, AppIcon.Heart)
    } else {
        var sort by rememberSaveable { mutableStateOf(AlbumSort.Default) }
        val albums = remember(model.favorites, sort) { model.favorites.sortedForDisplay(sort) }
        AlbumList(model, albums) {
            item(key = "favorites_header") {
                Box(Modifier.padding(horizontal = 16.dp, vertical = 4.dp)) {
                    SectionTitle("已收藏 · ${albums.size} 张") {
                        AlbumSortMenu(sort) { sort = it }
                    }
                }
            }
        }
    }
}

@Composable
internal fun AlbumGrid(
    model: CatalogModel,
    albums: List<Album>,
    showReleaseDate: Boolean = false,
    header: LazyGridScope.() -> Unit = {},
) {
    val keys = remember(model.favorites) { model.favorites.mapTo(hashSetOf(), Album::key) }
    LazyVerticalGrid(
        columns = GridCells.Adaptive(104.dp),
        modifier = Modifier.fillMaxSize(),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp),
    ) {
        header()
        itemsIndexed(albums, key = { _, album -> album.key }) { index, album ->
            AlbumCard(
                album = album,
                favorite = album.key in keys,
                showReleaseDate = showReleaseDate,
                modifier = Modifier.animateItem(fadeInSpec = null).cardEntrance(index),
                onOpen = { model.open(album) },
            )
        }
    }
}

/** 网易云音乐风格的紧凑专辑列表，左侧微露黑胶边缘。 */
@Composable
internal fun AlbumList(
    model: CatalogModel,
    albums: List<Album>,
    header: LazyListScope.() -> Unit = {},
) {
    val keys = remember(model.favorites) { model.favorites.mapTo(hashSetOf(), Album::key) }
    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(bottom = 24.dp),
    ) {
        header()
        listItemsIndexed(albums, key = { _, album -> album.key }) { index, album ->
            AlbumListRow(
                album = album,
                favorite = album.key in keys,
                modifier = Modifier.animateItem(fadeInSpec = null).cardEntrance(index),
                onOpen = { model.open(album) },
                onToggle = { model.toggle(album) },
            )
        }
    }
}

@Composable
private fun AlbumListRow(
    album: Album,
    favorite: Boolean,
    modifier: Modifier,
    onOpen: () -> Unit,
    onToggle: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val match = album.searchMatch?.track
    val releaseDate = remember(album.releaseDate) { album.releaseDateLabel() }
    val subtitle = if (match != null) {
        "包含单曲: ${match.title} · ${album.credit}"
    } else {
        listOfNotNull(album.credit, "${album.trackCount}首", releaseDate).joinToString(" · ")
    }
    Column(modifier.fillMaxWidth().clickable(role = Role.Button, onClick = onOpen)) {
        Row(
            Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 6.dp, top = 10.dp, bottom = 10.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            VinylAlbumCover(album = album, coverSize = 56.dp, peekWidth = 7.dp)
            Column(
                Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                Text(
                    album.title,
                    style = MaterialTheme.typography.bodyLarge,
                    fontWeight = FontWeight.Medium,
                    color = colors.onSurface,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = if (match != null) colors.onSurface else colors.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Heart(favorite = favorite, onClick = onToggle, sizeDp = 19)
        }
        HorizontalDivider(
            modifier = Modifier.padding(start = 91.dp),
            thickness = 0.5.dp,
            color = colors.outlineVariant,
        )
    }
}

/** 无外框 3 列封面网格项，参考音乐软件歌单/新碟架样式。 */
@Composable
private fun AlbumCard(
    album: Album,
    favorite: Boolean,
    showReleaseDate: Boolean,
    modifier: Modifier,
    onOpen: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val match = album.searchMatch?.track
    Column(
        modifier
            .pressScale(onClick = onOpen),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Box {
            AlbumCover(album, Modifier.fillMaxWidth().aspectRatio(1f))
            if (favorite) {
                Box(
                    Modifier
                        .align(Alignment.TopStart)
                        .padding(6.dp)
                        .background(Color(0x99000000), RoundedCornerShape(4.dp))
                        .padding(3.dp),
                ) {
                    Glyph(AppIcon.HeartFilled, Modifier.size(11.dp), "已收藏", Color.White)
                }
            }
            Text(
                "${album.trackCount}首",
                Modifier
                    .align(Alignment.BottomEnd)
                    .padding(5.dp)
                    .background(Color(0x99000000), RoundedCornerShape(4.dp))
                    .padding(horizontal = 5.dp, vertical = 2.dp),
                color = Color.White,
                style = MaterialTheme.typography.labelSmall,
            )
        }
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                album.title,
                style = MaterialTheme.typography.bodyMedium,
                fontWeight = FontWeight.Medium,
                color = colors.onSurface,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                match?.let { "♪ ${it.title}" } ?: album.credit,
                style = MaterialTheme.typography.labelSmall,
                fontWeight = if (match != null) FontWeight.Medium else FontWeight.Normal,
                color = if (match != null) colors.onSurface else colors.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (showReleaseDate) {
                Text(
                    remember(album.releaseDate) { album.releaseDateLabel() } ?: "发行日未知",
                    style = MaterialTheme.typography.labelSmall,
                    color = colors.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
internal fun Heart(favorite: Boolean, onClick: () -> Unit, sizeDp: Int = 20) {
    val colors = MaterialTheme.colorScheme
    val haptic = LocalHapticFeedback.current
    val press = remember { MutableInteractionSource() }
    val tint by animateColorAsState(
        if (favorite) colors.onSurface else colors.onSurfaceVariant,
        label = "收藏",
    )
    IconButton(
        onClick = {
            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
            onClick()
        },
        interactionSource = press,
        modifier = Modifier
            .size(38.dp)
            .scaleWith(rememberPressScale(press, targetScale = 0.86f)),
    ) {
        Glyph(
            if (favorite) AppIcon.HeartFilled else AppIcon.Heart,
            Modifier.size(sizeDp.dp).favoritePulse(favorite),
            if (favorite) "取消收藏" else "收藏专辑",
            tint,
        )
    }
}

@Composable
internal fun Loading(searching: Boolean = false) {
    var explain by remember { mutableStateOf(false) }
    if (searching) LaunchedEffect(Unit) {
        delay(INDEX_HINT_DELAY)
        explain = true
    }
    Column(
        Modifier.fillMaxSize().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        CircularProgressIndicator(color = MaterialTheme.colorScheme.onSurface, strokeWidth = 2.dp)
        if (explain) {
            Text(
                "正在检索，首次搜索可能需要建立索引",
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                style = MaterialTheme.typography.bodySmall,
            )
        }
    }
}

@Composable
internal fun Message(title: String, action: String, onClick: () -> Unit, icon: AppIcon = AppIcon.Disc) {
    val colors = MaterialTheme.colorScheme
    Column(
        Modifier.fillMaxSize().padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterVertically),
    ) {
        Glyph(icon, modifier = Modifier.size(44.dp), tint = colors.onSurfaceVariant)
        Text(
            title,
            textAlign = TextAlign.Center,
            modifier = Modifier.widthIn(max = 360.dp),
            color = colors.onSurface,
        )
        Button(
            onClick = onClick,
            colors = ButtonDefaults.buttonColors(
                containerColor = colors.onSurface,
                contentColor = colors.surface,
            ),
        ) { Text(action) }
    }
}
