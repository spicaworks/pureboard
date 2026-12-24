[English](README.md) | 简体中文

# PureBoard — 纯 Rust 本地隐私中英文输入法

![Rust](https://img.shields.io/badge/Rust-2021-d97706?style=flat-square)
![Windows TSF](https://img.shields.io/badge/Windows-TSF%20IME-0078d4?style=flat-square)
![Pure-Rust Tiny-Transformer](https://img.shields.io/badge/LM-5.08M%20INT8%20AVX2%2BFMA-7c3aed?style=flat-square)
![Direct2D](https://img.shields.io/badge/UI-Direct2D%204K-0f766e?style=flat-square)
![License: MIT](https://img.shields.io/badge/License-MIT-f59e0b?style=flat-square)

一款面向 Windows 的 **纯 Rust、零遥测、进程外架构中英文输入法**。

PureBoard 将 Windows TSF COM 轻壳与推理引擎通过 Named Pipe IPC 彻底解耦：宿主进程仅加载 **`565 KB`** 极轻 DLL，全机共享单个 **`1.04 MB`** 后台守护进程，内置 **86.3 万条离线中英词库**、**纯 Rust 5.08M INT8 因果 Tiny-Transformer**（手写 `AVX2+FMA`）、**零干扰英文伴随预测**、**退格删错自动回退权重** 与 **Direct2D 4K 紧凑双主题候选窗**。

---

## 核心特性

- **进程外极轻架构（彻底移除 ONNX Runtime / `tract-onnx`）**
  - `pureboard_win_tsf.dll`（**~565 KB**）：不向浏览器、Electron、游戏或终端加载词库与模型；
  - `pureboard-daemon.exe`（**~1.04 MB**）：单实例服务全机，兼容 AppContainer 沙箱命名管道。
- **纯 Rust 5.08M INT8 因果 Tiny-Transformer（`PBLM0001`）**
  - 从零训练（RoPE + SwiGLU + Pre-RMSNorm，Per-Row INT8 量化，模型仅 **4.94 MB**）；
  - 手写运行时分发 **AVX2+FMA** 点积内核 + 无损 LSE 剪枝 + 零脏态 **Prefix KV-Cache**（热态 `0.8–4.5 ms`）；
  - **16 KB 精确梯度个人 Adapter（`PBLORA02`）**：仅在接通交流电且连续空闲时静默微调（自动跳过连续 ≥6 位数字、`@`、`http`、`www.` 等敏感文本）。
- **863,505 条多源离线中英词库（严格隔离索引）**
  - **82.7 万+ 中文词条**（基础全拼、扩展词库、维基百科与流行专名）+ **36,061 条规范英文/科技词**（`en_50k` + `rime-ice en/en_ext`）；
  - 英文词严禁进入中文全拼倒排索引，零污染。
- **七合一拼音纠错 + 手快选错退格回退权重**
  - 支持邻键误触、相邻换位（`laing` → `liang`）、跨音节换位（`womnequchifan` → `我们去吃饭`）、重键折叠（`niihao`）、漏打补全（`yijng` → `已经`）、多按邻键删除（`nijhao`）及南方模糊音；
  - **退格自动回退**：选错词上屏后按 `Backspace` 删完（或删掉本体一半后重打），自动回滚个人词频、个人 Bigram、待微调 LoRA 样本并挂载短期内存降权（仅删末尾标点绝不误回退）。
- **不打乱节奏的英文伴随预测（Ghost Assist）**
  - 纯英文态下（非终端窗口）敲字母 `>= 2` 个即在光标下方柔和浮现 `EN` 预测条，**绝不创建预编辑串，绝不抢占 `Space` / `Enter` / 裸数字 `1..5` / 方向键 / 标点 / `Backspace`**；
  - 浮窗可见时按 **`Tab`** 一键采纳（大小写一致仅追加后缀零闪烁；大小写变化或纠错如 `gith` → `GitHub`、`teh` → `the` 先回读核验再原地替换），**`Alt+1..5`** 或鼠标点选，`Esc` 关闭；
  - 终端窗口（Windows Terminal / PowerShell / cmd）**100% 静默**；
  - 内置 1 步 Damerau-Levenshtein 拼写纠错、高频英文下一词 Bigram（`thank ` → `you`、`looking ` → `forward`、`machine ` → `learning`）与中文态 `Shift+字母` 临时英文补全。
- **Direct2D 4K 紧凑视觉 & 熟悉的主流操作逻辑**
  - 8 层弥散阴影、亮/暗双主题自动跟随系统、左侧品牌竖条与极淡描边选中胶囊、可点击 `‹ 1/N ›` 翻页与 `32×32 dp` 浮标；
  - `→/←` 左右选词（跨页）、`↓/↑`/`,`/`.`/`-`/`=` 翻页、`Ctrl+←/→` 移动拼音编辑光标、`u/` 物理/数学符号速输（如 `u/hbar` → `ℏ`）。

---

## 真实 4K Direct2D 渲染预览

| 亮色主题 | 暗色主题 |
| :---: | :---: |
| ![亮色候选窗](docs/screenshots/popup-light.png) | ![暗色候选窗](docs/screenshots/popup-dark.png) |

| 符号面板 (`u/hbar`) | 状态浮标 |
| :---: | :---: |
| ![符号候选窗](docs/screenshots/popup-symbol.png) | ![状态浮标](docs/screenshots/toast-zh.png) |

---

## 实测体积与延迟

| 指标 | 实测值 |
| :--- | :--- |
| `pureboard_win_tsf.dll`（TSF 轻壳） | `565 KB` |
| `pureboard-daemon.exe`（引擎守护进程） | `1.04 MB` |
| `pureboard.pbdc`（863,505 条中英词库） | `48.17 MB` |
| `pureboard_lm.pblm`（5.08M INT8 Tiny-Transformer） | `4.94 MB` |
| 英文预测 / 纠错 / 下一词 | `0.008 – 0.110 ms` |
| 中文解码 + 神经重排（KV-Cache 命中） | `0.8 – 4.5 ms` |
| 守护进程冷启动 | `~200 ms` |

---

## Windows x64 快速安装

1. 前往 [Releases](https://github.com/spicaworks/pureboard/releases) 下载 **`PureBoard-v0.2.0-windows-x64.zip`**。
2. 解压至本地固定目录（如 `D:\Apps\PureBoard`）。
3. 双击运行 **`安装PureBoard桌面输入法.bat`**（自动部署运行时与词库至 `%LOCALAPPDATA%\PureBoard`，请求一次 UAC 注册 TSF）。
4. 使用 **`Win + Space`** 切换至 **PureBoard** 即可使用。
5. 如需卸载，双击运行 **`卸载PureBoard桌面输入法.bat`**。

---

## 源码构建

```powershell
# 运行全工作区单元测试（缺少大词包时自动跳过资产相关测试）
cargo test --workspace

# 编译 Release 产物
cargo build --release --workspace
```

---

## 协议与第三方声明

- 本仓库源码采用 **[MIT License](LICENSE)** 开源。
- 离线词库与模型权重**未**直接提交至 Git 仓库，第三方数据源许可请详见 **[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)**。
