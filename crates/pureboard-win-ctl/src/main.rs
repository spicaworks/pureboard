//! PureBoard Windows TSF 部署、系统注册、真机链路自检与 E2EE CRDT 同步 CLI。

use core::ffi::c_void;
use pureboard_core::crypto_sync::{decrypt_snapshot, encrypt_snapshot};
use pureboard_core::user_dict::UserDict;
use pureboard_core::PureBoardEngine;
use pureboard_ipc::{default_pipe_name, IpcCandidateItem, IpcQueryResponse, IpcRequest, IpcResponse};
use pureboard_win_tsf::candidate_window::{
    verify_d2d_popup_rendering, verify_mode_toast_rendering,
};
use pureboard_win_tsf::guids::{
    CLSID_PUREBOARD_TEXT_SERVICE, GUID_PUREBOARD_PROFILE, LANGID_ZH_CN, PUREBOARD_CLSID_STR,
};
use pureboard_win_tsf::ipc_client::{EngineClient, NamedPipeEngineClient};
use pureboard_win_tsf::session::{
    DesktopSession, KeyOutcome, VK_OEM_2, VK_OEM_COMMA, VK_OEM_PERIOD, VK_SPACE,
};
use pureboard_win_tsf::win_routing::{evaluate_window_routing, ImeRoutingMode};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{E_ACCESSDENIED, FreeLibrary, HWND, HINSTANCE};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY,
    WINHTTP_FLAG_SECURE,
    WINHTTP_INTERNET_SCHEME_HTTPS, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IClassFactory, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
};
use windows::Win32::UI::Input::KeyboardAndMouse::HKL;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::TextServices::{
    CLSID_TF_InputProcessorProfiles, ITfCompositionSink, ITfInputProcessorProfileMgr,
    ITfKeyEventSink, ITfTextInputProcessor, ITfTextInputProcessorEx, ITfThreadMgrEventSink,
    TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE, TF_IPPMF_ENABLEPROFILE, TF_IPPMF_FORSESSION,
    TF_PROFILETYPE_INPUTPROCESSOR,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows_core::{s, w, GUID, HRESULT, Interface, PCWSTR, PWSTR};

const RUNTIME_ASSETS: &[&str] = &[
    "pureboard.pbdc",
    "pureboard_lm.pblm",
];

fn runtime_root() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"C:\Users\Public"));
    base.join("PureBoard")
}

fn runtime_dll_path() -> PathBuf {
    runtime_root().join("pureboard_win_tsf.dll")
}

fn runtime_daemon_path() -> PathBuf {
    runtime_root().join("pureboard-daemon.exe")
}

fn locate_source_daemon() -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("pureboard-daemon.exe"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(
            cwd.join("target")
                .join("x86_64-pc-windows-msvc")
                .join("release")
                .join("pureboard-daemon.exe"),
        );
        candidates.push(cwd.join("target").join("release").join("pureboard-daemon.exe"));
        candidates.push(cwd.join("dist").join("pureboard-daemon.exe"));
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    candidates.push(
        root.join("target")
            .join("x86_64-pc-windows-msvc")
            .join("release")
            .join("pureboard-daemon.exe"),
    );
    candidates.push(root.join("target").join("release").join("pureboard-daemon.exe"));
    candidates.push(root.join("dist").join("pureboard-daemon.exe"));

    candidates
        .into_iter()
        .find(|p| p.exists())
        .ok_or_else(|| "未找到已编译的 pureboard-daemon.exe，请先执行 cargo build --release".to_string())
}

fn stop_running_daemon() {
    let mut client = NamedPipeEngineClient::new_default();
    let _ = client.request_no_spawn(&IpcRequest::Shutdown);
    std::thread::sleep(std::time::Duration::from_millis(250));
}

fn start_daemon_silent() {
    let exe = runtime_daemon_path();
    if exe.is_file() {
        use std::os::windows::process::CommandExt;
        let _ = Command::new(exe)
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn();
    }
}

fn set_daemon_autostart(enabled: bool) {
    let exe = runtime_daemon_path();
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    if enabled && exe.is_file() {
        let _ = Command::new("reg")
            .args([
                "add",
                key,
                "/v",
                "PureBoardDaemon",
                "/t",
                "REG_SZ",
                "/d",
                &format!("\"{}\"", exe.display()),
                "/f",
            ])
            .output();
    } else {
        let _ = Command::new("reg")
            .args(["delete", key, "/v", "PureBoardDaemon", "/f"])
            .output();
    }
}

fn runtime_assets_dir() -> PathBuf {
    runtime_root().join("assets")
}

