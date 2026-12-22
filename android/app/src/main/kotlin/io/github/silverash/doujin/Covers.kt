package io.github.silverash.doujin

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import coil.compose.SubcomposeAsyncImage
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull

private val sleevePalette = listOf(
    Color(0xFF262629),
    Color(0xFF333338),
    Color(0xFF1E1E21),
    Color(0xFF3F3F45),
    Color(0xFF2C2C30),
    Color(0xFF38383E),
)

private val coverShape = RoundedCornerShape(8.dp)

/** 专辑和人物图片只加载不含凭据的 HTTPS 地址。 */
internal fun imageAddress(input: String?): String? = input?.toHttpUrlOrNull()?.takeIf {
    it.isHttps && it.username.isEmpty() && it.password.isEmpty()
}?.toString()

/** 缺封面时绘制黑白灰阶本地唱片，外部元数据仅允许交给网络图片加载器。 */
@Composable
internal fun AlbumCover(album: Album, modifier: Modifier = Modifier) {
    val sample = SampleCatalog.artIndex(album)
    val cover = imageAddress(album.coverUrl)
    val strokeColor = MaterialTheme.colorScheme.outlineVariant
    Box(
        modifier
            .albumTransition(album.key)
            .clip(coverShape)
            .border(0.5.dp, strokeColor, coverShape),
    ) {
        when {
            sample != null -> SampleArt(sample, Modifier.fillMaxSize())
            cover == null -> RecordSleeve(album)
            else -> SubcomposeAsyncImage(
                model = cover,
                contentDescription = null,
                contentScale = ContentScale.Crop,
                modifier = Modifier.fillMaxSize(),
                loading = { RecordSleeve(album) },
                error = { RecordSleeve(album) },
            )
        }
    }
}

/** 左侧正方形封面搭配右侧微露的黑胶边缘，参考音乐软件专辑装帧视觉。 */
@Composable
internal fun VinylAlbumCover(
    album: Album,
    coverSize: Dp,
    peekWidth: Dp,
    modifier: Modifier = Modifier,
) {
    val vinylSize = coverSize * 0.92f
    val labelColor = MaterialTheme.colorScheme.outline
    Box(modifier.size(width = coverSize + peekWidth, height = coverSize)) {
        Vinyl(
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .size(vinylSize),
            label = labelColor,
        )
        AlbumCover(
            album = album,
            modifier = Modifier
                .align(Alignment.CenterStart)
                .size(coverSize),
        )
    }
}

@Composable
private fun RecordSleeve(album: Album) {
    val ink = sleevePalette[album.key.hashCode().mod(sleevePalette.size)]
    val wash = Brush.linearGradient(listOf(ink, Color(0xFF121214)))
    Box(Modifier.fillMaxSize().background(wash)) {
        Vinyl(
            Modifier.fillMaxWidth(0.84f).align(Alignment.BottomEnd).offset(24.dp, 20.dp),
            Color(0xFF525257),
        )
        Text(
            album.catalogNumber?.takeIf(String::isNotBlank) ?: providerLabel(album.provider),
            modifier = Modifier.padding(10.dp),
            color = Color.White,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            fontWeight = FontWeight.SemiBold,
            style = MaterialTheme.typography.labelSmall,
        )
    }
}

@Composable
internal fun Vinyl(modifier: Modifier, label: Color) {
    Spacer(
        modifier.aspectRatio(1f).shadow(2.dp, CircleShape).drawWithCache {
            val black = Color(0xFF141414)
            val gleam = Color(0xFF3A3A3E)
            val grooves = Stroke(width = 0.5.dp.toPx())
            val sheen = Brush.sweepGradient(listOf(black, gleam, black, gleam, black))
            val radius = size.minDimension / 2
            onDrawBehind {
                drawCircle(sheen)
                repeat(15) {
                    drawCircle(
                        Color.White.copy(alpha = 0.11f),
                        radius * (0.94f - it * 0.04f),
                        style = grooves,
                    )
                }
                drawCircle(label, radius * 0.32f)
                drawCircle(Color.White.copy(alpha = 0.5f), radius * 0.23f, style = grooves)
                drawCircle(black, radius * 0.055f)
            }
        },
    )
}
