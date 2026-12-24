# Third-Party Notices

All **PureBoard source code** in this repository (Rust crates, Windows TSF shell, Android app, build scripts, and tooling) is licensed under the **MIT License** (see [LICENSE](LICENSE)).

Offline lexicon data files and neural model weights are **NOT committed** to this Git repository. If you build `pureboard.pbdc` locally with `tools/dict-builder/build_assets.py` or download the optional prebuilt Windows release bundle, the generated lexicon incorporates data derived from the following third-party open-source datasets under their respective licenses:

| Dataset | Purpose | Upstream License |
| :--- | :--- | :--- |
| [iDvel/rime-ice](https://github.com/iDvel/rime-ice) (`8105`, `base`, `ext`, `tencent`, `others`, `en`, `en_ext`) | Core Chinese pinyin lexicon & canonical English/tech vocabulary | GPL-3.0 |
| [hermitdave/FrequencyWords](https://github.com/hermitdave/FrequencyWords) (`en_50k.txt`) | English word frequency ranking | MIT / CC-BY-SA-4.0 |
| Chinese Wikipedia title/entry lexicon (`zhwiki`) | Encyclopedia entities, proper nouns, and works | CC-BY-SA-4.0 |
| MoegirlPedia title lexicon (`moegirl`) | Optional ACG / pop-culture proper nouns | CC-BY-NC-SA-3.0 |

> **Note:** Prebuilt release bundles distribute compiled binaries (`pureboard_win_tsf.dll`, `pureboard-daemon.exe`, `pureboard-win-ctl.exe`) alongside the independently generated offline assets (`pureboard.pbdc` and `pureboard_lm.pblm`). Users distributing derivative bundles containing third-party lexicons should comply with the corresponding upstream licenses (in particular, non-commercial attribution if retaining MoegirlPedia entries).
