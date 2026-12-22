package io.github.silverash.doujin

import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.rememberTextMeasurer

private const val SIDE = 256f
private val canvasSize = Size(SIDE, SIDE)

/** 离线示例专辑的原创封套，字标与插画一起按正方形画布缩放。 */
@Composable
internal fun SampleArt(index: Int, modifier: Modifier = Modifier) {
    val measurer = rememberTextMeasurer()
    Spacer(
        modifier.aspectRatio(1f).drawWithCache {
            // 只在尺寸变化时构建路径，封面过渡期间复用绘制指令。
            val layer = obtainGraphicsLayer()
            layer.clip = true
            layer.record {
                scale(size.width / SIDE, size.height / SIDE, Offset.Zero) {
                    drawSleeve(index, measurer)
                }
            }
            onDrawBehind { drawLayer(layer) }
        },
    )
}

private data class Label(val title: String, val center: Offset, val ink: Color = Color.White)

private fun DrawScope.drawSleeve(index: Int, measurer: TextMeasurer) {
    val label = when (index) {
        0 -> moonlit()
        1 -> lastTrain()
        2 -> tide()
        else -> sakura()
    }
    val style = TextStyle(
        color = label.ink,
        fontFamily = FontFamily.Serif,
        fontSize = 15f.toSp(),
        letterSpacing = 3f.toSp(),
    )
    val text = measurer.measure(label.title, style)
    drawText(text, topLeft = label.center - Offset(text.size.width / 2f, text.size.height / 2f))
}

private fun shape(path: String): Path = PathParser().parsePathString(path).toPath()

private fun DrawScope.wash(top: Color, high: Color, low: Color, bottom: Color) {
    val gradient = Brush.verticalGradient(listOf(top, high, low, bottom), endY = SIDE)
    drawRect(gradient, size = canvasSize)
}

private fun DrawScope.moonlit(): Label {
    wash(Color(0xFF141D58), Color(0xFF7366CE), Color(0xFFECB2DE), Color(0xFF291B62))
    val moon = Offset(147f, 96f)
    val glow = Brush.radialGradient(listOf(Color(0xFFC5DAFF), Color.Transparent), moon, 84f)
    drawCircle(glow, 84f, moon)
    repeat(67) { i ->
        val star = Offset((i * 157 % 253).toFloat(), (i * 73 % 113).toFloat())
        drawCircle(Color(0xDED2E7FF), if (i % 7 == 0) 1.1f else 0.5f, star)
    }
    drawLine(Color(0xBFFFFFFF), Offset(15f, 81f), Offset(53f, 60f), 0.7f)
    drawCircle(Color(0xFFFFF8E8), 31f, moon)
    drawPath(shape("M80 110L144 104L158 106L206 101L166 108Z M32 117L132 112L94 117Z"), Color(0xB4E3CEFE))
    drawPath(
        shape("M0 90L34 111L70 100L79 108L90 109L123 134L154 125L173 127L220 90L256 97V161H0Z"),
        Color(0xFF726EC3),
    )
    drawPath(
        shape("M0 91L54 134L71 130L135 154L187 135L212 116L225 118L256 102V162H0Z"),
        Color(0xFF49468E),
    )
    val lake = Brush.verticalGradient(
        listOf(Color(0xFFC9B2FF), Color(0xFF5159AC), Color(0xFF14204C)),
        startY = 155f,
        endY = SIDE,
    )
    drawRect(lake, Offset(0f, 155f), Size(SIDE, 101f))
    repeat(34) { i ->
        val start = Offset(moon.x - 23f + (i * 17 % 34), 156f + i * 2.7f)
        val glint = Color.White.copy(alpha = 0.91f - i * 0.024f)
        drawLine(glint, start, start + Offset(5f + i * 11 % 23, 0f), 1.3f)
    }
    val shore = Color(0xFF222A65)
    drawPath(
        shape("M0 115L48 145L76 147L107 158H0Z M256 128L206 149L191 148L165 157H256Z"),
        shore,
    )
    repeat(16) { i ->
        drawCircle(Color(0xFFFFDBAE), 1f, Offset(8f + i * 5.2f, 153f - i % 3))
    }
    drawPath(shape("M0 173L45 180L66 192L40 193L77 216L121 228L89 237L157 256H0Z"), Color(0xFF101936))
    return Label("MOONLIT", Offset(128f, 34f))
}

