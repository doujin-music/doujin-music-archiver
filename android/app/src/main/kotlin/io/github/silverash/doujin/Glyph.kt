package io.github.silverash.doujin

import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.unit.dp

private const val ICON_SIZE = 24
private const val ICON_STROKE = 1.8f
private const val HEART = "M12 20.8C9 18.6 2.4 14 2.4 8.9C2.4 3.8 8.4 1.4 12 6.2" +
    "C15.6 1.4 21.6 3.8 21.6 8.9C21.6 14 15 18.6 12 20.8Z"
private const val RIM = "M12 2.5A9.5 9.5 0 1 1 12 21.5A9.5 9.5 0 1 1 12 2.5Z"

/** 方向箭头随布局方向翻转，唱片、音符和指南针保持原方向。 */
internal enum class AppIcon(path: String, filled: Boolean = false, mirrored: Boolean = false) {
    Heart(HEART),
    HeartFilled(HEART, filled = true),
    ChevronRight("M9 5.5L15.5 12L9 18.5", mirrored = true),
    Disc(
        RIM + "M12 9.7A2.3 2.3 0 1 1 12 14.3A2.3 2.3 0 1 1 12 9.7Z" +
            "M5.9 11A6.2 6.2 0 0 1 11 5.9M18.1 13A6.2 6.2 0 0 1 13 18.1",
    ),
    Search("M10.3 2.8A7.5 7.5 0 1 1 10.3 17.8A7.5 7.5 0 1 1 10.3 2.8ZM15.7 15.7L21.2 21.2"),
    Music(
        "M8.5 18.3V5.4L20.5 2.8V16M8.5 9.4L20.5 6.8" +
            "M8.5 18.3A3 2.6 0 1 1 2.5 18.3A3 2.6 0 1 1 8.5 18.3Z" +
            "M20.5 16A3 2.6 0 1 1 14.5 16A3 2.6 0 1 1 20.5 16Z",
    ),
    ArrowBack("M20.5 12H3.5M11 4.5L3.5 12L11 19.5", mirrored = true),
    External(
        "M13 3.5H20.5V11M20.5 3.5L10.5 13.5M9 4.5H6A2.5 2.5 0 0 0 3.5 7" +
            "V18A2.5 2.5 0 0 0 6 20.5H17A2.5 2.5 0 0 0 19.5 18V15",
    ),
    Calendar(
        "M6 4.5H18Q21 4.5 21 7.5V18Q21 21 18 21H6Q3 21 3 18V7.5Q3 4.5 6 4.5Z" +
            "M7.5 2.5V6.5M16.5 2.5V6.5M3 10H21M7.5 14H9M12.5 14H14",
    ),
    Close("M5.5 5.5L18.5 18.5M5.5 18.5L18.5 5.5"),
    Filter(
        "M3 7.5H7M12 7.5H21M3 16.5H12M17 16.5H21" +
            "M7 7.5A2.5 2.5 0 1 0 12 7.5A2.5 2.5 0 1 0 7 7.5Z" +
            "M12 16.5A2.5 2.5 0 1 0 17 16.5A2.5 2.5 0 1 0 12 16.5Z",
    ),
    Settings(
        "M10.4 2.3H13.6L14.3 4.7A7.6 7.6 0 0 1 17.2 6.4L19.6 5.8L21.2 8.6L19.5 10.3" +
            "A7.6 7.6 0 0 1 19.5 13.7L21.2 15.4L19.6 18.2L17.2 17.6A7.6 7.6 0 0 1 14.3 19.3" +
            "L13.6 21.7H10.4L9.7 19.3A7.6 7.6 0 0 1 6.8 17.6L4.4 18.2L2.8 15.4L4.5 13.7" +
            "A7.6 7.6 0 0 1 4.5 10.3L2.8 8.6L4.4 5.8L6.8 6.4A7.6 7.6 0 0 1 9.7 4.7Z" +
            "M12 8.8A3.2 3.2 0 1 1 12 15.2A3.2 3.2 0 1 1 12 8.8Z",
    ),
    Compass(RIM + "M16.6 7.4L13.8 13.8L7.4 16.6L10.2 10.2ZM10.2 10.2L13.8 13.8"),
    Library(
        "M4.5 4H13Q15 4 15 6V18Q15 20 13 20H4.5Q2.5 20 2.5 18V6Q2.5 4 4.5 4Z" +
            "M6 4V20M15 5.5A6.5 6.5 0 0 1 15 18.5M15 9.5A2.5 2.5 0 0 1 15 14.5",
    ),
    Refresh("M20.5 4.5V10H15M20.5 10A8.7 8.7 0 1 0 20 15.5"),
    ChevronLeft("M15 5.5L8.5 12L15 18.5", mirrored = true),
    Cloud("M7 19C1.1 19 0.4 10.5 6 9.4C7.6 2 18.2 2.8 18.6 10.1C23.9 11.2 22.8 19 17.6 19Z"),
    Sun(
        "M12 7.4A4.6 4.6 0 1 1 12 16.6A4.6 4.6 0 1 1 12 7.4ZM12 2V4M12 20V22M2 12H4M20 12H22" +
            "M5 5L6.4 6.4M17.6 17.6L19 19M5 19L6.4 17.6M17.6 6.4L19 5",
    ),
    Moon("M20.9 14.3A9.2 9.2 0 1 1 9.7 3.1C7 10.5 13.5 17 20.9 14.3Z"),
    System(
        "M5 3.5H19Q21.5 3.5 21.5 6V15Q21.5 17.5 19 17.5H5Q2.5 17.5 2.5 15V6Q2.5 3.5 5 3.5Z" +
            "M12 17.5V21M8 21H16",
    ),
    ArrowRight("M3.5 12H20.5M13 4.5L20.5 12L13 19.5", mirrored = true),
    Grid(
        "M3.5 3.5H10V10H3.5ZM14 3.5H20.5V10H14Z" +
            "M3.5 14H10V20.5H3.5ZM14 14H20.5V20.5H14Z",
    ),
    ListView("M4 6.5H20M4 12H20M4 17.5H20"),
    Copy(
        "M9 9H19.5V20H9ZM4.5 15H6.5M4.5 4.5H15V6.5M4.5 4.5V15",
    ),
    Check("M5 12.5L10 17.5L19 7.5");

    val vector: ImageVector by lazy {
        val ink = SolidColor(Color.Black)
        ImageVector.Builder(
            name = name,
            defaultWidth = ICON_SIZE.dp,
            defaultHeight = ICON_SIZE.dp,
            viewportWidth = ICON_SIZE.toFloat(),
            viewportHeight = ICON_SIZE.toFloat(),
            autoMirror = mirrored,
        ).addPath(
            pathData = PathParser().parsePathString(path).toNodes(),
            fill = if (filled) ink else null,
            stroke = ink,
            strokeLineWidth = ICON_STROKE,
            strokeLineCap = StrokeCap.Round,
            strokeLineJoin = StrokeJoin.Round,
        ).build()
    }
}

/** 使用当前内容色绘制图标，装饰性图标省略描述。 */
@Composable
internal fun Glyph(
    icon: AppIcon,
    modifier: Modifier = Modifier,
    description: String? = null,
    tint: Color = LocalContentColor.current,
) {
    Icon(icon.vector, contentDescription = description, modifier = modifier, tint = tint)
}
