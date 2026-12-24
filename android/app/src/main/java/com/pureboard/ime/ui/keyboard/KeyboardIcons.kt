package com.pureboard.ime.ui.keyboard

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.path
import androidx.compose.ui.unit.dp

/**
 * PureBoard 原生矢量图标集（1:1 复刻 Gboard Material 线框与填充视觉，零 Emoji 字符）。
 */
object KeyboardIcons {

    private fun icon(name: String, block: ImageVector.Builder.() -> Unit): ImageVector {
        return ImageVector.Builder(
            name = name,
            defaultWidth = 24.dp,
            defaultHeight = 24.dp,
            viewportWidth = 24f,
            viewportHeight = 24f,
        ).apply(block).build()
    }

    /** 顶栏左侧：四圆角方块网格菜单（对应图 2 左上角图标）。 */
    val GridMenu: ImageVector by lazy {
        icon("GridMenu") {
            val fill = SolidColor(Color.Black)
            path(fill = fill) {
                moveTo(4f, 4f); lineTo(10f, 4f); lineTo(10f, 10f); lineTo(4f, 10f); close()
                moveTo(14f, 4f); lineTo(20f, 4f); lineTo(20f, 10f); lineTo(14f, 10f); close()
                moveTo(4f, 14f); lineTo(10f, 14f); lineTo(10f, 20f); lineTo(4f, 20f); close()
                moveTo(14f, 14f); lineTo(20f, 14f); lineTo(20f, 20f); lineTo(14f, 20f); close()
            }
        }
    }

    /** 调色板图标（点击一键进入背景/主题定制）。 */
    val Palette: ImageVector by lazy {
        icon("Palette") {
            path(
                fill = SolidColor(Color.Black),
            ) {
                moveTo(12f, 3f)
                curveTo(7.03f, 3f, 3f, 6.81f, 3f, 11.5f)
                curveTo(3f, 15.6f, 6.2f, 18.5f, 9.8f, 18.5f)
                lineTo(11.3f, 18.5f)
                curveTo(12.2f, 18.5f, 12.8f, 19.2f, 12.6f, 20.1f)
                curveTo(12.5f, 20.6f, 12.9f, 21f, 13.5f, 21f)
                curveTo(17.9f, 21f, 21f, 17.1f, 21f, 12.2f)
                curveTo(21f, 7.1f, 17.0f, 3f, 12f, 3f)
                close()
                // 四个调色孔负空间（实际在圆盘内做轮廓感：这里改用空心环或点缀，利用 EvenOdd 更美观）
            }
        }
    }

    /** 调色板（带清晰画板孔洞，EvenOdd 镂空）。 */
    val PaletteClean: ImageVector by lazy {
        ImageVector.Builder(
            name = "PaletteClean",
            defaultWidth = 24.dp,
            defaultHeight = 24.dp,
            viewportWidth = 24f,
            viewportHeight = 24f,
        ).apply {
            path(
                fill = SolidColor(Color.Black),
                pathFillType = androidx.compose.ui.graphics.PathFillType.EvenOdd,
            ) {
                moveTo(12f, 3f)
                curveTo(6.95f, 3f, 3f, 6.85f, 3f, 11.6f)
                curveTo(3f, 15.55f, 6.0f, 18.3f, 9.4f, 18.3f)
                lineTo(11.2f, 18.3f)
                curveTo(12.1f, 18.3f, 12.6f, 19.0f, 12.45f, 19.8f)
                curveTo(12.35f, 20.4f, 12.8f, 21f, 13.5f, 21f)
                curveTo(17.85f, 21f, 21f, 17.0f, 21f, 12.1f)
                curveTo(21f, 7.0f, 16.95f, 3f, 12f, 3f)
                close()
                // 3 个镂空小圆孔
                moveTo(7.5f, 11.5f); curveTo(6.67f, 11.5f, 6f, 10.83f, 6f, 10f); curveTo(6f, 9.17f, 6.67f, 8.5f, 7.5f, 8.5f); curveTo(8.33f, 8.5f, 9f, 9.17f, 9f, 10f); curveTo(9f, 10.83f, 8.33f, 11.5f, 7.5f, 11.5f); close()
                moveTo(11f, 7.8f); curveTo(10.17f, 7.8f, 9.5f, 7.13f, 9.5f, 6.3f); curveTo(9.5f, 5.47f, 10.17f, 4.8f, 11f, 4.8f); curveTo(11.83f, 4.8f, 12.5f, 5.47f, 12.5f, 6.3f); curveTo(12.5f, 7.13f, 11.83f, 7.8f, 11f, 7.8f); close()
                moveTo(15.5f, 9.8f); curveTo(14.67f, 9.8f, 14f, 9.13f, 14f, 8.3f); curveTo(14f, 7.47f, 14.67f, 6.8f, 15.5f, 6.8f); curveTo(16.33f, 6.8f, 17f, 7.47f, 17f, 8.3f); curveTo(17f, 9.13f, 16.33f, 9.8f, 15.5f, 9.8f); close()
            }
        }.build()
    }

