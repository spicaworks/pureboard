package com.pureboard.ime.core

import android.content.Context
import android.os.Build
import com.google.gson.Gson
import java.io.File

/**
 * 进程级单例托管 Rust `NativeEngine`，保证切换输入框与打开设置页时共享同一词库与个人词频状态。
 */
object EngineHolder {
    private val gson = Gson()
    private val lock = Any()

    @Volatile
    private var engine: NativeEngine? = null

    fun getOrInit(context: Context): NativeEngine {
        engine?.let { return it }
        synchronized(lock) {
            engine?.let { return it }
            val assetsDir = AssetExtractor.ensureExtracted(context.applicationContext)
            val userDictFile = File(context.applicationContext.filesDir, "user_dict_android.json")
            val deviceId = "android-${Build.MODEL.replace(" ", "_")}"
            val created = NativeEngine(
                assetsDir = assetsDir.absolutePath,
                userDictPath = userDictFile.absolutePath,
                deviceId = deviceId,
            )
            engine = created
            return created
        }
    }

    fun query(context: Context, rawInput: String, contextBeforeCursor: String, limit: Int = 96): QueryResponseDto {
        val rawJson = getOrInit(context).queryJson(rawInput, contextBeforeCursor, limit)
        return runCatching { gson.fromJson(rawJson, QueryResponseDto::class.java) }
            .getOrNull()
            ?: QueryResponseDto(rawInput = rawInput)
    }

    fun commit(context: Context, word: String, pinyinKey: String): Boolean {
        return getOrInit(context).commit(word, pinyinKey)
    }

    fun exportEncryptedSync(context: Context, passphrase: String): String {
        return getOrInit(context).exportEncryptedSync(passphrase)
    }

    fun importEncryptedSync(context: Context, envelopeJson: String, passphrase: String): Int {
        return getOrInit(context).importEncryptedSync(envelopeJson, passphrase)
    }
}
