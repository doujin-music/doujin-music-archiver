package io.github.silverash.doujin

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

@Composable
internal fun Library(model: CatalogModel) {
    val query = model.query
    val colors = MaterialTheme.colorScheme
    val focus = LocalFocusManager.current
    val keyboard = LocalSoftwareKeyboardController.current
    val searchButton = remember { FocusRequester() }
    var gridView by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(query) {
        // 实体回车关闭弹窗时，将焦点交还控件，避免自动唤起搜索键盘。
        searchButton.requestFocus()
        keyboard?.hide()
    }
    val submit = {
        focus.clearFocus()
        model.browse(query.copy(keyword = model.draftKeyword.trim(), offset = 0))
    }

    Column {
        Row(
            Modifier
                .fillMaxWidth()
                .background(colors.surface)
                .statusBarsPadding()
                .padding(horizontal = 16.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .height(40.dp)
                    .clip(CircleShape)
                    .background(colors.surfaceContainer)
                    .padding(start = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (model.draftKeyword.isEmpty()) {
                    Glyph(
                        AppIcon.Search,
                        Modifier.size(18.dp),
                        description = null,
                        tint = colors.onSurfaceVariant,
                    )
                } else {
                    IconButton(
                        onClick = {
                            model.draftKeyword = ""
                            submit()
                        },
                        modifier = Modifier.size(28.dp),
                    ) {
                        Glyph(
                            AppIcon.Close,
                            Modifier.size(16.dp),
                            description = "清空关键词",
                            tint = colors.onSurfaceVariant,
                        )
                    }
                }
                Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                    if (model.draftKeyword.isEmpty()) {
                        Text(
                            "专辑、曲目、原曲…",
                            color = colors.onSurfaceVariant,
                            style = MaterialTheme.typography.bodyMedium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    BasicTextField(
                        value = model.draftKeyword,
                        onValueChange = { model.draftKeyword = it },
                        modifier = Modifier.fillMaxWidth(),
                        singleLine = true,
                        textStyle = MaterialTheme.typography.bodyMedium.copy(color = colors.onSurface),
                        cursorBrush = SolidColor(colors.onSurface),
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                        keyboardActions = KeyboardActions(onSearch = { submit() }),
                    )
                }
                SearchButton("搜索", submit, Modifier.focusRequester(searchButton))
            }
        }
        val results = model.library
        FilterControls(
            model,
            query,
            (results as? Albums.Ready)?.page,
            Modifier.padding(horizontal = 16.dp, vertical = 2.dp),
        )
        HorizontalDivider(thickness = 0.5.dp, color = colors.outlineVariant)
        when (val state = results) {
            Albums.Loading -> Loading(
                searching = query.keyword.isNotBlank() || query.artist.isNotBlank() || query.circle.isNotBlank(),
            )
            is Albums.Failed -> Message(state.reason, "重试", { model.browse(query) }, AppIcon.Cloud)
            is Albums.Ready -> {
                val page = state.page
                if (page.items.isEmpty()) {
                    Message("没有找到符合条件的专辑", "浏览全部", {
                        model.browse(CatalogQuery(sort = query.sort))
                    }, AppIcon.Search)
                } else {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .padding(start = 16.dp, end = 6.dp, top = 2.dp, bottom = 2.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            "共 ${page.total} 张 · ${providerLabel(query.provider)}",
                            Modifier.weight(1f),
                            style = MaterialTheme.typography.labelMedium,
                            color = colors.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        val viewPress = remember { MutableInteractionSource() }
                        IconButton(
                            onClick = { gridView = !gridView },
                            interactionSource = viewPress,
                            modifier = Modifier
                                .size(34.dp)
                                .scaleWith(rememberPressScale(viewPress, targetScale = 0.88f)),
                        ) {
                            AnimatedContent(
                                targetState = gridView,
                                transitionSpec = {
                                    (fadeIn(tween(140)) + scaleIn(tween(140), initialScale = 0.78f)) togetherWith
                                        (fadeOut(tween(100)) + scaleOut(tween(100), targetScale = 0.78f))
                                },
                                label = "视图切换图标",
                            ) { isGrid ->
                                Glyph(
                                    if (isGrid) AppIcon.ListView else AppIcon.Grid,
                                    Modifier.size(18.dp),
                                    description = if (isGrid) "切换为列表" else "切换为网格",
                                    tint = colors.onSurfaceVariant,
                                )
                            }
                        }
                        AlbumSortMenu(query.sort) { sort ->
                            val next = query.selectSort(sort).copy(keyword = model.draftKeyword.trim())
                            model.browse(next)
                        }
                    }
                    Box(Modifier.weight(1f)) {
                        key(query, gridView) {
                            if (gridView) {
                                AlbumGrid(
                                    model,
                                    page.items,
                                    showReleaseDate = query.sort != AlbumSort.Default,
                                )
                            } else {
                                AlbumList(model, page.items)
                            }
                        }
                    }
                    if (page.total > page.limit) {
                        Pagination(page) { offset -> model.browse(query.copy(offset = offset)) }
                    }
                }
            }
        }
    }
}

@Composable
internal fun Pagination(page: AlbumPage, onPage: (Int) -> Unit) {
    val colors = MaterialTheme.colorScheme
    val current = page.offset / page.limit + 1
    val last = (page.total - 1) / page.limit + 1
    var jumping by rememberSaveable { mutableStateOf(false) }
    Column(Modifier.fillMaxWidth().background(colors.surface)) {
        HorizontalDivider(thickness = 0.5.dp, color = colors.outlineVariant)
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 8.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TextButton(enabled = current > 1, onClick = { onPage(page.offset - page.limit) }) {
                Glyph(AppIcon.ChevronLeft, modifier = Modifier.size(16.dp))
                Text("上一页")
            }
            TextButton(onClick = { jumping = true }) {
                Text("$current / $last", style = MaterialTheme.typography.labelLarge)
            }
            TextButton(enabled = current < last, onClick = { onPage(page.offset + page.limit) }) {
                Text("下一页")
                Glyph(AppIcon.ChevronRight, modifier = Modifier.size(16.dp))
            }
        }
    }
    if (jumping) {
        PageDialog(last, onDismiss = { jumping = false }) { number ->
            jumping = false
            if (number != current) onPage((number - 1) * page.limit)
        }
    }
}

@Composable
private fun PageDialog(last: Int, onDismiss: () -> Unit, onJump: (Int) -> Unit) {
    val colors = MaterialTheme.colorScheme
    var input by rememberSaveable { mutableStateOf("") }
    val number = input.toIntOrNull()?.takeIf { it in 1..last }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("跳转到指定页") },
        text = {
            OutlinedTextField(
                value = input,
                onValueChange = { input = it },
                label = { Text("页码（1 – $last）") },
                singleLine = true,
                isError = input.isNotEmpty() && number == null,
                keyboardOptions = KeyboardOptions(
                    keyboardType = KeyboardType.Number,
                    imeAction = ImeAction.Go,
                ),
                keyboardActions = KeyboardActions(onGo = { number?.let(onJump) }),
            )
        },
        confirmButton = {
            Button(
                enabled = number != null,
                onClick = { number?.let(onJump) },
                colors = ButtonDefaults.buttonColors(
                    containerColor = colors.onSurface,
                    contentColor = colors.surface,
                ),
            ) { Text("跳转") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("取消") } },
    )
}
