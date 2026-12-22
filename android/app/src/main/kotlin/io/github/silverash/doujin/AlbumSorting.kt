package io.github.silverash.doujin

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import java.time.YearMonth

private val releasePattern = Regex("""([0-9]{4})(?:-([0-9]{2})(?:-([0-9]{2}))?)?""")

/** 保留发行日原有精度，排除活动名和不存在的日期。 */
internal fun Album.releaseDateLabel(): String? {
    val value = releaseDate ?: return null
    val (year, month, day) = releasePattern.matchEntire(value)?.destructured ?: return null
    if (month.isEmpty()) return value
    val monthNumber = month.toInt()
    if (monthNumber !in 1..12) return null
    if (day.isNotEmpty() && !YearMonth.of(year.toInt(), monthNumber).isValidDay(day.toInt())) return null
    return value
}

/** 只对完整的本地列表排序。两种方向都将未知日期置后，同日保留原顺序。 */
internal fun List<Album>.sortedForDisplay(sort: AlbumSort): List<Album> {
    val order = when (sort) {
        AlbumSort.Default -> return this
        AlbumSort.Newest -> reverseOrder<String>()
        AlbumSort.Oldest -> naturalOrder<String>()
    }
    return map { it to it.releaseDateLabel() }
        .sortedWith(compareBy(nullsLast(order)) { it.second })
        .map { it.first }
}

/** 在专辑列表的标题行选择排序，不改写用户的收藏顺序。 */
@Composable
internal fun AlbumSortMenu(
    sort: AlbumSort,
    options: List<AlbumSort> = AlbumSort.entries,
    onSelect: (AlbumSort) -> Unit,
) {
    var expanded by remember { mutableStateOf(false) }
    Box {
        TextButton(onClick = { expanded = true }) {
            Glyph(AppIcon.Calendar, Modifier.size(16.dp), "按发行日期排序")
            Text(sort.label, Modifier.padding(horizontal = 5.dp), style = MaterialTheme.typography.labelLarge)
            Glyph(AppIcon.ChevronRight, Modifier.size(14.dp).rotate(90f))
        }
        DropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
            for (option in options) {
                val isCurrent = option == sort
                DropdownMenuItem(
                    text = { Text(option.label) },
                    leadingIcon = { RadioButton(selected = isCurrent, onClick = null) },
                    modifier = Modifier.semantics { selected = isCurrent },
                    onClick = {
                        expanded = false
                        if (!isCurrent) onSelect(option)
                    },
                )
            }
        }
    }
}
