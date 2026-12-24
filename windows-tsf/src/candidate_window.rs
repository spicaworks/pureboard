//! Direct2D + DirectWrite 4K Per-Monitor DPI 自适应圆角悬浮候选窗与「中 / 英」状态浮标。
//! 通过 32-bit Pre-multiplied Alpha DIBSection + UpdateLayeredWindow 绘制柔和阴影与抗锯齿圆角卡片，
//! 并使用 WS_EX_NOACTIVATE + WM_MOUSEACTIVATE(MA_NOACTIVATE) 保证鼠标点击选词不抢宿主输入框焦点。

use crate::session::{CandidateViewModel, PageCandidate};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Once;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_TEXT_METRICS,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, GetMonitorInfoW,
    MonitorFromPoint, ReleaseDC, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HBRUSH, HDC, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY_CURRENT_USER, KEY_READ, REG_DWORD,
    REG_VALUE_TYPE,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, KillTimer, LoadCursorW,
    RegisterClassExW, SetTimer, SetWindowLongPtrW, ShowWindow, UpdateLayeredWindow, CS_HREDRAW,
    CS_VREDRAW, GWLP_USERDATA, HICON, HMENU, IDC_ARROW, MA_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE,
    ULW_ALPHA, WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_NCDESTROY, WM_SETCURSOR, WM_TIMER,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows_core::{w, PCWSTR};

const POPUP_CLASS_NAME: PCWSTR = w!("PureBoardCandidatePopupWindow");
const TIMER_TOAST_HIDE: usize = 0x5042_01;
const TOAST_DURATION_MS: u32 = 850;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupAction {
    SelectSlot(usize),
    PrevPage,
    NextPage,
}

#[derive(Debug, Clone, Copy)]
struct RectF {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl RectF {
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }

    fn to_d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.left,
            top: self.top,
            right: self.right,
            bottom: self.bottom,
        }
    }
}

#[derive(Debug, Clone)]
struct HitZone {
    rect: RectF,
    action: PopupAction,
}

#[derive(Debug, Clone)]
pub struct RenderedFrameInfo {
    pub width: i32,
    pub height: i32,
    pub corner_alpha_zero: bool,
    pub center_max_alpha: u8,
    pub has_text_contrast: bool,
}

#[derive(Debug, Clone, Copy)]
struct ThemeColors {
    card_bg: D2D1_COLOR_F,
    card_border: D2D1_COLOR_F,
    card_top_sheen: D2D1_COLOR_F,
    highlight_bg: D2D1_COLOR_F,
    highlight_accent: D2D1_COLOR_F,
    highlight_text: D2D1_COLOR_F,
    badge_bg: D2D1_COLOR_F,
    badge_text: D2D1_COLOR_F,
    text_primary: D2D1_COLOR_F,
    text_secondary: D2D1_COLOR_F,
    index_muted: D2D1_COLOR_F,
    divider: D2D1_COLOR_F,
    shadow_base: D2D1_COLOR_F,
    toast_zh_bg: D2D1_COLOR_F,
    toast_zh_fg: D2D1_COLOR_F,
}

impl ThemeColors {
    /// 现代极简配色与材质（对齐微信输入法 / Win11 Fluent Mica）。
    fn for_mode(dark_mode: bool) -> Self {
        if dark_mode {
            Self {
                card_bg: rgba(0x1D, 0x1F, 0x24, 0.985),
                card_border: rgba(0xFF, 0xFF, 0xFF, 0.12),
                card_top_sheen: rgba(0xFF, 0xFF, 0xFF, 0.06),
                highlight_bg: rgba(0x24, 0x34, 0x4D, 1.0),
                highlight_accent: rgba(0x60, 0xA5, 0xFA, 1.0),
                highlight_text: rgba(0xE0, 0xEE, 0xFF, 1.0),
                badge_bg: rgba(0x2C, 0x31, 0x3B, 1.0),
                badge_text: rgba(0x93, 0xC5, 0xFD, 1.0),
                text_primary: rgba(0xEC, 0xEE, 0xF2, 1.0),
                text_secondary: rgba(0x94, 0xA3, 0xB8, 1.0),
                index_muted: rgba(0x64, 0x74, 0x8B, 1.0),
                divider: rgba(0xFF, 0xFF, 0xFF, 0.06),
                shadow_base: rgba(0x00, 0x00, 0x00, 0.055),
                toast_zh_bg: rgba(0x25, 0x63, 0xEB, 1.0),
                toast_zh_fg: rgba(0xFF, 0xFF, 0xFF, 1.0),
            }
        } else {
            Self {
                card_bg: rgba(0xFC, 0xFC, 0xFD, 0.985),
                card_border: rgba(0xD8, 0xDE, 0xE9, 0.95),
                card_top_sheen: rgba(0xFF, 0xFF, 0xFF, 0.85),
                highlight_bg: rgba(0xEA, 0xF2, 0xFF, 1.0),
                highlight_accent: rgba(0x25, 0x63, 0xEB, 1.0),
                highlight_text: rgba(0x1D, 0x4E, 0xD8, 1.0),
                badge_bg: rgba(0xF1, 0xF5, 0xF9, 1.0),
                badge_text: rgba(0x25, 0x63, 0xEB, 1.0),
                text_primary: rgba(0x1E, 0x29, 0x3B, 1.0),
                text_secondary: rgba(0x64, 0x74, 0x8B, 1.0),
                index_muted: rgba(0x94, 0xA3, 0xB8, 1.0),
                divider: rgba(0x0F, 0x17, 0x2A, 0.05),
                shadow_base: rgba(0x0F, 0x17, 0x2A, 0.028),
                toast_zh_bg: rgba(0x25, 0x63, 0xEB, 1.0),
                toast_zh_fg: rgba(0xFF, 0xFF, 0xFF, 1.0),
            }
        }
    }
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (r as f32) / 255.0,
        g: (g as f32) / 255.0,
        b: (b as f32) / 255.0,
        a,
    }
}

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub fn is_system_dark_mode() -> bool {
    unsafe {
        let mut hkey = windows::Win32::System::Registry::HKEY::default();
        let subkey = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey, 0, KEY_READ, &mut hkey).is_err() {
            return false;
        }
        let mut val: u32 = 1;
        let mut cb = std::mem::size_of::<u32>() as u32;
        let mut ty = REG_VALUE_TYPE::default();
        let status = RegQueryValueExW(
            hkey,
            w!("AppsUseLightTheme"),
            None,
            Some(&mut ty),
            Some((&mut val as *mut u32).cast::<u8>()),
            Some(&mut cb),
        );
        let _ = RegCloseKey(hkey);
        status.is_ok() && ty == REG_DWORD && val == 0
    }
}

