//! TSF 编辑会话与光标文本/锚点抽取模块。

use crate::candidate_window::CandidatePopupWindow;
use crate::session::CandidateViewModel;
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::{BOOL, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::TextServices::{
    ITfComposition, ITfCompositionSink, ITfContext, ITfContextComposition, ITfEditSession,
    ITfEditSession_Impl, ITfInsertAtSelection, ITfRange, TF_AE_END, TF_ANCHOR_END, TF_ANCHOR_START,
    TF_DEFAULT_SELECTION, TF_HALTCOND, TF_IAS_NO_DEFAULT_COMPOSITION, TF_IAS_QUERYONLY,
    TF_SELECTION, TF_SELECTIONSTYLE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO,
};
use windows_core::{implement, Interface, Result};

/// 从当前编辑区选区前端提取最多 `max_chars` 个字符作为神经网络上下文重排依据。
pub unsafe fn read_context_before_selection(
    context: &ITfContext,
    ec: u32,
    max_chars: usize,
) -> Option<String> {
    let mut sel = [TF_SELECTION::default()];
    let mut fetched = 0u32;
    context
        .GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)
        .ok()?;
    if fetched == 0 {
        return None;
    }
    let range = ManuallyDrop::take(&mut sel[0].range)?;
    let clone = range.Clone().ok()?;
    clone.Collapse(ec, TF_ANCHOR_START).ok()?;

    let mut shifted = 0i32;
    let halt = TF_HALTCOND {
        pHaltRange: ManuallyDrop::new(None),
        aHaltPos: TF_ANCHOR_START,
        dwFlags: 0,
    };
    let _ = clone.ShiftStart(ec, -(max_chars as i32), &mut shifted, &halt);

    let mut buf = [0u16; 96];
    let mut got = 0u32;
    clone.GetText(ec, 0, &mut buf, &mut got).ok()?;
    let n = (got as usize).min(buf.len());
    if n == 0 {
        return None;
    }
    let text = String::from_utf16_lossy(&buf[..n]);
    if text.trim().is_empty() {
        return None;
    }
    Some(text)
}

/// 更新或初始化 TSF 预编辑组合串，将光标折叠至组词末尾并返回屏幕锚点。
pub unsafe fn write_composition_preedit(
    context: &ITfContext,
    ec: u32,
    comp_slot: &mut Option<ITfComposition>,
    sink: &ITfCompositionSink,
    preedit: &str,
) -> Result<RECT> {
    let utf16: Vec<u16> = preedit.encode_utf16().collect();

    if comp_slot.is_none() {
        let insert: ITfInsertAtSelection = context.cast()?;
        let comp_ctx: ITfContextComposition = context.cast()?;
        let range = insert.InsertTextAtSelection(ec, TF_IAS_QUERYONLY, &[])?;
        let comp = comp_ctx.StartComposition(ec, &range, sink)?;
        *comp_slot = Some(comp);
    }

    let comp = comp_slot.as_ref().expect("comp 已确保存在");
    let range = comp.GetRange()?;
    range.SetText(ec, 0, &utf16)?;

    let cursor_range = range.Clone()?;
    cursor_range.Collapse(ec, TF_ANCHOR_END)?;
    let mut sel = [TF_SELECTION {
        range: ManuallyDrop::new(Some(cursor_range)),
        style: TF_SELECTIONSTYLE {
            ase: TF_AE_END,
            fInterimChar: BOOL(0),
        },
    }];
    let set_res = context.SetSelection(ec, &sel);
    let _ = ManuallyDrop::take(&mut sel[0].range);
    let _ = set_res;

    Ok(query_anchor_rect(context, ec, Some(&range)))
}

