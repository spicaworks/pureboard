package com.pureboard.ime.ui.theme

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import com.pureboard.ime.sync.ThemePreset

/**
 * Gboard 像素级审美色彩令牌（支持纯白/极夜黑/星空渐变/自定义壁纸无边框模式与动态莫奈）。
 */
@Immutable
data class KeyboardPalette(
    val boardBackground: Color,
    val backgroundBrush: Brush?,
    val isImageOrGradientBg: Boolean,
    val borderlessMode: Boolean,
    val scrimAlpha: Float,
    val textShadow: Boolean,
    val keySurface: Color,
    val keyPressed: Color,
    val keyShadowColor: Color,
    val functionKeySurface: Color,
    val pillSurface: Color,
    val accentKeySurface: Color,
    val onAccentKey: Color,
    val keyLabel: Color,
    val keyHintLabel: Color,
    val stripChipBackground: Color,
    val divider: Color,
    val popupBackground: Color,
)

val LocalKeyboardPalette = staticCompositionLocalOf {
    KeyboardPalette(
        boardBackground = Color(0xFF151618),
        backgroundBrush = null,
        isImageOrGradientBg = false,
        borderlessMode = false,
        scrimAlpha = 0f,
        textShadow = false,
        keySurface = Color(0xFF2B2D31),
        keyPressed = Color(0xFF3E4148),
        keyShadowColor = Color(0x55000000),
        functionKeySurface = Color(0xFF202226),
        pillSurface = Color(0xFF2B2D31),
        accentKeySurface = Color(0xFF6EA8FE),
        onAccentKey = Color(0xFFFFFFFF),
        keyLabel = Color(0xFFF1F3F4),
        keyHintLabel = Color(0xFF9AA0A6),
        stripChipBackground = Color(0xFF282A2E),
        divider = Color(0xFF2A2C30),
        popupBackground = Color(0xFF3C4047),
    )
}