struct WindowSharedState {
    hit_zones: Vec<HitZone>,
    callback: Option<Rc<dyn Fn(PopupAction)>>,
}

struct D2DRenderer {
    _d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    dc_target: ID2D1DCRenderTarget,
}

impl D2DRenderer {
    fn new() -> Result<Self, String> {
        unsafe {
            let d2d_factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                    .map_err(|e| format!("D2D1CreateFactory 失败: {e:?}"))?;
            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory 失败: {e:?}"))?;

            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let dc_target = d2d_factory
                .CreateDCRenderTarget(&props)
                .map_err(|e| format!("CreateDCRenderTarget 失败: {e:?}"))?;
            dc_target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            Ok(Self {
                _d2d_factory: d2d_factory,
                dwrite_factory,
                dc_target,
            })
        }
    }

    fn create_format(&self, size: f32, weight: i32) -> Result<IDWriteTextFormat, String> {
        unsafe {
            let w_enum = match weight {
                600 => DWRITE_FONT_WEIGHT_SEMI_BOLD,
                500 => DWRITE_FONT_WEIGHT_MEDIUM,
                _ => DWRITE_FONT_WEIGHT_NORMAL,
            };
            self.dwrite_factory
                .CreateTextFormat(
                    w!("Microsoft YaHei UI"),
                    None,
                    w_enum,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("zh-CN"),
                )
                .map_err(|e| format!("CreateTextFormat 失败: {e:?}"))
        }
    }

    fn measure_layout(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
    ) -> Result<(IDWriteTextLayout, f32, f32), String> {
        unsafe {
            let wide = utf16(text);
            let layout = self
                .dwrite_factory
                .CreateTextLayout(&wide, fmt, 2000.0, 200.0)
                .map_err(|e| format!("CreateTextLayout 失败: {e:?}"))?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout
                .GetMetrics(&mut metrics)
                .map_err(|e| format!("GetMetrics 失败: {e:?}"))?;
            Ok((
                layout,
                metrics.widthIncludingTrailingWhitespace.max(1.0),
                metrics.height.max(1.0),
            ))
        }
    }

