package io.github.silverash.doujin

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import kotlin.math.abs
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.filterIsInstance
import kotlinx.coroutines.launch

private const val PRESS_SCALE = 0.96f
private const val BUTTON_PRESS_SCALE = 0.93f
private const val TAP_SCALE = 0.97f
private const val FAVORITE_SCALE = 1.16f
private const val SELECTION_POP_SCALE = 1.16f
private const val CARD_COUNT = 6
private const val STAGGER_MS = 20
private const val ENTRANCE_MS = 180
private const val COLOR_MS = 170
private const val INDICATOR_THRESHOLD = 0.001f

private val pressTween = tween<Float>(durationMillis = 70)
private val tapTween = tween<Float>(durationMillis = 42)
private val popTween = tween<Float>(durationMillis = 95)
private val release = spring<Float>(Spring.DampingRatioMediumBouncy, Spring.StiffnessMedium)
private val settle = spring<Float>(Spring.DampingRatioLowBouncy, Spring.StiffnessMedium)
private val indicatorFrontSpring = spring<Float>(dampingRatio = 0.78f, stiffness = 520f)
private val indicatorTailSpring = spring<Float>(dampingRatio = 0.68f, stiffness = 340f)

/** 保持轻巧克制的按压反馈，快速轻触也会保留一小段下压回弹。 */
@Composable
internal fun rememberPressScale(
    source: MutableInteractionSource,
    targetScale: Float = PRESS_SCALE,
): State<Float> {
    val scale = remember(source) { Animatable(1f) }
    LaunchedEffect(source, targetScale) {
        source.interactions.filterIsInstance<PressInteraction>().collectLatest { event ->
            when (event) {
                is PressInteraction.Press -> scale.animateTo(targetScale, pressTween)
                is PressInteraction.Release -> {
                    if (scale.value > TAP_SCALE) {
                        scale.animateTo(minOf(TAP_SCALE, targetScale + 0.02f), tapTween)
                    }
                    scale.animateTo(1f, release)
                }
                is PressInteraction.Cancel -> scale.animateTo(1f, pressTween)
            }
        }
    }
    return scale.asState()
}

internal fun Modifier.scaleWith(factor: State<Float>): Modifier = graphicsLayer {
    scaleX = factor.value
    scaleY = factor.value
}

@Composable
internal fun Modifier.pressScale(
    targetScale: Float = PRESS_SCALE,
    enabled: Boolean = true,
    onClick: () -> Unit,
): Modifier {
    val source = remember { MutableInteractionSource() }
    return scaleWith(rememberPressScale(source, targetScale))
        .clickable(
            enabled = enabled,
            interactionSource = source,
            indication = ripple(),
            role = Role.Button,
            onClick = onClick,
        )
}

/** 跳过初次展示的状态切换，选中时做一次克制的弹性轻弹。 */
@Composable
internal fun Modifier.selectionPop(active: Boolean): Modifier {
    val current by rememberUpdatedState(active)
    val scale = remember { Animatable(1f) }
    LaunchedEffect(scale) {
        snapshotFlow { current }.drop(1).collectLatest { isSelected ->
            if (isSelected) {
                scale.animateTo(SELECTION_POP_SCALE, popTween)
                scale.animateTo(1f, settle)
            } else {
                scale.animateTo(1f, pressTween)
            }
        }
    }
    return scaleWith(scale.asState())
}

/** 跳过初次展示的收藏状态，列表回滚时不重放脉冲。 */
@Composable
internal fun Modifier.favoritePulse(favorite: Boolean): Modifier {
    val current by rememberUpdatedState(favorite)
    val pulse = remember { Animatable(1f) }
    LaunchedEffect(pulse) {
        snapshotFlow { current }.drop(1).collectLatest { active ->
            pulse.animateTo(if (active) FAVORITE_SCALE else 0.88f, popTween)
            pulse.animateTo(1f, settle)
        }
    }
    return scaleWith(pulse.asState())
}

@Composable
internal fun Modifier.cardEntrance(index: Int): Modifier {
    if (index >= CARD_COUNT) return this
    var seen by rememberSaveable { mutableStateOf(false) }
    val progress by animateFloatAsState(
        targetValue = if (seen) 1f else 0f,
        animationSpec = tween(ENTRANCE_MS, delayMillis = index * STAGGER_MS),
        label = "专辑入场",
    )
    LaunchedEffect(Unit) { seen = true }
    return graphicsLayer {
        alpha = progress
        translationY = (1f - progress) * 8.dp.toPx()
    }
}