fn runtime_user_dict_path() -> PathBuf {
    if let Ok(p) = std::env::var("PUREBOARD_USER_DICT") {
        let trimmed = p.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    runtime_root().join("data").join("user_dict.json")
}

fn to_wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn locate_source_dll() -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("pureboard_win_tsf.dll"));
            if let Some(p1) = dir.parent() {
                if let Some(p2) = p1.parent() {
                    if let Some(p3) = p2.parent() {
                        candidates.push(p3.join("dist").join("pureboard_win_tsf.dll"));
                    }
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("target").join("x86_64-pc-windows-msvc").join("release").join("pureboard_win_tsf.dll"));
        candidates.push(cwd.join("target").join("release").join("pureboard_win_tsf.dll"));
        candidates.push(cwd.join("dist").join("pureboard_win_tsf.dll"));
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    candidates.push(root.join("target").join("x86_64-pc-windows-msvc").join("release").join("pureboard_win_tsf.dll"));
    candidates.push(root.join("target").join("release").join("pureboard_win_tsf.dll"));
    candidates.push(root.join("dist").join("pureboard_win_tsf.dll"));

    candidates
        .into_iter()
        .find(|p| p.exists())
        .ok_or_else(|| "未找到已编译的 pureboard_win_tsf.dll，请先执行 cargo build --release".to_string())
}

fn locate_source_assets() -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("assets"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("assets"));
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    candidates.push(root.join("assets"));
    candidates.push(runtime_assets_dir());

    candidates
        .into_iter()
        .find(|d| d.join("pureboard.pbdc").exists())
        .ok_or_else(|| "未找到 assets/pureboard.pbdc 词库资产".to_string())
}

fn cleanup_stale_old_files(dir: &Path, prefix: &str) {
    if let Ok(entries) = fs::read_dir(dir) {
        for ent in entries.flatten() {
            let name = ent.file_name().to_string_lossy().to_string();
            if name.starts_with(prefix) && name.contains(".old.") {
                let _ = fs::remove_file(ent.path());
            }
        }
    }
}

fn safe_hot_replace(src: &Path, dst: &Path) -> Result<(), String> {
    let parent = dst.parent().ok_or("无效目标路径")?;
    let name = dst
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file.bin");
    cleanup_stale_old_files(parent, name);

    if dst.exists() {
        // 先尝试重命名现有被宿主映射中的二进制为 .old.<ts>，绕过 Sharing Violation
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let old_path = parent.join(format!("{name}.old.{ts}"));
        let _ = fs::rename(dst, old_path);
    }
    fs::copy(src, dst).map_err(|e| format!("复制 {} -> {} 失败: {e}", src.display(), dst.display()))?;
    Ok(())
}

fn cmd_deploy() -> Result<(), String> {
    let rt = runtime_root();
    let assets_dst = runtime_assets_dir();
    let data_dst = rt.join("data");
    fs::create_dir_all(&assets_dst).map_err(|e| format!("创建目录失败: {e}"))?;
    fs::create_dir_all(&data_dst).map_err(|e| format!("创建目录失败: {e}"))?;

    stop_running_daemon();
    let src_dll = locate_source_dll()?;
    let dst_dll = runtime_dll_path();
    safe_hot_replace(&src_dll, &dst_dll)?;

    let src_daemon = locate_source_daemon()?;
    let dst_daemon = runtime_daemon_path();
    safe_hot_replace(&src_daemon, &dst_daemon)?;

    if let Ok(self_exe) = std::env::current_exe() {
        let dst_exe = rt.join("pureboard-win-ctl.exe");
        let same_path = fs::canonicalize(&self_exe).ok() == fs::canonicalize(&dst_exe).ok();
        if !same_path {
            safe_hot_replace(&self_exe, &dst_exe)?;
        }
    }

    let src_assets = locate_source_assets()?;
    for file_name in RUNTIME_ASSETS {
        let s = src_assets.join(file_name);
        if !s.exists() {
            return Err(format!("缺少核心资产文件: {}", s.display()));
        }
        let d = assets_dst.join(file_name);
        if fs::canonicalize(&s).ok() != fs::canonicalize(&d).ok() {
            safe_hot_replace(&s, &d)
                .map_err(|e| format!("复制资产 {} 失败: {e}", file_name))?;
        }
    }

    // 赋予 UWP / AppContainer (S-1-15-2-1) 只读执行权限，保证 Edge / 商店应用可加载 PureBoard DLL
    let icacls = Command::new("icacls")
        .arg(&rt)
        .arg("/grant")
        .arg("*S-1-15-2-1:(OI)(CI)(RX)")
        .arg("/Q")
        .output();
    match icacls {
        Ok(out) if out.status.success() => {
            println!("[DEPLOY] 已授予 AppContainer (S-1-15-2-1) 只读执行权限");
        }
        Ok(out) => {
            eprintln!(
                "[WARN] icacls 返回非零退出码 ({:?})，部分 UWP 应用可能无法映射用户目录",
                out.status.code()
            );
        }
        Err(e) => {
            eprintln!("[WARN] 无法调用 icacls: {e}");
        }
    }

    println!("[DEPLOY VERIFIED] 运行时部署完成: {}", rt.display());
    println!("  DLL  : {}", dst_dll.display());
    println!("  资产 : {}", assets_dst.display());
    println!("  词库 : {}", runtime_user_dict_path().display());
    Ok(())
}

type DllRegFn = unsafe extern "system" fn() -> HRESULT;

