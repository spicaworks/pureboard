package com.pureboard.ime.ui.keyboard

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.pureboard.ime.core.CandidateItemDto
import com.pureboard.ime.core.ImeActionKind
import com.pureboard.ime.core.ImeController
import com.pureboard.ime.core.ImeUiState
import com.pureboard.ime.core.KeyboardMode
import com.pureboard.ime.core.ShiftState
import com.pureboard.ime.ui.theme.LocalKeyboardPalette

private data class KeySpec(val primary: String, val secondary: String? = null)

private val NUMBER_ROW = listOf("1", "2", "3", "4", "5", "6", "7", "8", "9", "0")

private val ROW1_QWERTY = listOf(
    KeySpec("q", "1"), KeySpec("w", "2"), KeySpec("e", "3"), KeySpec("r", "4"),
    KeySpec("t", "5"), KeySpec("y", "6"), KeySpec("u", "7"), KeySpec("i", "8"),
    KeySpec("o", "9"), KeySpec("p", "0"),
)

private val ROW2_QWERTY = listOf(
    KeySpec("a", "@"), KeySpec("s", "#"), KeySpec("d", "$"), KeySpec("f", "%"),
    KeySpec("g", "&"), KeySpec("h", "-"), KeySpec("j", "+"), KeySpec("k", "("),
    KeySpec("l", ")"),
)

private val ROW3_QWERTY = listOf(
    KeySpec("z", "*"), KeySpec("x", "\""), KeySpec("c", "'"), KeySpec("v", ":"),
    KeySpec("b", ";"), KeySpec("n", "!"), KeySpec("m", "?"),
)

private val SYMBOLS_PAGE_1 = listOf(
    listOf("1", "2", "3", "4", "5", "6", "7", "8", "9", "0"),
    listOf("@", "#", "¥", "_", "&", "-", "+", "(", ")", "/"),
    listOf("*", "\"", "'", ":", ";", "!", "?"),
)

private val SYMBOLS_PAGE_2 = listOf(
    listOf("~", "`", "|", "•", "√", "π", "÷", "×", "¶", "Δ"),
    listOf("£", "¢", "€", "$", "^", "°", "=", "{", "}", "\\"),
    listOf("ψ", "ℏ", "∇", "∂", "∫", "∑", "∞"),
)

private fun actionKindIcon(kind: ImeActionKind): ImageVector = when (kind) {
    ImeActionKind.ENTER -> KeyboardIcons.EnterReturn
    ImeActionKind.DONE -> KeyboardIcons.CheckDone
    ImeActionKind.SEARCH -> KeyboardIcons.SearchLens
    ImeActionKind.SEND -> KeyboardIcons.SendPlane
    ImeActionKind.GO, ImeActionKind.NEXT -> KeyboardIcons.ArrowForward
}

/**
 * PureBoard 1:1 复刻 Gboard 审美的多层沉浸式键盘视图：
 * - Layer 0: 自定义壁纸图片 / 渐变 / 纯色底板延伸至全面屏最底部 + 可调暗化遮罩；
 * - Layer 1: 极简顶栏 + (可选)独立数字行 + 26键/符号/剪贴板内容 + 底部防地球球遮挡安全下巴区。
 */
