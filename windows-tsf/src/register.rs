//! TSF COM CLSID、语言配置文件 (zh-CN) 与 Windows 10/11 全分类注册/卸载逻辑。

use crate::guids::{
    CLSID_PUREBOARD_TEXT_SERVICE, GUID_PUREBOARD_PROFILE, LANGID_ZH_CN, PUREBOARD_CLSID_STR,
    PUREBOARD_DESC,
};
use windows::Win32::Foundation::{BOOL, E_ACCESSDENIED, E_FAIL, HMODULE};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE,
    KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::Input::KeyboardAndMouse::HKL;
use windows::Win32::UI::TextServices::{
    CLSID_TF_CategoryMgr, CLSID_TF_InputProcessorProfiles, GUID_TFCAT_TIPCAP_COMLESS,
    GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT, GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT,
    GUID_TFCAT_TIPCAP_SECUREMODE, GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
    GUID_TFCAT_TIPCAP_UIELEMENTENABLED, GUID_TFCAT_TIP_KEYBOARD, ITfCategoryMgr,
    ITfInputProcessorProfileMgr, ITfInputProcessorProfiles,
};
use windows_core::{w, Error, GUID, Interface, PCWSTR, Result};

const WIN32_ERROR_ACCESS_DENIED: u32 = 5;

const CATEGORIES_TO_REGISTER: &[GUID] = &[
    GUID_TFCAT_TIP_KEYBOARD,
    GUID_TFCAT_TIPCAP_SECUREMODE,
    GUID_TFCAT_TIPCAP_UIELEMENTENABLED,
    GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT,
    GUID_TFCAT_TIPCAP_COMLESS,
    GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
    GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
];

fn to_wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn to_wide_bytes(s: &str) -> Vec<u8> {
    let wide = to_wide_z(s);
    wide.iter().flat_map(|u| u.to_le_bytes()).collect()
}

pub fn query_dll_path(hmod: HMODULE) -> Result<String> {
    let mut buf = [0u16; 1024];
    let len = unsafe { GetModuleFileNameW(hmod, &mut buf) } as usize;
    if len == 0 {
        return Err(Error::from(E_FAIL));
    }
    Ok(String::from_utf16_lossy(&buf[..len]))
}

fn reg_create_and_set_sz(subkey: &str, value_name: Option<&str>, data: &str) -> Result<()> {
    unsafe {
        let sk_w = to_wide_z(subkey);
        let mut hkey = HKEY::default();
        let err = RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(sk_w.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        );
        if err.0 == WIN32_ERROR_ACCESS_DENIED {
            return Err(Error::from(E_ACCESSDENIED));
        }
        if err.0 != 0 {
            return Err(Error::from(windows_core::HRESULT::from_win32(err.0)));
        }

        let name_w = value_name.map(to_wide_z);
        let name_ptr = match &name_w {
            Some(v) => PCWSTR(v.as_ptr()),
            None => PCWSTR::null(),
        };
        let bytes = to_wide_bytes(data);
        let set_err = RegSetValueExW(hkey, name_ptr, 0, REG_SZ, Some(&bytes));
        let _ = RegCloseKey(hkey);
        if set_err.0 == WIN32_ERROR_ACCESS_DENIED {
            return Err(Error::from(E_ACCESSDENIED));
        }
        if set_err.0 != 0 {
            return Err(Error::from(windows_core::HRESULT::from_win32(set_err.0)));
        }
        Ok(())
    }
}

