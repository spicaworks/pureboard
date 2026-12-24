//! PureBoard Windows TSF 固定 GUID 与 Profile 元数据定义。

use windows_core::GUID;

/// COM 类厂 CLSID: `{D8B4E6A2-7C91-4F3A-9E52-1A8C4D7F90B1}`
pub const CLSID_PUREBOARD_TEXT_SERVICE: GUID =
    GUID::from_u128(0xd8b4e6a2_7c91_4f3a_9e52_1a8c4d7f90b1);

/// 语言配置文件 Profile GUID: `{E9C5F7B3-8DA2-4E4B-AF63-2B9D5E80A1C2}`
pub const GUID_PUREBOARD_PROFILE: GUID =
    GUID::from_u128(0xe9c5f7b3_8da2_4e4b_af63_2b9d5e80a1c2);

/// 简体中文 (zh-CN) LCID / LANGID
pub const LANGID_ZH_CN: u16 = 0x0804;

/// 输入法显示名称
pub const PUREBOARD_DESC: &str = "PureBoard 极简全拼";
pub const PUREBOARD_CLSID_STR: &str = "{D8B4E6A2-7C91-4F3A-9E52-1A8C4D7F90B1}";
pub const PUREBOARD_PROFILE_GUID_STR: &str = "{E9C5F7B3-8DA2-4E4B-AF63-2B9D5E80A1C2}";
