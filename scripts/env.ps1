# PureBoard 双端编译环境变量注入脚本（PowerShell）
$ErrorActionPreference = "Stop"

$env:JAVA_HOME = Join-Path $env:USERPROFILE ".jdks\jdk-17"
$env:ANDROID_HOME = Join-Path $env:LOCALAPPDATA "Android\Sdk"
$env:ANDROID_SDK_ROOT = $env:ANDROID_HOME
$env:CARGO_HOME = Join-Path $env:USERPROFILE ".cargo"
$env:RUSTUP_HOME = Join-Path $env:USERPROFILE ".rustup"

$pathsToAdd = @(
    (Join-Path $env:CARGO_HOME "bin"),
    (Join-Path $env:JAVA_HOME "bin"),
    (Join-Path $env:ANDROID_HOME "platform-tools"),
    (Join-Path $env:ANDROID_HOME "cmdline-tools\latest\bin")
)

foreach ($p in $pathsToAdd) {
    if ((Test-Path $p) -and ($env:PATH -notlike "*$p*")) {
        $env:PATH = "$p;$env:PATH"
    }
}

$ndkRoot = Join-Path $env:ANDROID_HOME "ndk\27.2.12479018"
$ndkLlvm = Join-Path $ndkRoot "toolchains\llvm\prebuilt\windows-x86_64\bin"

if (Test-Path $ndkLlvm) {
    $env:ANDROID_NDK_HOME = $ndkRoot
    $env:CC_aarch64_linux_android = Join-Path $ndkLlvm "aarch64-linux-android26-clang.cmd"
    $env:CXX_aarch64_linux_android = Join-Path $ndkLlvm "aarch64-linux-android26-clang++.cmd"
    $env:AR_aarch64_linux_android = Join-Path $ndkLlvm "llvm-ar.exe"
    $env:CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = Join-Path $ndkLlvm "aarch64-linux-android26-clang.cmd"
}
