package com.pureboard.ime.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

private class FakeImeHost(var contextBefore: String = "") : ImeHostActions {
    val committed = StringBuilder()
    var composing: String = ""
    var cursorMoves: Int = 0
    var wordDeletes: Int = 0
    var lastAction: ImeActionKind? = null
    val learned = mutableListOf<Pair<String, String>>()

    override fun getContextBeforeCursor(maxChars: Int): String = contextBefore
    override fun setComposingText(text: String) {
        composing = text
    }

    override fun commitText(text: String) {
        composing = ""
        committed.append(text)
    }

    override fun deleteSurroundingChars(beforeLength: Int) {
        val len = committed.length
        if (len > 0) {
            committed.delete((len - beforeLength).coerceAtLeast(0), len)
        }
    }

    override fun deleteWordBeforeCursor() {
        wordDeletes++
    }

    override fun moveCursorBy(steps: Int) {
        cursorMoves += steps
    }

    override fun performEditorAction(actionKind: ImeActionKind) {
        lastAction = actionKind
    }

    override fun recordCommit(word: String, pinyinKey: String) {
        learned.add(word to pinyinKey)
    }

    override fun openSettings() {}
    override fun openThemeSettings() {}
    override fun switchToNextInputMethod() {}
}

class ImeControllerTest {

    private fun newController(
        host: FakeImeHost,
        nowProvider: () -> Long = { 1000L },
    ): ImeController {
        val gateway = EngineGateway { raw, ctx, _ ->
            when {
                raw == "" && ctx.endsWith("今天") -> QueryResponseDto(
                    rawInput = "",
                    candidates = listOf(
                        CandidateItemDto(text = "天气", pinyinKey = "", consumedChars = 0, syllableCount = 0),
                    ),
                )
                raw == "" && ctx.endsWith("今天天气") -> QueryResponseDto(
                    rawInput = "",
                    candidates = listOf(
                        CandidateItemDto(text = "不错", pinyinKey = "", consumedChars = 0, syllableCount = 0),
                    ),
                )
                raw == "" -> QueryResponseDto(rawInput = "")
                raw == "/hbar" -> QueryResponseDto(
                    rawInput = raw,
                    candidates = listOf(CandidateItemDto(text = "ℏ", pinyinKey = "/hbar", isSymbol = true)),
                )
                raw == "jsj" -> QueryResponseDto(
                    rawInput = raw,
                    candidates = listOf(CandidateItemDto(text = "计算机", pinyinKey = "ji suan ji")),
                )
                raw == "gongshi" && ctx.contains("达成") -> QueryResponseDto(
                    rawInput = raw,
                    candidates = listOf(CandidateItemDto(text = "共识", pinyinKey = "gong shi")),
                    usedNeuralRerank = true,
                )
                raw == "hajimi" -> QueryResponseDto(
                    rawInput = raw,
                    segmentedPinyin = "ha'ji'mi",
                    firstSyllable = "ha",
                    candidates = listOf(
                        CandidateItemDto(text = "哈机密", pinyinKey = "ha ji mi", consumedChars = 6, syllableCount = 3),
                        CandidateItemDto(text = "哈", pinyinKey = "ha", consumedChars = 2, syllableCount = 1),
                    ),
                )
                raw == "jimi" -> QueryResponseDto(
                    rawInput = raw,
                    segmentedPinyin = "ji'mi",
                    firstSyllable = "ji",
                    candidates = listOf(
                        CandidateItemDto(text = "机密", pinyinKey = "ji mi", consumedChars = 4, syllableCount = 2),
                        CandidateItemDto(text = "基", pinyinKey = "ji", consumedChars = 2, syllableCount = 1),
                    ),
                )
                raw == "mi" -> QueryResponseDto(
                    rawInput = raw,
                    segmentedPinyin = "mi",
                    firstSyllable = "mi",
                    candidates = listOf(
                        CandidateItemDto(text = "米", pinyinKey = "mi", consumedChars = 2, syllableCount = 1),
                    ),
                )
                else -> QueryResponseDto(
                    rawInput = raw,
                    candidates = listOf(CandidateItemDto(text = "测试", pinyinKey = "ce shi")),
                )
            }
        }
        return ImeController(gateway, host, onStateChanged = {}, clockMs = nowProvider)
    }