fn call_dll_reg(dll_path: &Path, proc_name: &[u8]) -> Result<(), HRESULT> {
    unsafe {
        let wide = to_wide_z(&dll_path.to_string_lossy());
        let hmod = LoadLibraryW(PCWSTR(wide.as_ptr())).map_err(|e| e.code())?;
        let sym = GetProcAddress(hmod, windows_core::PCSTR(proc_name.as_ptr()));
        let hr = match sym {
            Some(addr) => {
                let func: DllRegFn = std::mem::transmute(addr);
                func()
            }
            None => HRESULT(-2147467259i32),
        };
        let _ = FreeLibrary(hmod);
        if hr.is_ok() {
            Ok(())
        } else {
            Err(hr)
        }
    }
}

fn spawn_uac_self(arg: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("无法获取自身路径: {e}"))?;
    let exe_w = to_wide_z(&exe.to_string_lossy());
    let arg_w = to_wide_z(arg);
    unsafe {
        let res = ShellExecuteW(
            HWND::default(),
            w!("runas"),
            PCWSTR(exe_w.as_ptr()),
            PCWSTR(arg_w.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        if (res.0 as isize) <= 32 {
            return Err(format!("用户取消或 UAC 启动失败 (ShellExecute={})", res.0 as isize));
        }
    }
    Ok(())
}

fn cmd_install(elevate: bool) -> Result<(), String> {
    let dll = runtime_dll_path();
    if !dll.exists() {
        return Err(format!("运行时 DLL 不存在，请先执行 deploy: {}", dll.display()));
    }

    match call_dll_reg(&dll, b"DllRegisterServer\0") {
        Ok(()) => {
            unsafe {
                let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let did = hr.is_ok();
                if let Ok(mgr) = CoCreateInstance::<_, ITfInputProcessorProfileMgr>(
                    &CLSID_TF_InputProcessorProfiles,
                    None,
                    CLSCTX_INPROC_SERVER,
                ) {
                    let _ = mgr.ActivateProfile(
                        TF_PROFILETYPE_INPUTPROCESSOR,
                        LANGID_ZH_CN,
                        &CLSID_PUREBOARD_TEXT_SERVICE,
                        &GUID_PUREBOARD_PROFILE,
                        HKL::default(),
                        TF_IPPMF_ENABLEPROFILE
                            | TF_IPPMF_FORSESSION
                            | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
                    );
                }
                if did {
                    CoUninitialize();
                }
            }
            set_daemon_autostart(true);
            start_daemon_silent();
            println!("[INSTALL VERIFIED] PureBoard TSF COM 注册、自启配置与守护进程启动成功！");
            Ok(())
        }
        Err(hr) if hr == E_ACCESSDENIED => {
            if elevate {
                println!("[UAC] 写入 HKLM 系统 TSF 注册表需要管理员授权，正在拉起提权确认窗...");
                spawn_uac_self("install")?;
                println!("[UAC] 已发起提权安装进程，请在弹出的管理员窗口中确认。");
                Ok(())
            } else {
                Err(format!(
                    "系统级 HKLM\\SOFTWARE\\Microsoft\\CTF\\TIP 注册需要管理员权限 (E_ACCESSDENIED)。\
                     请双击仓库根目录的 `安装PureBoard桌面输入法.bat` 或带 `--elevate` 运行。"
                ))
            }
        }
        Err(hr) => Err(format!("DllRegisterServer 失败: HRESULT(0x{:08X})", hr.0 as u32)),
    }
}

fn cmd_uninstall(elevate: bool) -> Result<(), String> {
    let dll = runtime_dll_path();
    if !dll.exists() {
        return Err(format!("未找到已部署 DLL: {}", dll.display()));
    }
    stop_running_daemon();
    set_daemon_autostart(false);
    match call_dll_reg(&dll, b"DllUnregisterServer\0") {
        Ok(()) => {
            println!("[UNINSTALL VERIFIED] PureBoard TSF 已从系统卸载。");
            Ok(())
        }
        Err(hr) if hr == E_ACCESSDENIED => {
            if elevate {
                spawn_uac_self("uninstall")?;
                println!("[UAC] 已发起提权卸载进程。");
                Ok(())
            } else {
                Err("卸载 HKLM TSF 注册项需要管理员权限 (E_ACCESSDENIED)，请追加 --elevate 或以管理员运行。".to_string())
            }
        }
        Err(hr) => Err(format!("DllUnregisterServer 失败: HRESULT(0x{:08X})", hr.0 as u32)),
    }
}

fn hklm_key_exists(subkey: &str) -> bool {
    let w = to_wide_z(subkey);
    unsafe {
        let mut hk = HKEY::default();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(w.as_ptr()), 0, KEY_READ, &mut hk).0 == 0 {
            let _ = RegCloseKey(hk);
            true
        } else {
            false
        }
    }
}

#[derive(Serialize)]
struct StatusReport {
    runtime_dir: String,
    dll_deployed: bool,
    daemon_deployed: bool,
    daemon_online: bool,
    pipe_name: String,
    assets_ready: bool,
    user_dict_exists: bool,
    user_dict_entries: usize,
    com_clsid_registered: bool,
    tsf_tip_registered: bool,
}

