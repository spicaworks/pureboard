//! PureBoard Windows TSF (Text Services Framework) 极轻 COM 壳与 Direct2D 候选框实现。
//! 词库、用户词典与模型推理全部托管至进程外单实例 `pureboard-daemon.exe`。

pub mod candidate_window;
pub mod edit_session;
pub mod guids;
pub mod ipc_client;
pub mod register;
pub mod session;
pub mod tsf_service;
pub mod win_routing;

use crate::guids::CLSID_PUREBOARD_TEXT_SERVICE;
use crate::ipc_client::NamedPipeEngineClient;
use crate::tsf_service::create_text_service_unknown;
use core::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use windows::Win32::Foundation::{
    BOOL, CLASS_E_CLASSNOTAVAILABLE, E_INVALIDARG, E_NOINTERFACE, E_POINTER, HINSTANCE, HMODULE,
    S_FALSE, S_OK,
};
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl};
use windows::Win32::System::LibraryLoader::DisableThreadLibraryCalls;
use windows::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows_core::{implement, ComObject, HRESULT, IUnknown, Interface, GUID};

pub static GLOBAL_HINSTANCE: AtomicUsize = AtomicUsize::new(0);
pub static DLL_REF_COUNT: AtomicUsize = AtomicUsize::new(0);

static IPC_CLIENT_ONCE: OnceLock<Mutex<NamedPipeEngineClient>> = OnceLock::new();

/// 获取进程内全局复用的轻量 Named Pipe IPC 客户端（零词库与推理依赖加载）。
pub fn global_ipc_client() -> &'static Mutex<NamedPipeEngineClient> {
    IPC_CLIENT_ONCE.get_or_init(|| Mutex::new(NamedPipeEngineClient::new_default()))
}

#[implement(IClassFactory)]
struct PureBoardClassFactory;

impl IClassFactory_Impl for PureBoardClassFactory_Impl {
    fn CreateInstance(
        &self,
        punkouter: Option<&IUnknown>,
        riid: *const GUID,
        ppvobject: *mut *mut c_void,
    ) -> windows_core::Result<()> {
        if ppvobject.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe {
            *ppvobject = core::ptr::null_mut();
        }
        if punkouter.is_some() {
            return Err(windows_core::Error::from(HRESULT(-2147221232i32))); // CLASS_E_NOAGGREGATION
        }
        if riid.is_null() {
            return Err(E_INVALIDARG.into());
        }
        let service_unk = create_text_service_unknown();
        unsafe {
            let hr = service_unk.query(riid, ppvobject);
            if hr.is_err() {
                return Err(E_NOINTERFACE.into());
            }
        }
        Ok(())
    }

    fn LockServer(&self, flock: BOOL) -> windows_core::Result<()> {
        if flock.as_bool() {
            DLL_REF_COUNT.fetch_add(1, Ordering::Relaxed);
        } else {
            DLL_REF_COUNT.fetch_sub(1, Ordering::Relaxed);
        }
        Ok(())
    }
}

#[no_mangle]
pub extern "system" fn DllMain(
    hinst_dll: HINSTANCE,
    fdw_reason: u32,
    _lpv_reserved: *mut c_void,
) -> BOOL {
    if fdw_reason == DLL_PROCESS_ATTACH {
        GLOBAL_HINSTANCE.store(hinst_dll.0 as usize, Ordering::Relaxed);
        unsafe {
            let _ = DisableThreadLibraryCalls(HMODULE(hinst_dll.0));
        }
    }
    BOOL(1)
}

#[no_mangle]
pub extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() {
        return E_POINTER;
    }
    unsafe {
        *ppv = core::ptr::null_mut();
    }
    if rclsid.is_null() || riid.is_null() {
        return E_INVALIDARG;
    }
    let clsid = unsafe { *rclsid };
    if clsid != CLSID_PUREBOARD_TEXT_SERVICE {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let factory: IClassFactory = ComObject::new(PureBoardClassFactory).into_interface();
    unsafe { factory.query(riid, ppv) }
}

#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if DLL_REF_COUNT.load(Ordering::Relaxed) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[no_mangle]
pub extern "system" fn DllRegisterServer() -> HRESULT {
    let hmod = HMODULE(GLOBAL_HINSTANCE.load(Ordering::Relaxed) as *mut _);
    match register::register_server(hmod) {
        Ok(_) => S_OK,
        Err(e) => e.code(),
    }
}

#[no_mangle]
pub extern "system" fn DllUnregisterServer() -> HRESULT {
    match register::unregister_server() {
        Ok(_) => S_OK,
        Err(e) => e.code(),
    }
}

#[no_mangle]
pub extern "system" fn pureboard_tsf_abi_version() -> u32 {
    2
}
