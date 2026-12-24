package com.pureboard.ime.core

import com.google.gson.annotations.SerializedName

/**
 * 对应 Rust `pureboard_core::CandidateItem` 的 JSON 反序列化模型。
 */
data class CandidateItemDto(
    val text: String = "",
    @SerializedName("pinyin_key")
    val pinyinKey: String = "",
    val score: Double = 0.0,
    @SerializedName("neural_score")
    val neuralScore: Float = 0f,
    @SerializedName("is_symbol")
    val isSymbol: Boolean = false,
    @SerializedName("is_english")
    val isEnglish: Boolean = false,
    val hint: String = "",
    @SerializedName("consumed_chars")
    val consumedChars: Int = 0,
    @SerializedName("syllable_count")
    val syllableCount: Int = 0,
)

/**
 * 对应 Rust `pureboard_core::QueryResponse` 的 JSON 反序列化模型。
 */
data class QueryResponseDto(
    @SerializedName("raw_input")
    val rawInput: String = "",
    val candidates: List<CandidateItemDto> = emptyList(),
    @SerializedName("decode_ms")
    val decodeMs: Double = 0.0,
    @SerializedName("rerank_ms")
    val rerankMs: Double = 0.0,
    @SerializedName("total_ms")
    val totalMs: Double = 0.0,
    @SerializedName("used_neural_rerank")
    val usedNeuralRerank: Boolean = false,
    @SerializedName("segmented_pinyin")
    val segmentedPinyin: String = "",
    @SerializedName("first_syllable")
    val firstSyllable: String = "",
)

/** 分步选词过程中已锁定的前缀字/词及其消费的原始拼音块。 */
data class SelectedSegment(
    val text: String,
    val pinyinKey: String,
    val rawChunk: String,
)

/** 键盘当前主面板视图。 */
enum class KeyboardMode {
    PINYIN_26,
    ENGLISH_26,
    SYMBOLS_1,
    SYMBOLS_2,
    CLIPBOARD,
}

/** 英文 Shift 状态：关闭 / 单次首字母大写 / 连续大写锁定。 */
enum class ShiftState {
    OFF,
    ONCE,
    CAPS_LOCK,
}

/** 根据宿主输入框 `EditorInfo.imeOptions` 映射的回车键语义。 */
enum class ImeActionKind(val label: String) {
    ENTER("↵"),
    DONE("完成"),
    GO("前往"),
    SEARCH("搜索"),
    SEND("发送"),
    NEXT("下一项"),
}

/** 键盘对外暴露给 Compose UI 的不可变状态快照。 */
data class ImeUiState(
    val mode: KeyboardMode = KeyboardMode.PINYIN_26,
    val isChineseBase: Boolean = true,
    val shiftState: ShiftState = ShiftState.OFF,
    val selectedSegments: List<SelectedSegment> = emptyList(),
    val composingRaw: String = "",
    val candidates: List<CandidateItemDto> = emptyList(),
    val isCandidatesExpanded: Boolean = false,
    val singleCharFilter: Boolean = false,
    val segmentedPinyin: String = "",
    val firstSyllable: String = "",
    val isNextWordPrediction: Boolean = false,
    val showToolbarOverPrediction: Boolean = false,
    val totalMs: Double = 0.0,
    val usedNeuralRerank: Boolean = false,
    val actionKind: ImeActionKind = ImeActionKind.ENTER,
    val clipboardItems: List<String> = emptyList(),
    val latestClipPreview: String? = null,
    val showTelemetryBadge: Boolean = false,
)
