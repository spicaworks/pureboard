"""用户空间零 UAC 静默安装 Rustup、OpenJDK 17 与 Android SDK/NDK CLI。"""

from __future__ import annotations

import os
import shutil
import socket
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path
from typing import Optional

import httpx

USERPROFILE = Path(os.environ["USERPROFILE"])
LOCALAPPDATA = Path(os.environ["LOCALAPPDATA"])

CARGO_BIN = USERPROFILE / ".cargo" / "bin"
JDK_DIR = USERPROFILE / ".jdks" / "jdk-17"
ANDROID_SDK = LOCALAPPDATA / "Android" / "Sdk"
CMDLINE_LATEST = ANDROID_SDK / "cmdline-tools" / "latest"

RUSTUP_URL = "https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-msvc/rustup-init.exe"
JDK17_URL = "https://api.adoptium.net/v3/binary/latest/17/ga/windows/x64/jdk/hotspot/normal/eclipse"
CMDLINE_URL = "https://dl.google.com/android/repository/commandlinetools-win-11076708_latest.zip"


def detect_proxy() -> Optional[str]:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.settimeout(0.25)
        if s.connect_ex(("127.0.0.1", 7897)) == 0:
            return "http://127.0.0.1:7897"
    return None


def download_file(url: str, dest: Path, proxy: Optional[str]) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    for try_proxy in ([proxy, None] if proxy else [None]):
        try:
            print(f"[下载] {url} (代理={try_proxy or '直连'})")
            with httpx.Client(proxy=try_proxy, timeout=180.0, follow_redirects=True) as client:
                with client.stream("GET", url) as resp:
                    resp.raise_for_status()
                    with dest.open("wb") as fp:
                        for chunk in resp.iter_bytes(chunk_size=1024 * 256):
                            fp.write(chunk)
            print(f"[完成] {dest.name} ({dest.stat().st_size / (1024*1024):.1f} MB)")
            return
        except Exception as exc:
            print(f"[重试] 下载失败 ({type(exc).__name__}): {exc}")
    raise RuntimeError(f"无法下载文件: {url}")


def ensure_rust(tmp_dir: Path, proxy: Optional[str]) -> None:
    cargo_exe = CARGO_BIN / "cargo.exe"
    rustup_exe = CARGO_BIN / "rustup.exe"
    if not cargo_exe.exists():
        installer = tmp_dir / "rustup-init.exe"
        download_file(RUSTUP_URL, installer, proxy)
        env = os.environ.copy()
        if proxy:
            env["HTTP_PROXY"] = proxy
            env["HTTPS_PROXY"] = proxy
        print("[安装] 运行 rustup-init.exe -y --default-toolchain stable --profile minimal")
        subprocess.run(
            [str(installer), "-y", "--default-toolchain", "stable", "--profile", "minimal"],
            check=True,
            env=env,
        )
    else:
        print(f"[跳过] Cargo 已存在: {cargo_exe}")

    env = os.environ.copy()
    env["PATH"] = f"{CARGO_BIN};{env.get('PATH', '')}"
    if proxy:
        env["HTTP_PROXY"] = proxy
        env["HTTPS_PROXY"] = proxy
    print("[配置] 添加 rustup targets: x86_64-pc-windows-msvc, aarch64-linux-android")
    subprocess.run(
        [str(rustup_exe), "target", "add", "x86_64-pc-windows-msvc", "aarch64-linux-android"],
        check=True,
        env=env,
    )
    subprocess.run([str(cargo_exe), "--version"], check=True, env=env)