/// 将 PureBoard TSF COM 组件、zh-CN 语言配置与 Win10/Win11 全分类注册到系统。
pub fn register_server(hmod: HMODULE) -> Result<()> {
    let dll_path = query_dll_path(hmod)?;
    let clsid_key = format!("SOFTWARE\\Classes\\CLSID\\{PUREBOARD_CLSID_STR}");
    let inproc_key = format!("{clsid_key}\\InprocServer32");

    reg_create_and_set_sz(&clsid_key, None, "PureBoard Text Service")?;
    reg_create_and_set_sz(&inproc_key, None, &dll_path)?;
    reg_create_and_set_sz(&inproc_key, Some("ThreadingModel"), "Apartment")?;

    unsafe {
        let coinit_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let did_coinit = coinit_hr.is_ok();

        let res = (|| -> Result<()> {
            let profiles: ITfInputProcessorProfiles =
                CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
            let desc_u16: Vec<u16> = PUREBOARD_DESC.encode_utf16().collect();
            let icon_u16: Vec<u16> = dll_path.encode_utf16().collect();

            if let Ok(mgr) = profiles.cast::<ITfInputProcessorProfileMgr>() {
                mgr.RegisterProfile(
                    &CLSID_PUREBOARD_TEXT_SERVICE,
                    LANGID_ZH_CN,
                    &GUID_PUREBOARD_PROFILE,
                    &desc_u16,
                    &icon_u16,
                    0,
                    HKL::default(),
                    0,
                    BOOL(1),
                    0,
                )?;
            } else {
                profiles.Register(&CLSID_PUREBOARD_TEXT_SERVICE)?;
                profiles.AddLanguageProfile(
                    &CLSID_PUREBOARD_TEXT_SERVICE,
                    LANGID_ZH_CN,
                    &GUID_PUREBOARD_PROFILE,
                    &desc_u16,
                    &icon_u16,
                    0,
                )?;
            }

            let cat_mgr: ITfCategoryMgr =
                CoCreateInstance(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER)?;
            for cat in CATEGORIES_TO_REGISTER {
                cat_mgr.RegisterCategory(
                    &CLSID_PUREBOARD_TEXT_SERVICE,
                    cat,
                    &CLSID_PUREBOARD_TEXT_SERVICE,
                )?;
            }
            Ok(())
        })();

        if did_coinit {
            CoUninitialize();
        }
        res
    }
}

/// 从系统中干净移除 PureBoard TSF 配置文件、类别与 COM 注册表项。
pub fn unregister_server() -> Result<()> {
    unsafe {
        let coinit_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let did_coinit = coinit_hr.is_ok();

        let com_res = (|| -> Result<()> {
            if let Ok(cat_mgr) =
                CoCreateInstance::<_, ITfCategoryMgr>(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER)
            {
                for cat in CATEGORIES_TO_REGISTER {
                    let _ = cat_mgr.UnregisterCategory(
                        &CLSID_PUREBOARD_TEXT_SERVICE,
                        cat,
                        &CLSID_PUREBOARD_TEXT_SERVICE,
                    );
                }
            }
            if let Ok(profiles) = CoCreateInstance::<_, ITfInputProcessorProfiles>(
                &CLSID_TF_InputProcessorProfiles,
                None,
                CLSCTX_INPROC_SERVER,
            ) {
                if let Ok(mgr) = profiles.cast::<ITfInputProcessorProfileMgr>() {
                    let _ = mgr.UnregisterProfile(
                        &CLSID_PUREBOARD_TEXT_SERVICE,
                        LANGID_ZH_CN,
                        &GUID_PUREBOARD_PROFILE,
                        0,
                    );
                } else {
                    let _ = profiles.Unregister(&CLSID_PUREBOARD_TEXT_SERVICE);
                }
            }
            Ok(())
        })();

        if did_coinit {
            CoUninitialize();
        }
        com_res?;

        let clsid_key = to_wide_z(&format!("SOFTWARE\\Classes\\CLSID\\{PUREBOARD_CLSID_STR}"));
        let err = RegDeleteTreeW(HKEY_LOCAL_MACHINE, PCWSTR(clsid_key.as_ptr()));
        if err.0 == WIN32_ERROR_ACCESS_DENIED {
            return Err(Error::from(E_ACCESSDENIED));
        }
        let _ = w!("unused");
        Ok(())
    }
}
