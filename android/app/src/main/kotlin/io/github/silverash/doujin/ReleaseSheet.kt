package io.github.silverash.doujin

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp

/** 不把候选或站内搜索计入已核验的商品数。 */
internal fun releaseSummary(page: ReleasePage): String {
    val verified = page.releases.sumOf { release -> release.links.count(ShopLink::verified) }
    val candidates = page.releases.sumOf { it.links.size } - verified
    return when {
        verified > 0 -> "已核验 $verified 个商品"
        candidates > 0 -> "$candidates 个商品待核实"
        page.releases.isNotEmpty() -> "${page.releases.size} 个版本"
        else -> "前往商店搜索"
    }
}

/** 弹层放在同一个专辑页内，返回时保留曲目列表的位置。 */
@Composable
internal fun ReleaseEntry(panel: AlbumPanel, retry: () -> Unit) {
    val error = panel.releaseError
    if (error != null) {
        Row(
            Modifier.fillMaxWidth().padding(top = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("实体唱片 · $error", Modifier.weight(1f), style = MaterialTheme.typography.bodySmall)
            TextButton(onClick = retry) { Text("重试") }
        }
        return
    }
    val page = panel.releases ?: return
    if (page.empty) return
    var showing by rememberSaveable { mutableStateOf(false) }
    val colors = MaterialTheme.colorScheme
    val entryShape = RoundedCornerShape(10.dp)
    Row(
        Modifier.fillMaxWidth().padding(top = 12.dp).clip(entryShape)
            .pressScale { showing = true }
            .background(colors.surfaceContainer)
            .border(0.8.dp, colors.outlineVariant, entryShape)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Glyph(AppIcon.Disc, Modifier.size(18.dp), tint = colors.onSurface)
        Text("实体唱片", style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold)
        Text(
            releaseSummary(page),
            Modifier.weight(1f),
            style = MaterialTheme.typography.labelSmall,
            color = colors.onSurfaceVariant,
        )
        Glyph(AppIcon.ChevronRight, Modifier.size(16.dp), tint = colors.onSurfaceVariant)
    }
    if (showing) ReleaseSheet(panel.album, page) { showing = false }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ReleaseSheet(album: Album, page: ReleasePage, dismiss: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    ModalBottomSheet(
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        onDismissRequest = dismiss,
        containerColor = colors.surface,
    ) {
        LazyColumn(
            modifier = Modifier.fillMaxWidth(),
            contentPadding = PaddingValues(start = 20.dp, end = 20.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            item {
                SectionTitle("实体唱片") {
                    IconButton(onClick = dismiss) {
                        Glyph(AppIcon.Close, Modifier.size(18.dp), "关闭")
                    }
                }
                Text(album.title, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.Bold)
            }
            items(page.releases, key = PhysicalRelease::releaseId) { release ->
                EditionCard(release)
            }
            if (page.searchLinks.isNotEmpty()) {
                item { ShopGroup(LinkGroup.Search, page.searchLinks) }
            }
            item {
                val note = when {
                    album.provider == "sample" -> "示例专辑不提供购买链接。"
                    page.releases.all { it.links.isEmpty() } && page.searchLinks.isEmpty() -> "暂无商品直链。"
                    page.releases.all { it.links.isEmpty() } -> "暂无商品直链，搜索结果可能包含数字版。"
                    else -> "核验仅针对实体版本。价格与库存以商店页面为准。"
                }
                Text(note, style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
            }
        }
    }
}

@Composable
private fun EditionCard(release: PhysicalRelease) {
    val colors = MaterialTheme.colorScheme
    val cardShape = RoundedCornerShape(10.dp)
    Column(
        Modifier.fillMaxWidth().background(colors.surface, cardShape)
            .border(1.dp, colors.outlineVariant, cardShape).padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        val title = listOfNotNull(release.editionLabel, release.mediaType).joinToString(" · ")
        Text(
            title,
            modifier = Modifier.semantics { heading() },
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.SemiBold,
        )
        val facts = listOfNotNull(release.catalogNumber, release.releaseDate).filter(String::isNotBlank)
        if (facts.isNotEmpty()) {
            Text(facts.joinToString("  ·  "), style = MaterialTheme.typography.bodySmall)
        }
        release.barcode?.takeIf(String::isNotBlank)?.let { barcode ->
            Text("条码  $barcode", style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
        }
        val (verified, candidates) = release.links.partition(ShopLink::verified)
        if (verified.isNotEmpty()) ShopGroup(LinkGroup.Verified, verified)
        if (candidates.isNotEmpty()) ShopGroup(LinkGroup.Candidate, candidates)
    }
}

private enum class LinkGroup(val label: String) {
    Verified("已核验的实体商品"),
    Candidate("待核实 · 请确认商品介质和版本"),
    Search("在商店搜索"),
}

@Composable
private fun ShopGroup(group: LinkGroup, links: List<ShopLink>) {
    val colors = MaterialTheme.colorScheme
    val search = group == LinkGroup.Search
    val highlight = group == LinkGroup.Verified
    val background = if (highlight) colors.onSurface else colors.surfaceContainer
    val tint = if (highlight) colors.surface else colors.onSurface
    Text(
        group.label,
        Modifier.padding(top = 4.dp),
        style = MaterialTheme.typography.labelMedium,
        color = colors.onSurfaceVariant,
    )
    FlowRow(
        modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        for (link in links) {
            val condition = when (link.condition) {
                "used" -> "二手"
                "new" -> "全新"
                else -> null
            }
            val description = if (search) "搜索" else "查看商品"
            Row(
                Modifier.clip(RoundedCornerShape(14.dp)).pressScale(onClick = openWebLink(link.url))
                    .background(background).heightIn(min = 48.dp).padding(horizontal = 12.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                val name = if (search || condition == null) link.shopName else "${link.shopName} · $condition"
                Text(name, color = tint, style = MaterialTheme.typography.labelLarge)
                Glyph(if (search) AppIcon.Search else AppIcon.External, Modifier.size(16.dp), description, tint)
            }
        }
    }
}
