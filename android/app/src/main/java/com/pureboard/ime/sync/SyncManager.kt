package com.pureboard.ime.sync

import android.content.Context
import android.content.SharedPreferences
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.net.Uri
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.exifinterface.media.ExifInterface
import com.pureboard.ime.core.EngineHolder
import java.io.File
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import kotlin.math.max

/** 键盘视觉主题预设枚举。 */
enum class ThemePreset(val id: String, val displayName: String) {
    PURE_LIGHT("PURE_LIGHT", "纯净白"),
    PURE_DARK("PURE_DARK", "极夜黑"),
    TWILIGHT_GRADIENT("TWILIGHT_GRADIENT", "暮蓝渐变"),
    DYNAMIC("DYNAMIC", "动态莫奈"),
    CUSTOM_IMAGE("CUSTOM_IMAGE", "自定义壁纸");

    companion object {
        fun fromId(id: String?): ThemePreset =
            entries.firstOrNull { it.id == id } ?: PURE_LIGHT
    }
}

data class SyncSettings(
    val endpointUrl: String = "",
    val authBearer: String = "",
    val lastSyncSummary: String = "尚未同步",
    val hapticEnabled: Boolean = true,
    val keyPopupEnabled: Boolean = true,
    val showTelemetry: Boolean = false,
    // --- Gboard 审美与壁纸/全面屏适配配置 ---
    val themePreset: ThemePreset = ThemePreset.PURE_LIGHT,
    val keyBordersEnabled: Boolean = true,
    val bgScrimAlpha: Float = 0.42f,
    val showNumberRow: Boolean = true,
    val showSecondaryHints: Boolean = false,
    val bottomChinDp: Int = 38,
    val customBgVersion: Long = 0L,
)

/**
 * PureBoard 主题壁纸持久化与端到端加密同步管理器。
 */
object SyncManager {
    private const val PREFS_NAME = "pureboard_prefs"
    private const val KEY_ENDPOINT = "sync_endpoint"
    private const val KEY_TOKEN = "sync_token"
    private const val KEY_SUMMARY = "sync_summary"
    private const val KEY_HAPTIC = "pref_haptic"
    private const val KEY_POPUP = "pref_popup"
    private const val KEY_TELEMETRY = "pref_telemetry"

    private const val KEY_THEME_PRESET = "theme_preset"
    private const val KEY_BORDERS = "theme_key_borders"
    private const val KEY_SCRIM_ALPHA = "theme_bg_scrim_alpha"
    private const val KEY_NUMBER_ROW = "pref_show_number_row"
    private const val KEY_SECONDARY_HINTS = "pref_show_secondary_hints"
    private const val KEY_BOTTOM_CHIN = "pref_bottom_chin_dp"
    private const val KEY_CUSTOM_BG_VER = "theme_custom_bg_version"
    private const val KEY_INITIAL_BG_SEEDED = "theme_initial_bg_seeded"

    private const val CUSTOM_BG_DIR = "theme"
    private const val CUSTOM_BG_NAME = "custom_bg.jpg"
    private const val ASSET_DEFAULT_BG = "default_custom_bg.jpg"
    private const val MAX_BG_LONG_EDGE = 1600

    private val seedLock = Any()

    @Volatile
    var lastBgDiagError: String? = null
        private set

    fun ensureInitialWallpaperSeeded(context: Context) {
        val appCtx = context.applicationContext
        val prefs = appCtx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        if (prefs.getBoolean(KEY_INITIAL_BG_SEEDED, false)) {
            return
        }
        synchronized(seedLock) {
            if (prefs.getBoolean(KEY_INITIAL_BG_SEEDED, false)) {
                return
            }
            runCatching {
                val target = customBackgroundFile(appCtx)
                val tmp = File(target.parentFile, "$CUSTOM_BG_NAME.seed.tmp")
                appCtx.assets.open(ASSET_DEFAULT_BG).use { input ->
                    tmp.outputStream().use { output ->
                        input.copyTo(output, bufferSize = 32 * 1024)
                    }
                }
                if (target.exists()) target.delete()
                check(tmp.renameTo(target) && target.exists() && target.length() > 0L) {
                    "默认壁纸文件重命名失败"
                }
                prefs.edit()
                    .putBoolean(KEY_INITIAL_BG_SEEDED, true)
                    .putString(KEY_THEME_PRESET, ThemePreset.CUSTOM_IMAGE.id)
                    .putBoolean(KEY_BORDERS, false)
                    .putFloat(KEY_SCRIM_ALPHA, 0.38f)
                    .putLong(KEY_CUSTOM_BG_VER, System.currentTimeMillis())
                    .commit()
                lastBgDiagError = null
            }.onFailure { err ->
                lastBgDiagError = "seed: ${err.javaClass.simpleName}: ${err.message}"
            }
        }
    }

