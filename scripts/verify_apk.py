"""真机校验 PureBoard Release APK：签名完整性、未压缩资产、ARM64 JNI 与 Manifest 权限绑定。"""

from __future__ import annotations

import os
import pathlib
import subprocess
import zipfile

ROOT = pathlib.Path(__file__).resolve().parents[1]
APK_PATH = ROOT / "dist" / "PureBoard-v0.1.0-arm64.apk"
SDK_ROOT = pathlib.Path(os.environ.get("LOCALAPPDATA", "")) / "Android" / "Sdk"
BUILD_TOOLS = SDK_ROOT / "build-tools" / "35.0.0"
APKSIGNER = BUILD_TOOLS / "apksigner.bat"
AAPT2 = BUILD_TOOLS / "aapt2.exe"


def main() -> int:
    if not APK_PATH.exists():
        raise FileNotFoundError(f"未找到 Release APK: {APK_PATH}")

    size_mb = APK_PATH.stat().st_size / (1024 * 1024)
    print(f"[APK] 发现安装包: {APK_PATH} ({size_mb:.2f} MB)")

    # 1. 使用 apksigner verify 校验 V2 / V3 签名
    env = os.environ.copy()
    env["JAVA_HOME"] = str(pathlib.Path(os.environ["USERPROFILE"]) / ".jdks" / "jdk-17")
    sig_out = subprocess.check_output(
        [str(APKSIGNER), "verify", "--verbose", str(APK_PATH)],
        env=env,
        text=True,
        errors="ignore",
    )
    print("[APKSIGNER]\n" + "\n".join("  " + line for line in sig_out.strip().splitlines()[:12]))
    assert "Verifies" in sig_out, "apksigner 校验未通过"

    # 2. 检查 ZIP 条目：lib/arm64-v8a/libpureboard_ffi.so 与未压缩(STORED)的核心资产
    with zipfile.ZipFile(APK_PATH, "r") as zf:
        infos = {info.filename: info for info in zf.infolist()}
        so_info = infos.get("lib/arm64-v8a/libpureboard_ffi.so")
        assert so_info is not None and so_info.file_size > 1_000_000, "缺少 ARM64 native .so"

        for asset_name in ("assets/pureboard.pbdc", "assets/context_reranker_int8.onnx"):
            info = infos.get(asset_name)
            assert info is not None, f"缺少资产: {asset_name}"
            assert info.compress_type == zipfile.ZIP_STORED, (
                f"{asset_name} 必须以 STORED(未压缩) 打包，实际 compress_type={info.compress_type}"
            )
            print(f"[ZIP-CHECK] {asset_name}: size={info.file_size:,} B, compress=STORED (OK)")

        print(f"[ZIP-CHECK] lib/arm64-v8a/libpureboard_ffi.so: size={so_info.file_size:,} B (OK)")

    # 3. 使用 aapt2 校验 AndroidManifest.xml 中的 PureBoardImeService 与 BIND_INPUT_METHOD
    manifest_tree = subprocess.check_output(
        [str(AAPT2), "dump", "xmltree", "--file", "AndroidManifest.xml", str(APK_PATH)],
        text=True,
        encoding="utf-8",
        errors="ignore",
    )
    assert "com.pureboard.ime.service.PureBoardImeService" in manifest_tree, "Manifest 缺少 PureBoardImeService"
    assert "android.permission.BIND_INPUT_METHOD" in manifest_tree, "Manifest 缺少 BIND_INPUT_METHOD"
    assert "android.view.InputMethod" in manifest_tree, "Manifest 缺少 android.view.InputMethod"
    assert "com.pureboard.ime.ui.MainActivity" in manifest_tree, "Manifest 缺少 MainActivity"
    print("[AAPT2] AndroidManifest.xml 校验通过: PureBoardImeService + BIND_INPUT_METHOD + InputMethod IntentFilter")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
