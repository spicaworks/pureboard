package com.pureboard.ime.ui

import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.provider.Settings
import android.view.inputmethod.InputMethodManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import com.pureboard.ime.core.EngineHolder
import com.pureboard.ime.core.ImeUiState
import com.pureboard.ime.service.PureBoardImeService
import com.pureboard.ime.sync.SyncManager
import com.pureboard.ime.sync.ThemePreset
import com.pureboard.ime.ui.keyboard.PureBoardKeyboard
import com.pureboard.ime.ui.theme.PureBoardTheme
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.roundToInt

/**
 * PureBoard 极简引导、Gboard 主题壁纸工作台与加密同步设置页。
 */
class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        setContent {
            PureBoardTheme {
                PureBoardSettingsScreen(hostLifecycle = this@MainActivity.lifecycle)
            }
        }
    }

    companion object {
        const val EXTRA_FOCUS_THEME = "extra_focus_theme"
    }
}

private fun checkImeEnabled(context: Context): Boolean {
    val imm = context.getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager ?: return false
    val pkg = context.packageName
    return imm.enabledInputMethodList.any { it.packageName == pkg }
}

private fun checkImeSelectedAsDefault(context: Context): Boolean {
    val current = Settings.Secure.getString(context.contentResolver, Settings.Secure.DEFAULT_INPUT_METHOD) ?: ""
    return current.startsWith(context.packageName) || current.contains(PureBoardImeService::class.java.simpleName)
}

