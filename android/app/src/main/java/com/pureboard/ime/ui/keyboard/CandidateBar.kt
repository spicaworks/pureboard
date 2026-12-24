package com.pureboard.ime.ui.keyboard

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.pureboard.ime.core.CandidateItemDto
import com.pureboard.ime.core.ImeUiState
import com.pureboard.ime.core.KeyboardMode
import com.pureboard.ime.ui.theme.LocalKeyboardPalette
import java.util.Locale

/**
 * 1:1 对齐 Gboard 的顶部功能条与候选词栏：
 * - 空闲态：居中匀称分布 5 枚圆润单色矢量图标按钮；
 * - 组词收起态：左侧若有分步已选前缀展示提示胶囊，右侧横排高清候选词 + 展开箭头；
 * - 组词展开态：不重复渲染候选词，左侧显示切分拼音/已选字提示，右侧提供 [全部] / [单字] 筛选胶囊与收起箭头。
 */
@Composable
fun CandidateBar(
    state: ImeUiState,
    onCandidateClick: (CandidateItemDto) -> Unit,
    onToggleExpand: () -> Unit,
    onOpenSingleCharPanel: () -> Unit,
    onSetSingleCharFilter: (Boolean) -> Unit,
    onToggleToolbarOverPrediction: () -> Unit,
    onToggleLanguage: () -> Unit,
    onTriggerSymbolSlash: () -> Unit,
    onOpenClipboard: () -> Unit,
    onOpenThemeSettings: () -> Unit,
    onOpenSettings: () -> Unit,
    onPasteClipPreview: (String) -> Unit,
) {
    val palette = LocalKeyboardPalette.current
    val textShadow = if (palette.textShadow) {
        Shadow(color = Color.Black.copy(alpha = 0.65f), offset = Offset(0f, 1.5f), blurRadius = 4f)
    } else {
        null
    }

    val barModifier = if (palette.isImageOrGradientBg) {
        Modifier
            .fillMaxWidth()
            .height(44.dp)
            .background(
                Brush.verticalGradient(
                    colors = listOf(Color.Black.copy(alpha = 0.34f), Color.Transparent),
                ),
            )
            .padding(horizontal = 8.dp)
    } else {
        Modifier
            .fillMaxWidth()
            .height(44.dp)
            .padding(horizontal = 8.dp)
    }

    Row(
        modifier = barModifier,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (state.composingRaw.isEmpty() && state.selectedSegments.isEmpty()) {
            val clip = state.latestClipPreview
            if (!clip.isNullOrBlank()) {
                StripIconButton(
                    icon = KeyboardIcons.GridMenu,
                    contentDescription = "切换中英文",
                    onClick = onToggleLanguage,
                )
                Spacer(modifier = Modifier.width(6.dp))
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .height(32.dp)
                        .clip(RoundedCornerShape(50))
                        .background(palette.stripChipBackground)
                        .clickable { onPasteClipPreview(clip) }
                        .padding(horizontal = 14.dp),
                    contentAlignment = Alignment.CenterStart,
                ) {
                    Text(
                        text = clip.replace('\n', ' '),
                        color = palette.keyLabel,
                        fontSize = 13.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        style = TextStyle(shadow = textShadow),
                    )
                }
                Spacer(modifier = Modifier.width(6.dp))
                StripIconButton(
                    icon = KeyboardIcons.Clipboard,
                    contentDescription = "剪贴板",
                    onClick = onOpenClipboard,
                )
                Spacer(modifier = Modifier.width(4.dp))
                StripIconButton(
                    icon = KeyboardIcons.PaletteClean,
                    contentDescription = "更换背景主题",
                    onClick = onOpenThemeSettings,
                )
            } else if (state.isNextWordPrediction && state.candidates.isNotEmpty() && !state.showToolbarOverPrediction) {
                // 空输入且输入框光标前有上文：呈现 Gboard 轻量下一词联想横条，左键可切工具栏
                StripIconButton(
                    icon = KeyboardIcons.GridMenu,
                    contentDescription = "切换工具栏",
                    onClick = onToggleToolbarOverPrediction,
                )
                Spacer(modifier = Modifier.width(4.dp))
                Row(
                    modifier = Modifier
                        .weight(1f)
                        .horizontalScroll(rememberScrollState()),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    state.candidates.forEachIndexed { index, item ->
                        Box(
                            modifier = Modifier
                                .height(32.dp)
                                .clip(RoundedCornerShape(10.dp))
                                .background(
                                    if (index == 0) palette.stripChipBackground else Color.Transparent,
                                )
                                .clickable { onCandidateClick(item) }
                                .padding(horizontal = 12.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                text = item.text,
                                color = palette.keyLabel,
                                fontSize = if (index == 0) 16.sp else 15.sp,
                                fontWeight = if (index == 0) FontWeight.Medium else FontWeight.Normal,
                                maxLines = 1,
                                style = TextStyle(shadow = textShadow),
                            )
                        }
                    }
                }
                Spacer(modifier = Modifier.width(4.dp))
                StripIconButton(
                    icon = KeyboardIcons.PaletteClean,
                    contentDescription = "主题与背景",
                    onClick = onOpenThemeSettings,
                )
            } else {
                // 极简 5 图标均匀横排工具栏（若存在预测状态，左键支持切回预测词）
                val hasPred = state.isNextWordPrediction && state.candidates.isNotEmpty()
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    StripIconButton(
                        icon = KeyboardIcons.GridMenu,
                        contentDescription = if (hasPred) "返回下一词联想" else "切换中英文",
                        onClick = if (hasPred) onToggleToolbarOverPrediction else onToggleLanguage,
                    )
                    StripIconButton(
                        icon = KeyboardIcons.PaletteClean,
                        contentDescription = "主题与壁纸背景",
                        onClick = onOpenThemeSettings,
                    )
                    StripIconButton(
                        icon = KeyboardIcons.Clipboard,
                        contentDescription = if (state.mode == KeyboardMode.CLIPBOARD) "返回键盘" else "剪贴板",
                        onClick = onOpenClipboard,
                    )
                    // 物理符号快捷触发 /ψ（矢量质感排版）
                    Box(
                        modifier = Modifier
                            .size(36.dp)
                            .clip(CircleShape)
                            .clickable { onTriggerSymbolSlash() },
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = "/ψ",
                            color = palette.keyLabel,
                            fontSize = 15.sp,
                            fontWeight = FontWeight.Medium,
                            style = TextStyle(shadow = textShadow),
                        )
                    }
                    StripIconButton(
                        icon = KeyboardIcons.SettingsGear,
                        contentDescription = "设置",
                        onClick = onOpenSettings,
                    )
                }
            }
        } else if (state.isCandidatesExpanded) {
            // 展开候选网格态：顶栏专注显示已选字+拼音切分与 [全部/单字] 切换，杜绝重复两排候选词
            val prefixText = state.selectedSegments.joinToString("") { it.text }
            val pinyinHint = state.segmentedPinyin.ifEmpty { state.composingRaw }
            Row(
                modifier = Modifier
                    .weight(1f)
                    .horizontalScroll(rememberScrollState()),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                if (prefixText.isNotEmpty()) {
                    Box(
                        modifier = Modifier
                            .clip(RoundedCornerShape(8.dp))
                            .background(palette.accentKeySurface.copy(alpha = 0.22f))
                            .padding(horizontal = 8.dp, vertical = 4.dp),
                    ) {
                        Text(
                            text = prefixText,
                            color = palette.keyLabel,
                            fontSize = 14.sp,
                            fontWeight = FontWeight.SemiBold,
                            style = TextStyle(shadow = textShadow),
                        )
                    }
                }
                Text(
                    text = pinyinHint,
                    color = palette.keyHintLabel,
                    fontSize = 14.sp,
                    maxLines = 1,
                    style = TextStyle(shadow = textShadow),
                )
            }

            val hasPhrases = state.candidates.any { it.isSymbol || it.text.length >= 2 }
            val hasSingles = state.candidates.any { !it.isSymbol && it.text.length == 1 }
            if (hasPhrases && hasSingles) {
                Row(
                    modifier = Modifier
                        .height(28.dp)
                        .clip(RoundedCornerShape(50))
                        .background(palette.stripChipBackground.copy(alpha = 0.72f))
                        .padding(2.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    FilterSegmentChip(
                        label = "全部",
                        selected = !state.singleCharFilter,
                        selectedSurface = palette.accentKeySurface,
                        selectedContent = palette.onAccentKey,
                        unselectedContent = palette.keyLabel,
                        textShadow = textShadow,
                        onClick = { onSetSingleCharFilter(false) },
                    )
                    FilterSegmentChip(
                        label = "单字",
                        selected = state.singleCharFilter,
                        selectedSurface = palette.accentKeySurface,
                        selectedContent = palette.onAccentKey,
                        unselectedContent = palette.keyLabel,
                        textShadow = textShadow,
                        onClick = { onSetSingleCharFilter(true) },
                    )
                }

                Spacer(modifier = Modifier.width(6.dp))
            }

            Box(
                modifier = Modifier
                    .size(34.dp)
                    .clip(CircleShape)
                    .clickable(enabled = state.candidates.isNotEmpty() || state.selectedSegments.isNotEmpty()) {
                        onToggleExpand()
                    },
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = KeyboardIcons.ChevronUp,
                    contentDescription = "收起候选词",
                    tint = palette.keyLabel,
                    modifier = Modifier.size(20.dp),
                )
            }
        } else {
            // 收起态：多音节且同时存在词组与单字时，横滑栏只展示词组并在右侧提供“单字”直达胶囊
            val phrases = state.candidates.filter { it.isSymbol || it.text.length >= 2 }
            val singles = state.candidates.filter { !it.isSymbol && it.text.length == 1 }
            val hasBoth = phrases.isNotEmpty() && singles.isNotEmpty()
            val barItems = if (hasBoth) phrases else state.candidates

            val prefixText = state.selectedSegments.joinToString("") { it.text }
            if (prefixText.isNotEmpty()) {
                Box(
                    modifier = Modifier
                        .height(30.dp)
                        .clip(RoundedCornerShape(8.dp))
                        .background(palette.accentKeySurface.copy(alpha = 0.18f))
                        .padding(horizontal = 8.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = "$prefixText·",
                        color = palette.keyLabel,
                        fontSize = 14.sp,
                        fontWeight = FontWeight.SemiBold,
                        style = TextStyle(shadow = textShadow),
                    )
                }
                Spacer(modifier = Modifier.width(4.dp))
            }

            Column(modifier = Modifier.weight(1f)) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState()),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    barItems.forEachIndexed { index, item ->
                        val isTop1 = index == 0
                        Box(
                            modifier = Modifier
                                .height(36.dp)
                                .clip(RoundedCornerShape(10.dp))
                                .background(
                                    if (isTop1) palette.stripChipBackground else Color.Transparent,
                                )
                                .clickable { onCandidateClick(item) }
                                .padding(horizontal = 12.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            val display = if (item.isSymbol && item.hint.isNotEmpty()) {
                                "${item.text} ${item.hint.substringBefore('·').trim()}"
                            } else {
                                item.text
                            }
                            Text(
                                text = display,
                                color = palette.keyLabel,
                                fontSize = if (isTop1) 17.sp else 16.sp,
                                fontWeight = if (isTop1) FontWeight.SemiBold else FontWeight.Normal,
                                maxLines = 1,
                                style = TextStyle(shadow = textShadow),
                            )
                        }
                    }
                }
            }

            if (state.showTelemetryBadge && state.totalMs > 0.0) {
                Text(
                    text = String.format(Locale.US, "%.1fms", state.totalMs),
                    color = palette.keyHintLabel,
                    fontSize = 10.sp,
                    modifier = Modifier.padding(horizontal = 4.dp),
                    style = TextStyle(shadow = textShadow),
                )
            }

            if (hasBoth) {
                Box(
                    modifier = Modifier
                        .height(28.dp)
                        .clip(RoundedCornerShape(50))
                        .background(palette.stripChipBackground)
                        .clickable { onOpenSingleCharPanel() }
                        .padding(horizontal = 10.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = "单字",
                        color = palette.keyLabel,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Medium,
                        style = TextStyle(shadow = textShadow),
                    )
                }
                Spacer(modifier = Modifier.width(4.dp))
            }

            Box(
                modifier = Modifier
                    .size(34.dp)
                    .clip(CircleShape)
                    .clickable(enabled = state.candidates.isNotEmpty() || state.selectedSegments.isNotEmpty()) {
                        onToggleExpand()
                    },
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = KeyboardIcons.ChevronDown,
                    contentDescription = "展开候选词",
                    tint = palette.keyLabel,
                    modifier = Modifier.size(20.dp),
                )
            }
        }
    }
}

@Composable
private fun FilterSegmentChip(
    label: String,
    selected: Boolean,
    selectedSurface: Color,
    selectedContent: Color,
    unselectedContent: Color,
    textShadow: Shadow?,
    onClick: () -> Unit,
) {
    Box(
        modifier = Modifier
            .fillMaxHeight()
            .clip(RoundedCornerShape(50))
            .background(if (selected) selectedSurface else Color.Transparent)
            .clickable { onClick() }
            .padding(horizontal = 10.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            color = if (selected) selectedContent else unselectedContent,
            fontSize = 12.sp,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
            style = if (selected) TextStyle.Default else TextStyle(shadow = textShadow),
        )
    }
}

@Composable
private fun StripIconButton(
    icon: ImageVector,
    contentDescription: String,
    onClick: () -> Unit,
) {
    val palette = LocalKeyboardPalette.current
    Box(
        modifier = Modifier
            .size(36.dp)
            .clip(CircleShape)
            .clickable { onClick() },
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = contentDescription,
            tint = palette.keyLabel.copy(alpha = 0.88f),
            modifier = Modifier.size(21.dp),
        )
    }
}