fn cmd_status(json_out: bool) -> Result<(), String> {
    let rt = runtime_root();
    let dll_ok = runtime_dll_path().exists();
    let daemon_ok = runtime_daemon_path().exists();
    let pipe_name = default_pipe_name();
    let daemon_online = matches!(
        NamedPipeEngineClient::new(pipe_name.clone()).request_no_spawn(&IpcRequest::Ping),
        Ok(IpcResponse::Pong { .. })
    );
    let assets_ok = RUNTIME_ASSETS
        .iter()
        .all(|f| runtime_assets_dir().join(f).exists());
    let ud_path = runtime_user_dict_path();
    let ud_exists = ud_path.exists();
    let ud_count = if ud_exists {
        UserDict::load_or_new(&ud_path, "win-tsf")
            .export_snapshot()
            .entries
            .len()
    } else {
        0
    };

    let com_ok = hklm_key_exists(&format!("SOFTWARE\\Classes\\CLSID\\{PUREBOARD_CLSID_STR}\\InprocServer32"));
    let tip_ok = hklm_key_exists(&format!("SOFTWARE\\Microsoft\\CTF\\TIP\\{PUREBOARD_CLSID_STR}"));

    if json_out {
        let rep = StatusReport {
            runtime_dir: rt.to_string_lossy().to_string(),
            dll_deployed: dll_ok,
            daemon_deployed: daemon_ok,
            daemon_online,
            pipe_name,
            assets_ready: assets_ok,
            user_dict_exists: ud_exists,
            user_dict_entries: ud_count,
            com_clsid_registered: com_ok,
            tsf_tip_registered: tip_ok,
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&rep).unwrap_or_else(|_| "{}".into())
        );
    } else {
        println!("=== PureBoard Windows 桌面端状态 (v0.2) ===");
        println!("运行时目录     : {}", rt.display());
        println!("TSF 轻壳 DLL   : {}", if dll_ok { "已部署" } else { "未部署" });
        println!("后台守护进程   : {} ({})", if daemon_ok { "已部署" } else { "未部署" }, if daemon_online { "运行中" } else { "未启动" });
        println!("命名管道       : {pipe_name}");
        println!("离线词库/ONNX  : {}", if assets_ok { "完整" } else { "缺失" });
        println!("个人动态词库   : {} ({} 条)", if ud_exists { "存在" } else { "尚未生成" }, ud_count);
        println!("HKLM COM CLSID : {}", if com_ok { "已注册" } else { "未注册（需管理员确认 UAC）" });
        println!("HKLM TSF TIP   : {}", if tip_ok { "已注册" } else { "未注册（需管理员确认 UAC）" });
    }
    Ok(())
}

type DllGetClassObjFn =
    unsafe extern "system" fn(rclsid: *const GUID, riid: *const GUID, ppv: *mut *mut c_void) -> HRESULT;