@Composable
private fun PureBoardSettingsScreen(hostLifecycle: Lifecycle) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var isEnabled by remember { mutableStateOf(checkImeEnabled(context)) }
    var isDefault by remember { mutableStateOf(checkImeSelectedAsDefault(context)) }
    var testDraft by remember { mutableStateOf("") }

    val initialPrefs = remember { SyncManager.loadSettings(context) }
    var haptic by remember { mutableStateOf(initialPrefs.hapticEnabled) }
    var keyPopup by remember { mutableStateOf(initialPrefs.keyPopupEnabled) }
    var telemetry by remember { mutableStateOf(initialPrefs.showTelemetry) }
    var showNumberRow by remember { mutableStateOf(initialPrefs.showNumberRow) }
    var showSecondaryHints by remember { mutableStateOf(initialPrefs.showSecondaryHints) }
    var bottomChinDp by remember { mutableIntStateOf(initialPrefs.bottomChinDp) }

    var themePreset by remember { mutableStateOf(initialPrefs.themePreset) }
    var keyBorders by remember { mutableStateOf(initialPrefs.keyBordersEnabled) }
    var scrimAlpha by remember { mutableFloatStateOf(initialPrefs.bgScrimAlpha) }
    var customBgBitmap by remember { mutableStateOf<ImageBitmap?>(null) }
    var themeFeedback by remember { mutableStateOf("") }

    var endpoint by remember { mutableStateOf(initialPrefs.endpointUrl) }
    var bearer by remember { mutableStateOf(initialPrefs.authBearer) }
    var passphrase by remember { mutableStateOf("") }
    var syncStatus by remember { mutableStateOf(initialPrefs.lastSyncSummary) }

    // 初始化载入已保存的自定义背景预览（并兜底消费专属外部目录中的待导入壁纸）
    LaunchedEffect(Unit) {
        val imported = withContext(Dispatchers.IO) {
            SyncManager.consumeExternalWallpaperImport(context, scrimAlpha = 0.38f)
        }
        if (imported) {
            val updated = SyncManager.loadSettings(context)
            themePreset = updated.themePreset
            keyBorders = updated.keyBordersEnabled
            scrimAlpha = updated.bgScrimAlpha
        }
        customBgBitmap = withContext(Dispatchers.IO) {
            SyncManager.loadCustomBackgroundBitmap(context)
        }
    }

    DisposableEffect(hostLifecycle) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) {
                isEnabled = checkImeEnabled(context)
                isDefault = checkImeSelectedAsDefault(context)
                val latest = SyncManager.loadSettings(context)
                themePreset = latest.themePreset
                keyBorders = latest.keyBordersEnabled
                scrimAlpha = latest.bgScrimAlpha
                scope.launch {
                    customBgBitmap = withContext(Dispatchers.IO) {
                        SyncManager.loadCustomBackgroundBitmap(context)
                    }
                }
            }
        }
        hostLifecycle.addObserver(observer)
        onDispose { hostLifecycle.removeObserver(observer) }
    }

    // 相册壁纸选择器（Zero Storage Permission，系统 PhotoPicker）
    val photoPickerLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.PickVisualMedia(),
    ) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            val res = withContext(Dispatchers.IO) {
                SyncManager.saveCustomBackground(context, uri)
            }
            res.fold(
                onSuccess = {
                    customBgBitmap = withContext(Dispatchers.IO) {
                        SyncManager.loadCustomBackgroundBitmap(context)
                    }
                    themePreset = ThemePreset.CUSTOM_IMAGE
                    keyBorders = false
                    SyncManager.saveThemePreferences(context, themePreset, keyBorders, scrimAlpha)
                    themeFeedback = "壁纸已更换（下次弹出键盘自动生效）"
                },
                onFailure = { err ->
                    themeFeedback = "壁纸保存失败: ${err.message}"
                },
            )
        }
    }

    val exportLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.CreateDocument("application/json"),
    ) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        if (passphrase.length < 4) {
            syncStatus = "导出失败：请先输入至少 4 位端到端加密口令"
            return@rememberLauncherForActivityResult
        }
        scope.launch {
            val msg = withContext(Dispatchers.IO) {
                runCatching {
                    val sealed = EngineHolder.exportEncryptedSync(context, passphrase)
                    context.contentResolver.openOutputStream(uri)?.use { os ->
                        os.write(sealed.toByteArray(Charsets.UTF_8))
                    }
                    "已导出加密词库文件 (${sealed.length} B)"
                }.getOrElse { "导出失败: ${it.message}" }
            }
            syncStatus = msg
        }
    }

    val importLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocument(),
    ) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        if (passphrase.length < 4) {
            syncStatus = "导入失败：请先输入加密口令"
            return@rememberLauncherForActivityResult
        }
        scope.launch {
            val msg = withContext(Dispatchers.IO) {
                runCatching {
                    val raw = context.contentResolver.openInputStream(uri)?.bufferedReader(Charsets.UTF_8)?.readText()
                        ?: throw IllegalStateException("无法读取文件")
                    val merged = EngineHolder.importEncryptedSync(context, raw, passphrase)
                    require(merged >= 0) { "解密失败或口令不匹配" }
                    "成功从文件合并 $merged 条个人词频"
                }.getOrElse { "导入失败: ${it.message}" }
            }
            syncStatus = msg
        }
    }

    fun persistPrefs() {
        SyncManager.savePreferences(
            context = context,
            hapticEnabled = haptic,
            keyPopupEnabled = keyPopup,
            showTelemetry = telemetry,
            showNumberRow = showNumberRow,
            showSecondaryHints = showSecondaryHints,
            bottomChinDp = bottomChinDp,
        )
    }

    Scaffold { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text(
                text = "PureBoard 极简输入法",
                style = MaterialTheme.typography.headlineSmall,
                fontWeight = FontWeight.Bold,
            )

            // 1. 启用与即时试打卡片
            Card(
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text(
                        text = "系统启用：${if (isEnabled) "✓ 已启用" else "○ 未启用"}   " +
                            "设为默认：${if (isDefault) "✓ 已设为默认" else "○ 未设为默认"}",
                        style = MaterialTheme.typography.bodyMedium,
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(
                            onClick = { context.startActivity(Intent(Settings.ACTION_INPUT_METHOD_SETTINGS)) },
                            modifier = Modifier.weight(1f),
                        ) {
                            Text("1. 启用输入法")
                        }
                        OutlinedButton(
                            onClick = {
                                val imm = context.getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager
                                imm?.showInputMethodPicker()
                            },
                            modifier = Modifier.weight(1f),
                        ) {
                            Text("2. 切换默认")
                        }
                    }
                    OutlinedTextField(
                        value = testDraft,
                        onValueChange = { testDraft = it },
                        label = { Text("页内即时试打区（调好背景直接点击此处弹出体验）") },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }

            // 2. Gboard 主题与自定义背景工作台（含 1:1 实时键盘效果预览）
            Card(
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text(
                        text = "主题与自定义背景",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                    )

                    // 1:1 迷你真实键盘预览窗（底部垫高仅在预览取轻值以便框内美观）
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(14.dp)),
                    ) {
                        PureBoardTheme(
                            themePreset = themePreset,
                            keyBorders = keyBorders,
                            bgScrimAlpha = scrimAlpha,
                            hasCustomImage = customBgBitmap != null,
                        ) {
                            PureBoardKeyboard(
                                state = ImeUiState(),
                                controller = null,
                                customBackground = customBgBitmap,
                                hapticEnabled = false,
                                popupEnabled = false,
                                showNumberRow = showNumberRow,
                                showSecondaryHints = showSecondaryHints,
                                bottomChinDp = 10,
                            )
                        }
                    }

                    // 预设主题胶囊横排
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        ThemePreset.entries.forEach { preset ->
                            FilterChip(
                                selected = themePreset == preset,
                                onClick = {
                                    if (preset == ThemePreset.CUSTOM_IMAGE && customBgBitmap == null) {
                                        photoPickerLauncher.launch(
                                            PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                                        )
                                    } else {
                                        themePreset = preset
                                        if (preset == ThemePreset.CUSTOM_IMAGE || preset == ThemePreset.TWILIGHT_GRADIENT) {
                                            keyBorders = false
                                        }
                                        SyncManager.saveThemePreferences(context, themePreset, keyBorders, scrimAlpha)
                                    }
                                },
                                label = { Text(preset.displayName) },
                            )
                        }
                    }

                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(
                            onClick = {
                                photoPickerLauncher.launch(
                                    PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                                )
                            },
                            modifier = Modifier.weight(1f),
                        ) {
                            Text("从相册选背景图")
                        }
                        if (customBgBitmap != null) {
                            OutlinedButton(
                                onClick = {
                                    SyncManager.clearCustomBackground(context)
                                    customBgBitmap = null
                                    themePreset = ThemePreset.PURE_LIGHT
                                    keyBorders = true
                                    themeFeedback = "已清除自定义壁纸"
                                },
                            ) {
                                Text("清除壁纸")
                            }
                        }
                    }

                    if (themeFeedback.isNotEmpty()) {
                        Text(
                            text = themeFeedback,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.primary,
                        )
                    }

                    PreferenceSwitchRow("显示按键边框（壁纸推荐关闭）", keyBorders) {
                        keyBorders = it
                        SyncManager.saveThemePreferences(context, themePreset, keyBorders, scrimAlpha)
                    }

                    if (themePreset == ThemePreset.CUSTOM_IMAGE || themePreset == ThemePreset.TWILIGHT_GRADIENT) {
                        Column {
                            Text(
                                text = "背景暗化遮罩浓度：${(scrimAlpha * 100).roundToInt()}%",
                                style = MaterialTheme.typography.bodySmall,
                            )
                            Slider(
                                value = scrimAlpha,
                                onValueChange = { scrimAlpha = it },
                                onValueChangeFinished = {
                                    SyncManager.saveThemePreferences(context, themePreset, keyBorders, scrimAlpha)
                                },
                                valueRange = 0f..0.85f,
                            )
                        }
                    }
                }
            }

            // 3. 键盘布局与全面屏避让调节
            Card(
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(
                        text = "布局与手势偏好",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                    )
                    PreferenceSwitchRow("顶部独立数字行 (1-0)", showNumberRow) {
                        showNumberRow = it
                        persistPrefs()
                    }
                    PreferenceSwitchRow("字母右上角小符号角标（上滑手势始终可用）", showSecondaryHints) {
                        showSecondaryHints = it
                        persistPrefs()
                    }
                    PreferenceSwitchRow("按键微震动反馈", haptic) {
                        haptic = it
                        persistPrefs()
                    }
                    PreferenceSwitchRow("按键悬浮放大气泡", keyPopup) {
                        keyPopup = it
                        persistPrefs()
                    }
                    PreferenceSwitchRow("候选栏显示端侧耗时", telemetry) {
                        telemetry = it
                        persistPrefs()
                    }

                    Spacer(modifier = Modifier.height(4.dp))
                    Text(
                        text = "底部防系统地球键遮挡安全高度：${bottomChinDp} dp",
                        style = MaterialTheme.typography.bodySmall,
                    )
                    Slider(
                        value = bottomChinDp.toFloat(),
                        onValueChange = { bottomChinDp = it.roundToInt() },
                        onValueChangeFinished = { persistPrefs() },
                        valueRange = 0f..56f,
                    )
                }
            }

            // 4. AES-256-GCM 端到端加密 CRDT 同步
            Card(
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text(
                        text = "AES-256-GCM 加密词库同步",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                    )
                    OutlinedTextField(
                        value = passphrase,
                        onValueChange = { passphrase = it },
                        label = { Text("加密口令（至少 4 位）") },
                        visualTransformation = PasswordVisualTransformation(),
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = endpoint,
                        onValueChange = { endpoint = it },
                        label = { Text("WebDAV / 自建同步 URL（可选）") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = bearer,
                        onValueChange = { bearer = it },
                        label = { Text("Bearer Token（可选）") },
                        visualTransformation = PasswordVisualTransformation(),
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )

                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(
                            onClick = {
                                SyncManager.saveEndpoint(context, endpoint, bearer)
                                syncStatus = "正在端到端加密同步..."
                                scope.launch {
                                    val result = withContext(Dispatchers.IO) {
                                        SyncManager.syncWithRemote(context, passphrase)
                                    }
                                    syncStatus = result.fold(
                                        onSuccess = { it },
                                        onFailure = { "同步失败: ${it.message}" },
                                    )
                                }
                            },
                            modifier = Modifier.weight(1f),
                        ) {
                            Text("云同步")
                        }
                        OutlinedButton(
                            onClick = { exportLauncher.launch("pureboard_sync.enc.json") },
                            modifier = Modifier.weight(1f),
                        ) {
                            Text("导出密文")
                        }
                        OutlinedButton(
                            onClick = { importLauncher.launch(arrayOf("application/json", "*/*")) },
                            modifier = Modifier.weight(1f),
                        ) {
                            Text("导入密文")
                        }
                    }

                    Text(
                        text = "状态：$syncStatus",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }

            Spacer(modifier = Modifier.height(12.dp))
        }
    }
}

@Composable
private fun PreferenceSwitchRow(
    title: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Text(text = title, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
        Switch(checked = checked, onCheckedChange = onCheckedChange)
    }
}
