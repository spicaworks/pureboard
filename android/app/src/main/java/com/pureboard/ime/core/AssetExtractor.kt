package com.pureboard.ime.core

import android.content.Context
import java.io.File

/**
 * 将 APK 内的 `pureboard.pbdc` 与 ONNX 资产按版本解压至私有文件目录，
 * 供 Rust 引擎通过 `memmap2` 零拷贝映射（二次启动命中版本标记即 0ms 返回）。
 */
object AssetExtractor {
    private const val ASSET_VERSION = "v0.2.0-pbdc2-ctx-typo"
    private val ASSET_FILES = listOf(
        "pureboard.pbdc",
        "context_reranker_int8.onnx",
        "reranker_vocab.json",
    )

    fun ensureExtracted(context: Context): File {
        val targetDir = File(context.filesDir, "pureboard_assets")
        if (!targetDir.exists()) {
            targetDir.mkdirs()
        }
        val marker = File(targetDir, ".version")
        val allPresent = ASSET_FILES.all { File(targetDir, it).let { f -> f.exists() && f.length() > 0 } }
        if (allPresent && marker.exists() && marker.readText().trim() == ASSET_VERSION) {
            return targetDir
        }

        val assetManager = context.assets
        for (name in ASSET_FILES) {
            val outFile = File(targetDir, name)
            val tmpFile = File(targetDir, "$name.tmp")
            assetManager.open(name).use { input ->
                tmpFile.outputStream().use { output ->
                    input.copyTo(output, bufferSize = 64 * 1024)
                }
            }
            if (outFile.exists()) {
                outFile.delete()
            }
            tmpFile.renameTo(outFile)
        }
        marker.writeText(ASSET_VERSION)
        return targetDir
    }
}