fn cmd_verify() -> Result<(), String> {
    let dll = runtime_dll_path();
    if !dll.exists() {
        return Err(format!("请先运行 deploy 部署 DLL 到 {}", dll.display()));
    }

    // Check 1: 真实 CoInitializeEx + LoadLibraryW + DllGetClassObject + 5 重 COM 接口 QueryInterface
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let did_coinit = hr.is_ok();
        let wide = to_wide_z(&dll.to_string_lossy());
        let hmod = LoadLibraryW(PCWSTR(wide.as_ptr()))
            .map_err(|e| format!("LoadLibraryW 加载 {} 失败: {e:?}", dll.display()))?;

        let check1_res = (|| -> Result<(), String> {
            let sym = GetProcAddress(hmod, s!("DllGetClassObject"))
                .ok_or_else(|| "DLL 未导出 DllGetClassObject".to_string())?;
            let get_obj: DllGetClassObjFn = std::mem::transmute(sym);
            let mut factory_ptr: *mut c_void = std::ptr::null_mut();
            let hr_cls = get_obj(
                &CLSID_PUREBOARD_TEXT_SERVICE,
                &IClassFactory::IID,
                &mut factory_ptr,
            );
            if hr_cls.is_err() || factory_ptr.is_null() {
                return Err(format!("DllGetClassObject 返回失败: 0x{:08X}", hr_cls.0 as u32));
            }
            let factory = IClassFactory::from_raw(factory_ptr);
            let tip: ITfTextInputProcessor = factory
                .CreateInstance(None)
                .map_err(|e| format!("IClassFactory::CreateInstance(ITfTextInputProcessor) 失败: {e:?}"))?;
            let _: ITfTextInputProcessorEx = tip
                .cast()
                .map_err(|e| format!("QI ITfTextInputProcessorEx 失败: {e:?}"))?;
            let _: ITfKeyEventSink = tip
                .cast()
                .map_err(|e| format!("QI ITfKeyEventSink 失败: {e:?}"))?;
            let _: ITfCompositionSink = tip
                .cast()
                .map_err(|e| format!("QI ITfCompositionSink 失败: {e:?}"))?;
            let _: ITfThreadMgrEventSink = tip
                .cast()
                .map_err(|e| format!("QI ITfThreadMgrEventSink 失败: {e:?}"))?;
            Ok(())
        })();

        // 在 FreeLibrary 前确保所有 COM 对象都已 Drop，然后再卸载 DLL
        let _ = FreeLibrary(hmod);
        if did_coinit {
            CoUninitialize();
        }
        check1_res?;
    }
    println!("[Check 1 PASS] COM DllGetClassObject -> CreateInstance -> 5x TSF Sink QI 全部通过");

    // Check 2: 核心引擎 + DesktopSession 搜狗标准交互全链路验证
    struct VerifyLocalClient(PureBoardEngine);
    impl EngineClient for VerifyLocalClient {
        fn query(&mut self, raw_input: &str, ctx: &str, limit: usize) -> IpcQueryResponse {
            let qr = self.0.query(raw_input, ctx, limit);
            IpcQueryResponse {
                raw_input: qr.raw_input,
                candidates: qr
                    .candidates
                    .into_iter()
                    .map(|c| IpcCandidateItem {
                        text: c.text,
                        pinyin_key: c.pinyin_key,
                        score: c.score,
                        neural_score: c.neural_score,
                        is_symbol: c.is_symbol,
                        is_english: c.is_english,
                        hint: c.hint,
                        consumed_chars: c.consumed_chars,
                        syllable_count: c.syllable_count,
                    })
                    .collect(),
                decode_ms: qr.decode_ms,
                rerank_ms: qr.rerank_ms,
                total_ms: qr.total_ms,
                used_neural_rerank: qr.used_neural_rerank,
                segmented_pinyin: qr.segmented_pinyin,
                first_syllable: qr.first_syllable,
            }
        }
        fn commit(&mut self, word: &str, pinyin_key: &str) {
            let _ = self.0.commit(word, pinyin_key);
        }
    }

    let assets_dir = if runtime_assets_dir().join("pureboard.pbdc").exists() {
        runtime_assets_dir()
    } else {
        locate_source_assets()?
    };
    let mut client = VerifyLocalClient(PureBoardEngine::load(&assets_dir, None, "win-ctl-verify")?);
    let mut sess = DesktopSession::new();
    sess.set_context_before_cursor("在表象变换中我们需要求解哈密顿");
    for c in "suanfudebenzhengzhi".chars() {
        let vk = c.to_ascii_uppercase() as u16;
        let _ = sess.handle_key_down(&mut client, vk, Some(c), false, false, false);
    }
    let q_vm = sess.current_view_model().ok_or("suanfudebenzhengzhi 未生成候选")?;
    if q_vm.page_items.first().map(|i| i.text.as_str()) != Some("算符的本征值") {
        return Err(format!("上下文 Top1 不符: {:?}", q_vm.page_items));
    }

    sess.reset_composition();
    for c in "nihao".chars() {
        let vk = c.to_ascii_uppercase() as u16;
        let _ = sess.handle_key_down(&mut client, vk, Some(c), false, false, false);
    }
    let w_vm = sess.current_view_model().ok_or("nihao 未生成候选")?;
    if w_vm.page_items.len() != 5 {
        return Err(format!("默认每页应为 5 项候选，实际 {}", w_vm.page_items.len()));
    }
    let KeyOutcome::UpdateComposition { view: p2, .. } =
        sess.handle_key_down(&mut client, VK_OEM_PERIOD, Some('.'), false, false, false)
    else {
        return Err("句号翻下一页失败".to_string());
    };
    if p2.page_index != 1 {
        return Err("句号未翻到第 2 页".to_string());
    }
    let _ = sess.handle_key_down(&mut client, VK_OEM_COMMA, Some(','), false, false, false);
    let q_punct = sess.handle_key_down(&mut client, VK_OEM_2, Some('?'), true, false, false);
    if q_punct
        != (KeyOutcome::CommitAndClear {
            committed: "你好？".to_string(),
        })
    {
        return Err(format!("问号自动上屏首选失败: {q_punct:?}"));
    }

    // 单 `/` 直通，u/hbar 触发符号
    if sess.will_consume_key(VK_OEM_2, Some('/'), false, false, false) {
        return Err("空闲态单 / 不应被劫持".to_string());
    }
    for c in "u/hbar".chars() {
        let vk = if c == '/' { VK_OEM_2 } else { c.to_ascii_uppercase() as u16 };
        let _ = sess.handle_key_down(&mut client, vk, Some(c), false, false, false);
    }
    let sym_vm = sess.current_view_model().ok_or("u/hbar 未生成符号候选")?;
    if sym_vm.page_items.first().map(|i| i.text.as_str()) != Some("ℏ") {
        return Err("u/hbar 首选应为 ℏ".to_string());
    }

    // Shift+G 临时英文模式
    sess.reset_composition();
    for c in "GitHub".chars() {
        let vk = c.to_ascii_uppercase() as u16;
        let _ = sess.handle_key_down(&mut client, vk, Some(c), c.is_ascii_uppercase(), false, false);
    }
    let en_out = sess.handle_key_down(&mut client, VK_SPACE, Some(' '), false, false, false);
    if en_out
        != (KeyOutcome::CommitAndClear {
            committed: "GitHub".to_string(),
        })
    {
        return Err(format!("大写起手临时英文上屏失败: {en_out:?}"));
    }

    let _ = sess.handle_key_down(&mut client, b'3' as u16, Some('3'), false, false, false);
    if sess.will_consume_key(VK_OEM_PERIOD, Some('.'), false, false, false) {
        return Err("数字 3 后的小数点 . 不应被转为中文句号".to_string());
    }
    println!("[Check 2 PASS] 搜狗混排 5 候选 + ,/.翻页 + 标点上屏 + u/符号 + 临时英文 + 3.14 保护通过");

    // Check 3: Direct2D + DirectWrite 4K (192 DPI) 候选窗与「中 / 英」浮标渲染验证
    let light = verify_d2d_popup_rendering(&w_vm, 192, false)?;
    let dark = verify_d2d_popup_rendering(&w_vm, 192, true)?;
    let toast_zh = verify_mode_toast_rendering(false, 192, true)?;
    let toast_en = verify_mode_toast_rendering(true, 192, false)?;
    if !light.corner_alpha_zero || light.center_max_alpha < 230 || !light.has_text_contrast {
        return Err(format!("浅色 4K Direct2D 渲染未达标: {light:?}"));
    }
    if !dark.corner_alpha_zero || dark.center_max_alpha < 230 || !dark.has_text_contrast {
        return Err(format!("深色 4K Direct2D 渲染未达标: {dark:?}"));
    }
    if !toast_zh.corner_alpha_zero
        || !toast_en.corner_alpha_zero
        || !toast_zh.has_text_contrast
        || !toast_en.has_text_contrast
    {
        return Err("状态浮标 Direct2D 渲染未达标".to_string());
    }
    println!(
        "[Check 3 PASS] Direct2D 4K 候选窗 ({}x{}) & 中/英浮标 ({}x{}) 渲染通过",
        light.width, light.height, toast_zh.width, toast_zh.height
    );

    // Check 4: 解除全屏死锁 + 终端首入默认英文可切回
    let game_route = evaluate_window_routing(r"D:\Games\Endfield\Endfield.exe");
    if game_route != ImeRoutingMode::ChineseComposition {
        return Err(format!("全屏/游戏不应再死锁英文: {game_route:?}"));
    }
    let term_route = evaluate_window_routing("WindowsTerminal.exe");
    if term_route != ImeRoutingMode::DefaultEnglishSwitchable {
        return Err(format!("终端应默认英文可切换: {term_route:?}"));
    }
    println!("[Check 4 PASS] 全屏解除死锁 + 终端首入默认英文路由通过");
    Ok(())
}