@Composable
fun PureBoardKeyboard(
    state: ImeUiState,
    controller: ImeController?,
    customBackground: ImageBitmap? = null,
    hapticEnabled: Boolean = true,
    popupEnabled: Boolean = true,
    showNumberRow: Boolean = true,
    showSecondaryHints: Boolean = false,
    bottomChinDp: Int = 38,
) {
    val palette = LocalKeyboardPalette.current
    val bgBrush = palette.backgroundBrush

    val baseBgMod = when {
        bgBrush != null -> Modifier.background(bgBrush)
        else -> Modifier.background(palette.boardBackground)
    }

    Box(
        modifier = Modifier
            .fillMaxWidth()
            .then(baseBgMod),
    ) {
        // 自定义图片背景延伸至全面屏底边
        if (customBackground != null && palette.isImageOrGradientBg && bgBrush == null) {
            Image(
                bitmap = customBackground,
                contentDescription = null,
                contentScale = ContentScale.Crop,
                modifier = Modifier.matchParentSize(),
            )
        }
        // 背景暗化遮罩层
        if (palette.isImageOrGradientBg && palette.scrimAlpha > 0f) {
            Box(
                modifier = Modifier
                    .matchParentSize()
                    .background(Color.Black.copy(alpha = palette.scrimAlpha)),
            )
        }

        Column(modifier = Modifier.fillMaxWidth()) {
            CandidateBar(
                state = state,
                onCandidateClick = { controller?.onCandidateItemClick(it) },
                onToggleExpand = { controller?.toggleCandidateExpanded() },
                onOpenSingleCharPanel = { controller?.openSingleCharPanel() },
                onSetSingleCharFilter = { controller?.setSingleCharFilter(it) },
                onToggleToolbarOverPrediction = { controller?.toggleToolbarOverPrediction() },
                onToggleLanguage = { controller?.toggleLanguage() },
                onTriggerSymbolSlash = { controller?.triggerSymbolCommandPrefix() },
                onOpenClipboard = {
                    val target = if (state.mode == KeyboardMode.CLIPBOARD) {
                        if (state.isChineseBase) KeyboardMode.PINYIN_26 else KeyboardMode.ENGLISH_26
                    } else {
                        KeyboardMode.CLIPBOARD
                    }
                    controller?.setMode(target)
                },
                onOpenThemeSettings = { controller?.openThemeSettings() },
                onOpenSettings = { controller?.openSettings() },
                onPasteClipPreview = { controller?.onClipboardItemClick(it) },
            )

            if (!palette.isImageOrGradientBg) {
                HorizontalDivider(color = palette.divider, thickness = 0.5.dp)
            }

            when {
                state.isCandidatesExpanded && state.candidates.isNotEmpty() -> {
                    ExpandedCandidateGrid(
                        state = state,
                        gridHeightDp = if (showNumberRow) 248 else 211,
                        onSelectItem = { controller?.onCandidateItemClick(it) },
                        onShowAll = { controller?.setSingleCharFilter(false) },
                    )
                }
                state.mode == KeyboardMode.CLIPBOARD -> {
                    ClipboardPanel(
                        items = state.clipboardItems,
                        onSelect = { controller?.onClipboardItemClick(it) },
                        onBack = { controller?.returnToMainPanel() },
                    )
                }
                state.mode == KeyboardMode.SYMBOLS_1 || state.mode == KeyboardMode.SYMBOLS_2 -> {
                    SymbolsKeyboardBody(
                        isPage2 = state.mode == KeyboardMode.SYMBOLS_2,
                        state = state,
                        controller = controller,
                        hapticEnabled = hapticEnabled,
                        popupEnabled = popupEnabled,
                    )
                }
                else -> {
                    QwertyKeyboardBody(
                        state = state,
                        controller = controller,
                        hapticEnabled = hapticEnabled,
                        popupEnabled = popupEnabled,
                        showNumberRow = showNumberRow,
                        showSecondaryHints = showSecondaryHints,
                    )
                }
            }

            // 底部全面屏手势导航 / 地球球避让安全下巴区（壁纸模式下加柔和暗角保证白色地球图标高对比可见）
            if (bottomChinDp > 0) {
                val chinModifier = if (palette.isImageOrGradientBg) {
                    Modifier
                        .fillMaxWidth()
                        .height(bottomChinDp.dp)
                        .background(
                            Brush.verticalGradient(
                                colors = listOf(
                                    Color.Transparent,
                                    Color.Black.copy(alpha = 0.52f),
                                ),
                            ),
                        )
                } else {
                    Modifier
                        .fillMaxWidth()
                        .height(bottomChinDp.dp)
                }
                Spacer(modifier = chinModifier)
            }
        }
    }
}

