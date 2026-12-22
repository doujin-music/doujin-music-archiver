package io.github.silverash.doujin

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import coil.compose.SubcomposeAsyncImage

private val artistSortOptions = listOf(AlbumSort.Newest, AlbumSort.Oldest)

/** 网易云歌手页风格：圆形头像 + 下划线职务 Tab + 紧凑专辑列表。 */
@Composable
internal fun ArtistDetail(model: CatalogModel, panel: ArtistPanel) {
    val colors = MaterialTheme.colorScheme
    val query = panel.query
    val page = panel.page
    val error = panel.error
    if (error != null) {
        Column(
            Modifier.fillMaxSize().navigationBarsPadding(),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Box(Modifier.weight(1f)) {
                Message(error, "重试", { model.loadPanel(panel) }, AppIcon.Cloud)
            }
            TextButton(
                onClick = { model.filterFromDetail(CatalogFilter.Artist, panel.creditedName) },
            ) {
                Text("按署名「${panel.creditedName}」搜索曲库")
            }
        }
        return
    }
    if (page == null) {
        Loading()
        return
    }

    fun select(next: ArtistQuery) {
        if (query == next) return
        panel.select(next)
        model.loadPanel(panel)
    }

    Column(Modifier.fillMaxSize().background(colors.surface).navigationBarsPadding()) {
        Box(Modifier.weight(1f)) {
            key(query) {
                AlbumList(model, page.items) {
                    item(key = "artist_header") {
                        Column(Modifier.fillMaxWidth()) {
                            ArtistHeader(page.artist, panel.creditedName)
                            RoleTabs(page.roles, page.total, query.role) {
                                select(query.selectRole(it))
                            }
                            Row(
                                Modifier
                                    .fillMaxWidth()
                                    .padding(start = 16.dp, end = 6.dp, top = 4.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    "参与作品 · ${page.total} 张",
                                    Modifier.weight(1f).semantics { heading() },
                                    style = MaterialTheme.typography.labelLarge,
                                    fontWeight = FontWeight.SemiBold,
                                )
                                AlbumSortMenu(query.sort, artistSortOptions) {
                                    select(query.selectSort(it))
                                }
                            }
                            if (page.items.isEmpty()) {
                                Text(
                                    "当前没有作品",
                                    Modifier.padding(16.dp),
                                    color = colors.onSurfaceVariant,
                                )
                            }
                        }
                    }
                }
            }
        }
        if (page.total > page.limit || page.offset > 0) {
            Pagination(page.works) { select(query.copy(offset = it)) }
        }
    }
}

@Composable
private fun RoleTabs(
    roles: List<ArtistRole>,
    total: Int,
    selectedRole: String?,
    onSelect: (String?) -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Column(Modifier.fillMaxWidth()) {
        HorizontalDivider(thickness = 0.5.dp, color = colors.outlineVariant)
        LazyRow(
            modifier = Modifier.fillMaxWidth(),
            contentPadding = PaddingValues(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            item(key = "all") {
                RoleTabItem(
                    label = if (selectedRole == null) "全部 $total" else "全部",
                    isSelected = selectedRole == null,
                ) { onSelect(null) }
            }
            items(roles, key = { it.role }) { entry ->
                RoleTabItem(
                    label = "${roleLabel(entry.role)} ${entry.albumCount}",
                    isSelected = selectedRole == entry.role,
                ) { onSelect(entry.role) }
            }
        }
        HorizontalDivider(thickness = 0.5.dp, color = colors.outlineVariant)
    }
}

@Composable
private fun RoleTabItem(label: String, isSelected: Boolean, onClick: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val ink by animateColorAsState(
        if (isSelected) colors.onSurface else colors.onSurfaceVariant,
        tween(160),
        label = "职务Tab文字色",
    )
    val lineWidth by animateDpAsState(
        if (isSelected) 20.dp else 0.dp,
        spring(dampingRatio = 0.72f, stiffness = 480f),
        label = "职务下划线宽度",
    )
    val lineAlpha by animateFloatAsState(
        if (isSelected) 1f else 0f,
        tween(140),
        label = "职务下划线透明度",
    )
    Column(
        modifier = Modifier
            .semantics { selected = isSelected }
            .pressScale(targetScale = 0.94f, onClick = onClick)
            .padding(top = 12.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(
            label,
            style = MaterialTheme.typography.bodyMedium,
            fontWeight = if (isSelected) FontWeight.Bold else FontWeight.Normal,
            color = ink,
            maxLines = 1,
        )
        Spacer(Modifier.height(10.dp))
        Box(
            Modifier
                .width(lineWidth)
                .height(2.dp)
                .background(colors.onSurface.copy(alpha = lineAlpha)),
        )
    }
}

@Composable
private fun ArtistHeader(artist: Artist, creditedName: String) {
    val colors = MaterialTheme.colorScheme
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 16.dp)) {
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ArtistPortrait(artist)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    artist.name,
                    Modifier.semantics { heading() },
                    style = MaterialTheme.typography.titleLarge,
                    fontWeight = FontWeight.Bold,
                )
                if (creditedName != artist.name) {
                    Text(
                        "署名 · $creditedName",
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.onSurfaceVariant,
                    )
                }
                val category = artist.artistType?.takeIf(String::isNotBlank)?.let(::artistTypeLabel)
                val source = listOfNotNull(category, providerLabel(artist.provider))
                    .joinToString(" · ")
                SourceLink(artist.sourceUrl, source)
            }
        }
        Description(artist.description)
    }
}

@Composable
private fun ArtistPortrait(artist: Artist) {
    val colors = MaterialTheme.colorScheme
    val address = imageAddress(artist.imageUrl)
    Box(
        Modifier
            .size(72.dp)
            .clip(CircleShape)
            .border(0.5.dp, colors.outlineVariant, CircleShape),
    ) {
        if (address == null) {
            Vinyl(Modifier.fillMaxSize(), colors.outline)
        } else {
            SubcomposeAsyncImage(
                model = address,
                contentDescription = null,
                contentScale = ContentScale.Crop,
                modifier = Modifier.fillMaxSize(),
                loading = { Vinyl(Modifier.fillMaxSize(), colors.outline) },
                error = { Vinyl(Modifier.fillMaxSize(), colors.outline) },
            )
        }
    }
}

/** 区分创作者身份和具体署名职务，合成音源保留产品名称。 */
internal fun artistTypeLabel(value: String): String = when (value.lowercase()) {
    "person" -> "个人"
    "otherindividual" -> "其他个人"
    "company" -> "公司"
    "group" -> "组合"
    "othergroup" -> "其他组合"
    "band" -> "乐队"
    "circle" -> "社团"
    "label" -> "厂牌"
    "producer" -> "制作人"
    "lyricist" -> "作词人"
    "instrumentalist" -> "演奏者"
    "vocalist" -> "歌手"
    "othervocalist" -> "其他歌手"
    "utaite" -> "唱见"
    "coverartist" -> "翻唱制作人"
    "illustrator" -> "插画师"
    "animator" -> "动画师"
    "designer" -> "设计师"
    "character" -> "角色"
    "othervoicesynthesizer" -> "其他合成音源"
    "vocaloid" -> "VOCALOID 音源"
    "synthesizerv" -> "Synthesizer V 音源"
    "acevirtualsinger" -> "ACE 虚拟歌手"
    "aivoice" -> "A.I.VOICE 音源"
    "voiceroid" -> "VOICEROID 音源"
    "utau", "voisona", "cevio", "voicevox", "neutrino", "newtype" -> "$value 音源"
    "unknown" -> "类型未标注"
    else -> value
}