/// 上屏最终文本并结束（若有）正在进行的 TSF 组合会话。
pub unsafe fn commit_text_and_end(
    context: &ITfContext,
    ec: u32,
    comp_slot: &mut Option<ITfComposition>,
    committed: &str,
) -> Result<()> {
    let utf16: Vec<u16> = committed.encode_utf16().collect();

    if let Some(comp) = comp_slot.take() {
        if let Ok(range) = comp.GetRange() {
            let _ = range.SetText(ec, 0, &utf16);
            if let Ok(end_range) = range.Clone() {
                let _ = end_range.Collapse(ec, TF_ANCHOR_END);
                let mut sel = [TF_SELECTION {
                    range: ManuallyDrop::new(Some(end_range)),
                    style: TF_SELECTIONSTYLE {
                        ase: TF_AE_END,
                        fInterimChar: BOOL(0),
                    },
                }];
                let _ = context.SetSelection(ec, &sel);
                let _ = ManuallyDrop::take(&mut sel[0].range);
            }
        }
        let _ = comp.EndComposition(ec);
        return Ok(());
    }

    if let Ok(insert) = context.cast::<ITfInsertAtSelection>() {
        if let Ok(range) = insert.InsertTextAtSelection(ec, TF_IAS_NO_DEFAULT_COMPOSITION, &utf16) {
            if let Ok(end_range) = range.Clone() {
                let _ = end_range.Collapse(ec, TF_ANCHOR_END);
                let mut sel = [TF_SELECTION {
                    range: ManuallyDrop::new(Some(end_range)),
                    style: TF_SELECTIONSTYLE {
                        ase: TF_AE_END,
                        fInterimChar: BOOL(0),
                    },
                }];
                let _ = context.SetSelection(ec, &sel);
                let _ = ManuallyDrop::take(&mut sel[0].range);
            }
        }
    }
    Ok(())
}

/// 取消并清空当前未上屏组词串。
pub unsafe fn clear_composition(_context: &ITfContext, ec: u32, comp_slot: &mut Option<ITfComposition>) {
    if let Some(comp) = comp_slot.take() {
        if let Ok(range) = comp.GetRange() {
            let _ = range.SetText(ec, 0, &[]);
        }
        let _ = comp.EndComposition(ec);
    }
}

/// 采纳透明英文伴随预测：
/// - 大小写完全一致的前缀补全或下一词预测：仅追加剩余后缀，零删除零闪烁；
/// - 大小写变化或拼写纠错：先回读校验光标前确为 `expected_prefix` 才原地替换，绝不误删正文。
pub unsafe fn replace_text_before_selection(
    context: &ITfContext,
    ec: u32,
    expected_prefix: &str,
    replacement: &str,
) -> Result<bool> {
    // 1. 快速无损追加分支
    if expected_prefix.is_empty() || replacement.starts_with(expected_prefix) {
        let suffix = &replacement[expected_prefix.len()..];
        let utf16: Vec<u16> = suffix.encode_utf16().collect();
        if let Ok(insert) = context.cast::<ITfInsertAtSelection>() {
            if let Ok(range) = insert.InsertTextAtSelection(ec, TF_IAS_NO_DEFAULT_COMPOSITION, &utf16) {
                if let Ok(end_range) = range.Clone() {
                    let _ = end_range.Collapse(ec, TF_ANCHOR_END);
                    let mut sel = [TF_SELECTION {
                        range: ManuallyDrop::new(Some(end_range)),
                        style: TF_SELECTIONSTYLE {
                            ase: TF_AE_END,
                            fInterimChar: BOOL(0),
                        },
                    }];
                    let _ = context.SetSelection(ec, &sel);
                    let _ = ManuallyDrop::take(&mut sel[0].range);
                }
                return Ok(true);
            }
        }
        return Ok(false);
    }

    // 2. 安全回读校验替换分支（用于大小写规范化如 gith->GitHub 或纠错如 teh->the）
    let mut sel = [TF_SELECTION::default()];
    let mut fetched = 0u32;
    if context
        .GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)
        .is_err()
        || fetched == 0
    {
        return Ok(false);
    }
    let Some(range) = ManuallyDrop::take(&mut sel[0].range) else {
        return Ok(false);
    };
    let Ok(clone) = range.Clone() else {
        return Ok(false);
    };
    if clone.Collapse(ec, TF_ANCHOR_START).is_err() {
        return Ok(false);
    }
    let prefix_chars = expected_prefix.chars().count();
    let mut shifted = 0i32;
    let halt = TF_HALTCOND {
        pHaltRange: ManuallyDrop::new(None),
        aHaltPos: TF_ANCHOR_START,
        dwFlags: 0,
    };
    let _ = clone.ShiftStart(ec, -(prefix_chars as i32), &mut shifted, &halt);

    let mut buf = [0u16; 96];
    let mut got = 0u32;
    if clone.GetText(ec, 0, &mut buf, &mut got).is_err() {
        return Ok(false);
    }
    let n = (got as usize).min(buf.len());
    let actual = String::from_utf16_lossy(&buf[..n]);
    if !actual.eq_ignore_ascii_case(expected_prefix) {
        return Ok(false);
    }

    let utf16: Vec<u16> = replacement.encode_utf16().collect();
    if clone.SetText(ec, 0, &utf16).is_ok() {
        if let Ok(end_range) = clone.Clone() {
            let _ = end_range.Collapse(ec, TF_ANCHOR_END);
            let mut next_sel = [TF_SELECTION {
                range: ManuallyDrop::new(Some(end_range)),
                style: TF_SELECTIONSTYLE {
                    ase: TF_AE_END,
                    fInterimChar: BOOL(0),
                },
            }];
            let _ = context.SetSelection(ec, &next_sel);
            let _ = ManuallyDrop::take(&mut next_sel[0].range);
        }
        return Ok(true);
    }
    Ok(false)
}