    @Test
    fun testProgressiveSingleCharSelectionAndBackspaceUndo() {
        val host = FakeImeHost()
        val ctrl = newController(host)

        "hajimi".forEach { ctrl.onKeyTap(it.toString()) }
        ctrl.toggleCandidateExpanded()
        assertTrue(ctrl.state.isCandidatesExpanded)

        // 1. 先点 "哈"，进入剩余 "jimi"，展开面板保持打开
        ctrl.onCandidateClick(1)
        assertEquals(listOf("哈"), ctrl.state.selectedSegments.map { it.text })
        assertEquals("jimi", ctrl.state.composingRaw)
        assertEquals("哈jimi", host.composing)
        assertTrue(ctrl.state.isCandidatesExpanded)

        // 2. 演示中途退格：回退刚才选中的 "哈"，恢复完整 "hajimi"
        ctrl.onBackspaceTap()
        assertTrue(ctrl.state.selectedSegments.isEmpty())
        assertEquals("hajimi", ctrl.state.composingRaw)

        // 3. 重新按 "哈" -> "基" -> "米" 分步上屏整词并写入自学习
        ctrl.onCandidateClick(1) // "哈"
        ctrl.onCandidateClick(1) // "基"
        assertEquals("哈基mi", host.composing)
        ctrl.onCandidateClick(0) // "米"
        assertEquals("哈基米", host.committed.toString())
        assertEquals("", ctrl.state.composingRaw)
        assertTrue(ctrl.state.selectedSegments.isEmpty())
        assertFalse(ctrl.state.isCandidatesExpanded)
        assertEquals(listOf("哈基米" to "ha ji mi"), host.learned)
    }

    @Test
    fun testOpenSingleCharPanelPreservesSingleCharFilterUntilCommit() {
        val host = FakeImeHost()
        val ctrl = newController(host)

        "hajimi".forEach { ctrl.onKeyTap(it.toString()) }
        ctrl.openSingleCharPanel()
        assertTrue(ctrl.state.isCandidatesExpanded)
        assertTrue(ctrl.state.singleCharFilter)

        // 1. 纯单字模式下选中 "哈"，进入剩余 "jimi"，必须继续停留在纯单字矩阵模式
        ctrl.onCandidateClick(1) // "哈"
        assertEquals("jimi", ctrl.state.composingRaw)
        assertEquals("哈jimi", host.composing)
        assertTrue(ctrl.state.isCandidatesExpanded)
        assertTrue(ctrl.state.singleCharFilter)

        // 2. 继续点选 "基"，仍停留在纯单字模式
        ctrl.onCandidateClick(1) // "基"
        assertEquals("mi", ctrl.state.composingRaw)
        assertTrue(ctrl.state.isCandidatesExpanded)
        assertTrue(ctrl.state.singleCharFilter)

        // 3. 点选 "米" 整词上屏后，同时重置展开面板与纯单字过滤标记
        ctrl.onCandidateClick(0) // "米"
        assertEquals("哈基米", host.committed.toString())
        assertFalse(ctrl.state.isCandidatesExpanded)
        assertFalse(ctrl.state.singleCharFilter)

        // 4. 再测试 setSingleCharFilter 显式切换全部 / 单字
        "hajimi".forEach { ctrl.onKeyTap(it.toString()) }
        ctrl.openSingleCharPanel()
        assertTrue(ctrl.state.singleCharFilter)
        ctrl.setSingleCharFilter(false)
        assertFalse(ctrl.state.singleCharFilter)
        assertTrue(ctrl.state.isCandidatesExpanded)
    }

    @Test
    fun testNextWordPredictionChainAfterCommit() {
        val host = FakeImeHost(contextBefore = "")
        val ctrl = newController(host)

        // 先模拟在上下文已有 "今天" 的情况下刷新预测，或通过退格后触发，点击连续上屏 "天气" -> "不错"
        host.contextBefore = "今天"
        ctrl.refreshContextPredictions()
        assertTrue(ctrl.state.isNextWordPrediction)
        assertEquals("天气", ctrl.state.candidates.first().text)

        ctrl.onCandidateClick(0)
        assertEquals("天气", host.committed.toString())
        assertTrue(ctrl.state.isNextWordPrediction)
        assertEquals("不错", ctrl.state.candidates.first().text)

        // 模拟 Host 上下文更新为 "今天天气" 后再点击第二轮联想词
        host.contextBefore = "今天天气"
        ctrl.onCandidateClick(0)
        assertEquals("天气不错", host.committed.toString())
    }

