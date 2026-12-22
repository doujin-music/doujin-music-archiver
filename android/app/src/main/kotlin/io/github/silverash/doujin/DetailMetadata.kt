package io.github.silverash.doujin

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.util.Locale

private const val CREDIT_PREVIEW = 8
private const val DESCRIPTION_PREVIEW = 2

/** 按服务端职务标识显示中文名，保留未收录的原始职务。 */
internal fun roleLabel(role: String): String = when (role) {
    "composer" -> "作曲"
    "arranger" -> "编曲"
    "lyricist" -> "作词"
    "vocalist" -> "演唱"
    "producer" -> "制作人"
    "remixer" -> "混音改编"
    "illustrator" -> "插画"
    "animator" -> "动画制作"
    "encoder" -> "编码"
    "designer" -> "设计"
    "mixing" -> "混音"
    "mastering" -> "母带制作"
    "instrumentalist" -> "乐器演奏"
    "band" -> "乐队"
    "voice_actor" -> "声优"
    "circle" -> "社团"
    "label" -> "厂牌"
    "publisher" -> "发行商"
    "distributor" -> "分销商"
    "artist" -> "艺术家"
    "original_work" -> "原作"
    "recording" -> "录音"
    "recording_engineer" -> "录音师"
    "script" -> "脚本"
    "narration" -> "旁白"
    "vocal_editing" -> "人声编辑"
    "vocal_direction" -> "演唱指导"
    "guest" -> "嘉宾"
    "sound_director" -> "音响监督"
    "choir" -> "合唱"
    "chorus" -> "伴唱"
    "backing_vocals" -> "和声"
    "voice_manipulator" -> "调声"
    "vocal_data_provider" -> "音源提供"
    "subject" -> "题材"
    "other" -> "其他"
    else -> role
}

/** 只展示来源提供的时长，超过一小时改用时分秒。 */
internal fun formatDuration(seconds: Int): String {
    val minutes = seconds / 60
    return if (minutes < 60) {
        String.format(Locale.ROOT, "%d:%02d", minutes, seconds % 60)
    } else {
        String.format(Locale.ROOT, "%d:%02d:%02d", minutes / 60, minutes % 60, seconds % 60)
    }
}

/** 原始标题已与译名相同时只保留一份。 */
@Composable
internal fun AlternateTitles(title: String, chinese: String?, english: String?) {
    val names = listOfNotNull(chinese, english).filter { it.isNotBlank() && it != title }.distinct()
    if (names.isEmpty()) return
    Text(
        names.joinToString(" · "),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

/** 长简介折叠时保留前几行，避免挡住作品列表。 */
@Composable
internal fun Description(text: String?) {
    if (text.isNullOrBlank()) return
    var expanded by rememberSaveable { mutableStateOf(false) }
    var truncated by remember(text) { mutableStateOf(false) }
    Text(
        text,
        Modifier.padding(top = 8.dp),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        maxLines = if (expanded) Int.MAX_VALUE else DESCRIPTION_PREVIEW,
        overflow = TextOverflow.Ellipsis,
        onTextLayout = { if (!expanded) truncated = it.hasVisualOverflow },
    )
    if (expanded || truncated) {
        TextButton(
            onClick = { expanded = !expanded },
            contentPadding = PaddingValues(horizontal = 0.dp, vertical = 2.dp),
        ) {
            Text(
                if (expanded) "收起简介" else "展开详情",
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurface,
            )
        }
    }
}

/** 专辑署名表格式排版：左列职务名，右列黑白细框轻标签。 */
@Composable
internal fun CreditRows(credits: List<Credit>, onCredit: (Credit) -> Unit) {
    if (credits.isEmpty()) return
    var expanded by rememberSaveable { mutableStateOf(false) }
    val rows = remember(credits, expanded) {
        val visible = if (expanded) credits else credits.take(CREDIT_PREVIEW)
        visible.groupBy { credit ->
            if (credit.role == "other" && !credit.rawRole.isNullOrBlank()) credit.rawRole
            else roleLabel(credit.role)
        }
    }
    val colors = MaterialTheme.colorScheme
    val shape = RoundedCornerShape(5.dp)
    for ((label, entries) in rows) {
        Row(
            Modifier.fillMaxWidth().padding(vertical = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.Top,
        ) {
            Text(
                label,
                Modifier.widthIn(min = 44.dp, max = 72.dp).padding(top = 4.dp),
                style = MaterialTheme.typography.labelSmall,
                color = colors.onSurfaceVariant,
            )
            FlowRow(
                modifier = Modifier.weight(1f),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                entries.forEach { credit ->
                    Row(
                        Modifier
                            .clip(shape)
                            .background(colors.surface)
                            .border(0.7.dp, colors.outlineVariant, shape)
                            .clickable(role = Role.Button) { onCredit(credit) }
                            .padding(horizontal = 8.dp, vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(3.dp),
                    ) {
                        if (credit.artistId.isNullOrBlank()) {
                            Glyph(
                                AppIcon.Search,
                                Modifier.size(11.dp),
                                "按署名检索",
                                colors.onSurfaceVariant,
                            )
                        }
                        Text(
                            credit.name,
                            style = MaterialTheme.typography.labelSmall,
                            color = colors.onSurface,
                            fontWeight = FontWeight.Medium,
                        )
                    }
                }
            }
        }
    }
    if (credits.size > CREDIT_PREVIEW) {
        TextButton(
            onClick = { expanded = !expanded },
            contentPadding = PaddingValues(horizontal = 0.dp, vertical = 2.dp),
        ) {
            Text(
                if (expanded) "收起署名" else "展开全部 ${credits.size} 条署名",
                style = MaterialTheme.typography.labelSmall,
                color = colors.onSurfaceVariant,
            )
        }
    }
}
