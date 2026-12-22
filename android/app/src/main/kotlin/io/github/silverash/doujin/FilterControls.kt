package io.github.silverash.doujin

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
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
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** 紧凑单色胶囊操作按钮，适配搜索框尾端。 */
@Composable
internal fun SearchButton(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val colors = MaterialTheme.colorScheme
    val press = remember { MutableInteractionSource() }
    Button(
        onClick = onClick,
        modifier = modifier
            .padding(end = 4.dp)
            .height(32.dp)
            .scaleWith(rememberPressScale(press, targetScale = 0.93f)),
        interactionSource = press,
        enabled = enabled,
        shape = CircleShape,
        contentPadding = PaddingValues(horizontal = 14.dp, vertical = 0.dp),
        colors = ButtonDefaults.buttonColors(
            containerColor = colors.onSurface,
            contentColor = colors.surface,
            disabledContainerColor = colors.surfaceContainerHigh,
            disabledContentColor = colors.onSurfaceVariant,
        ),
    ) {
        Text(label, style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.Medium)
    }
}

/** 发现页从当前专辑选取条件，曲库页保留关键词和其他已选项。 */
@Composable
internal fun FilterControls(
    model: CatalogModel,
    query: CatalogQuery,
    page: AlbumPage?,
    modifier: Modifier = Modifier,
) {
    var picker by rememberSaveable { mutableStateOf<CatalogFilter?>(null) }
    val focus = LocalFocusManager.current
    val filters = CatalogFilter.entries.filter { it != CatalogFilter.Provider || model.server != null }
    val active = filters.filter { it.selection(query).isNotEmpty() }
    val keyword = if (model.section == Section.Library) model.draftKeyword.trim() else ""
    val base = query.copy(keyword = keyword)
    Column(modifier.fillMaxWidth()) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 40.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            filters.forEach { filter ->
                FilterPill(filter.label, selected = filter in active, showChevron = true) {
                    focus.clearFocus()
                    picker = filter
                }
            }
            if (active.isNotEmpty()) {
                TextButton(
                    onClick = { model.browse(CatalogQuery(keyword = keyword, sort = query.sort)) },
                    contentPadding = PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                ) {
                    Text(
                        "清空",
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        style = MaterialTheme.typography.labelMedium,
                        maxLines = 1,
                    )
                }
            }
        }
        AnimatedVisibility(active.isNotEmpty()) {
            val list = rememberLazyListState()
            var previous by remember { mutableStateOf(query) }
            LaunchedEffect(query) {
                val added = active.indexOfFirst { it.selection(previous) != it.selection(query) }
                previous = query
                if (added >= 0) list.animateScrollToItem(added)
            }
            LazyRow(
                state = list,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                contentPadding = PaddingValues(top = 6.dp, bottom = 2.dp),
            ) {
                itemsIndexed(active, key = { _, filter -> filter.name }) { index, filter ->
                    val value = filter.selection(query)
                    val name = if (filter == CatalogFilter.Provider) providerLabel(value) else value
                    filter.CreditChip(name, index, Modifier.animateItem(), removable = true) {
                        model.browse(filter.applyTo(base, ""))
                    }
                }
            }
        }
    }
    picker?.let { filter ->
        FilterSheet(model, filter, base, page) { selection ->
            picker = null
            if (selection != null) model.browse(filter.applyTo(base, selection))
        }
    }
}

@Composable
internal fun FilterPill(
    label: String,
    selected: Boolean,
    showChevron: Boolean = false,
    onClick: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val background by animateColorAsState(
        if (selected) colors.onSurface else colors.surfaceContainer,
        tween(160),
        label = "筛选底色",
    )
    val ink by animateColorAsState(
        if (selected) colors.surface else colors.onSurfaceVariant,
        tween(160),
        label = "筛选文字色",
    )
    val shape = RoundedCornerShape(16.dp)
    Row(
        Modifier
            .selectionPop(selected)
            .clip(shape)
            .background(background)
            .semantics { this.selected = selected }
            .pressScale(targetScale = 0.94f, onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            label,
            color = ink,
            style = MaterialTheme.typography.labelMedium,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
            maxLines = 1,
        )
        if (showChevron) {
            Glyph(AppIcon.ChevronRight, Modifier.size(12.dp).rotate(90f), tint = ink)
        }
    }
}

/** 已选署名与详情页可点击标签，统一使用极简黑白细框。 */
@Composable
internal fun CatalogFilter.CreditChip(
    name: String,
    @Suppress("UNUSED_PARAMETER") index: Int,
    modifier: Modifier = Modifier,
    removable: Boolean = false,
    onClick: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val shape = RoundedCornerShape(6.dp)
    Row(
        modifier
            .widthIn(max = 240.dp)
            .clip(shape)
            .background(colors.surface)
            .border(0.8.dp, colors.outline, shape)
            .pressScale(targetScale = 0.95f, onClick = onClick)
            .padding(horizontal = 8.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Text(
            "$label: $name",
            Modifier.weight(1f, fill = false),
            style = MaterialTheme.typography.labelSmall,
            color = colors.onSurface,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (removable) {
            Glyph(AppIcon.Close, Modifier.size(12.dp), "移除${label}筛选", colors.onSurfaceVariant)
        }
    }
}