@Composable
private fun QwertyKeyboardBody(
    state: ImeUiState,
    controller: ImeController?,
    hapticEnabled: Boolean,
    popupEnabled: Boolean,
    showNumberRow: Boolean,
    showSecondaryHints: Boolean,
) {
    val upperCase = !state.isChineseBase && state.shiftState != ShiftState.OFF
    val isComposingPinyin = state.isChineseBase && state.composingRaw.isNotEmpty()

    val shiftIcon = when {
        state.isChineseBase -> KeyboardIcons.ShiftOutline
        state.shiftState == ShiftState.CAPS_LOCK -> KeyboardIcons.ShiftCapsLock
        state.shiftState == ShiftState.ONCE -> KeyboardIcons.ShiftFilled
        else -> KeyboardIcons.ShiftOutline
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 5.dp, vertical = 4.dp),
        verticalArrangement = Arrangement.spacedBy(if (showNumberRow) 5.dp else 7.dp),
    ) {
        if (showNumberRow) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                NUMBER_ROW.forEach { digit ->
                    GestureKey(
                        primary = digit,
                        keyHeightDp = 38,
                        fontSizeSp = 18,
                        modifier = Modifier.weight(1f),
                        hapticEnabled = hapticEnabled,
                        popupEnabled = popupEnabled,
                        onPrimaryTap = { controller?.onSecondaryKeyFlick(it) },
                        onSecondaryFlick = {},
                    )
                }
            }
        }

        // 第 1 排：Q..P
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            ROW1_QWERTY.forEach { spec ->
                val label = if (upperCase) spec.primary.uppercase() else spec.primary
                GestureKey(
                    primary = label,
                    secondary = spec.secondary,
                    showSecondaryHint = showSecondaryHints,
                    modifier = Modifier.weight(1f),
                    hapticEnabled = hapticEnabled,
                    popupEnabled = popupEnabled,
                    onPrimaryTap = { controller?.onKeyTap(it) },
                    onSecondaryFlick = { controller?.onSecondaryKeyFlick(it) },
                )
            }
        }

        // 第 2 排：A..L（左右微缩进）
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            ROW2_QWERTY.forEach { spec ->
                val label = if (upperCase) spec.primary.uppercase() else spec.primary
                GestureKey(
                    primary = label,
                    secondary = spec.secondary,
                    showSecondaryHint = showSecondaryHints,
                    modifier = Modifier.weight(1f),
                    hapticEnabled = hapticEnabled,
                    popupEnabled = popupEnabled,
                    onPrimaryTap = { controller?.onKeyTap(it) },
                    onSecondaryFlick = { controller?.onSecondaryKeyFlick(it) },
                )
            }
        }

        // 第 3 排：平时展示优雅 Shift 矢量箭头（中文点按切首字母大写英文），输入拼音时变分词键 '
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            if (isComposingPinyin) {
                FunctionKey(
                    label = "'",
                    modifier = Modifier.weight(1.42f),
                    hapticEnabled = hapticEnabled,
                    onClick = { controller?.onKeyTap("'") },
                )
            } else {
                FunctionKey(
                    icon = shiftIcon,
                    contentDescription = "大写切换",
                    modifier = Modifier.weight(1.42f),
                    accent = !state.isChineseBase && state.shiftState != ShiftState.OFF,
                    hapticEnabled = hapticEnabled,
                    onClick = {
                        if (state.isChineseBase) {
                            controller?.setMode(KeyboardMode.ENGLISH_26)
                            controller?.onShiftTap()
                        } else {
                            controller?.onShiftTap()
                        }
                    },
                )
            }

            ROW3_QWERTY.forEach { spec ->
                val label = if (upperCase) spec.primary.uppercase() else spec.primary
                GestureKey(
                    primary = label,
                    secondary = spec.secondary,
                    showSecondaryHint = showSecondaryHints,
                    modifier = Modifier.weight(1f),
                    hapticEnabled = hapticEnabled,
                    popupEnabled = popupEnabled,
                    onPrimaryTap = { controller?.onKeyTap(it) },
                    onSecondaryFlick = { controller?.onSecondaryKeyFlick(it) },
                )
            }

            BackspaceSwipeKey(
                modifier = Modifier.weight(1.42f),
                hapticEnabled = hapticEnabled,
                onTap = { controller?.onBackspaceTap() },
                onSwipeLeft = { dx -> controller?.onBackspaceSwipeLeft(dx) ?: false },
                onGestureEnd = { controller?.onBackspaceGestureEnd() },
            )
        }

        // 第 4 排：Gboard 全圆角胶囊底栏 (?123, 逗号, 中/EN, 空格轨迹条, 句号, 蓝底白标回车)
        BottomActionRow(
            leftModeLabel = "?123",
            onLeftModeClick = { controller?.setMode(KeyboardMode.SYMBOLS_1) },
            commaLabel = if (state.isChineseBase) "，" else ",",
            periodLabel = if (state.isChineseBase) "。" else ".",
            spaceLabel = if (state.isChineseBase) "拼音" else "English",
            state = state,
            controller = controller,
            hapticEnabled = hapticEnabled,
            popupEnabled = popupEnabled,
        )
    }
}

