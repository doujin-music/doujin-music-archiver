package io.github.silverash.doujin

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.widget.Toast
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.util.Locale
import kotlinx.coroutines.delay

private const val MILLIS_PER_SECOND = 1_000L
private const val MILLIS_PER_MINUTE = 60 * MILLIS_PER_SECOND

/** 保留毫秒精度，分钟超过两位时不截断。 */
internal fun formatTimestamp(timeMs: Long): String = String.format(
    Locale.ROOT,
    "%02d:%02d.%03d",
    timeMs / MILLIS_PER_MINUTE,
    timeMs / MILLIS_PER_SECOND % 60,
    timeMs % MILLIS_PER_SECOND,
)

/** 阅读界面展示精简的分秒时间戳，减少工程感。 */
internal fun formatShortTimestamp(timeMs: Long): String = String.format(
    Locale.ROOT,
    "%02d:%02d",
    timeMs / MILLIS_PER_MINUTE,
    timeMs / MILLIS_PER_SECOND % 60,
)

/** 同语种多版本用短序号区分，完整出处留在正文中。 */
internal fun lyricLabels(versions: List<Lyrics>): List<String> {
    val labels = versions.map { version ->
        val tag = version.language.lowercase()
        if (version.kind == "original" && tag.endsWith("-latn") &&
            (tag == "ja-latn" || tag == "und-latn" || " · Romanized" in version.source)
        ) {
            return@map "罗马字"
        }
        val kind = when (version.kind) {
            "original" -> "原文"
            "translation" -> "翻译"
            "timeline" -> "时间轴"
            else -> version.kind
        }
        val language = when (tag) {
            "ja", "jp" -> "日语"
            "zh" -> "中文"
            "zh-hans" -> "简中"
            "zh-hant" -> "繁中"
            "en" -> "英语"
            "ko" -> "韩语"
            "mul" -> "多语"
            "und", "" -> null
            else -> version.language
        }
        listOfNotNull(kind, language).joinToString(" · ")
    }
    val counts = labels.groupingBy { it }.eachCount()
    val indices = mutableMapOf<String, Int>()
    return labels.map { label ->
        val index = (indices[label] ?: 0) + 1
        indices[label] = index
        if (counts[label] == 1) label else "$label $index"
    }
}

/** 原文、翻译和时间轴在本地切换，支持原文与翻译双语对照及一键复制。 */
@Composable
internal fun LyricsDetail(panel: LyricsPanel, retry: () -> Unit) {
    val versions = panel.versions
    val error = panel.error
    when {
        error != null -> Message(error, "重试", retry, AppIcon.Cloud)
        versions == null -> Loading()
        versions.isEmpty() -> Message("这首曲目暂无歌词", "重新加载", retry, AppIcon.Music)
        else -> LyricsReader(panel.track.title, versions)
    }
}

private fun pickTranslation(versions: List<Lyrics>): Lyrics? {
    val translations = versions.filter { it.kind == "translation" }
    return translations.firstOrNull { it.language.lowercase().startsWith("zh") }
        ?: translations.firstOrNull()
}

@Composable
private fun LyricsReader(title: String, versions: List<Lyrics>) {
    val colors = MaterialTheme.colorScheme
    val context = LocalContext.current
    val haptic = LocalHapticFeedback.current
    var selected by rememberSaveable { mutableIntStateOf(0) }
    val currentIndex = selected.coerceIn(0, versions.lastIndex)
    val current = versions[currentIndex]
    val translation = remember(versions) { pickTranslation(versions) }
    val canPair = translation != null && current.kind != "translation"
    var showBilingual by rememberSaveable { mutableStateOf(true) }
    var copied by remember { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            delay(1_400L)
            copied = false
        }
    }
    val paired = if (canPair && showBilingual) translation else null
    val labels = remember(versions) { lyricLabels(versions) }

    Column(Modifier.fillMaxSize().background(colors.surface).navigationBarsPadding()) {
        Row(
            Modifier.fillMaxWidth().padding(start = 16.dp, end = 6.dp, top = 8.dp, bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            LazyRow(
                modifier = Modifier.weight(1f),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                itemsIndexed(labels) { index, label ->
                    FilterPill(label, selected = currentIndex == index) { selected = index }
                }
            }
            if (canPair) {
                val active = showBilingual
                val shape = RoundedCornerShape(4.dp)
                val bg by animateColorAsState(
                    if (active) colors.onSurface else colors.surface,
                    tween(160),
                    label = "译开关背景",
                )
                val borderTint by animateColorAsState(
                    if (active) colors.onSurface else colors.outline,
                    tween(160),
                    label = "译开关边框",
                )
                val textTint by animateColorAsState(
                    if (active) colors.surface else colors.onSurfaceVariant,
                    tween(160),
                    label = "译开关文字",
                )
                Box(
                    Modifier
                        .size(34.dp)
                        .clip(shape)
                        .pressScale(targetScale = 0.88f) {
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            showBilingual = !showBilingual
                        },
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        "译",
                        Modifier
                            .selectionPop(active)
                            .clip(shape)
                            .background(bg)
                            .border(1.dp, borderTint, shape)
                            .padding(horizontal = 5.dp, vertical = 2.dp),
                        style = MaterialTheme.typography.labelSmall,
                        fontWeight = FontWeight.SemiBold,
                        color = textTint,
                    )
                }
            }
            val copyPress = remember { MutableInteractionSource() }
            IconButton(
                onClick = {
                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                    copyLyrics(context, title, current, paired)
                    copied = true
                },
                interactionSource = copyPress,
                modifier = Modifier
                    .size(36.dp)
                    .scaleWith(rememberPressScale(copyPress, targetScale = 0.86f)),
            ) {
                AnimatedContent(
                    targetState = copied,
                    transitionSpec = {
                        (fadeIn(tween(120)) + scaleIn(tween(120), initialScale = 0.72f)) togetherWith
                            (fadeOut(tween(90)) + scaleOut(tween(90), targetScale = 0.72f))
                    },
                    label = "复制状态图标",
                ) { isCopied ->
                    Glyph(
                        if (isCopied) AppIcon.Check else AppIcon.Copy,
                        Modifier.size(18.dp),
                        description = if (isCopied) "已复制" else "复制歌词",
                        tint = if (isCopied) colors.onSurface else colors.onSurfaceVariant,
                    )
                }
            }
        }
        HorizontalDivider(thickness = 0.5.dp, color = colors.outlineVariant)
        key(currentIndex, paired != null) {
            LyricsBody(current, paired)
        }
    }
}