    fun customBackgroundFile(context: Context): File {
        val dir = File(context.applicationContext.filesDir, CUSTOM_BG_DIR)
        if (!dir.exists()) dir.mkdirs()
        return File(dir, CUSTOM_BG_NAME)
    }

    fun hasCustomBackground(context: Context): Boolean {
        val f = customBackgroundFile(context)
        return f.exists() && f.length() > 0L
    }

    fun registerPrefsListener(
        context: Context,
        listener: SharedPreferences.OnSharedPreferenceChangeListener,
    ) {
        context.applicationContext
            .getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            .registerOnSharedPreferenceChangeListener(listener)
    }

    fun unregisterPrefsListener(
        context: Context,
        listener: SharedPreferences.OnSharedPreferenceChangeListener,
    ) {
        context.applicationContext
            .getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            .unregisterOnSharedPreferenceChangeListener(listener)
    }

    /**
     * 安全采样并修正 EXIF 旋转角，将用户从相册挑选的 Uri 缩放到长边 <= 1600px 后持久化。
     */
    fun saveCustomBackground(context: Context, sourceUri: Uri): Result<File> {
        val resolver = context.applicationContext.contentResolver
        return saveBackgroundFromStreams(
            context = context,
            openStream = { resolver.openInputStream(sourceUri) },
            scrimAlpha = null,
        )
    }

    /**
     * 从本地文件流安全导入自定义键盘壁纸并自动切换为无边框自定义主题。
     */
    fun saveCustomBackgroundFromFile(
        context: Context,
        sourceFile: File,
        scrimAlpha: Float? = null,
    ): Result<File> {
        if (!sourceFile.exists() || sourceFile.length() <= 0L) {
            return Result.failure(IllegalArgumentException("壁纸源文件不存在或为空: ${sourceFile.name}"))
        }
        return saveBackgroundFromStreams(
            context = context,
            openStream = { sourceFile.inputStream() },
            scrimAlpha = scrimAlpha,
        )
    }

    /** 检查应用专属外部目录是否存在待导入壁纸，安全采样持久化后删除源文件，返回是否成功导入。 */
    fun consumeExternalWallpaperImport(context: Context, scrimAlpha: Float = 0.38f): Boolean {
        val extDir = context.applicationContext.getExternalFilesDir(null) ?: return false
        val importFile = File(extDir, "import_bg.img")
        if (!importFile.exists() || importFile.length() <= 0L) return false
        val res = saveCustomBackgroundFromFile(context.applicationContext, importFile, scrimAlpha = scrimAlpha)
        return if (res.isSuccess) {
            runCatching { importFile.delete() }
            true
        } else {
            false
        }
    }

    private fun saveBackgroundFromStreams(
        context: Context,
        openStream: () -> InputStream?,
        scrimAlpha: Float?,
    ): Result<File> = runCatching {
        val appCtx = context.applicationContext

        // 1. 先读取尺寸与 EXIF 方向
        val boundsOpts = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        openStream()?.use { input ->
            BitmapFactory.decodeStream(input, null, boundsOpts)
        } ?: throw IllegalStateException("无法读取所选图片")

        val rawW = boundsOpts.outWidth
        val rawH = boundsOpts.outHeight
        require(rawW > 0 && rawH > 0) { "无效的图片尺寸" }

        var sampleSize = 1
        val longest = max(rawW, rawH)
        while (longest / sampleSize > MAX_BG_LONG_EDGE * 2) {
            sampleSize *= 2
        }

        val decodeOpts = BitmapFactory.Options().apply {
            inSampleSize = sampleSize
            inPreferredConfig = Bitmap.Config.ARGB_8888
        }
        val decoded = openStream()?.use { input ->
            BitmapFactory.decodeStream(input, null, decodeOpts)
        } ?: throw IllegalStateException("图片解码失败")

        val exifAngle = openStream()?.use { input ->
            runCatching {
                val exif = ExifInterface(input)
                when (exif.getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)) {
                    ExifInterface.ORIENTATION_ROTATE_90 -> 90f
                    ExifInterface.ORIENTATION_ROTATE_180 -> 180f
                    ExifInterface.ORIENTATION_ROTATE_270 -> 270f
                    else -> 0f
                }
            }.getOrDefault(0f)
        } ?: 0f