/** 紧凑单色底部导航栏，带顶部弹性滑条、按压缩放与图标轻弹反馈。 */
@Composable
internal fun TabBar(section: Section, onSelect: (Section) -> Unit) {
    val colors = MaterialTheme.colorScheme
    val haptic = LocalHapticFeedback.current
    Column(Modifier.fillMaxWidth().background(colors.surface).navigationBarsPadding()) {
        HorizontalDivider(thickness = 0.5.dp, color = colors.outlineVariant)
        Row(
            Modifier
                .fillMaxWidth()
                .height(56.dp)
                .selectableGroup()
                .tabIndicatorBar(section),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            for (tab in Section.entries) {
                val selected = section == tab
                val source = remember { MutableInteractionSource() }
                val focused by source.collectIsFocusedAsState()
                val pressScale = rememberPressScale(source, targetScale = BUTTON_PRESS_SCALE)
                val tint by animateColorAsState(
                    if (selected) colors.onSurface else colors.onSurfaceVariant,
                    tween(COLOR_MS),
                    label = "底栏颜色",
                )
                val icon = if (selected && tab == Section.Saved) AppIcon.HeartFilled else tab.icon
                Column(
                    Modifier
                        .weight(1f)
                        .height(56.dp)
                        .scaleWith(pressScale)
                        .selectable(
                            selected = selected,
                            role = Role.Tab,
                            interactionSource = source,
                            indication = ripple(bounded = false, radius = 30.dp),
                            onClick = {
                                if (!selected) {
                                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                }
                                onSelect(tab)
                            },
                        ),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(3.dp, Alignment.CenterVertically),
                ) {
                    Glyph(
                        icon,
                        modifier = Modifier.size(22.dp).tabIconBounce(tab, selected),
                        tint = tint,
                    )
                    Text(
                        tab.title,
                        style = MaterialTheme.typography.labelSmall,
                        color = tint,
                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                        textDecoration = if (focused) TextDecoration.Underline else null,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

/** 切换底栏时让图标轻弹，并按语义附加轻微旋转或上跳。 */
@Composable
private fun Modifier.tabIconBounce(tab: Section, selected: Boolean): Modifier {
    val current by rememberUpdatedState(selected)
    val scale = remember { Animatable(1f) }
    val tilt = remember { Animatable(0f) }
    val lift = remember { Animatable(0f) }
    LaunchedEffect(scale, tilt, lift) {
        snapshotFlow { current }.drop(1).collectLatest { isSelected ->
            if (!isSelected) {
                scale.animateTo(1f, pressTween)
                tilt.animateTo(0f, pressTween)
                lift.animateTo(0f, pressTween)
                return@collectLatest
            }
            launch {
                scale.animateTo(1.18f, popTween)
                scale.animateTo(1f, settle)
            }
            when (tab) {
                Section.Discover -> launch {
                    tilt.snapTo(-18f)
                    tilt.animateTo(0f, settle)
                }
                Section.Settings -> launch {
                    tilt.snapTo(0f)
                    tilt.animateTo(45f, spring(dampingRatio = 0.7f, stiffness = 280f))
                    tilt.snapTo(0f)
                }
                Section.Library, Section.Saved -> launch {
                    lift.animateTo(-2.5f, popTween)
                    lift.animateTo(0f, settle)
                }
            }
        }
    }
    return graphicsLayer {
        scaleX = scale.value
        scaleY = scale.value
        rotationZ = tilt.value
        translationY = lift.value.dp.toPx()
    }
}

/** 底栏顶缘的极简黑白滑动短条，双弹簧营造轻微弹性拖尾。 */
@Composable
private fun Modifier.tabIndicatorBar(section: Section): Modifier {
    val barColor = MaterialTheme.colorScheme.onSurface
    val target = section.ordinal.toFloat()
    val front by animateFloatAsState(
        target,
        indicatorFrontSpring,
        visibilityThreshold = INDICATOR_THRESHOLD,
        label = "底栏滑条前端",
    )
    val tail by animateFloatAsState(
        target,
        indicatorTailSpring,
        visibilityThreshold = INDICATOR_THRESHOLD,
        label = "底栏滑条尾端",
    )
    return drawWithCache {
        val count = Section.entries.size
        val pitch = size.width / count
        val halfWidth = minOf(12.dp.toPx(), pitch * 0.22f)
        val height = 2.dp.toPx()
        val corner = CornerRadius(height / 2f)
        val direction = if (layoutDirection == LayoutDirection.Ltr) 1 else -1
        onDrawWithContent {
            drawContent()
            val center = (front + 0.5f) * pitch
            val x = if (direction == 1) center else size.width - center
            val lag = ((tail - front) * pitch * direction).coerceIn(-pitch * 0.45f, pitch * 0.45f)
            val left = x - halfWidth + minOf(0f, lag)
            val width = halfWidth * 2f + abs(lag)
            drawRoundRect(
                color = barColor,
                topLeft = Offset(left, 0f),
                size = Size(width, height),
                cornerRadius = corner,
            )
        }
    }
}
