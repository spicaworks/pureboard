package com.pureboard.ime.core

/**
 * PureBoard Rust 共享引擎 JNI 桥接包装类（对应 `libpureboard_ffi.so`）。
 */
class NativeEngine(
    assetsDir: String,
    userDictPath: String,
    deviceId: String,
) : AutoCloseable {

    private var nativeHandle: Long = nativeCreate(assetsDir, userDictPath, deviceId)

    init {
        check(nativeHandle != 0L) { "无法初始化 PureBoard NativeEngine（请检查词库与 ONNX 资产路径）" }
    }

    fun queryJson(rawInput: String, contextBeforeCursor: String, limit: Int = 8): String {
        check(nativeHandle != 0L) { "NativeEngine 已释放" }
        return nativeQuery(nativeHandle, rawInput, contextBeforeCursor, limit)
    }

    fun commit(word: String, pinyinKey: String): Boolean {
        check(nativeHandle != 0L) { "NativeEngine 已释放" }
        return nativeCommit(nativeHandle, word, pinyinKey) == 0
    }

    fun exportEncryptedSync(passphrase: String): String {
        check(nativeHandle != 0L) { "NativeEngine 已释放" }
        return nativeExportEncryptedSync(nativeHandle, passphrase)
    }

    fun importEncryptedSync(envelopeJson: String, passphrase: String): Int {
        check(nativeHandle != 0L) { "NativeEngine 已释放" }
        return nativeImportEncryptedSync(nativeHandle, envelope_json = envelopeJson, passphrase = passphrase)
    }

    override fun close() {
        if (nativeHandle != 0L) {
            nativeDestroy(nativeHandle)
            nativeHandle = 0L
        }
    }

    companion object {
        init {
            System.loadLibrary("pureboard_ffi")
        }

        @JvmStatic
        private external fun nativeCreate(
            assetsDir: String,
            userDictPath: String,
            deviceId: String,
        ): Long

        @JvmStatic
        private external fun nativeQuery(
            handle: Long,
            rawInput: String,
            contextBeforeCursor: String,
            limit: Int,
        ): String

        @JvmStatic
        private external fun nativeCommit(
            handle: Long,
            word: String,
            pinyinKey: String,
        ): Int

        @JvmStatic
        private external fun nativeExportEncryptedSync(
            handle: Long,
            passphrase: String,
        ): String

        @JvmStatic
        private external fun nativeImportEncryptedSync(
            handle: Long,
            envelope_json: String,
            passphrase: String,
        ): Int

        @JvmStatic
        private external fun nativeDestroy(handle: Long)
    }
}
