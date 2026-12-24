package com.pureboard.ime.service

import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.content.res.Configuration
import android.inputmethodservice.InputMethodService
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.platform.ComposeView
import androidx.compose.ui.platform.ViewCompositionStrategy
import androidx.core.view.WindowCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.LifecycleRegistry
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.setViewTreeLifecycleOwner
import androidx.lifecycle.setViewTreeViewModelStoreOwner
import androidx.savedstate.SavedStateRegistry
import androidx.savedstate.SavedStateRegistryController
import androidx.savedstate.SavedStateRegistryOwner
import androidx.savedstate.setViewTreeSavedStateRegistryOwner
import com.pureboard.ime.core.EngineHolder
import com.pureboard.ime.core.ImeActionKind
import com.pureboard.ime.core.ImeController
import com.pureboard.ime.core.ImeHostActions
import com.pureboard.ime.core.ImeUiState
import com.pureboard.ime.sync.SyncManager
import com.pureboard.ime.sync.ThemePreset
import com.pureboard.ime.ui.MainActivity
import com.pureboard.ime.ui.keyboard.PureBoardKeyboard
import com.pureboard.ime.ui.theme.PureBoardTheme
import java.io.FileDescriptor
import java.io.PrintWriter
import java.util.concurrent.Executors

/**
 * PureBoard 系统输入法核心服务：
 * - 开启全屏透明沉浸窗口，让自定义壁纸铺满导航栏区并预留安全下巴防系统切换球遮挡；
 * - 热加载相册自定义背景图与实时主题参数；
 * - 完整托管 Compose 所需的三套 ViewTreeOwner 生命周期。
 */