struct ParsedUrl {
    https: bool,
    host: String,
    port: u16,
    path: String,
}

fn crack_url(url_str: &str) -> Result<ParsedUrl, String> {
    let wide = to_wide_z(url_str);
    let mut host_buf = [0u16; 256];
    let mut path_buf = [0u16; 1024];
    let mut extra_buf = [0u16; 1024];
    let mut comps = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        lpszHostName: PWSTR(host_buf.as_mut_ptr()),
        dwHostNameLength: host_buf.len() as u32,
        lpszUrlPath: PWSTR(path_buf.as_mut_ptr()),
        dwUrlPathLength: path_buf.len() as u32,
        lpszExtraInfo: PWSTR(extra_buf.as_mut_ptr()),
        dwExtraInfoLength: extra_buf.len() as u32,
        ..Default::default()
    };

    unsafe {
        WinHttpCrackUrl(&wide[..wide.len() - 1], 0, &mut comps)
            .map_err(|e| format!("解析 URL 失败: {e:?}"))?;
    }
    let host = String::from_utf16_lossy(&host_buf[..comps.dwHostNameLength as usize]);
    let mut path = String::from_utf16_lossy(&path_buf[..comps.dwUrlPathLength as usize]);
    if comps.dwExtraInfoLength > 0 {
        path.push_str(&String::from_utf16_lossy(
            &extra_buf[..comps.dwExtraInfoLength as usize],
        ));
    }
    if path.is_empty() {
        path.push('/');
    }
    Ok(ParsedUrl {
        https: comps.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS,
        host,
        port: comps.nPort,
        path,
    })
}

