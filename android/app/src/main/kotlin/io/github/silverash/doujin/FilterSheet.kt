package io.github.silverash.doujin

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private const val LOOKUP_DELAY_MS = 320L
private const val SELECTION_MS = 180
private val optionHeight = 440.dp

/** 关闭完成后再刷新曲库，避免半途切换页面打断收起动画。 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun FilterSheet(
    model: CatalogModel,
    filter: CatalogFilter,
    query: CatalogQuery,
    current: AlbumPage?,
    onClose: (String?) -> Unit,
) {
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val scope = rememberCoroutineScope()
    var closing by remember { mutableStateOf(false) }
    val selected = filter.selection(query)

    fun choose(value: String) {
        if (closing) return
        closing = true
        scope.launch {
            try {
                sheet.hide()
                if (!sheet.isVisible) onClose(value)
            } finally {
                closing = false
            }
        }
    }

    ModalBottomSheet(
        sheetState = sheet,
        onDismissRequest = { if (!closing) onClose(null) },
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            Modifier.fillMaxWidth().padding(horizontal = 22.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("选择${filter.label}", Modifier.weight(1f), style = MaterialTheme.typography.titleLarge)
                if (selected.isNotEmpty()) {
                    TextButton(onClick = { choose("") }) { Text("清除${filter.label}") }
                }
            }
            if (filter == CatalogFilter.Provider) {
                OptionList(listOf("") + providers.keys, selected, ::providerLabel, ::choose)
            } else {
                CreditPicker(model, filter, query, current, ::choose)
            }
        }
    }
}

@Composable
private fun CreditPicker(
    model: CatalogModel,
    filter: CatalogFilter,
    query: CatalogQuery,
    current: AlbumPage?,
    onSelect: (String) -> Unit,
) {
    var draft by rememberSaveable { mutableStateOf("") }
    val term = draft.trim()
    val selected = filter.selection(query)
    val focus = LocalFocusManager.current
    val select = { name: String ->
        focus.clearFocus()
        onSelect(name)
    }
    var retry by remember { mutableIntStateOf(0) }
    // 输入时按当前来源和另一项署名查全库，独立于尚未提交的主搜索词。
    val lookup = filter.applyTo(query.copy(keyword = ""), term)
    val seed = current?.takeIf { term.isEmpty() && selected.isEmpty() && it.items.isNotEmpty() }
    val useCurrent = seed != null
    var results by remember(lookup, useCurrent, retry) { mutableStateOf<Albums>(Albums.Loading) }
    LaunchedEffect(lookup, useCurrent, retry) {
        if (!useCurrent) {
            if (term.isNotEmpty()) delay(LOOKUP_DELAY_MS)
            results = model.fetchPage(lookup)
        }
    }
    OutlinedTextField(
        value = draft,
        onValueChange = { draft = it },
        modifier = Modifier.fillMaxWidth(),
        placeholder = { Text("搜索${filter.label}名称", maxLines = 1, overflow = TextOverflow.Ellipsis) },
        shape = CircleShape,
        singleLine = true,
        leadingIcon = {
            if (draft.isEmpty()) {
                Glyph(AppIcon.Search)
            } else {
                IconButton(onClick = { draft = "" }) {
                    Glyph(AppIcon.Close, Modifier.size(18.dp), "清空输入")
                }
            }
        },
        trailingIcon = {
            SearchButton("应用", onClick = { select(term) }, enabled = term.isNotEmpty())
        },
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        keyboardActions = KeyboardActions(onSearch = { if (term.isNotEmpty()) select(term) }),
    )
    Text(
        when {
            useCurrent -> "以下来自本页专辑，输入名称可搜索曲库"
            filter == CatalogFilter.Artist -> "可按专辑或曲目署名筛选"
            else -> "可按社团名称或别名筛选"
        },
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
    )
    HorizontalDivider()
    // 为候选区保留相同高度，避免键盘弹出后每次输入都让搜索框跳动。
    Box(Modifier.fillMaxWidth().height(optionHeight)) {
        when (val state = seed?.let(Albums::Ready) ?: results) {
            Albums.Loading -> LinearProgressIndicator(Modifier.fillMaxWidth())
            is Albums.Failed -> Column {
                Text(state.reason, color = MaterialTheme.colorScheme.error)
                TextButton(onClick = { retry++ }) { Text("重试") }
            }
            is Albums.Ready -> {
                val names = remember(state.page, term, selected) {
                    val options = state.page.creditOptions(filter, term)
                    if (selected.isBlank() || term.isNotEmpty()) options
                    else listOf(selected) + options.filterNot { it == selected }
                }
                if (names.isEmpty()) {
                    val message = if (term.isBlank()) "暂无可选署名，请输入名称" else "没有找到匹配的${filter.label}"
                    Text(message, Modifier.padding(vertical = 16.dp))
                } else {
                    OptionList(names, selected, { it }, select)
                }
            }
        }
    }
}

@Composable
private fun OptionList(
    names: List<String>,
    selection: String,
    label: (String) -> String,
    onSelect: (String) -> Unit,
) {
    LazyColumn(
        Modifier.fillMaxWidth().heightIn(max = optionHeight),
        contentPadding = PaddingValues(bottom = 28.dp),
    ) {
        items(names, key = { it }) { name ->
            val isSelected = name == selection
            val colors = MaterialTheme.colorScheme
            val tint by animateColorAsState(
                if (isSelected) colors.surfaceContainer else Color.Transparent,
                tween(SELECTION_MS),
                label = "已选署名",
            )
            Row(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp))
                    .semantics { selected = isSelected }
                    .pressScale { onSelect(name) }.background(tint).padding(horizontal = 12.dp, vertical = 14.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    label(name),
                    Modifier.weight(1f),
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    color = if (isSelected) colors.onSurface else colors.onSurfaceVariant,
                )
                if (isSelected) {
                    Text(
                        "已选",
                        color = colors.onSurface,
                        style = MaterialTheme.typography.labelMedium,
                    )
                }
            }
        }
    }
}