@Composable
private fun SymbolsKeyboardBody(
    isPage2: Boolean,
    state: ImeUiState,
    controller: ImeController?,
    hapticEnabled: Boolean,
    popupEnabled: Boolean,
) {
    val rows = if (isPage2) SYMBOLS_PAGE_2 else SYMBOLS_PAGE_1

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 5.dp, vertical = 6.dp),
        verticalArrangement = Arrangement.spacedBy(7.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            rows[0].forEach { sym ->
                GestureKey(
                    primary = sym,
                    modifier = Modifier.weight(1f),
                    hapticEnabled = hapticEnabled,
                    popupEnabled = popupEnabled,
                    onPrimaryTap = { controller?.onKeyTap(it) },
                    onSecondaryFlick = {},
                )
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            rows[1].forEach { sym ->
                GestureKey(
                    primary = sym,
                    modifier = Modifier.weight(1f),
                    hapticEnabled = hapticEnabled,
                    popupEnabled = popupEnabled,
                    onPrimaryTap = { controller?.onKeyTap(it) },
                    onSecondaryFlick = {},
                )
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            FunctionKey(
                label = if (isPage2) "?123" else "=\\<",
                modifier = Modifier.weight(1.42f),
                hapticEnabled = hapticEnabled,
                onClick = {
                    controller?.setMode(if (isPage2) KeyboardMode.SYMBOLS_1 else KeyboardMode.SYMBOLS_2)
                },
            )
            rows[2].forEach { sym ->
                GestureKey(
                    primary = sym,
                    modifier = Modifier.weight(1f),
                    hapticEnabled = hapticEnabled,
                    popupEnabled = popupEnabled,
                    onPrimaryTap = { controller?.onKeyTap(it) },
                    onSecondaryFlick = {},
                )
            }
            BackspaceSwipeKey(
                modifier = Modifier.weight(1.42f),
                hapticEnabled = hapticEnabled,
                onTap = { controller?.onBackspaceTap() },
                onSwipeLeft = { dx -> controller?.onBackspaceSwipeLeft(dx) ?: false },
                onGestureEnd = { controller?.onBackspaceGestureEnd() },
            )
        }

        BottomActionRow(
            leftModeLabel = "ABC",
            onLeftModeClick = { controller?.returnToMainPanel() },
            commaLabel = "/",
            periodLabel = ".",
            spaceLabel = "符号",
            state = state,
            controller = controller,
            hapticEnabled = hapticEnabled,
            popupEnabled = popupEnabled,
        )
    }
}

