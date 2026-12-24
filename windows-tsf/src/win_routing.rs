//! 前景窗口信息采集与轻量终端默认英文路由判定（零 pureboard-core 依赖，解除全屏死锁）。

use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId,
};
use windows_core::PWSTR;

/// 输入法针对当前前景窗口的按键处理模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImeRoutingMode {
    /// 正常中文全拼/混输模式（含全屏窗口与游戏，用户可随时 Shift 切换）
    ChineseComposition,
    /// 开发者终端首入默认英文态（可由用户 Shift 随时切回中文）
    DefaultEnglishSwitchable,
}

const TERMINAL_PROCESS_NAMES: &[&str] = &[
    "windowsterminal.exe",
    "wt.exe",
    "powershell.exe",
    "pwsh.exe",
    "cmd.exe",
    "conhost.exe",
    "alacritty.exe",
    "wezterm-gui.exe",
    "mintty.exe",
];

#[derive(Debug, Clone)]
pub struct WindowContextInfo {
    pub hwnd: isize,
    pub process_name: String,
    pub window_class: String,
    pub routing: ImeRoutingMode,
}

impl Default for WindowContextInfo {
    fn default() -> Self {
        Self {
            hwnd: 0,
            process_name: String::new(),
            window_class: String::new(),
            routing: ImeRoutingMode::ChineseComposition,
        }
    }
}

/// 根据活动进程名判定路由模式：仅终端首入默认英文且随时可切回中文，普通与全屏窗口一律允许中文。
pub fn evaluate_window_routing(process_name: &str) -> ImeRoutingMode {
    let proc_lower = process_name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(process_name)
        .trim()
        .to_ascii_lowercase();
    if TERMINAL_PROCESS_NAMES.iter().any(|&p| p == proc_lower) {
        ImeRoutingMode::DefaultEnglishSwitchable
    } else {
        ImeRoutingMode::ChineseComposition
    }
}

/// 采集当前前景窗口的进程名、类名并计算路由模式（仅在激活或切换焦点时调用，不在每次按键上调用）。
pub fn inspect_foreground_window() -> WindowContextInfo {
    unsafe {
        let hwnd: HWND = GetForegroundWindow();
        if hwnd.0.is_null() {
            return WindowContextInfo::default();
        }

        let mut class_buf = [0u16; 256];
        let cls_len = GetClassNameW(hwnd, &mut class_buf);
        let window_class = if cls_len > 0 {
            String::from_utf16_lossy(&class_buf[..cls_len as usize])
        } else {
            String::new()
        };

        let mut pid: u32 = 0;
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process_name = if pid != 0 {
            query_process_filename(pid)
        } else {
            String::new()
        };

        let routing = evaluate_window_routing(&process_name);
        WindowContextInfo {
            hwnd: hwnd.0 as isize,
            process_name,
            window_class,
            routing,
        }
    }
}

unsafe fn query_process_filename(pid: u32) -> String {
    let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return String::new();
    };
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(
        handle,
        PROCESS_NAME_FORMAT(0),
        PWSTR(buf.as_mut_ptr()),
        &mut len,
    )
    .is_ok();
    let _ = CloseHandle(handle);

    if !ok || len == 0 {
        return String::new();
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    full.rsplit(['\\', '/']).next().unwrap_or(&full).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_light_routing_allows_fullscreen_and_defaults_terminal_english() {
        assert_eq!(
            evaluate_window_routing("WindowsTerminal.exe"),
            ImeRoutingMode::DefaultEnglishSwitchable
        );
        assert_eq!(
            evaluate_window_routing(r"C:\Windows\System32\cmd.exe"),
            ImeRoutingMode::DefaultEnglishSwitchable
        );
        assert_eq!(
            evaluate_window_routing(r"D:\Games\Endfield\Endfield.exe"),
            ImeRoutingMode::ChineseComposition
        );
        assert_eq!(
            evaluate_window_routing("chrome.exe"),
            ImeRoutingMode::ChineseComposition
        );
    }
}
