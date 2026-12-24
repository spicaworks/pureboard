English | [简体中文](README.zh-CN.md)

# PureBoard

![Rust](https://img.shields.io/badge/Rust-2021-d97706?style=flat-square)
![Windows TSF](https://img.shields.io/badge/Windows-TSF%20IME-0078d4?style=flat-square)
![Pure-Rust Tiny-Transformer](https://img.shields.io/badge/LM-5.08M%20INT8%20AVX2%2BFMA-7c3aed?style=flat-square)
![Direct2D](https://img.shields.io/badge/UI-Direct2D%204K-0f766e?style=flat-square)
![License: MIT](https://img.shields.io/badge/License-MIT-f59e0b?style=flat-square)

A **local-first, zero-telemetry Windows TSF Chinese & English input method** written in pure Rust.

PureBoard decouples the Windows Text Services Framework (TSF) COM shell from the inference engine via Named Pipe IPC: host apps only load a **565 KB** lightweight DLL, while a single **1.04 MB** background daemon serves all windows with an **863K-entry offline lexicon**, a **pure-Rust 5.08M INT8 causal Tiny-Transformer** (`AVX2+FMA`), **zero-disruption English ghost predictions**, and **backspace-to-revert weight learning**.

---

## Highlights

- **Out-of-Process IPC Architecture (Zero Runtime Bloat)**
  - Thin TSF shell (`pureboard_win_tsf.dll`, **~565 KB**) never loads dictionaries or neural weights into host apps (safe for browsers, Electron, terminals, and full-screen games).
  - Single-instance background daemon (`pureboard-daemon.exe`, **~1.04 MB**) with AppContainer-compatible Named Pipe SDDL — zero `tract-onnx` / ONNX Runtime dependency.
- **Pure-Rust 5.08M INT8 Causal Tiny-Transformer (`PBLM0001`)**
  - Trained from scratch (RoPE + SwiGLU + Pre-RMSNorm, Per-Row INT8 quantization, **4.94 MB** model file).
  - Hand-written runtime-dispatched **AVX2+FMA** dot-product kernels, lossless LSE pruning, and zero-dirty-state **Prefix KV-Cache** (`0.8–4.5 ms` P50 total latency).
  - **16 KB exact-gradient Bottleneck Residual Adapter (`PBLORA02`)**: silently fine-tunes on idle AC power with privacy filters (skips 6+ consecutive digits, `@`, `http`, `www.`).
- **863,505-Entry Multi-Source Lexicon (Isolated CN/EN Indices)**
  - **827K+ Chinese entries** (core pinyin, extended terms, encyclopedia & pop-culture proper nouns) + **36,061 canonical English & tech words** (`en_50k` + `rime-ice en/en_ext`).
  - Strict index isolation keeps English entries out of Chinese pinyin postings.
- **7-in-1 Pinyin Correction & Mis-commit Backspace Revert**
  - Handles QWERTY neighbor typos, adjacent swaps (`laing` → `liang`), cross-syllable swaps (`womnequchifan` → `我们去吃饭`), duplicate keys (`niihao`), missing letters (`yijng` → `已经`), extra neighbor keys (`nijhao`), and southern fuzzy initials/nasals.
  - **Backspace-to-revert**: deleting a just-committed wrong word immediately rolls back its personal frequency, Bigram, pending LoRA sample, and applies temporary in-memory suppression (`-45,000`).
- **Zero-Disruption English Ghost Assist**
  - In pure English mode (outside terminals), typing `>= 2` letters shows a non-intrusive `EN` assist strip without creating a TSF composition or eating `Space` / `Enter` / `1..5` / arrows.
  - Accept with `Tab` (zero-flicker suffix append when case matches; safe verified replace for casing/typos like `gith` → `GitHub`, `teh` → `the`), `Alt+1..5`, or mouse click; dismiss with `Esc`.
  - Terminals (`WindowsTerminal`, `PowerShell`, `cmd`, etc.) stay **100% silent** and default to English.
  - Includes **1-step Damerau-Levenshtein spell correction**, **common English next-word Bigrams** (`thank ` → `you`, `looking ` → `forward`, `machine ` → `learning`), and **Shift+Letter temp English completion**.
- **Direct2D 4K Per-Monitor DPI UI**
  - Compact rounded card with 8-layer soft shadow, light/dark Fluent colors, slim accent pill border, inline blue caret, clickable `‹ 1/N ›` pager, and `32×32 dp` mode toast.
- **Familiar Chinese Keybindings & Local E2EE CRDT Sync**
  - `→` / `←` navigate candidates across pages, `↓` / `↑` / `,` / `.` / `-` / `=` turn pages, `Ctrl+←/→` moves the pinyin caret, `u/` opens physics/math symbol search (e.g. `u/hbar` → `ℏ`).
  - Personal dictionary supports conflict-free CRDT merging and AES-256-GCM passphrase encryption.

---

## Screenshots

| Light Theme (4K Direct2D) | Dark Theme (4K Direct2D) |
| :---: | :---: |
| ![Light Popup](docs/screenshots/popup-light.png) | ![Dark Popup](docs/screenshots/popup-dark.png) |

| Symbol Picker (`u/hbar`) | Mode Toast |
| :---: | :---: |
| ![Symbol Popup](docs/screenshots/popup-symbol.png) | ![Mode Toast](docs/screenshots/toast-zh.png) |

---

## Benchmarks & Binary Sizes

Measured on Windows 11 x64 (`pureboard-daemon.exe` Release, AVX2+FMA enabled):

| Metric | Value |
| :--- | :--- |
| `pureboard_win_tsf.dll` (thin COM shell) | `565 KB` |
| `pureboard-daemon.exe` (full engine + AVX2 LM) | `1.04 MB` |
| `pureboard.pbdc` (863,505 CN/EN entries) | `48.17 MB` |
| `pureboard_lm.pblm` (5.08M INT8 Transformer) | `4.94 MB` |
| English prediction / spell correction / next-word | `0.008 – 0.110 ms` |
| Chinese decode + neural rerank (warm KV-Cache) | `0.8 – 4.5 ms` |
| Cold daemon startup | `~200 ms` |

---

## Quick Start (Windows x64)

1. Download **`PureBoard-v0.2.0-windows-x64.zip`** from [Releases](https://github.com/spicaworks/pureboard/releases).
2. Extract to a permanent local folder (e.g. `D:\Apps\PureBoard`).
3. Double-click **`安装PureBoard桌面输入法.bat`**:
   - Copies runtime and offline assets to `%LOCALAPPDATA%\PureBoard`;
   - Grants AppContainer read-execute permissions;
   - Requests one-time UAC elevation to register the TSF COM component.
4. Press `Win + Space` to switch to **PureBoard**.
5. To uninstall cleanly, run **`卸载PureBoard桌面输入法.bat`**.

---

## Building from Source

```powershell
# Run all unit tests (gracefully skips asset-dependent tests when large assets are absent)
cargo test --workspace

# Build optimized release binaries
cargo build --release --workspace
```

### Repository Layout

```text
PureBoard/
├── crates/
│   ├── pureboard-core/       # Lexicon mmap, pinyin/typo decoder, English engine, 5M INT8 LM, CRDT & E2EE
│   ├── pureboard-ipc/        # Lightweight Named Pipe framing protocol (zero ML/mmap deps)
│   ├── pureboard-daemon/     # Single-instance out-of-process engine daemon + idle LoRA trainer
│   ├── pureboard-win-ctl/    # Deploy / install / uninstall / verify CLI
│   ├── pureboard-cli/        # Headless query & benchmark CLI
│   └── pureboard-ffi/        # C-ABI bridge for Android / cross-platform callers
├── windows-tsf/              # Thin Windows TSF COM shell, key session state machine & Direct2D UI
├── android/                  # Companion Android IME shell (Kotlin + Compose)
├── tools/
│   ├── dict-builder/         # Offline PBDC lexicon builder (--pbdc-only supported)
│   ├── lm-trainer/           # PyTorch Tiny-Transformer trainer & INT8 PBLM exporter
│   └── sync-server/          # Optional self-hosted encrypted CRDT sync relay
├── docs/screenshots/         # Real 4K Direct2D rendered previews
└── .github/workflows/ci.yml  # Windows CI test workflow
```

---

## License & Third-Party Notices

- Source code is licensed under the **[MIT License](LICENSE)**.
- Offline dictionary assets are **not** committed to this repository; see **[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)** for upstream dataset licenses.