@Composable
private fun BottomActionRow(
    leftModeLabel: String,
    onLeftModeClick: () -> Unit,
    commaLabel: String,
    periodLabel: String,
    spaceLabel: String,
    state: ImeUiState,
    controller: ImeController?,
    hapticEnabled: Boolean,
    popupEnabled: Boolean,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        FunctionKey(
            label = leftModeLabel,
            keyHeightDp = 44,
            shape = RoundedCornerShape(50),
            pillStyle = true,
            modifier = Modifier.weight(1.45f),
            hapticEnabled = hapticEnabled,
            onClick = onLeftModeClick,
        )
        GestureKey(
            primary = commaLabel,
            secondary = if (commaLabel == "，") "," else null,
            keyHeightDp = 44,
            modifier = Modifier.weight(0.95f),
            hapticEnabled = hapticEnabled,
            popupEnabled = popupEnabled,
            onPrimaryTap = { controller?.onKeyTap(it) },
            onSecondaryFlick = { controller?.onSecondaryKeyFlick(it) },
        )
        FunctionKey(
            label = if (state.isChineseBase) "中" else "EN",
            keyHeightDp = 44,
            shape = RoundedCornerShape(50),
            pillStyle = true,
            modifier = Modifier.weight(1.0f),
            hapticEnabled = hapticEnabled,
            onClick = { controller?.toggleLanguage() },
        )
        SpaceTrackpadKey(
            label = spaceLabel,
            keyHeightDp = 44,
            modifier = Modifier.weight(3.55f),
            hapticEnabled = hapticEnabled,
            onTap = { controller?.onSpaceTap() },
            onDragDelta = { dx -> controller?.onSpaceDragDelta(dx) ?: 0 },
            onDragEnd = { controller?.onSpaceDragEnd() },
            onLongPressSwitchIme = { controller?.switchInputMethod() },
        )
        GestureKey(
            primary = periodLabel,
            secondary = "…",
            keyHeightDp = 44,
            modifier = Modifier.weight(0.95f),
            hapticEnabled = hapticEnabled,
            popupEnabled = popupEnabled,
            onPrimaryTap = { controller?.onKeyTap(it) },
            onSecondaryFlick = { controller?.onSecondaryKeyFlick(it) },
        )
        FunctionKey(
            icon = actionKindIcon(state.actionKind),
            contentDescription = state.actionKind.label,
            keyHeightDp = 44,
            shape = RoundedCornerShape(50),
            accent = true,
            modifier = Modifier.weight(1.55f),
            hapticEnabled = hapticEnabled,
            onClick = { controller?.onEnterTap() },
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ExpandedCandidateGrid(
    state: ImeUiState,
    gridHeightDp: Int,
    onSelectItem: (CandidateItemDto) -> Unit,
    onShowAll: () -> Unit,
) {
    val palette = LocalKeyboardPalette.current
    val firstCandidate = state.candidates.firstOrNull()
    val phrases = state.candidates.filter { it.isSymbol || it.text.length >= 2 }
    val singles = state.candidates.filter { !it.isSymbol && it.text.length == 1 }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .height(gridHeightDp.dp)
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 10.dp, vertical = 8.dp),
    ) {
        if (state.singleCharFilter) {
            if (singles.isEmpty()) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(140.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = "暂无单字候选 · 点此显示全部",
                        color = palette.keyHintLabel,
                        fontSize = 14.sp,
                        modifier = Modifier
                            .clip(RoundedCornerShape(10.dp))
                            .background(palette.pillSurface)
                            .clickable { onShowAll() }
                            .padding(horizontal = 14.dp, vertical = 8.dp),
                    )
                }
            } else {
                SingleCharMatrix(
                    singles = singles,
                    highlightFirst = true,
                    onSelectItem = onSelectItem,
                )
            }
        } else if (phrases.isEmpty()) {
            SingleCharMatrix(
                singles = singles,
                highlightFirst = true,
                onSelectItem = onSelectItem,
            )
        } else {
            if (singles.isNotEmpty()) {
                Text(
                    text = "词组",
                    color = palette.keyHintLabel,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Medium,
                    modifier = Modifier.padding(bottom = 6.dp),
                )
            }
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                phrases.forEach { item ->
                    val isPrimary = item == firstCandidate
                    Box(
                        modifier = Modifier
                            .defaultMinSize(minWidth = 64.dp)
                            .clip(RoundedCornerShape(10.dp))
                            .background(if (isPrimary) palette.stripChipBackground else palette.pillSurface)
                            .clickable { onSelectItem(item) }
                            .padding(horizontal = 14.dp, vertical = 10.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = item.text,
                            color = palette.keyLabel,
                            fontSize = 16.sp,
                            fontWeight = if (isPrimary) FontWeight.SemiBold else FontWeight.Normal,
                            maxLines = 1,
                        )
                    }
                }
            }

            if (singles.isNotEmpty()) {
                Spacer(modifier = Modifier.height(10.dp))
                HorizontalDivider(
                    color = palette.keyHintLabel.copy(alpha = 0.18f),
                    thickness = 0.5.dp,
                )
                Spacer(modifier = Modifier.height(8.dp))
                val firstSyllable = state.segmentedPinyin.trim()
                    .split(Regex("\\s+"))
                    .firstOrNull()
                    ?.takeIf { it.isNotEmpty() }
                Text(
                    text = if (firstSyllable != null) "单字 · $firstSyllable" else "单字",
                    color = palette.keyHintLabel,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Medium,
                )
                Spacer(modifier = Modifier.height(6.dp))
                SingleCharMatrix(
                    singles = singles,
                    highlightFirst = false,
                    onSelectItem = onSelectItem,
                )
            }
        }
    }
}