private fun copyLyrics(context: Context, title: String, version: Lyrics, paired: Lyrics?) {
    val content = buildString {
        if (paired == null) {
            append(version.body)
        } else {
            val origLines = if (version.lines.isEmpty()) {
                version.body.lines()
            } else {
                version.lines.map(LyricLine::text)
            }
            val transLines = paired.body.lines()
            if (origLines.size == transLines.size) {
                origLines.forEachIndexed { index, line ->
                    appendLine(line)
                    if (transLines[index].isNotBlank()) appendLine(transLines[index])
                }
            } else {
                appendLine(version.body)
                appendLine()
                append(paired.body)
            }
        }
    }.trim()
    val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
    if (clipboard != null) {
        clipboard.setPrimaryClip(ClipData.newPlainText(title, content))
        Toast.makeText(context, "已复制歌词", Toast.LENGTH_SHORT).show()
    }
}

@Composable
private fun LyricsBody(version: Lyrics, paired: Lyrics?) {
    val colors = MaterialTheme.colorScheme
    val translationLines = remember(paired) { paired?.body?.lines() }
    val sourceText = if (paired != null && paired.source != version.source) {
        "来源: ${version.source} · 译文: ${paired.source}"
    } else {
        "来源: ${version.source}"
    }

    SelectionContainer {
        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(start = 20.dp, end = 20.dp, top = 16.dp, bottom = 36.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            item(key = "source") {
                Text(
                    sourceText,
                    Modifier.padding(bottom = 8.dp),
                    style = MaterialTheme.typography.labelSmall,
                    color = colors.onSurfaceVariant,
                )
            }
            if (version.lines.isEmpty()) {
                val lines = version.body.lines()
                val sameCount = translationLines != null && translationLines.size == lines.size
                itemsIndexed(lines) { index, line ->
                    if (line.isBlank()) {
                        Spacer(Modifier.height(10.dp))
                    } else {
                        Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
                            Text(
                                line,
                                fontSize = 17.sp,
                                lineHeight = 26.sp,
                                fontWeight = FontWeight.Medium,
                                color = colors.onSurface,
                            )
                            if (sameCount) {
                                val trans = translationLines[index]
                                if (trans.isNotBlank()) {
                                    Text(
                                        trans,
                                        fontSize = 14.sp,
                                        lineHeight = 21.sp,
                                        color = colors.onSurfaceVariant,
                                    )
                                }
                            }
                        }
                    }
                }
                if (translationLines != null && !sameCount) {
                    item(key = "translation_divider") {
                        HorizontalDivider(
                            Modifier.padding(vertical = 12.dp),
                            thickness = 0.5.dp,
                            color = colors.outlineVariant,
                        )
                        Text(
                            "译文",
                            style = MaterialTheme.typography.labelMedium,
                            color = colors.onSurfaceVariant,
                        )
                    }
                    items(translationLines) { line ->
                        if (line.isBlank()) {
                            Spacer(Modifier.height(8.dp))
                        } else {
                            Text(
                                line,
                                fontSize = 15.sp,
                                lineHeight = 24.sp,
                                color = colors.onSurfaceVariant,
                            )
                        }
                    }
                }
            } else {
                val sameCount =
                    translationLines != null && translationLines.size == version.lines.size
                itemsIndexed(version.lines) { index, line ->
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(14.dp),
                    ) {
                        Text(
                            formatShortTimestamp(line.timeMs),
                            Modifier.padding(top = 4.dp),
                            fontFamily = FontFamily.Monospace,
                            color = colors.onSurfaceVariant,
                            style = MaterialTheme.typography.labelSmall,
                        )
                        Column(
                            Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(3.dp),
                        ) {
                            Text(
                                line.text,
                                fontSize = 17.sp,
                                lineHeight = 26.sp,
                                fontWeight = FontWeight.Medium,
                                color = colors.onSurface,
                            )
                            if (sameCount) {
                                val trans = translationLines[index]
                                if (trans.isNotBlank()) {
                                    Text(
                                        trans,
                                        fontSize = 14.sp,
                                        lineHeight = 21.sp,
                                        color = colors.onSurfaceVariant,
                                    )
                                }
                            }
                        }
                    }
                }
                if (translationLines != null && !sameCount) {
                    item(key = "timeline_translation_divider") {
                        HorizontalDivider(
                            Modifier.padding(vertical = 12.dp),
                            thickness = 0.5.dp,
                            color = colors.outlineVariant,
                        )
                        Text(
                            "译文",
                            style = MaterialTheme.typography.labelMedium,
                            color = colors.onSurfaceVariant,
                        )
                    }
                    items(translationLines) { line ->
                        if (line.isBlank()) {
                            Spacer(Modifier.height(8.dp))
                        } else {
                            Text(
                                line,
                                fontSize = 15.sp,
                                lineHeight = 24.sp,
                                color = colors.onSurfaceVariant,
                            )
                        }
                    }
                }
            }
        }
    }
}