private fun derivePalette(
    preset: ThemePreset,
    keyBorders: Boolean,
    scrimAlpha: Float,
    hasCustomImage: Boolean,
    scheme: ColorScheme,
    systemDark: Boolean,
): KeyboardPalette {
    // 若选了自定义壁纸但图不存在，回退到星空渐变
    val effectivePreset = if (preset == ThemePreset.CUSTOM_IMAGE && !hasCustomImage) {
        ThemePreset.TWILIGHT_GRADIENT
    } else {
        preset
    }

    return when (effectivePreset) {
        ThemePreset.CUSTOM_IMAGE, ThemePreset.TWILIGHT_GRADIENT -> {
            val isImage = effectivePreset == ThemePreset.CUSTOM_IMAGE
            val brush = if (!isImage) {
                Brush.verticalGradient(
                    colors = listOf(
                        Color(0xFF1A2238),
                        Color(0xFF253256),
                        Color(0xFF192033),
                    ),
                )
            } else {
                null
            }
            val borderless = !keyBorders
            KeyboardPalette(
                boardBackground = Color(0xFF141824),
                backgroundBrush = brush,
                isImageOrGradientBg = true,
                borderlessMode = borderless,
                scrimAlpha = if (isImage) scrimAlpha else 0.12f,
                textShadow = true,
                keySurface = if (borderless) Color.Transparent else Color.White.copy(alpha = 0.14f),
                keyPressed = Color.White.copy(alpha = 0.22f),
                keyShadowColor = Color.Transparent,
                functionKeySurface = if (borderless) Color.Transparent else Color.White.copy(alpha = 0.10f),
                pillSurface = Color.White.copy(alpha = 0.22f),
                accentKeySurface = Color(0xFF6EA8FE),
                onAccentKey = Color(0xFFFFFFFF),
                keyLabel = Color(0xFFFFFFFF),
                keyHintLabel = Color(0xFFE0E5EC),
                stripChipBackground = Color.White.copy(alpha = 0.20f),
                divider = Color.White.copy(alpha = 0.10f),
                popupBackground = Color(0xFF2A2E39),
            )
        }

        ThemePreset.PURE_DARK -> {
            val borderless = !keyBorders
            KeyboardPalette(
                boardBackground = Color(0xFF151618),
                backgroundBrush = null,
                isImageOrGradientBg = false,
                borderlessMode = borderless,
                scrimAlpha = 0f,
                textShadow = false,
                keySurface = if (borderless) Color.Transparent else Color(0xFF2B2D31),
                keyPressed = Color(0xFF3F4248),
                keyShadowColor = Color(0x66000000),
                functionKeySurface = if (borderless) Color.Transparent else Color(0xFF202226),
                pillSurface = Color(0xFF2B2D31),
                accentKeySurface = Color(0xFF6EA8FE),
                onAccentKey = Color(0xFF0A1E3D),
                keyLabel = Color(0xFFF1F3F4),
                keyHintLabel = Color(0xFF9AA0A6),
                stripChipBackground = Color(0xFF26282C),
                divider = Color(0xFF24262A),
                popupBackground = Color(0xFF3B3E45),
            )
        }

        ThemePreset.PURE_LIGHT -> {
            // 默认亮色自动兼容夜间系统（夜间切极夜黑防刺眼，日间用纯净 Pixel 灰白）
            if (systemDark) {
                return derivePalette(
                    ThemePreset.PURE_DARK,
                    keyBorders,
                    scrimAlpha,
                    hasCustomImage,
                    scheme,
                    true,
                )
            }
            val borderless = !keyBorders
            KeyboardPalette(
                boardBackground = Color(0xFFEFF1F5),
                backgroundBrush = null,
                isImageOrGradientBg = false,
                borderlessMode = borderless,
                scrimAlpha = 0f,
                textShadow = false,
                keySurface = if (borderless) Color.Transparent else Color(0xFFFFFFFF),
                keyPressed = Color(0xFFDDE3EC),
                keyShadowColor = Color(0x24000000),
                functionKeySurface = if (borderless) Color.Transparent else Color(0xFFDCE2EC),
                pillSurface = Color(0xFFFFFFFF),
                accentKeySurface = Color(0xFF4285F4),
                onAccentKey = Color(0xFFFFFFFF),
                keyLabel = Color(0xFF1F1F1F),
                keyHintLabel = Color(0xFF5F6368),
                stripChipBackground = Color(0xFFE0E5EE),
                divider = Color(0xFFD8DEE8),
                popupBackground = Color(0xFFFFFFFF),
            )
        }

        ThemePreset.DYNAMIC -> {
            val borderless = !keyBorders
            if (systemDark) {
                KeyboardPalette(
                    boardBackground = scheme.surfaceContainerLowest.takeIf { it != Color.Unspecified } ?: Color(0xFF16181C),
                    backgroundBrush = null,
                    isImageOrGradientBg = false,
                    borderlessMode = borderless,
                    scrimAlpha = 0f,
                    textShadow = false,
                    keySurface = if (borderless) Color.Transparent else (scheme.surfaceContainerHigh.takeIf { it != Color.Unspecified } ?: Color(0xFF2C2F35)),
                    keyPressed = scheme.surfaceContainerHighest.takeIf { it != Color.Unspecified } ?: Color(0xFF41454D),
                    keyShadowColor = Color(0x55000000),
                    functionKeySurface = if (borderless) Color.Transparent else (scheme.surfaceContainer.takeIf { it != Color.Unspecified } ?: Color(0xFF212429)),
                    pillSurface = scheme.surfaceContainerHigh.takeIf { it != Color.Unspecified } ?: Color(0xFF2C2F35),
                    accentKeySurface = scheme.primary,
                    onAccentKey = scheme.onPrimary,
                    keyLabel = scheme.onSurface,
                    keyHintLabel = scheme.onSurfaceVariant.copy(alpha = 0.8f),
                    stripChipBackground = scheme.secondaryContainer.copy(alpha = 0.8f),
                    divider = scheme.outlineVariant.copy(alpha = 0.35f),
                    popupBackground = scheme.surfaceContainerHighest.takeIf { it != Color.Unspecified } ?: Color(0xFF3E424A),
                )
            } else {
                KeyboardPalette(
                    boardBackground = Color(0xFFEDEFF4),
                    backgroundBrush = null,
                    isImageOrGradientBg = false,
                    borderlessMode = borderless,
                    scrimAlpha = 0f,
                    textShadow = false,
                    keySurface = if (borderless) Color.Transparent else Color(0xFFFFFFFF),
                    keyPressed = scheme.secondaryContainer,
                    keyShadowColor = Color(0x22000000),
                    functionKeySurface = if (borderless) Color.Transparent else Color(0xFFD9E0EB),
                    pillSurface = Color(0xFFFFFFFF),
                    accentKeySurface = scheme.primary,
                    onAccentKey = scheme.onPrimary,
                    keyLabel = Color(0xFF1F1F1F),
                    keyHintLabel = Color(0xFF5F6368),
                    stripChipBackground = scheme.secondaryContainer,
                    divider = scheme.outlineVariant.copy(alpha = 0.4f),
                    popupBackground = Color(0xFFFFFFFF),
                )
            }
        }
    }
}

@Composable
fun PureBoardTheme(
    themePreset: ThemePreset = ThemePreset.PURE_LIGHT,
    keyBorders: Boolean = true,
    bgScrimAlpha: Float = 0.42f,
    hasCustomImage: Boolean = false,
    darkTheme: Boolean = isSystemInDarkTheme(),
    content: @Composable () -> Unit,
) {
    val context = LocalContext.current
    val colorScheme = when {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.S -> {
            if (darkTheme) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
        }
        darkTheme -> darkColorScheme(
            primary = Color(0xFF8AB4F8),
            onPrimary = Color(0xFF062E6F),
            primaryContainer = Color(0xFF0842A0),
            onPrimaryContainer = Color(0xFFD3E3FD),
            secondaryContainer = Color(0xFF2B313B),
            onSecondaryContainer = Color(0xFFE3E3E3),
        )
        else -> lightColorScheme(
            primary = Color(0xFF4285F4),
            onPrimary = Color(0xFFFFFFFF),
            primaryContainer = Color(0xFFD3E3FD),
            onPrimaryContainer = Color(0xFF041E49),
            secondaryContainer = Color(0xFFDFE6F2),
            onSecondaryContainer = Color(0xFF1F1F1F),
        )
    }

    val palette = derivePalette(
        preset = themePreset,
        keyBorders = keyBorders,
        scrimAlpha = bgScrimAlpha,
        hasCustomImage = hasCustomImage,
        scheme = colorScheme,
        systemDark = darkTheme,
    )
    MaterialTheme(colorScheme = colorScheme) {
        CompositionLocalProvider(LocalKeyboardPalette provides palette, content = content)
    }
}
