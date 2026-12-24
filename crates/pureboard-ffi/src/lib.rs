//! PureBoard 跨平台 FFI & Android JNI 动态库接口。

use pureboard_core::app_profile::ImeRoutingMode;
use pureboard_core::PureBoardEngine;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::path::Path;
use std::ptr;
use std::sync::Mutex;

/// 不透明跨线程引擎句柄（供 Windows C ABI 与 Android JNI 共享）。
pub struct EngineHandle {
    engine: Mutex<PureBoardEngine>,
}

fn cstr_to_str<'a>(ptr: *const c_char) -> &'a str {
    if ptr.is_null() {
        return "";
    }
    unsafe { CStr::from_ptr(ptr) }.to_str().unwrap_or("")
}

fn to_c_string(s: String) -> *mut c_char {
    match CString::new(s) {
        Ok(cs) => cs.into_raw(),
        Err(_) => ptr::null_mut(),
    }
}

/// 初始化引擎实例并加载词库资产与可选个人词库文件，失败返回空指针。
#[no_mangle]
pub extern "C" fn pureboard_engine_create(
    assets_dir: *const c_char,
    user_dict_path: *const c_char,
    device_id: *const c_char,
) -> *mut EngineHandle {
    let assets_str = cstr_to_str(assets_dir);
    if assets_str.is_empty() {
        return ptr::null_mut();
    }
    let user_str = cstr_to_str(user_dict_path);
    let user_opt = if user_str.is_empty() {
        None
    } else {
        Some(Path::new(user_str))
    };
    let dev = cstr_to_str(device_id);
    let dev_id = if dev.is_empty() { "win-tsf" } else { dev };

    match PureBoardEngine::load(Path::new(assets_str), user_opt, dev_id) {
        Ok(engine) => Box::into_raw(Box::new(EngineHandle {
            engine: Mutex::new(engine),
        })),
        Err(_) => ptr::null_mut(),
    }
}

/// 查询当前拼音/符号输入，返回 UTF-8 JSON 字符串（需通过 `pureboard_string_free` 释放）。
#[no_mangle]
pub extern "C" fn pureboard_engine_query_json(
    handle: *mut EngineHandle,
    raw_input: *const c_char,
    context_before_cursor: *const c_char,
    limit: u32,
) -> *mut c_char {
    if handle.is_null() {
        return ptr::null_mut();
    }
    let handle_ref = unsafe { &*handle };
    let input = cstr_to_str(raw_input);
    let ctx = cstr_to_str(context_before_cursor);

    let Ok(guard) = handle_ref.engine.lock() else {
        return ptr::null_mut();
    };
    let resp = guard.query(input, ctx, (limit as usize).max(1));
    match serde_json::to_string(&resp) {
        Ok(json) => to_c_string(json),
        Err(_) => ptr::null_mut(),
    }
}

/// 记录一次成功选词上屏，成功返回 `0`，失败返回 `-1`。
#[no_mangle]
pub extern "C" fn pureboard_engine_commit(
    handle: *mut EngineHandle,
    word: *const c_char,
    pinyin_key: *const c_char,
) -> i32 {
    if handle.is_null() {
        return -1;
    }
    let handle_ref = unsafe { &*handle };
    let w = cstr_to_str(word);
    let pk = cstr_to_str(pinyin_key);

    let Ok(mut guard) = handle_ref.engine.lock() else {
        return -1;
    };
    match guard.commit(w, pk) {
        Ok(_) => 0,
        Err(_) => -1,
    }
}

/// 导出 AES-256-GCM 加密的个人词库 CRDT 同步信封 JSON（需由 `pureboard_string_free` 释放）。
#[no_mangle]
pub extern "C" fn pureboard_engine_export_encrypted_sync(
    handle: *mut EngineHandle,
    passphrase: *const c_char,
) -> *mut c_char {
    if handle.is_null() {
        return ptr::null_mut();
    }
    let handle_ref = unsafe { &*handle };
    let pass = cstr_to_str(passphrase);

    let Ok(guard) = handle_ref.engine.lock() else {
        return ptr::null_mut();
    };
    match guard.export_encrypted_sync(pass) {
        Ok(json) => to_c_string(json),
        Err(_) => ptr::null_mut(),
    }
}

/// 解密并无冲突合并来自远端的加密词库快照，成功返回变更条目数（>= 0），失败返回 `-1`。
#[no_mangle]
pub extern "C" fn pureboard_engine_import_encrypted_sync(
    handle: *mut EngineHandle,
    envelope_json: *const c_char,
    passphrase: *const c_char,
) -> i32 {
    if handle.is_null() {
        return -1;
    }
    let handle_ref = unsafe { &*handle };
    let env_json = cstr_to_str(envelope_json);
    let pass = cstr_to_str(passphrase);

    let Ok(mut guard) = handle_ref.engine.lock() else {
        return -1;
    };
    match guard.import_encrypted_sync(env_json, pass) {
        Ok(changed) => changed as i32,
        Err(_) => -1,
    }
}

/// 判断活动窗口路由模式：`0=中文`, `1=强制英文直通(游戏/全屏)`, `2=终端默认英文`。
#[no_mangle]
pub extern "C" fn pureboard_evaluate_window_routing(
    process_name: *const c_char,
    window_class: *const c_char,
    is_fullscreen: i32,
) -> i32 {
    let proc_s = cstr_to_str(process_name);
    let cls_s = cstr_to_str(window_class);
    match PureBoardEngine::evaluate_app_routing(proc_s, cls_s, is_fullscreen != 0) {
        ImeRoutingMode::ChineseComposition => 0,
        ImeRoutingMode::ForceAsciiPassthrough => 1,
        ImeRoutingMode::DefaultEnglishSwitchable => 2,
    }
}