/// 查询文本或插入光标屏幕矩形，含 GetTextExt -> GetGUIThreadInfo -> 鼠标指针三级优雅降级。
pub unsafe fn query_anchor_rect(
    context: &ITfContext,
    ec: u32,
    range: Option<&ITfRange>,
) -> RECT {
    if let (Some(r), Ok(view)) = (range, context.GetActiveView()) {
        let mut rc = RECT::default();
        let mut clipped = BOOL(0);
        if view.GetTextExt(ec, r, &mut rc, &mut clipped).is_ok()
            && (rc.right > rc.left || rc.bottom > rc.top)
        {
            return rc;
        }
    }

    let fg = GetForegroundWindow();
    if !fg.0.is_null() {
        let tid = GetWindowThreadProcessId(fg, None);
        let mut gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(tid, &mut gti).is_ok()
            && !gti.hwndCaret.0.is_null()
            && (gti.rcCaret.right > gti.rcCaret.left || gti.rcCaret.bottom > gti.rcCaret.top)
        {
            let mut tl = POINT {
                x: gti.rcCaret.left,
                y: gti.rcCaret.top,
            };
            let mut br = POINT {
                x: gti.rcCaret.right,
                y: gti.rcCaret.bottom,
            };
            let _ = ClientToScreen(gti.hwndCaret, &mut tl);
            let _ = ClientToScreen(gti.hwndCaret, &mut br);
            return RECT {
                left: tl.x,
                top: tl.y,
                right: br.x,
                bottom: br.y,
            };
        }
    }

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    RECT {
        left: pt.x,
        top: pt.y,
        right: pt.x + 2,
        bottom: pt.y + 24,
    }
}

/// 单纯由异步或鼠标点选触发的轻量编辑会话执行器。
#[implement(ITfEditSession)]
pub struct CallbackEditSession {
    func: Box<dyn Fn(u32) -> Result<()> + 'static>,
}

impl CallbackEditSession {
    pub fn new<F>(func: F) -> Self
    where
        F: Fn(u32) -> Result<()> + 'static,
    {
        Self {
            func: Box::new(func),
        }
    }
}

impl ITfEditSession_Impl for CallbackEditSession_Impl {
    fn DoEditSession(&self, ec: u32) -> Result<()> {
        (self.func)(ec)
    }
}

/// 向宿主上下文同步候选窗，避免直接把大块渲染逻辑塞进 `tsf_service.rs`。
pub unsafe fn present_popup(
    popup: Option<&CandidatePopupWindow>,
    context: &ITfContext,
    ec: u32,
    range: Option<&ITfRange>,
    view: &CandidateViewModel,
) {
    if let Some(p) = popup {
        let rc = query_anchor_rect(context, ec, range);
        let _ = p.show_at(rc, view);
    }
}
