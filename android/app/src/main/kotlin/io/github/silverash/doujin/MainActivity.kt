package io.github.silverash.doujin

import android.graphics.Color as SystemColor
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibilityScope
import androidx.compose.animation.ExperimentalSharedTransitionApi
import androidx.compose.animation.SharedTransitionLayout
import androidx.compose.animation.SharedTransitionScope
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import kotlinx.coroutines.launch
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.viewmodel.compose.viewModel

private val daylight = lightColorScheme(
    primary = Color(0xFF141414),
    onPrimary = Color(0xFFFFFFFF),
    primaryContainer = Color(0xFFF0F0F2),
    onPrimaryContainer = Color(0xFF141414),
    secondary = Color(0xFF141414),
    onSecondary = Color(0xFFFFFFFF),
    secondaryContainer = Color(0xFF141414),
    onSecondaryContainer = Color(0xFFFFFFFF),
    background = Color(0xFFFFFFFF),
    surface = Color(0xFFFFFFFF),
    surfaceContainer = Color(0xFFF5F5F7),
    surfaceContainerHigh = Color(0xFFEAEAEF),
    onSurface = Color(0xFF141414),
    onSurfaceVariant = Color(0xFF75757A),
    outline = Color(0xFFC7C7CC),
    outlineVariant = Color(0xFFE8E8EC),
)

private val twilight = darkColorScheme(
    primary = Color(0xFFF5F5F5),
    onPrimary = Color(0xFF111111),
    primaryContainer = Color(0xFF262629),
    onPrimaryContainer = Color(0xFFF2F2F2),
    secondary = Color(0xFFF5F5F5),
    onSecondary = Color(0xFF111111),
    secondaryContainer = Color(0xFFF5F5F5),
    onSecondaryContainer = Color(0xFF111111),
    background = Color(0xFF111111),
    surface = Color(0xFF161616),
    surfaceContainer = Color(0xFF1E1E20),
    surfaceContainerHigh = Color(0xFF2A2A2D),
    onSurface = Color(0xFFF2F2F2),
    onSurfaceVariant = Color(0xFF8E8E93),
    outline = Color(0xFF48484C),
    outlineVariant = Color(0xFF262629),
)

/** 同人音軌的 Android 入口。 */
class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            val model: CatalogModel = viewModel()
            val dark = when (model.appearance) {
                Appearance.System -> isSystemInDarkTheme()
                Appearance.Light -> false
                Appearance.Dark -> true
            }
            SideEffect {
                val systemBar = SystemBarStyle.auto(
                    SystemColor.TRANSPARENT,
                    SystemColor.TRANSPARENT,
                ) { dark }
                enableEdgeToEdge(statusBarStyle = systemBar, navigationBarStyle = systemBar)
            }
            MaterialTheme(colorScheme = if (dark) twilight else daylight) { MusicApp(model) }
        }
    }
}

private const val PAGE_MS = 180
private const val COVER_MS = 260
private const val LIST_MS = 150
private const val DETAIL_EXIT_MS = 220
private const val DETAIL_EXIT_SCALE = 0.96f

@OptIn(ExperimentalSharedTransitionApi::class)
internal class CoverTransition(val layout: SharedTransitionScope, val page: AnimatedVisibilityScope)

internal val LocalTransition = compositionLocalOf<CoverTransition?> { null }

@OptIn(ExperimentalSharedTransitionApi::class)
@Composable
internal fun Modifier.albumTransition(key: String): Modifier {
    val transition = LocalTransition.current ?: return this
    return with(transition.layout) {
        this@albumTransition.sharedBounds(
            sharedContentState = rememberSharedContentState(key),
            animatedVisibilityScope = transition.page,
            boundsTransform = { _, _ -> tween(COVER_MS) },
            enter = fadeIn(tween(COVER_MS)),
            exit = fadeOut(tween(COVER_MS)),
        )
    }
}