    /// 渲染现代旗舰输入法级双行候选卡片（8 层弥散投影 + 品牌左竖条选中胶囊 + 独立纤细蓝光标 + ‹ 1/3 › 可点击翻页）。
    fn render_to_dib(
        &self,
        screen_dc: HDC,
        vm: &CandidateViewModel,
        dpi: u32,
        dark_mode: bool,
    ) -> Result<(RenderedDibSurface, Vec<HitZone>, i32), String> {
        let scale = (dpi.max(96) as f32) / 96.0;
        let colors = ThemeColors::for_mode(dark_mode);

        let py_fmt = self.create_format(12.5 * scale, 400)?;
        let badge_fmt = self.create_format(10.0 * scale, 500)?;
        let pager_fmt = self.create_format(11.5 * scale, 400)?;
        let idx_fmt = self.create_format(11.5 * scale, 400)?;
        let cand_fmt = self.create_format(15.0 * scale, 400)?;
        let cand_bold_fmt = self.create_format(15.0 * scale, 500)?;
        let hint_fmt = self.create_format(11.0 * scale, 400)?;

        let shadow_pad = (14.0 * scale).ceil() as i32;
        let pad_x = 11.0 * scale;
        let pad_y = 6.5 * scale;
        let row_gap = 4.0 * scale;
        let pill_pad_x = 7.5 * scale;
        let pill_pad_y = 3.5 * scale;
        let accent_reserve = 3.0 * scale;
        let item_gap = 3.0 * scale;

        // 拼音行美化：单引号转清爽空格，并拆出独立光标 `|` 绘制为 1.5dp 品牌蓝纤细竖线
        let clean_py = vm.pinyin_header.replace('\'', " ");
        let (py_before_raw, py_after_raw) = if let Some(pos) = clean_py.find('|') {
            (&clean_py[..pos], Some(&clean_py[pos + 1..]))
        } else {
            (clean_py.as_str(), None)
        };
        let py_before_txt = if py_before_raw.is_empty() && py_after_raw.is_none() {
            " ".to_string()
        } else {
            py_before_raw.to_string()
        };
        let (py_pre_layout, py_pre_w, py_pre_h) = if py_before_txt.is_empty() {
            let (l, _, h) = self.measure_layout(" ", &py_fmt)?;
            (l, 0.0, h)
        } else {
            self.measure_layout(&py_before_txt, &py_fmt)?
        };
        let py_post_measured = match py_after_raw {
            Some(s) if !s.is_empty() => {
                let (l, w, h) = self.measure_layout(s, &py_fmt)?;
                Some((l, w, h))
            }
            _ => None,
        };
        let caret_gap = if py_after_raw.is_some() { 5.5 * scale } else { 0.0 };
        let py_w = py_pre_w
            + caret_gap
            + py_post_measured.as_ref().map(|(_, w, _)| *w).unwrap_or(0.0);
        let py_h = py_pre_h
            .max(py_post_measured.as_ref().map(|(_, _, h)| *h).unwrap_or(0.0));

        // 精致 ‹ 1/3 › 可点击翻页控件
        let (prev_layout, prev_w, prev_h) = self.measure_layout("‹", &pager_fmt)?;
        let page_str = format!("{}/{}", vm.page_index + 1, vm.total_pages.max(1));
        let (page_layout, page_w, page_h) = self.measure_layout(&page_str, &badge_fmt)?;
        let (next_layout, next_w, next_h) = self.measure_layout("›", &pager_fmt)?;
        let arrow_pad = 5.0 * scale;
        let pager_w = (prev_w + arrow_pad * 2.0) + 2.0 * scale + page_w + 2.0 * scale + (next_w + arrow_pad * 2.0);
        let pager_h = prev_h.max(page_h).max(next_h);

        let badge_measured = match &vm.mode_badge {
            Some(b) => {
                let (l, w, h) = self.measure_layout(b, &badge_fmt)?;
                Some((l, w, h))
            }
            None => None,
        };

        let badge_box_w = badge_measured
            .as_ref()
            .map(|(_, w, _)| w + 14.0 * scale)
            .unwrap_or(0.0);
        let top_row_w = py_w
            + 14.0 * scale
            + badge_box_w
            + if badge_measured.is_some() { 8.0 * scale } else { 0.0 }
            + pager_w;
        let top_row_h = py_h.max(pager_h).max(18.0 * scale);

        struct MeasuredCandidate {
            item: PageCandidate,
            idx_layout: IDWriteTextLayout,
            idx_w: f32,
            idx_h: f32,
            txt_layout: IDWriteTextLayout,
            txt_w: f32,
            txt_h: f32,
            hint_measured: Option<(IDWriteTextLayout, f32, f32)>,
            pill_w: f32,
        }

        let mut measured_cands = Vec::with_capacity(vm.page_items.len());
        let mut cands_row_w = 0.0f32;
        let mut cands_row_h = 26.0 * scale;

        for (pos, item) in vm.page_items.iter().enumerate() {
            // 去除土气句点 `.`，改为轻盈纯数字编号
            let idx_str = format!("{}", item.index_label);
            let (idx_layout, idx_w, idx_h) = self.measure_layout(&idx_str, &idx_fmt)?;
            let fmt = if item.is_highlighted {
                &cand_bold_fmt
            } else {
                &cand_fmt
            };
            let (txt_layout, txt_w, txt_h) = self.measure_layout(&item.text, fmt)?;
            let hint_measured = if item.hint.is_empty() {
                None
            } else {
                let (hl, hw, hh) = self.measure_layout(&item.hint, &hint_fmt)?;
                Some((hl, hw, hh))
            };
            let extra_hint_w = hint_measured
                .as_ref()
                .map(|(_, hw, _)| 5.0 * scale + hw)
                .unwrap_or(0.0);
            let left_pad = pill_pad_x + if item.is_highlighted { accent_reserve } else { 0.0 };
            let pill_w = left_pad + idx_w + 4.0 * scale + txt_w + extra_hint_w + pill_pad_x;
            let content_h = txt_h
                .max(idx_h)
                .max(hint_measured.as_ref().map(|(_, _, hh)| *hh).unwrap_or(0.0));
            let pill_h = content_h + pill_pad_y * 2.0;
            cands_row_h = cands_row_h.max(pill_h);
            cands_row_w += pill_w;
            if pos > 0 {
                cands_row_w += item_gap;
            }
            measured_cands.push(MeasuredCandidate {
                item: item.clone(),
                idx_layout,
                idx_w,
                idx_h,
                txt_layout,
                txt_w,
                txt_h,
                hint_measured,
                pill_w,
            });
        }

        let card_w = (top_row_w.max(cands_row_w) + pad_x * 2.0).max(165.0 * scale);
        let card_h = pad_y * 2.0 + top_row_h + row_gap + 1.0 + row_gap + cands_row_h;

        let total_w = (card_w.ceil() as i32) + shadow_pad * 2;
        let total_h = (card_h.ceil() as i32) + shadow_pad * 2;

        let surface = RenderedDibSurface::create(screen_dc, total_w, total_h)?;
        let mut hit_zones = Vec::new();

        unsafe {
            let bind_rect = RECT {
                left: 0,
                top: 0,
                right: total_w,
                bottom: total_h,
            };
            self.dc_target
                .BindDC(surface.mem_dc, &bind_rect)
                .map_err(|e| format!("BindDC 失败: {e:?}"))?;

            let brush_bg = self
                .dc_target
                .CreateSolidColorBrush(&colors.card_bg, None)
                .map_err(|e| format!("创建背景画刷失败: {e:?}"))?;
            let brush_border = self
                .dc_target
                .CreateSolidColorBrush(&colors.card_border, None)
                .map_err(|e| format!("创建边框画刷失败: {e:?}"))?;
            let brush_sheen = self
                .dc_target
                .CreateSolidColorBrush(&colors.card_top_sheen, None)
                .map_err(|e| format!("创建高光画刷失败: {e:?}"))?;
            let brush_hi_bg = self
                .dc_target
                .CreateSolidColorBrush(&colors.highlight_bg, None)
                .map_err(|e| format!("创建高亮画刷失败: {e:?}"))?;
            let brush_accent = self
                .dc_target
                .CreateSolidColorBrush(&colors.highlight_accent, None)
                .map_err(|e| format!("创建强调竖条画刷失败: {e:?}"))?;
            let brush_hi_txt = self
                .dc_target
                .CreateSolidColorBrush(&colors.highlight_text, None)
                .map_err(|e| format!("创建高亮字画刷失败: {e:?}"))?;
            let brush_badge_bg = self
                .dc_target
                .CreateSolidColorBrush(&colors.badge_bg, None)
                .map_err(|e| format!("创建胶囊画刷失败: {e:?}"))?;
            let brush_badge_txt = self
                .dc_target
                .CreateSolidColorBrush(&colors.badge_text, None)
                .map_err(|e| format!("创建胶囊文字画刷失败: {e:?}"))?;
            let brush_primary = self
                .dc_target
                .CreateSolidColorBrush(&colors.text_primary, None)
                .map_err(|e| format!("创建主色画刷失败: {e:?}"))?;
            let brush_secondary = self
                .dc_target
                .CreateSolidColorBrush(&colors.text_secondary, None)
                .map_err(|e| format!("创建次色画刷失败: {e:?}"))?;
            let brush_idx_muted = self
                .dc_target
                .CreateSolidColorBrush(&colors.index_muted, None)
                .map_err(|e| format!("创建编号画刷失败: {e:?}"))?;
            let brush_divider = self
                .dc_target
                .CreateSolidColorBrush(&colors.divider, None)
                .map_err(|e| format!("创建分割线画刷失败: {e:?}"))?;

            let card_left = shadow_pad as f32;
            let card_top = (shadow_pad as f32) - 2.0 * scale;
            let card_right = card_left + card_w;
            let card_bottom = card_top + card_h;
            let corner_r = 10.0 * scale;

            self.dc_target.BeginDraw();
            let transparent = D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            };
            self.dc_target.Clear(Some(&transparent));

            // 8 层高斯衰减弥散投影（紧凑投影半径，底部自然下沉，四周最外角保持 alpha=0）
            for layer in (1..=8).rev() {
                let t = (layer as f32) / 8.0;
                let spread = t * 10.0 * scale;
                let y_shift = t * 4.0 * scale;
                let mut sc = colors.shadow_base;
                sc.a *= (1.0 - t * 0.72).powi(2) * 1.65;
                if let Ok(s_brush) = self.dc_target.CreateSolidColorBrush(&sc, None) {
                    let sr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: (card_left - spread).max(1.0),
                            top: (card_top - spread * 0.35 + y_shift).max(1.0),
                            right: (card_right + spread).min((total_w - 1) as f32),
                            bottom: (card_bottom + spread + y_shift).min((total_h - 1) as f32),
                        },
                        radiusX: corner_r + spread * 0.55,
                        radiusY: corner_r + spread * 0.55,
                    };
                    self.dc_target.FillRoundedRectangle(&sr, &s_brush);
                }
            }

            let card_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: card_left,
                    top: card_top,
                    right: card_right,
                    bottom: card_bottom,
                },
                radiusX: corner_r,
                radiusY: corner_r,
            };
            self.dc_target.FillRoundedRectangle(&card_rr, &brush_bg);
            self.dc_target
                .DrawRoundedRectangle(&card_rr, &brush_border, (1.0 * scale).max(1.0), None);
            // 内顶部 1px 柔光微描边增强玻璃/瓷白立体层次
            let sheen_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: card_left + corner_r * 0.9,
                    top: card_top + (1.0 * scale).max(1.0),
                    right: card_right - corner_r * 0.9,
                    bottom: card_top + (2.0 * scale).max(1.5),
                },
                radiusX: 0.5,
                radiusY: 0.5,
            };
            self.dc_target.FillRoundedRectangle(&sheen_rr, &brush_sheen);

            // 顶行：拼音 + 独立 1.5dp 品牌蓝纤细光标竖线
            let top_y = card_top + pad_y;
            let py_x = card_left + pad_x;
            let py_y = top_y + (top_row_h - py_h) * 0.5;
            if py_pre_w > 0.0 {
                self.dc_target.DrawTextLayout(
                    D2D_POINT_2F { x: py_x, y: py_y },
                    &py_pre_layout,
                    &brush_primary,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                );
            }
            if py_after_raw.is_some() {
                let cx = py_x + py_pre_w + 2.0 * scale;
                let caret_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx,
                        top: py_y + 2.0 * scale,
                        right: cx + (1.5 * scale).max(1.5),
                        bottom: py_y + py_h - 2.0 * scale,
                    },
                    radiusX: 0.8 * scale,
                    radiusY: 0.8 * scale,
                };
                self.dc_target.FillRoundedRectangle(&caret_rr, &brush_accent);
            }
            if let Some((ref post_layout, _, _)) = py_post_measured {
                self.dc_target.DrawTextLayout(
                    D2D_POINT_2F {
                        x: py_x + py_pre_w + caret_gap,
                        y: py_y,
                    },
                    post_layout,
                    &brush_primary,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                );
            }

            // 右上角：精致 ‹ 1/3 › 可点击翻页热区
            let pager_left = card_right - pad_x - pager_w;
            let prev_rect = RectF {
                left: pager_left,
                top: top_y,
                right: pager_left + prev_w + arrow_pad * 2.0,
                bottom: top_y + top_row_h,
            };
            let prev_brush = if vm.page_index > 0 {
                &brush_secondary
            } else {
                &brush_idx_muted
            };
            self.dc_target.DrawTextLayout(
                D2D_POINT_2F {
                    x: prev_rect.left + arrow_pad,
                    y: top_y + (top_row_h - prev_h) * 0.5 - 0.5 * scale,
                },
                &prev_layout,
                prev_brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
            hit_zones.push(HitZone {
                rect: prev_rect,
                action: PopupAction::PrevPage,
            });

            let page_x = prev_rect.right + 2.0 * scale;
            self.dc_target.DrawTextLayout(
                D2D_POINT_2F {
                    x: page_x,
                    y: top_y + (top_row_h - page_h) * 0.5,
                },
                &page_layout,
                &brush_secondary,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );

            let next_left = page_x + page_w + 2.0 * scale;
            let next_rect = RectF {
                left: next_left,
                top: top_y,
                right: next_left + next_w + arrow_pad * 2.0,
                bottom: top_y + top_row_h,
            };
            let next_brush = if vm.page_index + 1 < vm.total_pages.max(1) {
                &brush_secondary
            } else {
                &brush_idx_muted
            };
            self.dc_target.DrawTextLayout(
                D2D_POINT_2F {
                    x: next_rect.left + arrow_pad,
                    y: top_y + (top_row_h - next_h) * 0.5 - 0.5 * scale,
                },
                &next_layout,
                next_brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
            hit_zones.push(HitZone {
                rect: next_rect,
                action: PopupAction::NextPage,
            });

            if let Some((b_layout, b_w, b_h)) = badge_measured {
                let badge_right = pager_left - 10.0 * scale;
                let badge_left = badge_right - (b_w + 14.0 * scale);
                let badge_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: badge_left,
                        top: top_y + 2.0 * scale,
                        right: badge_right,
                        bottom: top_y + top_row_h - 2.0 * scale,
                    },
                    radiusX: 7.0 * scale,
                    radiusY: 7.0 * scale,
                };
                self.dc_target
                    .FillRoundedRectangle(&badge_rr, &brush_badge_bg);
                self.dc_target.DrawTextLayout(
                    D2D_POINT_2F {
                        x: badge_left + 7.0 * scale,
                        y: top_y + (top_row_h - b_h) * 0.5,
                    },
                    &b_layout,
                    &brush_badge_txt,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                );
            }

            // 微妙内缩分割线（左右各缩进 16dp）
            let div_y = top_y + top_row_h + row_gap;
            let div_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: card_left + pad_x,
                    top: div_y,
                    right: card_right - pad_x,
                    bottom: div_y + (1.0 * scale).max(1.0),
                },
                radiusX: 0.5,
                radiusY: 0.5,
            };
            self.dc_target.FillRoundedRectangle(&div_rr, &brush_divider);

            let mut cur_x = card_left + pad_x;
            let row2_top = div_y + 1.0 + row_gap;

            for (slot_idx, mc) in measured_cands.into_iter().enumerate() {
                let pill_rect = RectF {
                    left: cur_x,
                    top: row2_top,
                    right: cur_x + mc.pill_w,
                    bottom: row2_top + cands_row_h,
                };
                if mc.item.is_highlighted {
                    let hi_rr = D2D1_ROUNDED_RECT {
                        rect: pill_rect.to_d2d(),
                        radiusX: 7.0 * scale,
                        radiusY: 7.0 * scale,
                    };
                    self.dc_target.FillRoundedRectangle(&hi_rr, &brush_hi_bg);

                    // 极淡 1px 描边增强胶囊层次感
                    let hi_border_color = if dark_mode {
                        rgba(0x60, 0xA5, 0xFA, 0.22)
                    } else {
                        rgba(0x25, 0x63, 0xEB, 0.14)
                    };
                    if let Ok(hi_border_brush) =
                        self.dc_target.CreateSolidColorBrush(&hi_border_color, None)
                    {
                        self.dc_target.DrawRoundedRectangle(
                            &hi_rr,
                            &hi_border_brush,
                            (1.0 * scale).max(1.0),
                            None,
                        );
                    }

                    // 左侧 2.5dp 圆角品牌强调竖条
                    let bar_h = cands_row_h * 0.50;
                    let bar_top = pill_rect.top + (cands_row_h - bar_h) * 0.5;
                    let bar_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: pill_rect.left + 2.0 * scale,
                            top: bar_top,
                            right: pill_rect.left + 4.5 * scale,
                            bottom: bar_top + bar_h,
                        },
                        radiusX: 1.25 * scale,
                        radiusY: 1.25 * scale,
                    };
                    self.dc_target.FillRoundedRectangle(&bar_rr, &brush_accent);
                }

                let inner_x = cur_x + pill_pad_x + if mc.item.is_highlighted { accent_reserve } else { 0.0 };
                let idx_y = pill_rect.top + (cands_row_h - mc.idx_h) * 0.5 + 0.5 * scale;
                let txt_y = pill_rect.top + (cands_row_h - mc.txt_h) * 0.5;
                let idx_brush = if mc.item.is_highlighted {
                    &brush_accent
                } else {
                    &brush_idx_muted
                };
                let txt_brush = if mc.item.is_highlighted {
                    &brush_hi_txt
                } else {
                    &brush_primary
                };

                self.dc_target.DrawTextLayout(
                    D2D_POINT_2F { x: inner_x, y: idx_y },
                    &mc.idx_layout,
                    idx_brush,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                );
                let txt_x = inner_x + mc.idx_w + 4.0 * scale;
                self.dc_target.DrawTextLayout(
                    D2D_POINT_2F { x: txt_x, y: txt_y },
                    &mc.txt_layout,
                    txt_brush,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                );
                if let Some((ref hl, _, hh)) = mc.hint_measured {
                    self.dc_target.DrawTextLayout(
                        D2D_POINT_2F {
                            x: txt_x + mc.txt_w + 5.0 * scale,
                            y: pill_rect.top + (cands_row_h - hh) * 0.5 + 0.5 * scale,
                        },
                        hl,
                        &brush_secondary,
                        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    );
                }

                hit_zones.push(HitZone {
                    rect: pill_rect,
                    action: PopupAction::SelectSlot(slot_idx),
                });
                cur_x += mc.pill_w + item_gap;
            }

            self.dc_target
                .EndDraw(None, None)
                .map_err(|e| format!("Direct2D EndDraw 失败: {e:?}"))?;
        }

        Ok((surface, hit_zones, shadow_pad))
    }

    /// 渲染现代品牌感「中 / 英」圆角状态浮标（32×32dp，中文态品牌蓝底白字，英文态瓷白/炭灰底）。
    fn render_mode_toast_to_dib(
        &self,
        screen_dc: HDC,
        ascii_mode: bool,
        dpi: u32,
        dark_mode: bool,
    ) -> Result<(RenderedDibSurface, i32), String> {
        let scale = (dpi.max(96) as f32) / 96.0;
        let colors = ThemeColors::for_mode(dark_mode);
        let label = if ascii_mode { "英" } else { "中" };
        let fmt = self.create_format(14.5 * scale, 500)?;
        let (layout, txt_w, txt_h) = self.measure_layout(label, &fmt)?;

        let shadow_pad = (9.0 * scale).ceil() as i32;
        let badge_size = 32.0 * scale;
        let total_w = (badge_size.ceil() as i32) + shadow_pad * 2;
        let total_h = (badge_size.ceil() as i32) + shadow_pad * 2;

        let surface = RenderedDibSurface::create(screen_dc, total_w, total_h)?;

        unsafe {
            let bind_rect = RECT {
                left: 0,
                top: 0,
                right: total_w,
                bottom: total_h,
            };
            self.dc_target
                .BindDC(surface.mem_dc, &bind_rect)
                .map_err(|e| format!("BindDC 失败: {e:?}"))?;

            let bg_color = if ascii_mode {
                colors.card_bg
            } else {
                colors.toast_zh_bg
            };
            let fg_color = if ascii_mode {
                colors.text_primary
            } else {
                colors.toast_zh_fg
            };
            let border_color = if ascii_mode {
                colors.card_border
            } else {
                rgba(0xFF, 0xFF, 0xFF, 0.18)
            };
            let brush_bg = self
                .dc_target
                .CreateSolidColorBrush(&bg_color, None)
                .map_err(|e| format!("创建浮标背景画刷失败: {e:?}"))?;
            let brush_border = self
                .dc_target
                .CreateSolidColorBrush(&border_color, None)
                .map_err(|e| format!("创建浮标边框画刷失败: {e:?}"))?;
            let brush_fg = self
                .dc_target
                .CreateSolidColorBrush(&fg_color, None)
                .map_err(|e| format!("创建浮标文字画刷失败: {e:?}"))?;

            let card_left = shadow_pad as f32;
            let card_top = (shadow_pad as f32) - 1.0 * scale;
            let card_right = card_left + badge_size;
            let card_bottom = card_top + badge_size;
            let corner_r = 8.5 * scale;

            self.dc_target.BeginDraw();
            let transparent = D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            };
            self.dc_target.Clear(Some(&transparent));

            for layer in (1..=6).rev() {
                let t = (layer as f32) / 6.0;
                let spread = t * 7.5 * scale;
                let y_shift = t * 3.0 * scale;
                let mut sc = colors.shadow_base;
                sc.a *= (1.0 - t * 0.72).powi(2) * 1.8;
                if let Ok(s_brush) = self.dc_target.CreateSolidColorBrush(&sc, None) {
                    let sr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: (card_left - spread).max(1.0),
                            top: (card_top - spread * 0.3 + y_shift).max(1.0),
                            right: (card_right + spread).min((total_w - 1) as f32),
                            bottom: (card_bottom + spread + y_shift).min((total_h - 1) as f32),
                        },
                        radiusX: corner_r + spread * 0.5,
                        radiusY: corner_r + spread * 0.5,
                    };
                    self.dc_target.FillRoundedRectangle(&sr, &s_brush);
                }
            }

            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: card_left,
                    top: card_top,
                    right: card_right,
                    bottom: card_bottom,
                },
                radiusX: corner_r,
                radiusY: corner_r,
            };
            self.dc_target.FillRoundedRectangle(&rr, &brush_bg);
            self.dc_target
                .DrawRoundedRectangle(&rr, &brush_border, (1.0 * scale).max(1.0), None);
            self.dc_target.DrawTextLayout(
                D2D_POINT_2F {
                    x: card_left + (badge_size - txt_w) * 0.5,
                    y: card_top + (badge_size - txt_h) * 0.5 - 0.5 * scale,
                },
                &layout,
                &brush_fg,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );

            self.dc_target
                .EndDraw(None, None)
                .map_err(|e| format!("Direct2D EndDraw 失败: {e:?}"))?;
        }

        Ok((surface, shadow_pad))
    }
}

