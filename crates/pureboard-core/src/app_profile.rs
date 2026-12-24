//! Windows / Android 场景自适应路由规则（仅终端首入默认英文且可随时切回中文，解除全屏死锁）。

use serde::{Deserialize, Serialize};

/// 输入法针对当前前景窗口的按键处理模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImeRoutingMode {
    /// 正常中文全拼/混输模式
    ChineseComposition,
    /// 游戏/全屏独占强制英文直通（保留枚举兼容，默认不再主动锁死全屏窗口）
    ForceAsciiPassthrough,
    /// 开发者终端/IDE 默认英文态（可由用户 Shift 随时切回中文）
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

/// 根据活动进程名判定推荐按键模式（全屏窗口与游戏均允许用户按 Shift 自由切中英）。
pub fn evaluate_window_routing(
    process_name: &str,
    _window_class: &str,
    _is_fullscreen: bool,
) -> ImeRoutingMode {
    let proc_lower = process_name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(process_name)
        .trim()
        .to_ascii_lowercase();

    if TERMINAL_PROCESS_NAMES.iter().any(|&p| p == proc_lower) {
        return ImeRoutingMode::DefaultEnglishSwitchable;
    }

    ImeRoutingMode::ChineseComposition
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_terminal_default_english_and_fullscreen_not_locked() {
        assert_eq!(
            evaluate_window_routing(r"D:\Games\Endfield\Endfield.exe", "UnityWndClass", true),
            ImeRoutingMode::ChineseComposition
        );
        assert_eq!(
            evaluate_window_routing("chrome.exe", "Chrome_WidgetWin_1", true),
            ImeRoutingMode::ChineseComposition
        );
        assert_eq!(
            evaluate_window_routing("wt.exe", "CASCADIA_HOSTING_WINDOW_CLASS", false),
            ImeRoutingMode::DefaultEnglishSwitchable
        );
        assert_eq!(
            evaluate_window_routing("WindowsTerminal.exe", "CASCADIA_HOSTING_WINDOW_CLASS", false),
            ImeRoutingMode::DefaultEnglishSwitchable
        );
        assert_eq!(
            evaluate_window_routing("chrome.exe", "Chrome_WidgetWin_1", false),
            ImeRoutingMode::ChineseComposition
        );
    }
}