@OptIn(ExperimentalSharedTransitionApi::class)
@Composable
private fun MusicApp(model: CatalogModel) {
    val colors = MaterialTheme.colorScheme
    val section = model.section
    val panels = model.panels
    val details = panels.lastOrNull()
    var lastSection by remember { mutableStateOf(section) }
    val progress = remember(section) { Animatable(if (lastSection == section) 1f else 0f) }
    LaunchedEffect(section) {
        if (lastSection != section) {
            lastSection = section
            progress.animateTo(1f, tween(PAGE_MS))
        }
    }
    val back = {
        if (model.panels.isNotEmpty()) model.closeDetail() else model.select(Section.Discover)
    }
    BackHandler(details != null || section != Section.Discover, onBack = back)

    Scaffold(
        modifier = Modifier.background(colors.background).imePadding(),
        containerColor = colors.background,
        contentColor = colors.onSurface,
        contentWindowInsets = WindowInsets(0),
        topBar = {
            if (details != null || section != Section.Library) {
                Header(model, back)
            }
        },
        bottomBar = {
            if (details == null) {
                TabBar(section, model::select)
            }
        },
    ) { padding ->
        key(model.server) {
            val states = rememberSaveableStateHolder()
            DisposableEffect(panels) {
                onDispose {
                    for (panel in panels) {
                        if (panel !in model.panels) states.removeState(panel.stateKey)
                    }
                }
            }
            SharedTransitionLayout(Modifier.fillMaxSize().padding(padding).clipToBounds()) {
                val layout = this
                AnimatedContent(
                    targetState = details,
                    transitionSpec = {
                        if (targetState == null) {
                            val shrink = scaleOut(
                                tween(DETAIL_EXIT_MS),
                                targetScale = DETAIL_EXIT_SCALE,
                            )
                            fadeIn(tween(LIST_MS)) togetherWith
                                (shrink + fadeOut(tween(DETAIL_EXIT_MS)))
                        } else {
                            fadeIn(tween(PAGE_MS)) togetherWith fadeOut(tween(LIST_MS))
                        }
                    },
                    label = "曲库详情",
                ) { panel ->
                    CompositionLocalProvider(LocalTransition provides CoverTransition(layout, this)) {
                        if (panel == null) {
                            states.SaveableStateProvider(section.name) {
                                SectionContent(model, progress.asState())
                            }
                        } else {
                            states.SaveableStateProvider(panel.stateKey) {
                                when (panel) {
                                    is AlbumPanel -> ShowDetails(model, panel)
                                    is ArtistPanel -> ArtistDetail(model, panel)
                                    is LyricsPanel -> LyricsDetail(panel) { model.loadPanel(panel) }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ShowDetails(model: CatalogModel, panel: AlbumPanel) {
    val album = panel.album
    AlbumDetail(
        panel = panel,
        album = album,
        tracks = panel.tracks,
        error = panel.error,
        favorite = model.favorites.any { it.key == album.key },
        actions = DetailActions(
            onFavorite = { model.toggle(album) },
            onRetry = { model.loadPanel(panel) },
            onRetryReleases = { model.loadReleases(panel) },
            onCircle = { model.filterFromDetail(CatalogFilter.Circle, it) },
            onArtist = { model.filterFromDetail(CatalogFilter.Artist, it) },
            onOriginal = { model.browse(CatalogQuery(keyword = it)) },
            onCredit = { model.openCredit(album.provider, it) },
            onLyrics = { model.openLyrics(album, it) },
        ),
    )
}

@Composable
private fun SectionContent(model: CatalogModel, progress: State<Float>) {
    Box(
        Modifier.fillMaxSize().graphicsLayer {
            alpha = 0.72f + 0.28f * progress.value
            translationY = 6.dp.toPx() * (1f - progress.value)
        },
    ) {
        when (model.section) {
            Section.Discover -> Discovery(model)
            Section.Library -> Library(model)
            Section.Saved -> Favorites(model)
            Section.Settings -> Settings(model)
        }
    }
}

@Composable
private fun Header(model: CatalogModel, onBack: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val details = model.panels.lastOrNull()
    val inDetail = details != null
    val home = !inDetail && model.section == Section.Discover
    Column(Modifier.fillMaxWidth().background(colors.surface).statusBarsPadding()) {
        Row(
            Modifier
                .fillMaxWidth()
                .height(48.dp)
                .padding(horizontal = if (inDetail) 4.dp else 16.dp),
            horizontalArrangement = Arrangement.spacedBy(if (home) 10.dp else 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            when {
                inDetail -> {
                    IconButton(onClick = onBack, modifier = Modifier.size(40.dp)) {
                        Glyph(AppIcon.ArrowBack, Modifier.size(22.dp), description = "返回")
                    }
                    val title = if (details is LyricsPanel) details.track.title else details.title
                    Text(
                        title,
                        modifier = Modifier.weight(1f).padding(end = 12.dp),
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                home -> {
                    Text(
                        stringResource(R.string.app_name),
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.Bold,
                        maxLines = 1,
                    )
                    Row(
                        modifier = Modifier
                            .weight(1f)
                            .height(34.dp)
                            .clip(CircleShape)
                            .background(colors.surfaceContainer)
                            .pressScale(targetScale = 0.97f) { model.select(Section.Library) }
                            .padding(horizontal = 12.dp),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Glyph(
                            AppIcon.Search,
                            Modifier.size(15.dp),
                            description = null,
                            tint = colors.onSurfaceVariant,
                        )
                        Text(
                            "搜索专辑、曲目、社团…",
                            color = colors.onSurfaceVariant,
                            style = MaterialTheme.typography.bodySmall,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    if (model.server == null) {
                        SampleBadge { model.select(Section.Settings) }
                    } else {
                        val spin = remember { Animatable(0f) }
                        val scope = rememberCoroutineScope()
                        val press = remember { MutableInteractionSource() }
                        IconButton(
                            onClick = {
                                scope.launch {
                                    spin.snapTo(0f)
                                    spin.animateTo(360f, tween(480))
                                }
                                model.refresh()
                            },
                            interactionSource = press,
                            modifier = Modifier
                                .size(34.dp)
                                .scaleWith(rememberPressScale(press, targetScale = 0.88f)),
                        ) {
                            Glyph(
                                AppIcon.Refresh,
                                Modifier.size(19.dp).graphicsLayer { rotationZ = spin.value },
                                description = "刷新专辑",
                            )
                        }
                    }
                }
                else -> {
                    Text(
                        model.section.title,
                        modifier = Modifier.weight(1f),
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.Bold,
                        maxLines = 1,
                    )
                    if (model.section != Section.Settings && model.server == null) {
                        SampleBadge { model.select(Section.Settings) }
                    }
                }
            }
        }
        if (inDetail) {
            HorizontalDivider(thickness = 0.5.dp, color = colors.outlineVariant)
        }
    }
}

@Composable
private fun SampleBadge(onClick: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Text(
        "示例",
        Modifier
            .clip(RoundedCornerShape(4.dp))
            .border(0.8.dp, colors.outline, RoundedCornerShape(4.dp))
            .pressScale(targetScale = 0.92f, onClick = onClick)
            .padding(horizontal = 7.dp, vertical = 3.dp),
        color = colors.onSurfaceVariant,
        style = MaterialTheme.typography.labelSmall,
        fontWeight = FontWeight.Medium,
    )
}