struct RenderedDibSurface {
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_obj: windows::Win32::Graphics::Gdi::HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl RenderedDibSurface {
    fn create(screen_dc: HDC, width: i32, height: i32) -> Result<Self, String> {
        unsafe {
            let mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc.is_invalid() {
                return Err("CreateCompatibleDC 失败".to_string());
            }

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: Default::default(),
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| {
                    let _ = DeleteDC(mem_dc);
                    format!("CreateDIBSection 失败: {e:?}")
                })?;

            let old_obj = SelectObject(mem_dc, bitmap);
            Ok(Self {
                mem_dc,
                bitmap,
                old_obj,
                bits: bits.cast::<u8>(),
                width,
                height,
            })
        }
    }

    fn pixels(&self) -> &[u8] {
        let len = (self.width as usize) * (self.height as usize) * 4;
        unsafe { std::slice::from_raw_parts(self.bits, len) }
    }
}

impl Drop for RenderedDibSurface {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.mem_dc, self.old_obj);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.mem_dc);
        }
    }
}

pub struct CandidatePopupWindow {
    hwnd: HWND,
    renderer: D2DRenderer,
    shared: Rc<RefCell<WindowSharedState>>,
    visible: AtomicBool,
}

impl CandidatePopupWindow {
    pub fn create(hinstance: HINSTANCE) -> Result<Self, String> {
        ensure_window_class(hinstance);
        let renderer = D2DRenderer::new()?;
        let shared = Rc::new(RefCell::new(WindowSharedState {
            hit_zones: Vec::new(),
            callback: None,
        }));

        let shared_ptr = Rc::into_raw(shared.clone());
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                POPUP_CLASS_NAME,
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                HMENU::default(),
                hinstance,
                None,
            )
            .map_err(|e| {
                let _ = Rc::from_raw(shared_ptr);
                format!("CreateWindowExW 创建候选窗失败: {e:?}")
            })?
        };

        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, shared_ptr as isize);
        }

        Ok(Self {
            hwnd,
            renderer,
            shared,
            visible: AtomicBool::new(false),
        })
    }

    pub fn set_action_callback<F>(&self, cb: F)
    where
        F: Fn(PopupAction) + 'static,
    {
        self.shared.borrow_mut().callback = Some(Rc::new(cb));
    }

    pub fn clear_action_callback(&self) {
        self.shared.borrow_mut().callback = None;
    }

    /// 根据光标/选区屏幕锚点自适应多屏 DPI 渲染并显示候选框。
    pub fn show_at(&self, anchor: RECT, vm: &CandidateViewModel) -> Result<(), String> {
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_TOAST_HIDE);
            let (dpi_x, work) = query_monitor_metrics(anchor);
            let screen_dc = GetDC(None);
            let render_res =
                self.renderer
                    .render_to_dib(screen_dc, vm, dpi_x, is_system_dark_mode());
            let (surface, hit_zones, shadow_pad) = match render_res {
                Ok(v) => v,
                Err(e) => {
                    let _ = ReleaseDC(None, screen_dc);
                    return Err(e);
                }
            };
            self.shared.borrow_mut().hit_zones = hit_zones;
            let res = self.blit_surface(screen_dc, anchor, work, dpi_x, &surface, shadow_pad);
            let _ = ReleaseDC(None, screen_dc);
            res
        }
    }

    /// 在光标旁显示 850ms 自动隐藏的「中 / 英」状态切换浮标。
    pub fn show_mode_toast(&self, anchor: RECT, ascii_mode: bool) -> Result<(), String> {
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_TOAST_HIDE);
            self.shared.borrow_mut().hit_zones.clear();
            let (dpi_x, work) = query_monitor_metrics(anchor);
            let screen_dc = GetDC(None);
            let render_res = self.renderer.render_mode_toast_to_dib(
                screen_dc,
                ascii_mode,
                dpi_x,
                is_system_dark_mode(),
            );
            let (surface, shadow_pad) = match render_res {
                Ok(v) => v,
                Err(e) => {
                    let _ = ReleaseDC(None, screen_dc);
                    return Err(e);
                }
            };
            let res = self.blit_surface(screen_dc, anchor, work, dpi_x, &surface, shadow_pad);
            let _ = ReleaseDC(None, screen_dc);
            let _ = SetTimer(self.hwnd, TIMER_TOAST_HIDE, TOAST_DURATION_MS, None);
            res
        }
    }

    unsafe fn blit_surface(
        &self,
        screen_dc: HDC,
        anchor: RECT,
        work: RECT,
        dpi_x: u32,
        surface: &RenderedDibSurface,
        shadow_pad: i32,
    ) -> Result<(), String> {
        let scale = (dpi_x.max(96) as f32) / 96.0;
        let gap = (6.0 * scale).round() as i32;
        let card_w = surface.width - shadow_pad * 2;
        let card_h = surface.height - shadow_pad * 2;

        let mut card_x = anchor.left;
        if card_x + card_w > work.right - 8 {
            card_x = (work.right - card_w - 8).max(work.left + 4);
        }
        if card_x < work.left + 4 {
            card_x = work.left + 4;
        }

        let mut card_y = anchor.bottom + gap;
        if card_y + card_h > work.bottom - 8 {
            let above = anchor.top - card_h - gap;
            card_y = if above >= work.top + 4 {
                above
            } else {
                (work.bottom - card_h - 8).max(work.top + 4)
            };
        }

        let dst_pt = POINT {
            x: card_x - shadow_pad,
            y: card_y - shadow_pad,
        };
        let src_pt = POINT { x: 0, y: 0 };
        let win_size = SIZE {
            cx: surface.width,
            cy: surface.height,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };

        UpdateLayeredWindow(
            self.hwnd,
            screen_dc,
            Some(&dst_pt),
            Some(&win_size),
            surface.mem_dc,
            Some(&src_pt),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
        .map_err(|e| format!("UpdateLayeredWindow 失败: {e:?}"))?;

        self.visible.store(true, Ordering::Release);
        let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        Ok(())
    }

    pub fn hide(&self) {
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_TOAST_HIDE);
            if self.visible.swap(false, Ordering::AcqRel) {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// 执行一次候选窗离屏 Direct2D 渲染并统计像素帧缓冲区质量。
    pub fn render_frame_for_test(
        &self,
        vm: &CandidateViewModel,
        dpi: u32,
        dark_mode: bool,
    ) -> Result<RenderedFrameInfo, String> {
        unsafe {
            let screen_dc = GetDC(None);
            let res = self.renderer.render_to_dib(screen_dc, vm, dpi, dark_mode);
            let _ = ReleaseDC(None, screen_dc);
            let (surface, _, _) = res?;
            Ok(analyze_surface(&surface))
        }
    }

    /// 执行一次「中 / 英」状态浮标离屏 Direct2D 渲染并统计像素质量。
    pub fn render_toast_for_test(
        &self,
        ascii_mode: bool,
        dpi: u32,
        dark_mode: bool,
    ) -> Result<RenderedFrameInfo, String> {
        unsafe {
            let screen_dc = GetDC(None);
            let res = self
                .renderer
                .render_mode_toast_to_dib(screen_dc, ascii_mode, dpi, dark_mode);
            let _ = ReleaseDC(None, screen_dc);
            let (surface, _) = res?;
            Ok(analyze_surface(&surface))
        }
    }
}

unsafe fn query_monitor_metrics(anchor: RECT) -> (u32, RECT) {
    let anchor_pt = POINT {
        x: anchor.left,
        y: anchor.bottom,
    };
    let hmon = MonitorFromPoint(anchor_pt, MONITOR_DEFAULTTONEAREST);
    let mut dpi_x: u32 = 96;
    let mut dpi_y: u32 = 96;
    let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);

    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let _ = GetMonitorInfoW(hmon, &mut mi);
    (dpi_x, mi.rcWork)
}

