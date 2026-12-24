package com.pureboard.ime.ui.keyboard

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import com.pureboard.ime.ui.theme.LocalKeyboardPalette
import kotlinx.coroutines.delay
import kotlin.math.abs

/**
 * Gboard 像素级手势键帽：
 * - 支持有边框实体键帽（带 1dp Gboard 立体底边阴影）与壁纸无边框悬浮透明模式；
 * - 按下即刻弹出圆润放大预览气泡；
 * - 支持上滑或长按触发副符号。
 */
@Composable
fun GestureKey(
    primary: String,
    secondary: String? = null,
    showSecondaryHint: Boolean = false,
    modifier: Modifier = Modifier,
    keyHeightDp: Int = 46,
    fontSizeSp: Int = 21,
    hapticEnabled: Boolean = true,
    popupEnabled: Boolean = true,
    onPrimaryTap: (String) -> Unit,
    onSecondaryFlick: (String) -> Unit,
) {
    val palette = LocalKeyboardPalette.current
    val haptic = LocalHapticFeedback.current
    val density = LocalDensity.current

    var isPressed by remember { mutableStateOf(false) }
    var selectSecondary by remember { mutableStateOf(false) }
    var pressEpoch by remember { mutableIntStateOf(0) }
    var keyHeightPx by remember { mutableIntStateOf(with(density) { keyHeightDp.dp.roundToPx() }) }
    val flickThresholdPx = remember(density) { with(density) { 26.dp.toPx() } }

    LaunchedEffect(isPressed, pressEpoch, secondary) {
        if (isPressed && !secondary.isNullOrEmpty()) {
            delay(420L)
            if (isPressed) {
                selectSecondary = true
                if (hapticEnabled) {
                    haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                }
            }
        }
    }

    val shape = RoundedCornerShape(7.dp)
    val bgColor = if (isPressed) palette.keyPressed else palette.keySurface
    val shadowMod = if (!palette.borderlessMode && !isPressed && palette.keySurface != Color.Transparent) {
        Modifier.shadow(elevation = 1.dp, shape = shape, clip = false)
    } else {
        Modifier
    }
    val textShadow = if (palette.textShadow) {
        Shadow(color = Color.Black.copy(alpha = 0.7f), offset = Offset(0f, 1.5f), blurRadius = 5f)
    } else {
        null
    }

    Box(
        modifier = modifier
            .height(keyHeightDp.dp)
            .then(shadowMod)
            .clip(shape)
            .background(bgColor)
            .onSizeChanged { keyHeightPx = it.height }
            .pointerInput(primary, secondary, hapticEnabled) {
                awaitPointerEventScope {
                    while (true) {
                        val downEvent = awaitPointerEvent(PointerEventPass.Initial)
                        val down = downEvent.changes.firstOrNull { it.pressed } ?: continue
                        val pointerId = down.id
                        val startY = down.position.y
                        isPressed = true
                        selectSecondary = false
                        pressEpoch++
                        if (hapticEnabled) {
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        }
                        down.consume()

                        var releasedNormally = false
                        while (true) {
                            val ev = awaitPointerEvent(PointerEventPass.Initial)
                            val change = ev.changes.firstOrNull { it.id == pointerId } ?: break
                            if (!change.pressed) {
                                releasedNormally = true
                                change.consume()
                                break
                            }
                            val dy = change.position.y - startY
                            if (!secondary.isNullOrEmpty() && dy < -flickThresholdPx) {
                                if (!selectSecondary && hapticEnabled) {
                                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                }
                                selectSecondary = true
                            }
                            change.consume()
                        }

                        val secToFire = if (selectSecondary && !secondary.isNullOrEmpty()) secondary else null
                        isPressed = false
                        selectSecondary = false
                        if (releasedNormally) {
                            if (secToFire != null) {
                                onSecondaryFlick(secToFire)
                            } else {
                                onPrimaryTap(primary)
                            }
                        }
                    }
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        if (showSecondaryHint && !secondary.isNullOrEmpty()) {
            Text(
                text = secondary,
                color = palette.keyHintLabel,
                fontSize = 10.sp,
                fontWeight = FontWeight.Medium,
                style = TextStyle(shadow = textShadow),
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .padding(top = 2.dp, end = 4.dp),
            )
        }
        Text(
            text = primary,
            color = palette.keyLabel,
            fontSize = fontSizeSp.sp,
            fontWeight = FontWeight.Normal,
            style = TextStyle(shadow = textShadow),
        )

        if (isPressed && popupEnabled) {
            val previewText = if (selectSecondary && !secondary.isNullOrEmpty()) secondary else primary
            Popup(
                alignment = Alignment.TopCenter,
                offset = IntOffset(0, -keyHeightPx - 14),
                properties = PopupProperties(focusable = false, clippingEnabled = false),
            ) {
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = if (selectSecondary) palette.accentKeySurface else palette.popupBackground,
                    shadowElevation = 8.dp,
                ) {
                    Box(
                        modifier = Modifier.padding(horizontal = 18.dp, vertical = 9.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = previewText,
                            color = if (selectSecondary) palette.onAccentKey else palette.keyLabel,
                            fontSize = 25.sp,
                            fontWeight = FontWeight.Medium,
                        )
                    }
                }
            }
        }
    }
}

/**
 * 极简功能键帽：支持纯矢量图标或文字、胶囊圆角、无边框/有边框自动适配。
 */
@Composable
fun FunctionKey(
    label: String? = null,
    icon: ImageVector? = null,
    contentDescription: String = "",
    modifier: Modifier = Modifier,
    keyHeightDp: Int = 46,
    shape: Shape = RoundedCornerShape(8.dp),
    pillStyle: Boolean = false,
    accent: Boolean = false,
    hapticEnabled: Boolean = true,
    onClick: () -> Unit,
) {
    val palette = LocalKeyboardPalette.current
    val haptic = LocalHapticFeedback.current
    val bg = when {
        accent -> palette.accentKeySurface
        pillStyle && palette.isImageOrGradientBg -> palette.pillSurface
        pillStyle -> palette.functionKeySurface
        else -> palette.functionKeySurface
    }
    val fg = if (accent) palette.onAccentKey else palette.keyLabel
    val textShadow = if (palette.textShadow && !accent) {
        Shadow(color = Color.Black.copy(alpha = 0.65f), offset = Offset(0f, 1.5f), blurRadius = 4f)
    } else {
        null
    }

    Box(
        modifier = modifier
            .height(keyHeightDp.dp)
            .clip(shape)
            .background(bg)
            .clickable {
                if (hapticEnabled) {
                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                }
                onClick()
            },
        contentAlignment = Alignment.Center,
    ) {
        if (icon != null) {
            Icon(
                imageVector = icon,
                contentDescription = contentDescription,
                tint = fg,
                modifier = Modifier.size(22.dp),
            )
        } else if (!label.isNullOrEmpty()) {
            Text(
                text = label,
                color = fg,
                fontSize = 15.sp,
                fontWeight = FontWeight.Medium,
                style = TextStyle(shadow = textShadow),
            )
        }
    }
}

/**
 * Gboard 圆角胶囊空格轨迹球：点击上屏/空格，水平滑动移动光标，长按切换系统输入法。
 */
@Composable
fun SpaceTrackpadKey(
    label: String,
    modifier: Modifier = Modifier,
    keyHeightDp: Int = 44,
    hapticEnabled: Boolean = true,
    onTap: () -> Unit,
    onDragDelta: (Float) -> Int,
    onDragEnd: () -> Unit,
    onLongPressSwitchIme: () -> Unit,
) {
    val palette = LocalKeyboardPalette.current
    val haptic = LocalHapticFeedback.current
    var pressed by remember { mutableStateOf(false) }
    var dragged by remember { mutableStateOf(false) }
    var longPressed by remember { mutableStateOf(false) }
    var epoch by remember { mutableIntStateOf(0) }

    LaunchedEffect(pressed, epoch) {
        if (pressed) {
            delay(500L)
            if (pressed && !dragged) {
                longPressed = true
                if (hapticEnabled) {
                    haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                }
                onLongPressSwitchIme()
            }
        }
    }

    val textShadow = if (palette.textShadow) {
        Shadow(color = Color.Black.copy(alpha = 0.6f), offset = Offset(0f, 1f), blurRadius = 3f)
    } else {
        null
    }
    val shape = RoundedCornerShape(50)
    val shadowMod = if (!palette.borderlessMode && !pressed) {
        Modifier.shadow(1.dp, shape, clip = false)
    } else {
        Modifier
    }

    Box(
        modifier = modifier
            .height(keyHeightDp.dp)
            .then(shadowMod)
            .clip(shape)
            .background(if (pressed) palette.keyPressed else palette.pillSurface)
            .pointerInput(hapticEnabled) {
                awaitPointerEventScope {
                    while (true) {
                        val downEv = awaitPointerEvent(PointerEventPass.Initial)
                        val down = downEv.changes.firstOrNull { it.pressed } ?: continue
                        val pid = down.id
                        val startX = down.position.x
                        var lastX = startX
                        pressed = true
                        dragged = false
                        longPressed = false
                        epoch++
                        down.consume()

                        while (true) {
                            val ev = awaitPointerEvent(PointerEventPass.Initial)
                            val ch = ev.changes.firstOrNull { it.id == pid } ?: break
                            if (!ch.pressed) {
                                ch.consume()
                                break
                            }
                            val curX = ch.position.x
                            val dx = curX - lastX
                            lastX = curX
                            if (abs(curX - startX) > 12f) {
                                dragged = true
                            }
                            if (dragged && abs(dx) > 0.5f) {
                                val moved = onDragDelta(dx)
                                if (moved != 0 && hapticEnabled) {
                                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                }
                            }
                            ch.consume()
                        }

                        val shouldTap = !dragged && !longPressed
                        pressed = false
                        dragged = false
                        onDragEnd()
                        if (shouldTap) {
                            if (hapticEnabled) {
                                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            }
                            onTap()
                        }
                    }
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            color = if (palette.isImageOrGradientBg) palette.keyLabel else palette.keyHintLabel,
            fontSize = 13.sp,
            fontWeight = FontWeight.Medium,
            style = TextStyle(shadow = textShadow),
        )
    }
}

/**
 * Gboard 五边形退格快删手势键：单按删单码，长按连删，左滑一键清拼音/整词快删。
 */
@Composable
fun BackspaceSwipeKey(
    modifier: Modifier = Modifier,
    keyHeightDp: Int = 46,
    hapticEnabled: Boolean = true,
    onTap: () -> Unit,
    onSwipeLeft: (Float) -> Boolean,
    onGestureEnd: () -> Unit,
) {
    val palette = LocalKeyboardPalette.current
    val haptic = LocalHapticFeedback.current
    var pressed by remember { mutableStateOf(false) }
    var usedSwipe by remember { mutableStateOf(false) }
    var repeatEpoch by remember { mutableIntStateOf(0) }

    LaunchedEffect(pressed, repeatEpoch) {
        if (pressed) {
            delay(380L)
            while (pressed && !usedSwipe) {
                if (hapticEnabled) {
                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                }
                onTap()
                delay(55L)
            }
        }
    }

    Box(
        modifier = modifier
            .height(keyHeightDp.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(if (pressed) palette.keyPressed else palette.functionKeySurface)
            .pointerInput(hapticEnabled) {
                awaitPointerEventScope {
                    while (true) {
                        val downEv = awaitPointerEvent(PointerEventPass.Initial)
                        val down = downEv.changes.firstOrNull { it.pressed } ?: continue
                        val pid = down.id
                        val startX = down.position.x
                        var lastX = startX
                        pressed = true
                        usedSwipe = false
                        repeatEpoch++
                        if (hapticEnabled) {
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        }
                        down.consume()

                        var releasedNormally = false
                        while (true) {
                            val ev = awaitPointerEvent(PointerEventPass.Initial)
                            val ch = ev.changes.firstOrNull { it.id == pid } ?: break
                            if (!ch.pressed) {
                                releasedNormally = true
                                ch.consume()
                                break
                            }
                            val curX = ch.position.x
                            val dx = curX - lastX
                            lastX = curX
                            if (curX - startX < -16f && dx < 0f) {
                                usedSwipe = true
                                if (onSwipeLeft(dx) && hapticEnabled) {
                                    haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                }
                            }
                            ch.consume()
                        }

                        val tapNow = releasedNormally && !usedSwipe
                        pressed = false
                        usedSwipe = false
                        onGestureEnd()
                        if (tapNow) {
                            onTap()
                        }
                    }
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = KeyboardIcons.Backspace,
            contentDescription = "退格",
            tint = palette.keyLabel,
            modifier = Modifier.size(22.dp),
        )
    }
}