/// 释放由 `pureboard_engine_query_json` 返回的堆内存字符串。
#[no_mangle]
pub extern "C" fn pureboard_string_free(ptr_str: *mut c_char) {
    if !ptr_str.is_null() {
        unsafe {
            let _ = CString::from_raw(ptr_str);
        }
    }
}

/// 销毁引擎句柄并释放全部映射内存。
#[no_mangle]
pub extern "C" fn pureboard_engine_destroy(handle: *mut EngineHandle) {
    if !handle.is_null() {
        unsafe {
            let _ = Box::from_raw(handle);
        }
    }
}

// =========================================================================
// Android JNI 导出接口 (仅在编译 aarch64-linux-android 等 Android 目标时激活)
// =========================================================================
#[cfg(target_os = "android")]
mod android_jni {
    use super::*;
    use jni::objects::{JClass, JString};
    use jni::sys::{jint, jlong, jstring};
    use jni::JNIEnv;

    fn jstr_to_rust(env: &mut JNIEnv, js: &JString) -> String {
        env.get_string(js).map(|s| s.into()).unwrap_or_default()
    }

    #[no_mangle]
    pub extern "system" fn Java_com_pureboard_ime_core_NativeEngine_nativeCreate(
        mut env: JNIEnv,
        _class: JClass,
        assets_dir: JString,
        user_dict_path: JString,
        device_id: JString,
    ) -> jlong {
        let assets = jstr_to_rust(&mut env, &assets_dir);
        let user_path = jstr_to_rust(&mut env, &user_dict_path);
        let dev = jstr_to_rust(&mut env, &device_id);
        let user_opt = if user_path.is_empty() {
            None
        } else {
            Some(Path::new(&user_path))
        };
        let dev_id = if dev.is_empty() { "android-ime" } else { &dev };

        match PureBoardEngine::load(Path::new(&assets), user_opt, dev_id) {
            Ok(engine) => Box::into_raw(Box::new(EngineHandle {
                engine: Mutex::new(engine),
            })) as jlong,
            Err(_) => 0,
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_pureboard_ime_core_NativeEngine_nativeQuery(
        mut env: JNIEnv,
        _class: JClass,
        handle: jlong,
        raw_input: JString,
        context_before_cursor: JString,
        limit: jint,
    ) -> jstring {
        if handle == 0 {
            return ptr::null_mut();
        }
        let handle_ref = unsafe { &*(handle as *const EngineHandle) };
        let input = jstr_to_rust(&mut env, &raw_input);
        let ctx = jstr_to_rust(&mut env, &context_before_cursor);

        let json_out = match handle_ref.engine.lock() {
            Ok(guard) => {
                let resp = guard.query(&input, &ctx, (limit.max(1)) as usize);
                serde_json::to_string(&resp).unwrap_or_else(|_| "{}".to_string())
            }
            Err(_) => "{}".to_string(),
        };

        env.new_string(json_out)
            .map(|s| s.into_raw())
            .unwrap_or(ptr::null_mut())
    }

    #[no_mangle]
    pub extern "system" fn Java_com_pureboard_ime_core_NativeEngine_nativeCommit(
        mut env: JNIEnv,
        _class: JClass,
        handle: jlong,
        word: JString,
        pinyin_key: JString,
    ) -> jint {
        if handle == 0 {
            return -1;
        }
        let handle_ref = unsafe { &*(handle as *const EngineHandle) };
        let w = jstr_to_rust(&mut env, &word);
        let pk = jstr_to_rust(&mut env, &pinyin_key);

        match handle_ref.engine.lock() {
            Ok(mut guard) => match guard.commit(&w, &pk) {
                Ok(_) => 0,
                Err(_) => -1,
            },
            Err(_) => -1,
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_pureboard_ime_core_NativeEngine_nativeExportEncryptedSync(
        mut env: JNIEnv,
        _class: JClass,
        handle: jlong,
        passphrase: JString,
    ) -> jstring {
        if handle == 0 {
            return ptr::null_mut();
        }
        let handle_ref = unsafe { &*(handle as *const EngineHandle) };
        let pass = jstr_to_rust(&mut env, &passphrase);
        let out = match handle_ref.engine.lock() {
            Ok(guard) => guard.export_encrypted_sync(&pass).unwrap_or_default(),
            Err(_) => String::new(),
        };
        env.new_string(out)
            .map(|s| s.into_raw())
            .unwrap_or(ptr::null_mut())
    }

    #[no_mangle]
    pub extern "system" fn Java_com_pureboard_ime_core_NativeEngine_nativeImportEncryptedSync(
        mut env: JNIEnv,
        _class: JClass,
        handle: jlong,
        envelope_json: JString,
        passphrase: JString,
    ) -> jint {
        if handle == 0 {
            return -1;
        }
        let handle_ref = unsafe { &*(handle as *const EngineHandle) };
        let env_json = jstr_to_rust(&mut env, &envelope_json);
        let pass = jstr_to_rust(&mut env, &passphrase);
        match handle_ref.engine.lock() {
            Ok(mut guard) => match guard.import_encrypted_sync(&env_json, &pass) {
                Ok(changed) => changed as jint,
                Err(_) => -1,
            },
            Err(_) => -1,
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_pureboard_ime_core_NativeEngine_nativeDestroy(
        _env: JNIEnv,
        _class: JClass,
        handle: jlong,
    ) {
        if handle != 0 {
            unsafe {
                let _ = Box::from_raw(handle as *mut EngineHandle);
            }
        }
    }
}