private fun DrawScope.lastTrain(): Label {
    wash(Color(0xFF905789), Color(0xFFFF8C81), Color(0xFFFFD483), Color(0xFFCA5B65))
    drawCircle(Color(0xFFFFECB3), 45f, Offset(80f, 138f))
    drawPath(
        shape("M0 83L64 91L43 86L141 99L0 91Z M104 116L256 83V95Z M0 121L64 129L0 126Z"),
        Color(0x88FFE8C7),
    )
    repeat(30) { i ->
        val top = 141f + (i * 29 % 37)
        drawRect(Color(0xFFCB6570), Offset(i * 9f, top), Size(10f, 55f))
    }
    val ink = Color(0xFF402A52)
    drawPath(
        shape("M0 136H29V163H48V180H70V188H105V167H126V141H157V158H213V114H256V256H0Z"),
        ink,
    )
    repeat(12) { i ->
        drawRect(Color(0xFFFFAC79), Offset(130f + (i % 4) * 7, 149f + (i / 4) * 8), Size(4f, 4f))
    }
    drawPath(shape("M79 187L181 256H0Z"), Color(0xFF743F60))
    drawPath(shape("M80 186L45 256H36Z M82 186L139 256H128Z"), Color(0xFFFFBF88))
    for (i in 1..6) {
        val depth = i * i * 1.65f
        drawLine(ink, Offset(80f - depth, 188f + depth), Offset(80f + depth, 188f + depth), 0.6f + depth / 20f)
    }
    drawPath(
        shape("M182 12H189L191 185H180Z M151 31H219V35H151Z M163 49H207V52H163Z M34 116H63V118H34Z M47 106H50V185H47Z"),
        ink,
    )
    val wires = shape(
        "M0 1Q75 49 156 31L256 6 M256 17L180 30Q102 104 38 116L0 101 " +
            "M256 24L208 31Q123 109 55 116L0 106 M256 39L203 50Q107 134 0 150",
    )
    drawPath(wires, ink, style = Stroke(width = 1.2f))
    return Label("LAST TRAIN", Offset(81f, 55f))
}

private fun DrawScope.tide(): Label {
    wash(Color(0xFFA2F6DC), Color(0xFF19B8BE), Color(0xFF146CAA), Color(0xFF092B64))
    drawPath(
        shape("M15 0L116 188L55 0Z M65 0L147 167L86 0Z M95 0L155 91L114 0Z"),
        Color(0x3DDAFFF3),
    )
    repeat(31) { i ->
        val origin = Offset((i * 83 % 256).toFloat() - 12f, (i * 19 % 31).toFloat())
        drawLine(Color(0x85E2FFF5), origin, origin + Offset(23f, 2f), 1.8f)
    }
    val deep = Color(0xFF084170)
    val whale = shape(
        "M22 105Q25 81 96 83L115 62L127 86Q157 91 194 125Q217 138 246 106Q242 132 219 141" +
            "Q231 155 226 175Q216 146 184 138Q105 120 23 108Z",
    )
    drawPath(whale, deep)
    drawPath(shape("M22 105Q110 96 188 137Q123 117 88 121Q41 122 22 105Z"), Color(0xFFA7EFE4))
    drawPath(shape("M70 107Q90 137 143 150L99 107Z"), deep)
    for (row in 0..2) {
        repeat(17) { i ->
            val spot = Offset(44f + i * 6.8f, 92f + row * 4.3f + (i - 5) * (i - 5) * 0.13f)
            drawCircle(Color(0xFFA1E0D9), 1.15f, spot)
        }
    }
    val fish = shape("M0 0Q4 -3 9 0L12 -2V2L9 0Q4 3 0 0Z")
    repeat(13) { i ->
        translate(16f + i * 8f, 138f + (i * 11 % 35)) {
            drawPath(fish, Color(0x9906375E))
        }
    }
    return Label("TIDE", Offset(128f, 211f))
}

private fun DrawScope.sakura(): Label {
    wash(Color(0xFFFFC0C5), Color(0xFFFFF5E1), Color(0xFFFFE7D8), Color(0xFFEFA4AC))
    drawCircle(Color(0xFFFFF5E4), 65f, Offset(128f, 128f))
    drawCircle(Color(0x99BF6B75), 60f, Offset(128f, 128f), style = Stroke(0.8f))
    val branch = shape("M0 0H27L62 43L107 64L64 49L82 94L48 36L0 27L34 25Z")
    val petal = shape("M0 1Q-19 -16 -6 -26L0 -21L5 -26Q19 -19 0 1Z")
    val blush = Brush.verticalGradient(listOf(Color(0xFFFFF8F4), Color(0xFFFF799A)), startY = -25f, endY = 0f)
    for (corner in listOf(0f, 180f)) {
        rotate(corner, Offset(128f, 128f)) {
            drawPath(branch, Color(0xFF954459))
            blossoms(petal, blush)
        }
    }
    return Label("SAKURA", Offset(128f, 128f), Color(0xFF802E4E))
}

private fun DrawScope.blossoms(petal: Path, blush: Brush) {
    val centers = listOf(
        Offset(8f, 8f), Offset(47f, 9f), Offset(19f, 31f), Offset(42f, 38f),
        Offset(54f, 55f), Offset(75f, 70f), Offset(89f, 49f), Offset(70f, 28f),
        Offset(105f, 62f), Offset(81f, 94f), Offset(7f, 51f),
    )
    centers.forEachIndexed { i, origin ->
        val factor = 0.45f + 0.18f * (i % 4)
        withTransform({
            translate(origin.x, origin.y)
            rotate(i * 29f, Offset.Zero)
            scale(factor, factor, Offset.Zero)
        }) {
            for (angle in 0 until 360 step 72) {
                rotate(angle.toFloat(), Offset.Zero) { drawPath(petal, blush) }
            }
            drawCircle(Color(0xFFCD5266), 3.5f, Offset.Zero)
            drawCircle(Color(0xFFFFCA85), 1.8f, Offset.Zero)
        }
    }
    repeat(8) { i ->
        withTransform({
            translate(14f + i * 16f, 126f + (i * 39 % 105))
            rotate(i * 75f, Offset.Zero)
            scale(0.32f, 0.32f, Offset.Zero)
        }) {
            drawPath(petal, blush)
        }
    }
}