fn analyze_surface(surface: &RenderedDibSurface) -> RenderedFrameInfo {
    let w = surface.width;
    let h = surface.height;
    let px = surface.pixels();
    let alpha_at = |x: i32, y: i32| -> u8 {
        let idx = ((y as usize) * (w as usize) + (x as usize)) * 4 + 3;
        px.get(idx).copied().unwrap_or(255)
    };

    let corner_alpha_zero = alpha_at(0, 0) == 0
        && alpha_at(w - 1, 0) == 0
        && alpha_at(0, h - 1) == 0
        && alpha_at(w - 1, h - 1) == 0;

    let cx0 = w / 4;
    let cx1 = (w * 3) / 4;
    let cy0 = h / 4;
    let cy1 = (h * 3) / 4;
    let mut center_max_alpha = 0u8;
    let mut min_luma = 255u32;
    let mut max_luma = 0u32;

    for y in cy0..cy1 {
        for x in cx0..cx1 {
            let idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
            let b = px[idx] as u32;
            let g = px[idx + 1] as u32;
            let r = px[idx + 2] as u32;
            let a = px[idx + 3];
            center_max_alpha = center_max_alpha.max(a);
            if a >= 230 {
                let luma = (r * 30 + g * 59 + b * 11) / 100;
                min_luma = min_luma.min(luma);
                max_luma = max_luma.max(luma);
            }
        }
    }

    RenderedFrameInfo {
        width: w,
        height: h,
        corner_alpha_zero,
        center_max_alpha,
        has_text_contrast: max_luma.saturating_sub(min_luma) >= 40,
    }
}