        val curLong = max(decoded.width, decoded.height)
        val scale = if (curLong > MAX_BG_LONG_EDGE) MAX_BG_LONG_EDGE.toFloat() / curLong.toFloat() else 1f
        val matrix = Matrix().apply {
            if (scale < 1f) postScale(scale, scale)
            if (exifAngle != 0f) postRotate(exifAngle)
        }
        val finalBmp = if (!matrix.isIdentity) {
            Bitmap.createBitmap(decoded, 0, 0, decoded.width, decoded.height, matrix, true).also {
                if (it != decoded) decoded.recycle()
            }
        } else {
            decoded
        }

        val target = customBackgroundFile(appCtx)
        val tmp = File(target.parentFile, "$CUSTOM_BG_NAME.tmp")
        tmp.outputStream().use { out ->
            finalBmp.compress(Bitmap.CompressFormat.JPEG, 92, out)
        }
        finalBmp.recycle()
        if (target.exists()) target.delete()
        tmp.renameTo(target)

        val nextVer = System.currentTimeMillis()
        val editor = appCtx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit()
            .putString(KEY_THEME_PRESET, ThemePreset.CUSTOM_IMAGE.id)
            .putBoolean(KEY_BORDERS, false)
            .putLong(KEY_CUSTOM_BG_VER, nextVer)
        if (scrimAlpha != null) {
            editor.putFloat(KEY_SCRIM_ALPHA, scrimAlpha.coerceIn(0f, 0.85f))
        }
        editor.apply()