@Composable
private fun SingleCharMatrix(
    singles: List<CandidateItemDto>,
    highlightFirst: Boolean,
    onSelectItem: (CandidateItemDto) -> Unit,
) {
    val palette = LocalKeyboardPalette.current
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        singles.chunked(6).forEachIndexed { rowIdx, rowItems ->
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                rowItems.forEachIndexed { colIdx, item ->
                    val isPrimary = highlightFirst && rowIdx == 0 && colIdx == 0
                    Box(
                        modifier = Modifier
                            .weight(1f)
                            .height(42.dp)
                            .clip(RoundedCornerShape(10.dp))
                            .background(if (isPrimary) palette.stripChipBackground else palette.pillSurface)
                            .clickable { onSelectItem(item) },
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = item.text,
                            color = palette.keyLabel,
                            fontSize = 18.sp,
                            fontWeight = if (isPrimary) FontWeight.SemiBold else FontWeight.Normal,
                            maxLines = 1,
                        )
                    }
                }
                repeat(6 - rowItems.size) {
                    Spacer(modifier = Modifier.weight(1f))
                }
            }
        }
    }
}

@Composable
private fun ClipboardPanel(
    items: List<String>,
    onSelect: (String) -> Unit,
    onBack: () -> Unit,
) {
    val palette = LocalKeyboardPalette.current
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .height(230.dp)
            .padding(10.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(
                text = "最近剪贴板（已跳过敏感密码）",
                color = palette.keyHintLabel,
                fontSize = 12.sp,
            )
            Text(
                text = "返回键盘",
                color = palette.accentKeySurface,
                fontSize = 13.sp,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier
                    .clip(RoundedCornerShape(8.dp))
                    .clickable { onBack() }
                    .padding(horizontal = 8.dp, vertical = 4.dp),
            )
        }
        Spacer(modifier = Modifier.height(8.dp))
        if (items.isEmpty()) {
            Box(modifier = Modifier.fillMaxWidth().weight(1f), contentAlignment = Alignment.Center) {
                Text(text = "暂无可粘贴文本", color = palette.keyHintLabel, fontSize = 13.sp)
            }
        } else {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                items.forEach { clip ->
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(10.dp))
                            .background(palette.pillSurface)
                            .clickable { onSelect(clip) }
                            .padding(horizontal = 12.dp, vertical = 10.dp),
                    ) {
                        Text(
                            text = clip.replace('\n', ' '),
                            color = palette.keyLabel,
                            fontSize = 14.sp,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
    }
}
