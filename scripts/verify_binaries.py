"""真机校验 Windows x64 DLL C ABI 动态加载调用 与 Android ARM64 ELF .so 导出符号。"""

from __future__ import annotations

import ctypes
import json
import struct
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "assets"
DLL_PATH = ROOT / "target" / "x86_64-pc-windows-msvc" / "release" / "pureboard_ffi.dll"
TSF_DLL_PATH = ROOT / "target" / "x86_64-pc-windows-msvc" / "release" / "pureboard_win_tsf.dll"
SO_PATH = ROOT / "target" / "aarch64-linux-android" / "release" / "libpureboard_ffi.so"


def verify_windows_dll() -> None:
    if not DLL_PATH.exists():
        raise FileNotFoundError(f"未找到 Windows DLL: {DLL_PATH}")

    lib = ctypes.CDLL(str(DLL_PATH))
    lib.pureboard_engine_create.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_char_p]
    lib.pureboard_engine_create.restype = ctypes.c_void_p

    lib.pureboard_engine_query_json.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint32]
    lib.pureboard_engine_query_json.restype = ctypes.c_void_p

    lib.pureboard_engine_commit.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p]
    lib.pureboard_engine_commit.restype = ctypes.c_int

    lib.pureboard_engine_export_encrypted_sync.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
    lib.pureboard_engine_export_encrypted_sync.restype = ctypes.c_void_p

    lib.pureboard_engine_import_encrypted_sync.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p]
    lib.pureboard_engine_import_encrypted_sync.restype = ctypes.c_int

    lib.pureboard_evaluate_window_routing.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_int]
    lib.pureboard_evaluate_window_routing.restype = ctypes.c_int

    lib.pureboard_string_free.argtypes = [ctypes.c_void_p]
    lib.pureboard_string_free.restype = None

    lib.pureboard_engine_destroy.argtypes = [ctypes.c_void_p]
    lib.pureboard_engine_destroy.restype = None

    handle = lib.pureboard_engine_create(
        str(ASSETS).encode("utf-8"),
        b"",
        b"win-ctypes-verify",
    )
    assert handle, "pureboard_engine_create 返回空指针"
    try:
        ptr = lib.pureboard_engine_query_json(
            handle,
            "suanfudebenzhengzhi".encode("utf-8"),
            "在表象变换中我们需要求解哈密顿".encode("utf-8"),
            6,
        )
        assert ptr, "pureboard_engine_query_json 返回空指针"
        try:
            raw_json = ctypes.cast(ptr, ctypes.c_char_p).value.decode("utf-8")
        finally:
            lib.pureboard_string_free(ptr)

        data = json.loads(raw_json)
        top1 = data["candidates"][0]["text"]
        assert top1 == "算符的本征值", f"DLL 期望 '算符的本征值', 实际: {top1}"

        # 测试 FFI 新增的 C ABI 加密同步导出/导入闭环
        assert lib.pureboard_engine_commit(handle, "量子纠缠".encode("utf-8"), b"liang zi jiu chan") == 0
        enc_ptr = lib.pureboard_engine_export_encrypted_sync(handle, b"ffi-sync-test")
        assert enc_ptr, "pureboard_engine_export_encrypted_sync 返回空指针"
        try:
            enc_json = ctypes.cast(enc_ptr, ctypes.c_char_p).value.decode("utf-8")
        finally:
            lib.pureboard_string_free(enc_ptr)
        assert "PB_SYNC_E2EE_V1" in enc_json and "量子纠缠" not in enc_json
        assert lib.pureboard_engine_import_encrypted_sync(handle, enc_json.encode("utf-8"), b"ffi-sync-test") >= 0

        route = lib.pureboard_evaluate_window_routing(b"Endfield.exe", b"UnityWndClass", 0)
        assert route == 1, f"期望游戏直通模式 1, 实际: {route}"
        print(
            f"[WIN-DLL VERIFIED] {DLL_PATH.name} ({DLL_PATH.stat().st_size / (1024*1024):.2f} MB) | "
            f"top1='{top1}' | total_ms={data['total_ms']:.3f}ms | Endfield_route={route} | C-ABI E2EE=OK"
        )
    finally:
        lib.pureboard_engine_destroy(handle)


def verify_tsf_com_dll() -> None:
    if not TSF_DLL_PATH.exists():
        raise FileNotFoundError(f"未找到 Windows TSF COM DLL: {TSF_DLL_PATH}")
    lib = ctypes.WinDLL(str(TSF_DLL_PATH))
    for fn_name in (
        "DllGetClassObject",
        "DllCanUnloadNow",
        "DllRegisterServer",
        "DllUnregisterServer",
        "pureboard_tsf_abi_version",
    ):
        assert hasattr(lib, fn_name), f"{TSF_DLL_PATH.name} 缺少导出函数: {fn_name}"
    abi_ver = lib.pureboard_tsf_abi_version()
    assert abi_ver == 1, f"TSF ABI 版本异常: {abi_ver}"
    print(
        f"[WIN-TSF-DLL VERIFIED] {TSF_DLL_PATH.name} ({TSF_DLL_PATH.stat().st_size / (1024*1024):.2f} MB) | "
        f"5/5 COM+ABI 导出函数完整 (abi={abi_ver})"
    )


def verify_android_so() -> None:
    if not SO_PATH.exists():
        raise FileNotFoundError(f"未找到 Android ARM64 .so: {SO_PATH}")

    raw = SO_PATH.read_bytes()
    assert raw[:4] == b"\x7fELF", "不是合法 ELF 文件"
    ei_class = raw[4]  # 2 = ELF64
    ei_data = raw[5]   # 1 = Little-Endian
    e_machine = struct.unpack_from("<H", raw, 18)[0]
    assert ei_class == 2 and ei_data == 1 and e_machine == 0xB7, (
        f"ELF 架构非 ARM64 AArch64: class={ei_class}, data={ei_data}, machine=0x{e_machine:x}"
    )

    expected_jni = [
        b"Java_com_pureboard_ime_core_NativeEngine_nativeCreate",
        b"Java_com_pureboard_ime_core_NativeEngine_nativeQuery",
        b"Java_com_pureboard_ime_core_NativeEngine_nativeCommit",
        b"Java_com_pureboard_ime_core_NativeEngine_nativeExportEncryptedSync",
        b"Java_com_pureboard_ime_core_NativeEngine_nativeImportEncryptedSync",
        b"Java_com_pureboard_ime_core_NativeEngine_nativeDestroy",
    ]
    for sym in expected_jni:
        assert sym in raw, f"Android .so 缺少导出 JNI 符号: {sym.decode()}"

    print(
        f"[ANDROID-SO VERIFIED] {SO_PATH.name} ({SO_PATH.stat().st_size / (1024*1024):.2f} MB) | "
        f"ELF64 Little-Endian e_machine=0x{e_machine:02X}(EM_AARCH64) | 6/6 JNI符号完整"
    )


if __name__ == "__main__":
    verify_windows_dll()
    verify_tsf_com_dll()
    verify_android_so()