        target
    }

    fun clearCustomBackground(context: Context) {
        val f = customBackgroundFile(context)
        if (f.exists()) f.delete()
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit()
            .putString(KEY_THEME_PRESET, ThemePreset.PURE_LIGHT.id)
            .putBoolean(KEY_BORDERS, true)
            .putLong(KEY_CUSTOM_BG_VER, System.currentTimeMillis())
            .apply()
    }

    fun loadCustomBackgroundBitmap(context: Context): ImageBitmap? {
        val file = customBackgroundFile(context)
        if (!file.exists() || file.length() == 0L) return null
        return runCatching {
            BitmapFactory.decodeFile(file.absolutePath)?.asImageBitmap()
        }.onFailure { err ->
            lastBgDiagError = "decode: ${err.javaClass.simpleName}: ${err.message}"
        }.getOrNull()
    }

    fun loadSettings(context: Context): SyncSettings {
        ensureInitialWallpaperSeeded(context)
        val prefs = context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        return SyncSettings(
            endpointUrl = prefs.getString(KEY_ENDPOINT, "") ?: "",
            authBearer = prefs.getString(KEY_TOKEN, "") ?: "",
            lastSyncSummary = prefs.getString(KEY_SUMMARY, "尚未同步") ?: "尚未同步",
            hapticEnabled = prefs.getBoolean(KEY_HAPTIC, true),
            keyPopupEnabled = prefs.getBoolean(KEY_POPUP, true),
            showTelemetry = prefs.getBoolean(KEY_TELEMETRY, false),
            themePreset = ThemePreset.fromId(prefs.getString(KEY_THEME_PRESET, ThemePreset.PURE_LIGHT.id)),
            keyBordersEnabled = prefs.getBoolean(KEY_BORDERS, true),
            bgScrimAlpha = prefs.getFloat(KEY_SCRIM_ALPHA, 0.42f).coerceIn(0f, 0.85f),
            showNumberRow = prefs.getBoolean(KEY_NUMBER_ROW, true),
            showSecondaryHints = prefs.getBoolean(KEY_SECONDARY_HINTS, false),
            bottomChinDp = prefs.getInt(KEY_BOTTOM_CHIN, 38).coerceIn(0, 56),
            customBgVersion = prefs.getLong(KEY_CUSTOM_BG_VER, 0L),
        )
    }

    fun savePreferences(
        context: Context,
        hapticEnabled: Boolean,
        keyPopupEnabled: Boolean,
        showTelemetry: Boolean,
        showNumberRow: Boolean,
        showSecondaryHints: Boolean,
        bottomChinDp: Int,
    ) {
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit()
            .putBoolean(KEY_HAPTIC, hapticEnabled)
            .putBoolean(KEY_POPUP, keyPopupEnabled)
            .putBoolean(KEY_TELEMETRY, showTelemetry)
            .putBoolean(KEY_NUMBER_ROW, showNumberRow)
            .putBoolean(KEY_SECONDARY_HINTS, showSecondaryHints)
            .putInt(KEY_BOTTOM_CHIN, bottomChinDp.coerceIn(0, 56))
            .apply()
    }

    fun saveThemePreferences(
        context: Context,
        preset: ThemePreset,
        keyBordersEnabled: Boolean,
        bgScrimAlpha: Float,
    ) {
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit()
            .putString(KEY_THEME_PRESET, preset.id)
            .putBoolean(KEY_BORDERS, keyBordersEnabled)
            .putFloat(KEY_SCRIM_ALPHA, bgScrimAlpha.coerceIn(0f, 0.85f))
            .apply()
    }

    fun saveEndpoint(context: Context, endpointUrl: String, authBearer: String) {
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit()
            .putString(KEY_ENDPOINT, endpointUrl.trim())
            .putString(KEY_TOKEN, authBearer.trim())
            .apply()
    }

    private fun updateSummary(context: Context, msg: String) {
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit()
            .putString(KEY_SUMMARY, msg)
            .apply()
    }

    /** 先从远端拉取密文并无冲突合并，再上传本地加密快照（兼容 WebDAV PUT/GET 与自定义同步端点）。 */
    fun syncWithRemote(context: Context, passphrase: String): Result<String> = runCatching {
        val settings = loadSettings(context)
        require(settings.endpointUrl.startsWith("http")) { "请先填写合法的 http(s):// 同步端点 URL" }
        require(passphrase.length >= 4) { "端到端加密口令至少需要 4 个字符" }

        var mergedCount = 0
        val getConn = (URL(settings.endpointUrl).openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 8000
            readTimeout = 8000
            if (settings.authBearer.isNotEmpty()) {
                setRequestProperty("Authorization", "Bearer ${settings.authBearer}")
            }
        }
        val getCode = getConn.responseCode
        if (getCode in 200..299) {
            val remoteEnvelope = getConn.inputStream.bufferedReader(Charsets.UTF_8).readText().trim()
            if (remoteEnvelope.isNotEmpty()) {
                val res = EngineHolder.importEncryptedSync(context, remoteEnvelope, passphrase)
                require(res >= 0) { "解密合并远端快照失败（请确认两端加密口令一致）" }
                mergedCount = res
            }
        }
        getConn.disconnect()

        val sealed = EngineHolder.exportEncryptedSync(context, passphrase)
        require(sealed.isNotEmpty()) { "导出本地加密同步载荷失败" }

        val putConn = (URL(settings.endpointUrl).openConnection() as HttpURLConnection).apply {
            requestMethod = "PUT"
            doOutput = true
            connectTimeout = 8000
            readTimeout = 8000
            setRequestProperty("Content-Type", "application/json; charset=utf-8")
            if (settings.authBearer.isNotEmpty()) {
                setRequestProperty("Authorization", "Bearer ${settings.authBearer}")
            }
        }
        putConn.outputStream.use { it.write(sealed.toByteArray(Charsets.UTF_8)) }
        val putCode = putConn.responseCode
        putConn.disconnect()
        require(putCode in 200..299) { "上传加密快照失败: HTTP $putCode" }

        val summary = "同步成功：合并远端 $mergedCount 条，已加密上传 ${sealed.length} B"
        updateSummary(context, summary)
        summary
    }
}