def ensure_jdk17(tmp_dir: Path, proxy: Optional[str]) -> None:
    java_exe = JDK_DIR / "bin" / "java.exe"
    if java_exe.exists():
        print(f"[跳过] OpenJDK 17 已存在: {java_exe}")
        return

    zip_path = tmp_dir / "jdk17.zip"
    download_file(JDK17_URL, zip_path, proxy)

    extract_root = tmp_dir / "jdk_extract"
    if extract_root.exists():
        shutil.rmtree(extract_root)
    with zipfile.ZipFile(zip_path, "r") as zf:
        zf.extractall(extract_root)

    subdirs = [p for p in extract_root.iterdir() if p.is_dir()]
    src_dir = subdirs[0] if len(subdirs) == 1 and (subdirs[0] / "bin" / "java.exe").exists() else extract_root
    if JDK_DIR.exists():
        shutil.rmtree(JDK_DIR)
    JDK_DIR.parent.mkdir(parents=True, exist_ok=True)
    shutil.move(str(src_dir), str(JDK_DIR))
    print(f"[完成] OpenJDK 17 安装至: {JDK_DIR}")
    subprocess.run([str(java_exe), "-version"], check=True)


def ensure_android_sdk(tmp_dir: Path, proxy: Optional[str]) -> None:
    sdkmanager = CMDLINE_LATEST / "bin" / "sdkmanager.bat"
    if not sdkmanager.exists():
        zip_path = tmp_dir / "commandlinetools.zip"
        download_file(CMDLINE_URL, zip_path, proxy)
        extract_root = tmp_dir / "cmdline_extract"
        if extract_root.exists():
            shutil.rmtree(extract_root)
        with zipfile.ZipFile(zip_path, "r") as zf:
            zf.extractall(extract_root)

        src = extract_root / "cmdline-tools"
        if not src.exists():
            src = extract_root
        if CMDLINE_LATEST.exists():
            shutil.rmtree(CMDLINE_LATEST)
        CMDLINE_LATEST.parent.mkdir(parents=True, exist_ok=True)
        shutil.move(str(src), str(CMDLINE_LATEST))
        print(f"[完成] command-line tools 解压至: {CMDLINE_LATEST}")
    else:
        print(f"[跳过] sdkmanager 已存在: {sdkmanager}")

    env = os.environ.copy()
    env["JAVA_HOME"] = str(JDK_DIR)
    env["ANDROID_HOME"] = str(ANDROID_SDK)
    env["ANDROID_SDK_ROOT"] = str(ANDROID_SDK)
    env["PATH"] = f"{JDK_DIR / 'bin'};{env.get('PATH', '')}"

    packages = [
        "platform-tools",
        "platforms;android-35",
        "build-tools;35.0.0",
        "ndk;27.2.12479018",
    ]
    # 预先检查是否已全部存在
    needed = [
        ANDROID_SDK / "platform-tools" / "adb.exe",
        ANDROID_SDK / "platforms" / "android-35",
        ANDROID_SDK / "build-tools" / "35.0.0",
        ANDROID_SDK / "ndk" / "27.2.12479018" / "toolchains" / "llvm" / "prebuilt" / "windows-x86_64" / "bin" / "aarch64-linux-android26-clang.cmd",
    ]
    if all(p.exists() for p in needed):
        print("[跳过] Android SDK/NDK 组件已全部就绪")
        return

    proxy_args = []
    if proxy:
        proxy_args = ["--proxy=http", "--proxy_host=127.0.0.1", "--proxy_port=7897"]

    for args_set in ([proxy_args, []] if proxy_args else [[]]):
        cmd = [str(sdkmanager), *args_set, *packages]
        print(f"[安装] 运行 sdkmanager: {' '.join(cmd)}")
        yes_input = "y\n" * 30
        proc = subprocess.run(cmd, input=yes_input, text=True, env=env)
        if proc.returncode == 0 and all(p.exists() for p in needed):
            print("[完成] Android SDK + NDK 27.2.12479018 安装成功")
            return
        print(f"[警告] sdkmanager 返回码 {proc.returncode}，尝试回退...")

    raise RuntimeError("Android SDK / NDK 安装未完成")


def main() -> int:
    proxy = detect_proxy()
    print(f"探测代理: {proxy or '未开放（将直连）'}")
    with tempfile.TemporaryDirectory(prefix="pureboard_tools_") as td:
        tmp = Path(td)
        ensure_rust(tmp, proxy)
        ensure_jdk17(tmp, proxy)
        ensure_android_sdk(tmp, proxy)
    print("=== 全部双端编译工具链配置完成 ===")
    return 0


if __name__ == "__main__":
    sys.exit(main())