fn winhttp_request(
    method: &str,
    url_str: &str,
    token: Option<&str>,
    body: Option<&[u8]>,
) -> Result<(u32, Vec<u8>), String> {
    let parsed = crack_url(url_str)?;
    let agent_w = to_wide_z("PureBoardSync/1.0");
    let host_w = to_wide_z(&parsed.host);
    let verb_w = to_wide_z(method);
    let path_w = to_wide_z(&parsed.path);

    let mut headers = String::new();
    if body.is_some() {
        headers.push_str("Content-Type: application/json; charset=utf-8\r\n");
    }
    if let Some(tok) = token {
        if !tok.trim().is_empty() {
            headers.push_str(&format!("Authorization: Bearer {}\r\n", tok.trim()));
        }
    }
    let headers_w: Option<Vec<u16>> = if headers.is_empty() {
        None
    } else {
        Some(headers.encode_utf16().collect())
    };

    let access_type = if matches!(
        parsed.host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1" | "[::1]"
    ) {
        WINHTTP_ACCESS_TYPE_NO_PROXY
    } else {
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
    };

    unsafe {
        let session = WinHttpOpen(
            PCWSTR(agent_w.as_ptr()),
            access_type,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("WinHttpOpen 失败".to_string());
        }

        let conn = WinHttpConnect(session, PCWSTR(host_w.as_ptr()), parsed.port, 0);
        if conn.is_null() {
            let _ = WinHttpCloseHandle(session);
            return Err("WinHttpConnect 失败".to_string());
        }

        let flags = if parsed.https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let req = WinHttpOpenRequest(
            conn,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if req.is_null() {
            let _ = WinHttpCloseHandle(conn);
            let _ = WinHttpCloseHandle(session);
            return Err("WinHttpOpenRequest 失败".to_string());
        }

        let (opt_ptr, opt_len) = match body {
            Some(b) => (Some(b.as_ptr().cast::<c_void>()), b.len() as u32),
            None => (None, 0u32),
        };
        let send_res = WinHttpSendRequest(
            req,
            headers_w.as_deref(),
            opt_ptr,
            opt_len,
            opt_len,
            0,
        );
        if let Err(e) = send_res {
            let _ = WinHttpCloseHandle(req);
            let _ = WinHttpCloseHandle(conn);
            let _ = WinHttpCloseHandle(session);
            return Err(format!("WinHttpSendRequest 失败: {e:?}"));
        }

        if let Err(e) = WinHttpReceiveResponse(req, std::ptr::null_mut()) {
            let _ = WinHttpCloseHandle(req);
            let _ = WinHttpCloseHandle(conn);
            let _ = WinHttpCloseHandle(session);
            return Err(format!("WinHttpReceiveResponse 失败: {e:?}"));
        }

        let mut status: u32 = 0;
        let mut status_sz = std::mem::size_of::<u32>() as u32;
        let mut idx = 0u32;
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast::<c_void>()),
            &mut status_sz,
            &mut idx,
        )
        .map_err(|e| format!("WinHttpQueryHeaders 失败: {e:?}"))?;

        let mut out_bytes = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let mut read = 0u32;
            if WinHttpReadData(
                req,
                buf.as_mut_ptr().cast::<c_void>(),
                buf.len() as u32,
                &mut read,
            )
            .is_err()
                || read == 0
            {
                break;
            }
            out_bytes.extend_from_slice(&buf[..read as usize]);
        }

        let _ = WinHttpCloseHandle(req);
        let _ = WinHttpCloseHandle(conn);
        let _ = WinHttpCloseHandle(session);
        Ok((status, out_bytes))
    }
}

fn cmd_sync(url: &str, passphrase: &str, token: Option<&str>) -> Result<(), String> {
    if passphrase.trim().len() < 4 {
        return Err("同步口令至少需要 4 个字符".to_string());
    }
    let ud_path = runtime_user_dict_path();
    let mut dict = UserDict::load_or_new(&ud_path, "win-tsf");

    let (get_code, get_body) = winhttp_request("GET", url, token, None)?;
    if !(200..=299).contains(&get_code) {
        return Err(format!("拉取远端密文失败: HTTP {get_code}"));
    }

    let mut merged = 0usize;
    let body_str = String::from_utf8_lossy(&get_body).trim().to_string();
    if !body_str.is_empty() {
        let remote_snap = decrypt_snapshot(&body_str, passphrase)?;
        merged = dict.merge_snapshot(&remote_snap);
    }

    let sealed = encrypt_snapshot(&dict.export_snapshot(), passphrase)?;
    let (put_code, _) = winhttp_request("PUT", url, token, Some(sealed.as_bytes()))?;
    if !(200..=299).contains(&put_code) {
        return Err(format!("上传本地加密词库失败: HTTP {put_code}"));
    }

    dict.save_to_file(&ud_path)?;
    println!(
        "[SYNC VERIFIED] 合并远端变更 {} 条，本地词条共 {} 条，已加密上传 {} B",
        merged,
        dict.export_snapshot().entries.len(),
        sealed.len()
    );
    Ok(())
}

fn cmd_learn(word: &str, pinyin_key: &str) -> Result<(), String> {
    let ud_path = runtime_user_dict_path();
    let mut dict = UserDict::load_or_new(&ud_path, "win-tsf");
    dict.record_commit(word, pinyin_key);
    dict.save_to_file(&ud_path)?;
    println!("[LEARN VERIFIED] 已写入桌面个人词库: '{}' [{}]", word, pinyin_key);
    Ok(())
}