    @Test
    fun testPinyinAndSymbolCommitFlow() {
        val host = FakeImeHost(contextBefore = "经过磋商双方达成")
        val ctrl = newController(host)

        "gongshi".forEach { ctrl.onKeyTap(it.toString()) }
        assertEquals("gongshi", ctrl.state.composingRaw)
        assertEquals("共识", ctrl.state.candidates.first().text)
        assertTrue(ctrl.state.usedNeuralRerank)

        // 空格上屏第 1 候选并触发自学习记录
        ctrl.onSpaceTap()
        assertEquals("共识", host.committed.toString())
        assertEquals("", ctrl.state.composingRaw)
        assertEquals(listOf("共识" to "gong shi"), host.learned)

        // `/` 符号快速输入不进入学习记录
        ctrl.triggerSymbolCommandPrefix()
        "hbar".forEach { ctrl.onKeyTap(it.toString()) }
        ctrl.onCandidateClick(0)
        assertEquals("共识ℏ", host.committed.toString())
        assertEquals(1, host.learned.size)
    }

    @Test
    fun testSecondaryFlickCommitsPendingPinyinFirst() {
        val host = FakeImeHost()
        val ctrl = newController(host)

        "jsj".forEach { ctrl.onKeyTap(it.toString()) }
        ctrl.onSecondaryKeyFlick("1")
        assertEquals("计算机1", host.committed.toString())
        assertEquals("", ctrl.state.composingRaw)
    }

    @Test
    fun testSpacebarCursorTrackingBlockedWhileComposing() {
        val host = FakeImeHost()
        val ctrl = newController(host)

        "jsj".forEach { ctrl.onKeyTap(it.toString()) }
        assertEquals(0, ctrl.onSpaceDragDelta(60f, thresholdPx = 25f))
        assertEquals(0, host.cursorMoves)

        ctrl.onSpaceTap() // 上屏清空组合串后可正常滑动光标
        val steps = ctrl.onSpaceDragDelta(-55f, thresholdPx = 25f)
        assertEquals(-2, steps)
        assertEquals(-2, host.cursorMoves)
    }

    @Test
    fun testBackspaceSwipeClearsComposingOrDeletesWord() {
        val host = FakeImeHost()
        val ctrl = newController(host)

        "jsj".forEach { ctrl.onKeyTap(it.toString()) }
        assertTrue(ctrl.onBackspaceSwipeLeft(-30f))
        assertEquals("", ctrl.state.composingRaw)
        assertEquals(0, host.wordDeletes)
        ctrl.onBackspaceGestureEnd()

        // 无拼音时左滑达到阈值按词块快删
        assertFalse(ctrl.onBackspaceSwipeLeft(-20f, wordDeleteThresholdPx = 40f))
        assertTrue(ctrl.onBackspaceSwipeLeft(-25f, wordDeleteThresholdPx = 40f))
        assertEquals(1, host.wordDeletes)
    }

    @Test
    fun testEnglishShiftDoubleTapCapsLock() {
        var now = 1000L
        val host = FakeImeHost()
        val ctrl = newController(host) { now }
        ctrl.setMode(KeyboardMode.ENGLISH_26)

        ctrl.onShiftTap()
        assertEquals(ShiftState.ONCE, ctrl.state.shiftState)

        now = 1150L // 320ms 内双击锁定 CAPS_LOCK
        ctrl.onShiftTap()
        assertEquals(ShiftState.CAPS_LOCK, ctrl.state.shiftState)

        ctrl.onKeyTap("a")
        ctrl.onKeyTap("b")
        assertEquals("AB", host.committed.toString())
        assertEquals(ShiftState.CAPS_LOCK, ctrl.state.shiftState)
    }

    @Test
    fun testRustJsonDeserializationCompatibility() {
        val rustJson = """
            {
              "raw_input":"suanfudebenzhengzhi",
              "candidates":[
                {"text":"算符的本征值","pinyin_key":"suan fu de ben zheng zhi","score":512000.0,"neural_score":0.934,"is_symbol":false,"is_english":false,"hint":""}
              ],
              "decode_ms":0.91,
              "rerank_ms":0.74,
              "total_ms":1.65,
              "used_neural_rerank":true
            }
        """.trimIndent()
        val dto = ImeController.parseQueryJson(rustJson)
        assertEquals("suanfudebenzhengzhi", dto.rawInput)
        assertEquals("算符的本征值", dto.candidates.first().text)
        assertEquals("suan fu de ben zheng zhi", dto.candidates.first().pinyinKey)
        assertTrue(dto.usedNeuralRerank)
    }
}