class PureBoardImeService :
    InputMethodService(),
    LifecycleOwner,
    ViewModelStoreOwner,
    SavedStateRegistryOwner,
    ImeHostActions {

    private val lifecycleRegistry = LifecycleRegistry(this)
    private val savedStateRegistryController = SavedStateRegistryController.create(this)
    private val store = ViewModelStore()

    override val lifecycle: Lifecycle
        get() = lifecycleRegistry
    override val viewModelStore: ViewModelStore
        get() = store
    override val savedStateRegistry: SavedStateRegistry
        get() = savedStateRegistryController.savedStateRegistry

    private val mainHandler = Handler(Looper.getMainLooper())
    private val bgExecutor = Executors.newSingleThreadExecutor()

    private var uiState by mutableStateOf(ImeUiState())
    private var hapticEnabled by mutableStateOf(true)
    private var keyPopupEnabled by mutableStateOf(true)
    private var showNumberRow by mutableStateOf(true)
    private var showSecondaryHints by mutableStateOf(false)
    private var bottomChinDp by mutableIntStateOf(38)

    private var themePreset by mutableStateOf(ThemePreset.PURE_LIGHT)
    private var keyBordersEnabled by mutableStateOf(true)
    private var bgScrimAlpha by mutableFloatStateOf(0.42f)
    private var customBgBitmap by mutableStateOf<ImageBitmap?>(null)
    private var loadedBgVersion: Long = -1L

    private var currentImeActionId: Int = EditorInfo.IME_ACTION_UNSPECIFIED

    private val clipboardHistory = ArrayDeque<String>(12)
    private var clipboardManager: ClipboardManager? = null
    private val clipListener = ClipboardManager.OnPrimaryClipChangedListener {
        captureClipboardSafely()
    }
    private val prefsListener = SharedPreferences.OnSharedPreferenceChangeListener { _, _ ->
        mainHandler.post { reloadSettingsAndTheme() }
    }

    private lateinit var controller: ImeController

    override fun onCreate() {
        super.onCreate()
        savedStateRegistryController.performRestore(null)
        lifecycleRegistry.handleLifecycleEvent(Lifecycle.Event.ON_CREATE)

        controller = ImeController(
            engineGateway = { rawInput, ctxBefore, limit ->
                EngineHolder.query(this, rawInput, ctxBefore, limit)
            },
            host = this,
            onStateChanged = { next -> uiState = next },
        )

        reloadSettingsAndTheme()
        bgExecutor.execute {
            runCatching { EngineHolder.getOrInit(applicationContext) }
            checkAndConsumeExternalWallpaperImport()
        }

        clipboardManager = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
        clipboardManager?.addPrimaryClipChangedListener(clipListener)
        SyncManager.registerPrefsListener(this, prefsListener)
        captureClipboardSafely(showBubble = false)
    }

    private fun applyEdgeToEdgeNavigationBar() {
        val win = window?.window ?: return
        WindowCompat.setDecorFitsSystemWindows(win, false)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            win.isNavigationBarContrastEnforced = false
        }
        syncSystemNavigationBarAppearance()
    }

    private fun syncSystemNavigationBarAppearance() {
        val win = window?.window ?: return
        val nightFlags = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
        val systemDark = nightFlags == Configuration.UI_MODE_NIGHT_YES
        val effectivePreset = if (
            themePreset == ThemePreset.CUSTOM_IMAGE &&
            customBgBitmap == null &&
            !SyncManager.hasCustomBackground(this)
        ) {
            ThemePreset.TWILIGHT_GRADIENT
        } else {
            themePreset
        }
        val isLightBoard = when (effectivePreset) {
            ThemePreset.PURE_LIGHT, ThemePreset.DYNAMIC -> !systemDark
            ThemePreset.PURE_DARK, ThemePreset.TWILIGHT_GRADIENT, ThemePreset.CUSTOM_IMAGE -> false
        }
        @Suppress("DEPRECATION")
        win.navigationBarColor = if (isLightBoard) {
            0xFFEFF1F5.toInt()
        } else {
            android.graphics.Color.TRANSPARENT
        }
        WindowCompat.getInsetsController(win, win.decorView).apply {
            isAppearanceLightNavigationBars = isLightBoard
            isAppearanceLightStatusBars = isLightBoard
        }
    }

    override fun onCreateInputView(): View {
        applyEdgeToEdgeNavigationBar()
        window?.window?.decorView?.let { decor ->
            decor.setViewTreeLifecycleOwner(this)
            decor.setViewTreeViewModelStoreOwner(this)
            decor.setViewTreeSavedStateRegistryOwner(this)
        }

        return ComposeView(this).apply {
            setViewTreeLifecycleOwner(this@PureBoardImeService)
            setViewTreeViewModelStoreOwner(this@PureBoardImeService)
            setViewTreeSavedStateRegistryOwner(this@PureBoardImeService)
            setViewCompositionStrategy(ViewCompositionStrategy.DisposeOnViewTreeLifecycleDestroyed)
            setContent {
                PureBoardTheme(
                    themePreset = themePreset,
                    keyBorders = keyBordersEnabled,
                    bgScrimAlpha = bgScrimAlpha,
                    hasCustomImage = customBgBitmap != null,
                ) {
                    PureBoardKeyboard(
                        state = uiState,
                        controller = controller,
                        customBackground = customBgBitmap,
                        hapticEnabled = hapticEnabled,
                        popupEnabled = keyPopupEnabled,
                        showNumberRow = showNumberRow,
                        showSecondaryHints = showSecondaryHints,
                        bottomChinDp = bottomChinDp,
                    )
                }
            }
        }
    }

    override fun onWindowShown() {
        super.onWindowShown()
        applyEdgeToEdgeNavigationBar()
    }

    override fun onStartInputView(info: EditorInfo?, restarting: Boolean) {
        super.onStartInputView(info, restarting)
        applyEdgeToEdgeNavigationBar()
        if (lifecycleRegistry.currentState.isAtLeast(Lifecycle.State.CREATED)) {
            lifecycleRegistry.handleLifecycleEvent(Lifecycle.Event.ON_START)
            lifecycleRegistry.handleLifecycleEvent(Lifecycle.Event.ON_RESUME)
        }

        reloadSettingsAndTheme()
        bgExecutor.execute { checkAndConsumeExternalWallpaperImport() }

        val actionId = (info?.imeOptions ?: 0) and EditorInfo.IME_MASK_ACTION
        currentImeActionId = actionId
        val actionKind = when (actionId) {
            EditorInfo.IME_ACTION_DONE -> ImeActionKind.DONE
            EditorInfo.IME_ACTION_GO -> ImeActionKind.GO
            EditorInfo.IME_ACTION_SEARCH -> ImeActionKind.SEARCH
            EditorInfo.IME_ACTION_SEND -> ImeActionKind.SEND
            EditorInfo.IME_ACTION_NEXT -> ImeActionKind.NEXT
            else -> ImeActionKind.ENTER
        }
        controller.setActionKind(actionKind)
        controller.resetComposingOnly()
        controller.refreshContextPredictions()
    }

    override fun onUpdateSelection(
        oldSelStart: Int,
        oldSelEnd: Int,
        newSelStart: Int,
        newSelEnd: Int,
        candidatesStart: Int,
        candidatesEnd: Int,
    ) {
        super.onUpdateSelection(oldSelStart, oldSelEnd, newSelStart, newSelEnd, candidatesStart, candidatesEnd)
        if (uiState.composingRaw.isEmpty() && uiState.selectedSegments.isEmpty()) {
            controller.refreshContextPredictions()
        }
    }

    private fun reloadSettingsAndTheme() {
        val prefs = SyncManager.loadSettings(this)
        hapticEnabled = prefs.hapticEnabled
        keyPopupEnabled = prefs.keyPopupEnabled
        showNumberRow = prefs.showNumberRow
        showSecondaryHints = prefs.showSecondaryHints
        bottomChinDp = prefs.bottomChinDp
        themePreset = prefs.themePreset
        keyBordersEnabled = prefs.keyBordersEnabled
        bgScrimAlpha = prefs.bgScrimAlpha
        controller.setShowTelemetry(prefs.showTelemetry)
        syncSystemNavigationBarAppearance()

        if (loadedBgVersion != prefs.customBgVersion) {
            val ver = prefs.customBgVersion
            bgExecutor.execute {
                val bmp = SyncManager.loadCustomBackgroundBitmap(applicationContext)
                mainHandler.post {
                    customBgBitmap = bmp
                    loadedBgVersion = ver
                    syncSystemNavigationBarAppearance()
                }
            }
        }
    }

    /** 检查应用专属外部目录是否存在待导入壁纸，安全采样持久化后即删除源文件并热刷新主题。 */
    private fun checkAndConsumeExternalWallpaperImport() {
        if (SyncManager.consumeExternalWallpaperImport(applicationContext, scrimAlpha = 0.38f)) {
            mainHandler.post { reloadSettingsAndTheme() }
        }
    }

    override fun dump(fd: FileDescriptor, fout: PrintWriter, args: Array<out String>?) {
        super.dump(fd, fout, args)
        val bgFile = SyncManager.customBackgroundFile(this)
        fout.println("  PureBoardRuntimeState:")
        fout.println("    themePreset=${themePreset.id} keyBorders=$keyBordersEnabled scrim=$bgScrimAlpha")
        fout.println(
            "    customBgLoaded=${customBgBitmap != null} " +
                "customBgSize=${customBgBitmap?.let { "${it.width}x${it.height}" } ?: "none"}",
        )
        fout.println(
            "    customBgFileExists=${bgFile.exists()} " +
                "customBgFileBytes=${if (bgFile.exists()) bgFile.length() else 0}",
        )
        SyncManager.lastBgDiagError?.let { err ->
            fout.println("    lastBgDiagError=$err")
        }
    }

    override fun onFinishInputView(finishingInput: Boolean) {
        controller.resetComposingOnly()
        if (lifecycleRegistry.currentState.isAtLeast(Lifecycle.State.STARTED)) {
            lifecycleRegistry.handleLifecycleEvent(Lifecycle.Event.ON_PAUSE)
            lifecycleRegistry.handleLifecycleEvent(Lifecycle.Event.ON_STOP)
        }
        super.onFinishInputView(finishingInput)
    }

    override fun onDestroy() {
        clipboardManager?.removePrimaryClipChangedListener(clipListener)
        SyncManager.unregisterPrefsListener(this, prefsListener)
        bgExecutor.shutdownNow()
        lifecycleRegistry.handleLifecycleEvent(Lifecycle.Event.ON_DESTROY)
        store.clear()
        super.onDestroy()
    }

    override fun getContextBeforeCursor(maxChars: Int): String {
        val ic = currentInputConnection ?: return ""
        return ic.getTextBeforeCursor(maxChars.coerceAtLeast(64), 0)?.toString() ?: ""
    }

    override fun setComposingText(text: String) {
        val ic = currentInputConnection ?: return
        ic.setComposingText(text, 1)
    }

    override fun commitText(text: String) {
        val ic = currentInputConnection ?: return
        ic.commitText(text, 1)
    }

    override fun deleteSurroundingChars(beforeLength: Int) {
        val ic = currentInputConnection ?: return
        if (beforeLength <= 1) {
            val selected = ic.getSelectedText(0)
            if (!selected.isNullOrEmpty()) {
                ic.commitText("", 1)
            } else {
                ic.deleteSurroundingText(1, 0)
            }
        } else {
            ic.deleteSurroundingText(beforeLength, 0)
        }
    }

    override fun deleteWordBeforeCursor() {
        val ic = currentInputConnection ?: return
        val before = ic.getTextBeforeCursor(32, 0)?.toString() ?: ""
        if (before.isEmpty()) return

        var idx = before.length
        while (idx > 0 && before[idx - 1].isWhitespace()) {
            idx--
        }
        if (idx == 0) {
            ic.deleteSurroundingText(before.length, 0)
            return
        }

        val lastCh = before[idx - 1]
        if (lastCh.isLetterOrDigit() && lastCh.code < 128) {
            while (idx > 0 && before[idx - 1].isLetterOrDigit() && before[idx - 1].code < 128) {
                idx--
            }
            ic.deleteSurroundingText((before.length - idx).coerceAtLeast(1), 0)
        } else {
            val step = (before.length - idx + 2).coerceAtMost(before.length)
            ic.deleteSurroundingText(step, 0)
        }
    }

    override fun moveCursorBy(steps: Int) {
        if (steps == 0) return
        val code = if (steps < 0) KeyEvent.KEYCODE_DPAD_LEFT else KeyEvent.KEYCODE_DPAD_RIGHT
        val repeat = kotlin.math.abs(steps).coerceAtMost(8)
        repeat(repeat) {
            sendDownUpKeyEvents(code)
        }
    }

    override fun performEditorAction(actionKind: ImeActionKind) {
        val ic = currentInputConnection
        if (ic != null &&
            currentImeActionId != EditorInfo.IME_ACTION_NONE &&
            currentImeActionId != EditorInfo.IME_ACTION_UNSPECIFIED &&
            actionKind != ImeActionKind.ENTER
        ) {
            ic.performEditorAction(currentImeActionId)
        } else {
            sendDownUpKeyEvents(KeyEvent.KEYCODE_ENTER)
        }
    }

    override fun recordCommit(word: String, pinyinKey: String) {
        bgExecutor.execute {
            runCatching { EngineHolder.commit(applicationContext, word, pinyinKey) }
        }
    }

    override fun openSettings() {
        val intent = Intent(this, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        startActivity(intent)
    }

    override fun openThemeSettings() {
        val intent = Intent(this, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            putExtra(MainActivity.EXTRA_FOCUS_THEME, true)
        }
        startActivity(intent)
    }

    override fun switchToNextInputMethod() {
        val imm = getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager
        imm?.showInputMethodPicker()
    }

    private fun captureClipboardSafely(showBubble: Boolean = true) {
        val cm = clipboardManager ?: return
        val clip = cm.primaryClip ?: return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            val sensitive = clip.description.extras?.getBoolean(
                ClipDescription.EXTRA_IS_SENSITIVE,
                false,
            ) == true
            if (sensitive) return
        }
        if (clip.itemCount <= 0) return
        val text = clip.getItemAt(0).coerceToText(this)?.toString()?.trim() ?: return
        if (text.isEmpty()) return
        val clipped = if (text.length > 4000) text.substring(0, 4000) else text

        clipboardHistory.remove(clipped)
        clipboardHistory.addFirst(clipped)
        while (clipboardHistory.size > 12) {
            clipboardHistory.removeAt(clipboardHistory.lastIndex)
        }
        val listCopy = clipboardHistory.toList()
        mainHandler.post {
            controller.updateClipboard(listCopy, if (showBubble) clipped else null)
        }
    }
}