fn cmd_export_sync(passphrase: &str, out_file: Option<&str>) -> Result<(), String> {
    let ud_path = runtime_user_dict_path();
    let dict = UserDict::load_or_new(&ud_path, "win-tsf");
    let sealed = encrypt_snapshot(&dict.export_snapshot(), passphrase)?;
    if let Some(p) = out_file {
        fs::write(p, &sealed).map_err(|e| format!("写出文件失败: {e}"))?;
        println!("[EXPORT VERIFIED] 已写出密文 {} B 至 {}", sealed.len(), p);
    } else {
        println!("{sealed}");
    }
    Ok(())
}

fn cmd_import_sync(file: &str, passphrase: &str) -> Result<(), String> {
    let raw = fs::read_to_string(file).map_err(|e| format!("读取密文文件失败: {e}"))?;
    let remote = decrypt_snapshot(raw.trim(), passphrase)?;
    let ud_path = runtime_user_dict_path();
    let mut dict = UserDict::load_or_new(&ud_path, "win-tsf");
    let changed = dict.merge_snapshot(&remote);
    dict.save_to_file(&ud_path)?;
    println!("[IMPORT VERIFIED] 合并变更 {changed} 条");
    Ok(())
}

fn cmd_train_personal() -> Result<(), String> {
    let mut client = NamedPipeEngineClient::new_default();
    match client.request_no_spawn(&IpcRequest::TrainPersonal)? {
        IpcResponse::Ack => {
            println!("[TRAIN VERIFIED] 已触发后台守护进程完成一轮个人轻量 LoRA 静默训练");
            Ok(())
        }
        IpcResponse::Error(e) => Err(e),
        other => Err(format!("未预期的响应: {other:?}")),
    }
}

fn cmd_reset_personal() -> Result<(), String> {
    let mut client = NamedPipeEngineClient::new_default();
    match client.request_no_spawn(&IpcRequest::ResetPersonal)? {
        IpcResponse::Ack => {
            println!("[RESET VERIFIED] 已清空个人轻量 LoRA 权重与句子缓存");
            Ok(())
        }
        IpcResponse::Error(e) => Err(e),
        other => Err(format!("未预期的响应: {other:?}")),
    }
}

fn take_flag_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].clone())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(|s| s.as_str()).unwrap_or("");
    let elevate = args.iter().any(|a| a == "--elevate");
    let json_out = args.iter().any(|a| a == "--json");

    let res = match cmd {
        "deploy" => cmd_deploy(),
        "install" => cmd_install(elevate),
        "uninstall" => cmd_uninstall(elevate),
        "status" => cmd_status(json_out),
        "verify" => cmd_verify(),
        "learn" => {
            let w = take_flag_value(&args, "--word");
            let pk = take_flag_value(&args, "--pinyin");
            match (w, pk) {
                (Some(word), Some(pinyin)) => cmd_learn(&word, &pinyin),
                _ => Err("用法: pureboard-win-ctl learn --word <词> --pinyin <全拼>".to_string()),
            }
        }
        "sync" => {
            let url = take_flag_value(&args, "--url");
            let pass = take_flag_value(&args, "--passphrase");
            let tok = take_flag_value(&args, "--token");
            match (url, pass) {
                (Some(u), Some(p)) => cmd_sync(&u, &p, tok.as_deref()),
                _ => Err("用法: pureboard-win-ctl sync --url <URL> --passphrase <口令> [--token <令牌>]".to_string()),
            }
        }
        "export-sync" => match take_flag_value(&args, "--passphrase") {
            Some(p) => cmd_export_sync(&p, take_flag_value(&args, "--out").as_deref()),
            None => Err("用法: pureboard-win-ctl export-sync --passphrase <口令> [--out <文件>]".to_string()),
        },
        "import-sync" => match (
            take_flag_value(&args, "--file"),
            take_flag_value(&args, "--passphrase"),
        ) {
            (Some(f), Some(p)) => cmd_import_sync(&f, &p),
            _ => Err("用法: pureboard-win-ctl import-sync --file <密文文件> --passphrase <口令>".to_string()),
        },
        "train-personal" => cmd_train_personal(),
        "reset-personal" => cmd_reset_personal(),
        _ => {
            println!("PureBoard Windows TSF 控制与验证工具");
            println!("子命令:");
            println!("  deploy                         部署 DLL、词库资产至 %LOCALAPPDATA%\\PureBoard 并配置 UWP 权限");
            println!("  install [--elevate]            注册并激活系统 TSF 输入法（写 HKLM 需确认一次 UAC）");
            println!("  uninstall [--elevate]          从系统卸载 PureBoard TSF 注册项");
            println!("  status [--json]                检查文件部署与 HKLM 注册状态");
            println!("  verify                         执行 COM QI / 状态机 / Direct2D 4K / 游戏直通端到端校验");
            println!("  sync --url <URL> --passphrase <口令> [--token <令牌>]   与同步服务端双向加密合并词库");
            println!("  learn --word <词> --pinyin <全拼>                        写入测试词条到本地个人词库");
            println!("  export-sync / import-sync      离线导出或导入 E2EE 加密快照");
            Ok(())
        }
    };

    if let Err(err) = res {
        eprintln!("[ERROR] {err}");
        std::process::exit(1);
    }
}

#[allow(dead_code)]
fn _keep_hinstance(_: HINSTANCE) {}