    /** 剪贴板线框图标。 */
    val Clipboard: ImageVector by lazy {
        icon("Clipboard") {
            path(
                stroke = SolidColor(Color.Black),
                strokeLineWidth = 1.9f,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            ) {
                moveTo(9f, 4.5f)
                lineTo(6.5f, 4.5f)
                curveTo(5.67f, 4.5f, 5f, 5.17f, 5f, 6f)
                lineTo(5f, 19.5f)
                curveTo(5f, 20.33f, 5.67f, 21f, 6.5f, 21f)
                lineTo(17.5f, 21f)
                curveTo(18.33f, 21f, 19f, 20.33f, 19f, 19.5f)
                lineTo(19f, 6f)
                curveTo(19f, 5.17f, 18.33f, 4.5f, 17.5f, 4.5f)
                lineTo(15f, 4.5f)
            }
            path(
                stroke = SolidColor(Color.Black),
                strokeLineWidth = 1.9f,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            ) {
                moveTo(9.5f, 3f); lineTo(14.5f, 3f); lineTo(14.5f, 6f); lineTo(9.5f, 6f); close()
                moveTo(8.5f, 11f); lineTo(15.5f, 11f)
                moveTo(8.5f, 15f); lineTo(13.5f, 15f)
            }
        }
    }

    /** 齿轮设置图标。 */
    val SettingsGear: ImageVector by lazy {
        icon("SettingsGear") {
            path(
                stroke = SolidColor(Color.Black),
                strokeLineWidth = 1.85f,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            ) {
                // 内圆
                moveTo(15f, 12f)
                curveTo(15f, 13.66f, 13.66f, 15f, 12f, 15f)
                curveTo(10.34f, 15f, 9f, 13.66f, 9f, 12f)
                curveTo(9f, 10.34f, 10.34f, 9f, 12f, 9f)
                curveTo(13.66f, 9f, 15f, 10.34f, 15f, 12f)
                close()
                // 外齿廓
                moveTo(19.4f, 15f)
                lineTo(20.6f, 16f)
                lineTo(19f, 18.8f)
                lineTo(17.5f, 18.2f)
                lineTo(16.2f, 19.1f)
                lineTo(15.9f, 20.6f)
                lineTo(12.6f, 20.6f)
                lineTo(12.3f, 19.1f)
                lineTo(10.8f, 18.5f)
                lineTo(9.4f, 19.2f)
                lineTo(6.8f, 17.7f)
                lineTo(7.4f, 16.2f)
                lineTo(6.4f, 14.9f)
                lineTo(4.9f, 14.6f)
                lineTo(4.9f, 11.4f)
                lineTo(6.4f, 11.1f)
                lineTo(7.4f, 9.7f)
                lineTo(6.8f, 8.2f)
                lineTo(9.4f, 6.7f)
                lineTo(10.8f, 7.5f)
                lineTo(12.3f, 6.9f)
                lineTo(12.6f, 5.4f)
                lineTo(15.9f, 5.4f)
                lineTo(16.2f, 6.9f)
                lineTo(17.5f, 7.8f)
                lineTo(19f, 7.2f)
                lineTo(20.6f, 10f)
                lineTo(19.4f, 11f)
                close()
            }
        }
    }

    /** Shift 空心上箭头（对齐图 2 左侧 Shift）。 */
    val ShiftOutline: ImageVector by lazy {
        icon("ShiftOutline") {
            path(
                stroke = SolidColor(Color.Black),
                strokeLineWidth = 1.95f,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            ) {
                moveTo(12f, 4.2f)
                lineTo(4.5f, 12.2f)
                lineTo(9.2f, 12.2f)
                lineTo(9.2f, 19.5f)
                lineTo(14.8f, 19.5f)
                lineTo(14.8f, 12.2f)
                lineTo(19.5f, 12.2f)
                close()
            }
        }
    }

    /** Shift 实心上箭头（单次大写激活态）。 */
    val ShiftFilled: ImageVector by lazy {
        icon("ShiftFilled") {
            path(fill = SolidColor(Color.Black)) {
                moveTo(12f, 4.2f)
                lineTo(4.5f, 12.2f)
                lineTo(9.2f, 12.2f)
                lineTo(9.2f, 19.5f)
                lineTo(14.8f, 19.5f)
                lineTo(14.8f, 12.2f)
                lineTo(19.5f, 12.2f)
                close()
            }
        }
    }

    /** Shift 大写锁定态（带下横线）。 */
    val ShiftCapsLock: ImageVector by lazy {
        icon("ShiftCapsLock") {
            path(fill = SolidColor(Color.Black)) {
                moveTo(12f, 3.5f)
                lineTo(4.5f, 11.2f)
                lineTo(9.2f, 11.2f)
                lineTo(9.2f, 16.8f)
                lineTo(14.8f, 16.8f)
                lineTo(14.8f, 11.2f)
                lineTo(19.5f, 11.2f)
                close()
                moveTo(7.5f, 19f)
                lineTo(16.5f, 19f)
                lineTo(16.5f, 21f)
                lineTo(7.5f, 21f)
                close()
            }
        }
    }

