package com.pureboard.ime.core

import com.google.gson.Gson

/**
 * PureBoard 查询回调接口（解耦 JNI 与纯 JVM 单元测试）。
 */
fun interface EngineGateway {
    fun query(rawInput: String, contextBeforeCursor: String, limit: Int): QueryResponseDto
}

/**
 * 输入法宿主能力抽象，隔离 Android `InputConnection` 以实现 100% 单元测试覆盖。
 */
interface ImeHostActions {
    fun getContextBeforeCursor(maxChars: Int = 24): String
    fun setComposingText(text: String)
    fun commitText(text: String)
    fun deleteSurroundingChars(beforeLength: Int)
    fun deleteWordBeforeCursor()
    fun moveCursorBy(steps: Int)
    fun performEditorAction(actionKind: ImeActionKind)
    fun recordCommit(word: String, pinyinKey: String)
    fun openSettings()
    fun openThemeSettings()
    fun switchToNextInputMethod()
}

/**
 * PureBoard 核心键盘交互状态机：
 * 统一处理全拼/简拼/混输组合、`/` 物理符号、Gboard 上滑副键、空格滑移光标与退格左滑快删。
 */
class ImeController(
    private val engineGateway: EngineGateway,
    private val host: ImeHostActions,
    private val onStateChanged: (ImeUiState) -> Unit,
    private val clockMs: () -> Long = { System.currentTimeMillis() },
) {
    var state: ImeUiState = ImeUiState()
        private set

    private var lastShiftTapMs: Long = 0L
    private var cursorDragAccumulatorPx: Float = 0f
    private var deleteDragAccumulatorPx: Float = 0f
    private var swipedDeleteActive: Boolean = false

    private fun publish(newState: ImeUiState) {
        state = newState
        onStateChanged(newState)
    }

    /** 重置当前未上屏组合状态（切输入框或完成编辑时调用）。 */
    fun resetComposingOnly() {
        cursorDragAccumulatorPx = 0f
        deleteDragAccumulatorPx = 0f
        swipedDeleteActive = false
        publish(
            state.copy(
                selectedSegments = emptyList(),
                composingRaw = "",
                candidates = emptyList(),
                isCandidatesExpanded = false,
                singleCharFilter = false,
                segmentedPinyin = "",
                firstSyllable = "",
                isNextWordPrediction = false,
                showToolbarOverPrediction = false,
                totalMs = 0.0,
                usedNeuralRerank = false,
            ),
        )
    }

    /** 基于输入框光标前上文刷新空输入时的下一词智能联想候选。 */
    fun refreshContextPredictions(overrideContext: String? = null) {
        if (!state.isChineseBase || state.composingRaw.isNotEmpty() || state.selectedSegments.isNotEmpty()) {
            return
        }
        val ctx = overrideContext ?: host.getContextBeforeCursor(64)
        if (ctx.isBlank()) {
            if (state.isNextWordPrediction || state.candidates.isNotEmpty()) {
                publish(
                    state.copy(
                        candidates = emptyList(),
                        isNextWordPrediction = false,
                        showToolbarOverPrediction = false,
                    ),
                )
            }
            return
        }
        val resp = engineGateway.query("", ctx, 12)
        publish(
            state.copy(
                candidates = resp.candidates,
                isNextWordPrediction = resp.candidates.isNotEmpty(),
                showToolbarOverPrediction = false,
                totalMs = resp.totalMs,
                usedNeuralRerank = resp.usedNeuralRerank,
            ),
        )
    }

    fun toggleToolbarOverPrediction() {
        publish(state.copy(showToolbarOverPrediction = !state.showToolbarOverPrediction))
    }

    fun setActionKind(kind: ImeActionKind) {
        if (state.actionKind != kind) {
            publish(state.copy(actionKind = kind))
        }
    }

    fun setShowTelemetry(show: Boolean) {
        if (state.showTelemetryBadge != show) {
            publish(state.copy(showTelemetryBadge = show))
        }
    }

    fun updateClipboard(items: List<String>, latestPreview: String?) {
        publish(state.copy(clipboardItems = items, latestClipPreview = latestPreview))
    }

    fun dismissLatestClipPreview() {
        publish(state.copy(latestClipPreview = null))
    }

    fun toggleCandidateExpanded() {
        if (state.candidates.isNotEmpty() || state.selectedSegments.isNotEmpty()) {
            val next = !state.isCandidatesExpanded
            publish(
                state.copy(
                    isCandidatesExpanded = next,
                    singleCharFilter = if (!next) false else state.singleCharFilter,
                ),
            )
        }
    }

    /** 收起态点击“单字”胶囊：直接展开面板并进入纯单字渐进选字模式 */
    fun openSingleCharPanel() {
        if (state.candidates.isNotEmpty() || state.selectedSegments.isNotEmpty()) {
            publish(
                state.copy(
                    isCandidatesExpanded = true,
                    singleCharFilter = true,
                ),
            )
        }
    }

    fun setSingleCharFilter(onlySingle: Boolean) {
        if (state.singleCharFilter != onlySingle) {
            publish(state.copy(singleCharFilter = onlySingle))
        }
    }

    fun setMode(mode: KeyboardMode) {
        if (mode == KeyboardMode.PINYIN_26 || mode == KeyboardMode.ENGLISH_26) {
            // 切换到纯英文面板前先提交未上屏拼音避免丢失
            if (mode == KeyboardMode.ENGLISH_26 && (state.composingRaw.isNotEmpty() || state.selectedSegments.isNotEmpty())) {
                commitBestOrRaw(refreshPredictions = false)
            }
            val enteringEnglish = mode == KeyboardMode.ENGLISH_26
            publish(
                state.copy(
                    mode = mode,
                    isChineseBase = mode == KeyboardMode.PINYIN_26,
                    isCandidatesExpanded = false,
                    singleCharFilter = false,
                    candidates = if (enteringEnglish) emptyList() else state.candidates,
                    isNextWordPrediction = if (enteringEnglish) false else state.isNextWordPrediction,
                    showToolbarOverPrediction = false,
                ),
            )
            if (mode == KeyboardMode.PINYIN_26 && state.composingRaw.isEmpty() && state.selectedSegments.isEmpty()) {
                refreshContextPredictions()
            }
        } else {
            publish(state.copy(mode = mode, isCandidatesExpanded = false, singleCharFilter = false))
        }
    }

    fun toggleLanguage() {
        val nextMode = if (state.isChineseBase) KeyboardMode.ENGLISH_26 else KeyboardMode.PINYIN_26
        setMode(nextMode)
    }

    fun returnToMainPanel() {
        val base = if (state.isChineseBase) KeyboardMode.PINYIN_26 else KeyboardMode.ENGLISH_26
        publish(state.copy(mode = base))
    }

    /** 点击 Shift 键：英文态支持单击首字母大写，300ms 内双击锁定全大写。 */
    fun onShiftTap() {
        val now = clockMs()
        val next = when (state.shiftState) {
            ShiftState.OFF -> ShiftState.ONCE
            ShiftState.ONCE -> if (now - lastShiftTapMs <= 320L) ShiftState.CAPS_LOCK else ShiftState.OFF
            ShiftState.CAPS_LOCK -> ShiftState.OFF
        }
        lastShiftTapMs = now
        publish(state.copy(shiftState = next))
    }

    /** 快捷启动 `/` 物理/数学符号速输模式。 */
    fun triggerSymbolCommandPrefix() {
        if (!state.isChineseBase) {
            setMode(KeyboardMode.PINYIN_26)
        }
        if ((state.composingRaw.isNotEmpty() || state.selectedSegments.isNotEmpty()) && !state.composingRaw.startsWith('/')) {
            commitBestOrRaw(refreshPredictions = false)
        }
        updateComposingAndQuery("/")
    }

    /** 处理普通按键点击。 */
    fun onKeyTap(label: String) {
        if (label.isEmpty()) return

        when (state.mode) {
            KeyboardMode.PINYIN_26 -> handleChineseKeyTap(label)
            KeyboardMode.ENGLISH_26 -> handleEnglishKeyTap(label)
            KeyboardMode.SYMBOLS_1, KeyboardMode.SYMBOLS_2 -> handleDirectSymbolTap(label)
            KeyboardMode.CLIPBOARD -> handleDirectSymbolTap(label)
        }
    }

    /** 处理上滑或长按触发的快捷副键（例如第一排 Q..P 上滑输 1..0）。 */
    fun onSecondaryKeyFlick(secondaryText: String) {
        if (secondaryText.isEmpty()) return
        if (state.composingRaw.isNotEmpty() || state.selectedSegments.isNotEmpty()) {
            commitBestOrRaw(refreshPredictions = false)
        }
        host.commitText(secondaryText)
        refreshContextPredictions()
    }

    /** 点击候选栏中指定索引的候选词。 */
    fun onCandidateClick(index: Int) {
        val item = state.candidates.getOrNull(index) ?: return
        onCandidateItemClick(item)
    }

    /** 点击候选词条目：支持空串下一词连环联想上屏、渐进分步选单字，全串选完后自动拼合上屏并写入个人词库。 */
    fun onCandidateItemClick(item: CandidateItemDto) {
        val raw = state.composingRaw
        if (raw.isEmpty() && state.selectedSegments.isEmpty()) {
            if (state.isNextWordPrediction) {
                val prevCtx = host.getContextBeforeCursor(64)
                host.commitText(item.text)
                if (!item.isSymbol && item.pinyinKey.isNotEmpty()) {
                    host.recordCommit(item.text, item.pinyinKey)
                }
                refreshContextPredictions(overrideContext = prevCtx + item.text)
            }
            return
        }
        if (raw.isEmpty()) return

        val effectiveConsumed = if (item.consumedChars in 1..raw.length) {
            item.consumedChars
        } else {
            raw.length
        }

        // 分支 A：部分消费（如 "hajimi" 中点选单字 "哈"，消费前 2 字符留 "jimi" 继续选）
        if (effectiveConsumed < raw.length && !item.isSymbol) {
            val chunk = raw.substring(0, effectiveConsumed)
            val remain = raw.substring(effectiveConsumed)
            val nextSegments = state.selectedSegments + SelectedSegment(
                text = item.text,
                pinyinKey = item.pinyinKey,
                rawChunk = chunk,
            )
            updateComposingAndQuery(remain, nextSegments, resetSingleCharFilter = false)
            return
        }

        // 分支 B：完整消费（全部拼音拼合完毕，合并已选前缀后一次上屏并学习整词）
        val prevCtx = host.getContextBeforeCursor(64)
        val prefixText = state.selectedSegments.joinToString("") { it.text }
        val finalWord = prefixText + item.text
        val finalPinyin = (state.selectedSegments.map { it.pinyinKey } + item.pinyinKey)
            .filter { it.isNotBlank() }
            .joinToString(" ")
        host.commitText(finalWord)
        if (!item.isSymbol && finalPinyin.isNotEmpty()) {
            host.recordCommit(finalWord, finalPinyin)
        }
        resetComposingOnly()
        if (state.isChineseBase) {
            refreshContextPredictions(overrideContext = prevCtx + finalWord)
        }
    }

    /** 点击空格键：有候选词时上屏第 1 位，否则直接插入空格并刷新联想状态。 */
    fun onSpaceTap() {
        if (state.composingRaw.isNotEmpty() || state.selectedSegments.isNotEmpty()) {
            commitBestOrRaw(refreshPredictions = true)
        } else {
            host.commitText(" ")
            refreshContextPredictions()
        }
    }

    /** 空格左右滑动轨迹球移动光标（每累计达 thresholdPx 步长移动 1 格）。 */
    fun onSpaceDragDelta(deltaPx: Float, thresholdPx: Float = 26f): Int {
        // 正在组词拼音时屏蔽滑动防误触
        if (state.composingRaw.isNotEmpty() || state.selectedSegments.isNotEmpty()) {
            return 0
        }
        cursorDragAccumulatorPx += deltaPx
        val steps = (cursorDragAccumulatorPx / thresholdPx).toInt()
        if (steps != 0) {
            cursorDragAccumulatorPx -= steps * thresholdPx
            host.moveCursorBy(steps)
        }
        return steps
    }

    fun onSpaceDragEnd() {
        cursorDragAccumulatorPx = 0f
    }

    /** 退格键单击：若有已锁定分步选字先回退上一段，否则删 1 个未上屏字母或光标前字符并刷新联想。 */
    fun onBackspaceTap() {
        if (swipedDeleteActive) {
            return
        }
        if (state.selectedSegments.isNotEmpty()) {
            val lastSeg = state.selectedSegments.last()
            val prevSegments = state.selectedSegments.dropLast(1)
            val restoredRaw = lastSeg.rawChunk + state.composingRaw
            updateComposingAndQuery(restoredRaw, prevSegments)
            return
        }
        val raw = state.composingRaw
        if (raw.isNotEmpty()) {
            val next = raw.dropLast(1)
            updateComposingAndQuery(next)
        } else {
            host.deleteSurroundingChars(1)
            refreshContextPredictions()
        }
    }

    /** 退格键向左滑动（Gboard 整词快删手势）。 */
    fun onBackspaceSwipeLeft(deltaPx: Float, wordDeleteThresholdPx: Float = 42f): Boolean {
        if (deltaPx >= 0f) return false
        if (state.composingRaw.isNotEmpty() || state.selectedSegments.isNotEmpty()) {
            swipedDeleteActive = true
            host.setComposingText("")
            resetComposingOnly()
            refreshContextPredictions()
            return true
        }
        deleteDragAccumulatorPx += -deltaPx
        if (deleteDragAccumulatorPx >= wordDeleteThresholdPx) {
            swipedDeleteActive = true
            deleteDragAccumulatorPx -= wordDeleteThresholdPx
            host.deleteWordBeforeCursor()
            refreshContextPredictions()
            return true
        }
        return false
    }

    fun onBackspaceGestureEnd() {
        deleteDragAccumulatorPx = 0f
        swipedDeleteActive = false
    }

    /** 回车/发送/搜索键处理。 */
    fun onEnterTap() {
        if (state.composingRaw.isNotEmpty() || state.selectedSegments.isNotEmpty()) {
            // 有未上屏拼音/分步选字时回车按“已选前缀 + 剩余原字母”上屏
            val raw = state.selectedSegments.joinToString("") { it.text } + state.composingRaw
            host.commitText(raw)
            resetComposingOnly()
        } else {
            host.performEditorAction(state.actionKind)
        }
    }

    /** 粘贴剪贴板条目的内容并切回主键盘。 */
    fun onClipboardItemClick(text: String) {
        if (state.composingRaw.isNotEmpty() || state.selectedSegments.isNotEmpty()) {
            commitBestOrRaw(refreshPredictions = false)
        }
        host.commitText(text)
        publish(state.copy(latestClipPreview = null))
        returnToMainPanel()
    }

    fun openSettings() = host.openSettings()

    fun openThemeSettings() = host.openThemeSettings()

    fun switchInputMethod() = host.switchToNextInputMethod()

    private fun handleChineseKeyTap(label: String) {
        val ch = label.first()
        if (ch == '/' && state.composingRaw.isEmpty()) {
            updateComposingAndQuery("/")
            return
        }
        if (state.composingRaw.startsWith('/') && (ch.isLetterOrDigit() || ch == '\'')) {
            updateComposingAndQuery(state.composingRaw + ch)
            return
        }
        if (ch in 'a'..'z' || ch in 'A'..'Z' || ch == '\'') {
            val outChar = when (state.shiftState) {
                ShiftState.OFF -> ch.lowercaseChar()
                ShiftState.ONCE, ShiftState.CAPS_LOCK -> ch.uppercaseChar()
            }
            if (state.shiftState == ShiftState.ONCE) {
                publish(state.copy(shiftState = ShiftState.OFF))
            }
            updateComposingAndQuery(state.composingRaw + outChar)
            return
        }
        // 非字母符号直接先提交当前最优候选词再上屏标点
        handleDirectSymbolTap(label)
    }

    private fun handleEnglishKeyTap(label: String) {
        val ch = label.first()
        val out = if (ch.isLetter()) {
            when (state.shiftState) {
                ShiftState.OFF -> ch.lowercaseChar().toString()
                ShiftState.ONCE -> {
                    publish(state.copy(shiftState = ShiftState.OFF))
                    ch.uppercaseChar().toString()
                }
                ShiftState.CAPS_LOCK -> ch.uppercaseChar().toString()
            }
        } else {
            label
        }
        host.commitText(out)
    }

    private fun handleDirectSymbolTap(label: String) {
        if (state.composingRaw.isNotEmpty() || state.selectedSegments.isNotEmpty()) {
            commitBestOrRaw(refreshPredictions = false)
        }
        host.commitText(label)
        refreshContextPredictions()
    }

    private fun commitBestOrRaw(refreshPredictions: Boolean = true) {
        val prevCtx = if (refreshPredictions) host.getContextBeforeCursor(64) else ""
        val prefixText = state.selectedSegments.joinToString("") { it.text }
        val committedText: String
        val first = state.candidates.firstOrNull()
        if (first != null && !state.isNextWordPrediction) {
            val finalWord = prefixText + first.text
            val finalPinyin = (state.selectedSegments.map { it.pinyinKey } + first.pinyinKey)
                .filter { it.isNotBlank() }
                .joinToString(" ")
            host.commitText(finalWord)
            if (!first.isSymbol && finalPinyin.isNotEmpty()) {
                host.recordCommit(finalWord, finalPinyin)
            }
            committedText = finalWord
        } else {
            val rawWord = prefixText + state.composingRaw
            if (rawWord.isNotEmpty()) {
                host.commitText(rawWord)
            }
            committedText = rawWord
        }
        resetComposingOnly()
        if (refreshPredictions && state.isChineseBase && committedText.isNotEmpty()) {
            refreshContextPredictions(overrideContext = prevCtx + committedText)
        }
    }

    private fun updateComposingAndQuery(
        nextRaw: String,
        segments: List<SelectedSegment> = state.selectedSegments,
        resetSingleCharFilter: Boolean = false,
    ) {
        if (nextRaw.isEmpty() && segments.isEmpty()) {
            host.setComposingText("")
            resetComposingOnly()
            refreshContextPredictions()
            return
        }
        val prefixText = segments.joinToString("") { it.text }
        host.setComposingText(prefixText + nextRaw)
        val ctxBefore = host.getContextBeforeCursor(64) + prefixText
        val resp = engineGateway.query(nextRaw, ctxBefore, 96)
        publish(
            state.copy(
                selectedSegments = segments,
                composingRaw = nextRaw,
                candidates = resp.candidates,
                isNextWordPrediction = false,
                showToolbarOverPrediction = false,
                totalMs = resp.totalMs,
                usedNeuralRerank = resp.usedNeuralRerank,
                segmentedPinyin = resp.segmentedPinyin,
                firstSyllable = resp.firstSyllable,
                singleCharFilter = if (resetSingleCharFilter) false else state.singleCharFilter,
            ),
        )
    }

    companion object {
        private val gson = Gson()

        fun parseQueryJson(json: String): QueryResponseDto {
            return runCatching { gson.fromJson(json, QueryResponseDto::class.java) }
                .getOrNull()
                ?: QueryResponseDto()
        }
    }
}