impl Drop for CandidatePopupWindow {
    fn drop(&mut self) {
        self.clear_action_callback();
        unsafe {
            if !self.hwnd.0.is_null() {
                let _ = KillTimer(self.hwnd, TIMER_TOAST_HIDE);
                let _ = DestroyWindow(self.hwnd);
                self.hwnd = HWND::default();
            }
        }
    }
}

fn ensure_window_class(hinstance: HINSTANCE) {
    static INIT: Once = Once::new();
    INIT.call_once(|| unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(popup_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: HICON::default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: POPUP_CLASS_NAME,
            hIconSm: HICON::default(),
        };
        let _ = RegisterClassExW(&wc);
    });
}

unsafe extern "system" fn popup_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_TIMER => {
            if wparam.0 == TIMER_TOAST_HIDE {
                let _ = KillTimer(hwnd, TIMER_TOAST_HIDE);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if let Ok(cursor) = LoadCursorW(None, IDC_ARROW) {
                windows::Win32::UI::WindowsAndMessaging::SetCursor(cursor);
            }
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<WindowSharedState>;
            if !ptr.is_null() {
                let x = ((lparam.0 & 0xFFFF) as i16) as f32;
                let y = (((lparam.0 >> 16) & 0xFFFF) as i16) as f32;
                let (action_opt, cb_opt) = {
                    let state = (&*ptr).borrow();
                    let act = state
                        .hit_zones
                        .iter()
                        .find(|z| z.rect.contains(x, y))
                        .map(|z| z.action);
                    (act, state.callback.clone())
                };
                if let (Some(action), Some(cb)) = (action_opt, cb_opt) {
                    cb(action);
                }
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let _ = KillTimer(hwnd, TIMER_TOAST_HIDE);
            let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *const RefCell<WindowSharedState>;
            if !ptr.is_null() {
                let _ = Rc::from_raw(ptr);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// 高层独立渲染测试入口，供 `pureboard-win-ctl verify` 与单测直接调用。
pub fn verify_d2d_popup_rendering(
    vm: &CandidateViewModel,
    dpi: u32,
    dark_mode: bool,
) -> Result<RenderedFrameInfo, String> {
    let hinst = unsafe {
        windows::Win32::System::LibraryLoader::GetModuleHandleW(None)
            .map(Into::into)
            .unwrap_or_default()
    };
    let popup = CandidatePopupWindow::create(hinst)?;
    popup.render_frame_for_test(vm, dpi, dark_mode)
}

/// 「中 / 英」状态浮标独立离屏渲染测试入口。
pub fn verify_mode_toast_rendering(
    ascii_mode: bool,
    dpi: u32,
    dark_mode: bool,
) -> Result<RenderedFrameInfo, String> {
    let hinst = unsafe {
        windows::Win32::System::LibraryLoader::GetModuleHandleW(None)
            .map(Into::into)
            .unwrap_or_default()
    };
    let popup = CandidatePopupWindow::create(hinst)?;
    popup.render_toast_for_test(ascii_mode, dpi, dark_mode)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::PageCandidate;

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn adler32(data: &[u8]) -> u32 {
        let mut a = 1u32;
        let mut b = 0u32;
        for &byte in data {
            a = (a + byte as u32) % 65521;
            b = (b + a) % 65521;
        }
        (b << 16) | a
    }

    fn write_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(payload);
        let mut crc_buf = Vec::with_capacity(4 + payload.len());
        crc_buf.extend_from_slice(tag);
        crc_buf.extend_from_slice(payload);
        out.extend_from_slice(&crc32(&crc_buf).to_be_bytes());
    }

    /// 零依赖将 BGRA 预乘 Alpha DIB 合成到浅/深预览背景后写出标准 PNG。
    fn save_surface_png(surface: &RenderedDibSurface, bg_rgb: [u8; 3], path: &str) {
        let w = surface.width as usize;
        let h = surface.height as usize;
        let px = surface.pixels();
        let mut raw = Vec::with_capacity(h * (1 + w * 3));
        for y in 0..h {
            raw.push(0); // filter type None
            for x in 0..w {
                let off = (y * w + x) * 4;
                let b = px[off] as f32;
                let g = px[off + 1] as f32;
                let r = px[off + 2] as f32;
                let a = (px[off + 3] as f32) / 255.0;
                // 预乘 Alpha 合成到背景色
                let inv = 1.0 - a;
                raw.push((r + bg_rgb[0] as f32 * inv).clamp(0.0, 255.0) as u8);
                raw.push((g + bg_rgb[1] as f32 * inv).clamp(0.0, 255.0) as u8);
                raw.push((b + bg_rgb[2] as f32 * inv).clamp(0.0, 255.0) as u8);
            }
        }
        // 使用无压缩 zlib stored blocks 打包 PNG IDAT
        let mut z = Vec::with_capacity(raw.len() + 64);
        z.extend_from_slice(&[0x78, 0x01]);
        let chunks: Vec<&[u8]> = raw.chunks(65535).collect();
        for (i, ch) in chunks.iter().enumerate() {
            let is_last = if i + 1 == chunks.len() { 1u8 } else { 0u8 };
            z.push(is_last);
            let len = ch.len() as u16;
            z.extend_from_slice(&len.to_le_bytes());
            z.extend_from_slice(&(!len).to_le_bytes());
            z.extend_from_slice(ch);
        }
        z.extend_from_slice(&adler32(&raw).to_be_bytes());

        let mut png = Vec::new();
        png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&(w as u32).to_be_bytes());
        ihdr.extend_from_slice(&(h as u32).to_be_bytes());
        ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
        write_png_chunk(&mut png, b"IHDR", &ihdr);
        write_png_chunk(&mut png, b"IDAT", &z);
        write_png_chunk(&mut png, b"IEND", &[]);
        if let Some(parent) = std::path::Path::new(path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(path, png).expect("写出预览 PNG 失败");
    }

    #[test]
    fn test_direct2d_popup_and_mode_toast_render_4k() {
        let vm = CandidateViewModel {
            pinyin_header: "bu ru".to_string(),
            mode_badge: None,
            page_items: vec![
                PageCandidate {
                    index_label: 1,
                    global_index: 0,
                    text: "不如".to_string(),
                    hint: String::new(),
                    is_highlighted: true,
                },
                PageCandidate {
                    index_label: 2,
                    global_index: 1,
                    text: "步入".to_string(),
                    hint: String::new(),
                    is_highlighted: false,
                },
                PageCandidate {
                    index_label: 3,
                    global_index: 2,
                    text: "哺乳".to_string(),
                    hint: String::new(),
                    is_highlighted: false,
                },
                PageCandidate {
                    index_label: 4,
                    global_index: 3,
                    text: "不入".to_string(),
                    hint: String::new(),
                    is_highlighted: false,
                },
                PageCandidate {
                    index_label: 5,
                    global_index: 4,
                    text: "比如".to_string(),
                    hint: String::new(),
                    is_highlighted: false,
                },
            ],
            page_index: 0,
            total_pages: 4,
        };

        let vm_sym = CandidateViewModel {
            pinyin_header: "u/|hbar".to_string(),
            mode_badge: Some("符号".to_string()),
            page_items: vec![
                PageCandidate {
                    index_label: 1,
                    global_index: 0,
                    text: "ℏ".to_string(),
                    hint: "约化普朗克".to_string(),
                    is_highlighted: true,
                },
                PageCandidate {
                    index_label: 2,
                    global_index: 1,
                    text: "ħ".to_string(),
                    hint: "h-bar".to_string(),
                    is_highlighted: false,
                },
            ],
            page_index: 0,
            total_pages: 1,
        };

        let light = verify_d2d_popup_rendering(&vm, 192, false).expect("浅色 Direct2D 渲染失败");
        assert!(light.width > 280 && light.height > 80);
        assert!(light.corner_alpha_zero && light.center_max_alpha >= 230 && light.has_text_contrast);

        let dark = verify_d2d_popup_rendering(&vm, 192, true).expect("深色 Direct2D 渲染失败");
        assert!(dark.corner_alpha_zero && dark.center_max_alpha >= 230 && dark.has_text_contrast);

        for ascii in [false, true] {
            for dark_mode in [false, true] {
                let toast = verify_mode_toast_rendering(ascii, 192, dark_mode)
                    .expect("状态浮标 Direct2D 渲染失败");
                assert!(toast.corner_alpha_zero && toast.center_max_alpha >= 230 && toast.has_text_contrast);
            }
        }

        // 若设置了预览导出目录环境变量，导出 4 张 4K 真实渲染截图供视觉目检
        if let Ok(out_dir) = std::env::var("PUREBOARD_UI_PREVIEW_DIR") {
            let hinst = unsafe {
                windows::Win32::System::LibraryLoader::GetModuleHandleW(None)
                    .map(Into::into)
                    .unwrap_or_default()
            };
            let popup = CandidatePopupWindow::create(hinst).unwrap();
            let hdc = unsafe { GetDC(HWND::default()) };
            if !hdc.is_invalid() {
                if let Ok((surf, _, _)) = popup.renderer.render_to_dib(hdc, &vm, 192, false) {
                    save_surface_png(&surf, [0xE8, 0xEC, 0xF2], &format!("{out_dir}/ui_preview_light.png"));
                }
                if let Ok((surf, _, _)) = popup.renderer.render_to_dib(hdc, &vm, 192, true) {
                    save_surface_png(&surf, [0x11, 0x13, 0x18], &format!("{out_dir}/ui_preview_dark.png"));
                }
                if let Ok((surf, _, _)) = popup.renderer.render_to_dib(hdc, &vm_sym, 192, false) {
                    save_surface_png(&surf, [0xE8, 0xEC, 0xF2], &format!("{out_dir}/ui_preview_symbol.png"));
                }
                if let Ok((surf, _)) = popup.renderer.render_mode_toast_to_dib(hdc, false, 192, false) {
                    save_surface_png(&surf, [0xE8, 0xEC, 0xF2], &format!("{out_dir}/ui_preview_toast_zh.png"));
                }
                if let Ok((surf, _)) = popup.renderer.render_mode_toast_to_dib(hdc, true, 192, false) {
                    save_surface_png(&surf, [0xE8, 0xEC, 0xF2], &format!("{out_dir}/ui_preview_toast_en.png"));
                }
                unsafe {
                    let _ = ReleaseDC(HWND::default(), hdc);
                }
            }
        }
    }
}