    /** 退格键五边形带 × 图标（对齐图 2 右侧退格键）。 */
    val Backspace: ImageVector by lazy {
        icon("Backspace") {
            path(
                stroke = SolidColor(Color.Black),
                strokeLineWidth = 1.9f,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            ) {
                moveTo(8.5f, 5.5f)
                lineTo(20f, 5.5f)
                curveTo(20.83f, 5.5f, 21.5f, 6.17f, 21.5f, 7f)
                lineTo(21.5f, 17f)
                curveTo(21.5f, 17.83f, 20.83f, 18.5f, 20f, 18.5f)
                lineTo(8.5f, 18.5f)
                lineTo(3.2f, 12f)
                close()
                moveTo(11.8f, 9.5f); lineTo(16.8f, 14.5f)
                moveTo(16.8f, 9.5f); lineTo(11.8f, 14.5f)
            }
        }
    }

    /** 回车键左折弯箭头（对齐图 2 蓝色胶囊回车键）。 */
    val EnterReturn: ImageVector by lazy {
        icon("EnterReturn") {
            path(
                stroke = SolidColor(Color.Black),
                strokeLineWidth = 2.15f,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            ) {
                moveTo(19f, 7f)
                lineTo(19f, 13.5f)
                lineTo(5.8f, 13.5f)
                moveTo(9.8f, 9.5f)
                lineTo(5.5f, 13.5f)
                lineTo(9.8f, 17.5f)
            }
        }
    }

    /** 完成对勾图标。 */
    val CheckDone: ImageVector by lazy {
        icon("CheckDone") {
            path(
                stroke = SolidColor(Color.Black),
                strokeLineWidth = 2.25f,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            ) {
                moveTo(5.5f, 12.5f)
                lineTo(10f, 17f)
                lineTo(19f, 7.5f)
            }
        }
    }

    /** 搜索放大镜图标。 */
    val SearchLens: ImageVector by lazy {
        icon("SearchLens") {
            path(
                stroke = SolidColor(Color.Black),
                strokeLineWidth = 2.1f,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            ) {
                moveTo(15.5f, 10.5f)
                curveTo(15.5f, 13.26f, 13.26f, 15.5f, 10.5f, 15.5f)
                curveTo(7.74f, 15.5f, 5.5f, 13.26f, 5.5f, 10.5f)
                curveTo(5.5f, 7.74f, 7.74f, 5.5f, 10.5f, 5.5f)
                curveTo(13.26f, 5.5f, 15.5f, 7.74f, 15.5f, 10.5f)
                close()
                moveTo(14.5f, 14.5f)
                lineTo(19.5f, 19.5f)
            }
        }
    }

    /** 发送纸飞机图标。 */
    val SendPlane: ImageVector by lazy {
        icon("SendPlane") {
            path(fill = SolidColor(Color.Black)) {
                moveTo(3.5f, 20f)
                lineTo(21f, 12f)
                lineTo(3.5f, 4f)
                lineTo(3.5f, 10.2f)
                lineTo(14.5f, 12f)
                lineTo(3.5f, 13.8f)
                close()
            }
        }
    }

    /** 前往/下一项右箭头图标。 */
    val ArrowForward: ImageVector by lazy {
        icon("ArrowForward") {
            path(
                stroke = SolidColor(Color.Black),
                strokeLineWidth = 2.15f,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            ) {
                moveTo(5f, 12f); lineTo(19f, 12f)
                moveTo(13.5f, 6.5f); lineTo(19f, 12f); lineTo(13.5f, 17.5f)
            }
        }
    }

    /** 地球仪图标（中/英快捷切换）。 */
    val Globe: ImageVector by lazy {
        icon("Globe") {
            path(
                stroke = SolidColor(Color.Black),
                strokeLineWidth = 1.75f,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            ) {
                moveTo(12f, 3f)
                curveTo(16.97f, 3f, 21f, 7.03f, 21f, 12f)
                curveTo(21f, 16.97f, 16.97f, 21f, 12f, 21f)
                curveTo(7.03f, 21f, 3f, 16.97f, 3f, 12f)
                curveTo(3f, 7.03f, 7.03f, 3f, 12f, 3f)
                close()
                moveTo(3.5f, 12f); lineTo(20.5f, 12f)
                moveTo(12f, 3f); curveTo(14.8f, 6.2f, 14.8f, 17.8f, 12f, 21f)
                moveTo(12f, 3f); curveTo(9.2f, 6.2f, 9.2f, 17.8f, 12f, 21f)
            }
        }
    }

    /** 展开与收起折线。 */
    val ChevronDown: ImageVector by lazy {
        icon("ChevronDown") {
            path(
                stroke = SolidColor(Color.Black),
                strokeLineWidth = 2.0f,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            ) {
                moveTo(6.5f, 9.5f); lineTo(12f, 15f); lineTo(17.5f, 9.5f)
            }
        }
    }

    val ChevronUp: ImageVector by lazy {
        icon("ChevronUp") {
            path(
                stroke = SolidColor(Color.Black),
                strokeLineWidth = 2.0f,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            ) {
                moveTo(6.5f, 15f); lineTo(12f, 9.5f); lineTo(17.5f, 15f)
            }
        }
    }
}
