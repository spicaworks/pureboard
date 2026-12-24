//! PureBoard TSF 极轻文本输入处理器 COM 组件 (`ITfTextInputProcessorEx` + 全量 Sink)。
//! 仅通过 Named Pipe IPC 调用进程外 `pureboard-daemon.exe`，不在宿主进程加载词库或模型。

use crate::candidate_window::{CandidatePopupWindow, PopupAction};
use crate::edit_session::{
    clear_composition, commit_text_and_end, present_popup, query_anchor_rect,
    read_context_before_selection, replace_text_before_selection, write_composition_preedit,
    CallbackEditSession,
};
use crate::global_ipc_client;
use crate::guids::CLSID_PUREBOARD_TEXT_SERVICE;
use crate::ipc_client::EngineClient;
use crate::session::{DesktopSession, KeyOutcome};
use crate::win_routing::inspect_foreground_window;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use windows::Win32::Foundation::{BOOL, HINSTANCE, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardState, GetKeyState, ToUnicode, VK_CAPITAL, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN,
    VK_SHIFT,
};
use windows::Win32::UI::TextServices::{
    ITfCompartment, ITfCompartmentEventSink, ITfCompartmentEventSink_Impl, ITfCompartmentMgr,
    ITfComposition, ITfCompositionSink, ITfCompositionSink_Impl, ITfContext, ITfDocumentMgr,
    ITfEditSession, ITfKeyEventSink, ITfKeyEventSink_Impl, ITfKeystrokeMgr, ITfSource,
    ITfTextInputProcessor, ITfTextInputProcessorEx, ITfTextInputProcessorEx_Impl,
    ITfTextInputProcessor_Impl, ITfThreadMgr, ITfThreadMgrEventSink,
    ITfThreadMgrEventSink_Impl, GUID_COMPARTMENT_KEYBOARD_OPENCLOSE, TF_ES_ASYNCDONTCARE,
    TF_ES_READ, TF_ES_READWRITE, TF_INVALID_COOKIE,
};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
use windows_core::{implement, ComObject, IUnknown, IUnknownImpl, Interface, Result, GUID, VARIANT};

pub struct ServiceRuntime {
    pub thread_mgr: Option<ITfThreadMgr>,
    pub client_id: u32,
    pub thread_mgr_cookie: u32,
    pub open_close_cookie: u32,
    pub composition: Option<ITfComposition>,
    pub active_context: Option<ITfContext>,
    pub session: DesktopSession,
    pub popup: Option<CandidatePopupWindow>,
    pub syncing_compartment: bool,
}

impl ServiceRuntime {
    fn new() -> Self {
        Self {
            thread_mgr: None,
            client_id: 0,
            thread_mgr_cookie: TF_INVALID_COOKIE,
            open_close_cookie: TF_INVALID_COOKIE,
            composition: None,
            active_context: None,
            session: DesktopSession::new(),
            popup: None,
            syncing_compartment: false,
        }
    }
}

#[implement(
    ITfTextInputProcessor,
    ITfTextInputProcessorEx,
    ITfKeyEventSink,
    ITfCompositionSink,
    ITfThreadMgrEventSink,
    ITfCompartmentEventSink
)]
pub struct PureBoardTextService {
    rt: Rc<RefCell<ServiceRuntime>>,
}

impl PureBoardTextService {
    pub fn new() -> Self {
        crate::DLL_REF_COUNT.fetch_add(1, Ordering::Relaxed);
        Self {
            rt: Rc::new(RefCell::new(ServiceRuntime::new())),
        }
    }

    fn outer_impl(&self) -> &PureBoardTextService_Impl {
        unsafe { PureBoardTextService_Impl::from_inner_ref(self) }
    }

    fn activate_internal(&self, ptim: Option<&ITfThreadMgr>, tid: u32) -> Result<()> {
        let Some(thread_mgr) = ptim.cloned() else {
            return Ok(());
        };
        self.deactivate_internal();

        let outer = self.outer_impl();
        let hinst = HINSTANCE(crate::GLOBAL_HINSTANCE.load(Ordering::Relaxed) as *mut _);
        let popup = CandidatePopupWindow::create(hinst).ok();

        if let Some(ref p) = popup {
            let rt_weak = Rc::downgrade(&self.rt);
            let comp_sink: ITfCompositionSink = outer.to_interface();
            p.set_action_callback(move |action| {
                let Some(rt_rc) = rt_weak.upgrade() else {
                    return;
                };
                let (ctx_opt, cid) = {
                    let st = rt_rc.borrow();
                    (st.active_context.clone(), st.client_id)
                };
                let Some(ctx) = ctx_opt else {
                    return;
                };
                let rt_inner = rt_rc.clone();
                let sink_inner = comp_sink.clone();
                let ctx_inner = ctx.clone();
                let edit_task: ITfEditSession = ComObject::new(CallbackEditSession::new(move |ec| {
                    let mut st = rt_inner.borrow_mut();
                    let outcome = match action {
                        PopupAction::SelectSlot(slot) => {
                            let Ok(mut client) = global_ipc_client().lock() else {
                                return Ok(());
                            };
                            st.session.select_page_slot(&mut *client, slot)
                        }
                        PopupAction::PrevPage => st.session.prev_page(),
                        PopupAction::NextPage => st.session.next_page(),
                    };
                    unsafe {
                        apply_outcome_in_edit_session(&mut st, &ctx_inner, ec, &sink_inner, outcome);
                    }
                    Ok(())
                }))
                .into_interface();
                unsafe {
                    let _ = ctx.RequestEditSession(
                        cid,
                        &edit_task,
                        TF_ES_ASYNCDONTCARE | TF_ES_READWRITE,
                    );
                }
            });
        }

        let mut thread_mgr_cookie = TF_INVALID_COOKIE;
        let mut open_close_cookie = TF_INVALID_COOKIE;

        unsafe {
            if let Ok(km) = thread_mgr.cast::<ITfKeystrokeMgr>() {
                let key_sink: ITfKeyEventSink = outer.to_interface();
                let _ = km.AdviseKeyEventSink(tid, &key_sink, BOOL(1));
            }
            if let Ok(src) = thread_mgr.cast::<ITfSource>() {
                let tm_sink: IUnknown = outer.to_interface::<ITfThreadMgrEventSink>().cast()?;
                if let Ok(c) = src.AdviseSink(&ITfThreadMgrEventSink::IID, &tm_sink) {
                    thread_mgr_cookie = c;
                }
            }
            if let Ok(cmgr) = thread_mgr.cast::<ITfCompartmentMgr>() {
                if let Ok(comp) = cmgr.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE) {
                    if let Ok(src) = comp.cast::<ITfSource>() {
                        let cmp_sink: IUnknown =
                            outer.to_interface::<ITfCompartmentEventSink>().cast()?;
                        if let Ok(c) = src.AdviseSink(&ITfCompartmentEventSink::IID, &cmp_sink) {
                            open_close_cookie = c;
                        }
                    }
                    let _ = set_open_close_compartment(&thread_mgr, tid, true);
                }
            }
        }

        {
            let mut st = self.rt.borrow_mut();
            st.thread_mgr = Some(thread_mgr);
            st.client_id = tid;
            st.thread_mgr_cookie = thread_mgr_cookie;
            st.open_close_cookie = open_close_cookie;
            st.popup = popup;

            let win_ctx = inspect_foreground_window();
            st.session.apply_window_routing(win_ctx.hwnd, win_ctx.routing);
        }
        Ok(())
    }

    fn deactivate_internal(&self) {
        let mut st = self.rt.borrow_mut();
        if let Some(ref p) = st.popup {
            p.hide();
            p.clear_action_callback();
        }
        st.popup = None;
        st.composition = None;
        st.active_context = None;
        st.session.reset_composition();

        if let Some(ref tm) = st.thread_mgr {
            unsafe {
                if let Ok(km) = tm.cast::<ITfKeystrokeMgr>() {
                    let _ = km.UnadviseKeyEventSink(st.client_id);
                }
                if st.thread_mgr_cookie != TF_INVALID_COOKIE {
                    if let Ok(src) = tm.cast::<ITfSource>() {
                        let _ = src.UnadviseSink(st.thread_mgr_cookie);
                    }
                }
                if st.open_close_cookie != TF_INVALID_COOKIE {
                    if let Ok(cmgr) = tm.cast::<ITfCompartmentMgr>() {
                        if let Ok(comp) = cmgr.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE) {
                            if let Ok(src) = comp.cast::<ITfSource>() {
                                let _ = src.UnadviseSink(st.open_close_cookie);
                            }
                        }
                    }
                }
            }
        }
        st.thread_mgr = None;
        st.client_id = 0;
        st.thread_mgr_cookie = TF_INVALID_COOKIE;
        st.open_close_cookie = TF_INVALID_COOKIE;
    }

    fn sync_foreground_routing(&self) {
        let win_ctx = inspect_foreground_window();
        let mut st = self.rt.borrow_mut();
        st.session.apply_window_routing(win_ctx.hwnd, win_ctx.routing);
    }

    fn show_mode_toast_fallback(&self, ascii_mode: bool) {
        let st = self.rt.borrow();
        if let Some(ref p) = st.popup {
            let mut pt = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut pt);
            }
            let rc = RECT {
                left: pt.x,
                top: pt.y,
                right: pt.x + 2,
                bottom: pt.y + 22,
            };
            let _ = p.show_mode_toast(rc, ascii_mode);
        }
    }
}

impl Drop for PureBoardTextService {
    fn drop(&mut self) {
        self.deactivate_internal();
        crate::DLL_REF_COUNT.fetch_sub(1, Ordering::Relaxed);
    }
}

impl ITfTextInputProcessor_Impl for PureBoardTextService_Impl {
    fn Activate(&self, ptim: Option<&ITfThreadMgr>, tid: u32) -> Result<()> {
        self.this.activate_internal(ptim, tid)
    }

    fn Deactivate(&self) -> Result<()> {
        self.this.deactivate_internal();
        Ok(())
    }
}

impl ITfTextInputProcessorEx_Impl for PureBoardTextService_Impl {
    fn ActivateEx(&self, ptim: Option<&ITfThreadMgr>, tid: u32, _dwflags: u32) -> Result<()> {
        self.this.activate_internal(ptim, tid)
    }
}

impl ITfKeyEventSink_Impl for PureBoardTextService_Impl {
    fn OnSetFocus(&self, fforeground: BOOL) -> Result<()> {
        if fforeground.as_bool() {
            self.this.sync_foreground_routing();
        } else {
            let mut st = self.this.rt.borrow_mut();
            if let Some(ref p) = st.popup {
                p.hide();
            }
            st.session.clear_recent_commits();
            st.session.clear_ascii_assist();
            st.session.reset_composition();
        }
        Ok(())
    }

    fn OnTestKeyDown(
        &self,
        pic: Option<&ITfContext>,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Result<BOOL> {
        let (vk, ch, shift, ctrl_down, alt_down, win_down, caps_on) =
            translate_key_event(wparam, lparam);
        let alt_win_down = alt_down || win_down;
        let ctrl_alt_win = ctrl_down || alt_win_down;

        let (eat, revert_ev, assist_outcome, client_id) = {
            let mut st = self.this.rt.borrow_mut();
            if let Some(ctx) = pic {
                st.active_context = Some(ctx.clone());
            }
            // 组词态允许 Ctrl+←/→ 移动拼音编辑光标
            if ctrl_down && !alt_win_down && st.session.is_composing() && matches!(vk, 0x25 | 0x27) {
                return Ok(BOOL(1));
            }
            // 纯英文态浮窗可见时允许 Alt+1..5 直接采纳指定候选（不占用裸数字键）
            if alt_down
                && !ctrl_down
                && !win_down
                && matches!(vk, 0x31..=0x35)
                && st.session.has_ascii_suggestions()
            {
                return Ok(BOOL(1));
            }

            let eat = st
                .session
                .will_consume_key(vk, ch, shift, ctrl_alt_win, caps_on);
            if eat {
                return Ok(BOOL(1));
            }

            let (ev, assist) = if let Ok(mut client) = global_ipc_client().lock() {
                st.session
                    .observe_ascii_passthrough(&mut *client, vk, ch, ctrl_alt_win, caps_on)
            } else {
                (
                    st.session.observe_test_key_idle(vk, ch, ctrl_alt_win),
                    None,
                )
            };
            (eat, ev, assist, st.client_id)
        };

        if let Some(ev) = revert_ev {
            if let Ok(mut client) = global_ipc_client().lock() {
                client.revert_commit_with_context(
                    &ev.word,
                    &ev.pinyin_key,
                    &ev.context_before_cursor,
                );
            }
        }

        match assist_outcome {
            Some(KeyOutcome::HideAssistPopup) => {
                if let Some(ref p) = self.this.rt.borrow().popup {
                    p.hide();
                }
            }
            Some(KeyOutcome::ShowAssistPopup { view }) => {
                if let Some(ctx) = pic {
                    let rt_clone = self.this.rt.clone();
                    let ctx_owned = ctx.clone();
                    let edit_task: ITfEditSession =
                        ComObject::new(CallbackEditSession::new(move |ec| {
                            let st = rt_clone.borrow();
                            unsafe {
                                present_popup(st.popup.as_ref(), &ctx_owned, ec, None, &view);
                            }
                            Ok(())
                        }))
                        .into_interface();
                    unsafe {
                        let _ = ctx.RequestEditSession(
                            client_id,
                            &edit_task,
                            TF_ES_ASYNCDONTCARE | TF_ES_READ,
                        );
                    }
                }
            }
            _ => {}
        }

        Ok(BOOL::from(eat))
    }

    fn OnTestKeyUp(
        &self,
        _pic: Option<&ITfContext>,
        _wparam: WPARAM,
        _lparam: LPARAM,
    ) -> Result<BOOL> {
        Ok(BOOL(0))
    }

    fn OnKeyDown(
        &self,
        pic: Option<&ITfContext>,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Result<BOOL> {
        let (vk, ch, shift, ctrl_down, alt_down, win_down, caps_on) =
            translate_key_event(wparam, lparam);
        let alt_win_down = alt_down || win_down;
        let ctrl_alt_win = ctrl_down || alt_win_down;

        let was_composing_before = self.this.rt.borrow().session.is_composing();
        let outcome = {
            let mut st = self.this.rt.borrow_mut();
            if let Some(ctx) = pic {
                st.active_context = Some(ctx.clone());
            }
            if ctrl_down && !alt_win_down && st.session.is_composing() && matches!(vk, 0x25 | 0x27) {
                let delta = if vk == 0x27 { 1 } else { -1 };
                st.session.move_caret(delta)
            } else if alt_down
                && !ctrl_down
                && !win_down
                && matches!(vk, 0x31..=0x35)
                && st.session.has_ascii_suggestions()
            {
                let slot = (vk - 0x31) as usize;
                let Ok(mut client) = global_ipc_client().lock() else {
                    return Ok(BOOL(0));
                };
                st.session.accept_ascii_suggestion(&mut *client, slot)
            } else {
                let Ok(mut client) = global_ipc_client().lock() else {
                    return Ok(BOOL(0));
                };
                st.session
                    .handle_key_down(&mut *client, vk, ch, shift, ctrl_alt_win, caps_on)
            }
        };

        if matches!(outcome, KeyOutcome::Passthrough) {
            return Ok(BOOL(0));
        }
        if matches!(outcome, KeyOutcome::ConsumedNoOp) {
            return Ok(BOOL(1));
        }

        if let Some(ctx) = pic {
            let need_ctx_refresh = !was_composing_before
                && matches!(outcome, KeyOutcome::UpdateComposition { .. });
            let rt_clone = self.this.rt.clone();
            let comp_sink: ITfCompositionSink = self.this.outer_impl().to_interface();
            let client_id = self.this.rt.borrow().client_id;
            let ctx_owned = ctx.clone();

            let edit_task: ITfEditSession = ComObject::new(CallbackEditSession::new(move |ec| {
                let mut st = rt_clone.borrow_mut();
                let mut final_outcome = outcome.clone();
                if need_ctx_refresh {
                    if let Some(ctx_str) =
                        unsafe { read_context_before_selection(&ctx_owned, ec, 36) }
                    {
                        if let Ok(mut client) = global_ipc_client().lock() {
                            final_outcome = st.session.refresh_with_context(&mut *client, &ctx_str);
                        }
                    }
                }
                unsafe {
                    apply_outcome_in_edit_session(&mut st, &ctx_owned, ec, &comp_sink, final_outcome);
                }
                Ok(())
            }))
            .into_interface();

            unsafe {
                let _ = ctx.RequestEditSession(
                    client_id,
                    &edit_task,
                    TF_ES_ASYNCDONTCARE | TF_ES_READWRITE,
                );
            }
        }
        Ok(BOOL(1))
    }

    fn OnKeyUp(
        &self,
        pic: Option<&ITfContext>,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Result<BOOL> {
        let (vk, _, _, ctrl_down, alt_down, win_down, _) = translate_key_event(wparam, lparam);
        let ctrl_alt_win = ctrl_down || alt_down || win_down;
        let outcome = {
            let mut st = self.this.rt.borrow_mut();
            st.session.on_key_up(vk, ctrl_alt_win)
        };

        if let KeyOutcome::ToggleAsciiMode {
            ascii_mode,
            commit_raw,
        } = outcome
        {
            let (tm_opt, tid) = {
                let mut st = self.this.rt.borrow_mut();
                st.syncing_compartment = true;
                (st.thread_mgr.clone(), st.client_id)
            };
            if let Some(tm) = tm_opt {
                unsafe {
                    let _ = set_open_close_compartment(&tm, tid, !ascii_mode);
                }
            }
            {
                let mut st = self.this.rt.borrow_mut();
                st.syncing_compartment = false;
            }

            if let Some(ctx) = pic {
                let rt_clone = self.this.rt.clone();
                let _comp_sink: ITfCompositionSink = self.this.outer_impl().to_interface();
                let ctx_owned = ctx.clone();
                let edit_task: ITfEditSession =
                    ComObject::new(CallbackEditSession::new(move |ec| {
                        let mut st = rt_clone.borrow_mut();
                        unsafe {
                            if let Some(ref raw_text) = commit_raw {
                                let _ = commit_text_and_end(
                                    &ctx_owned,
                                    ec,
                                    &mut st.composition,
                                    raw_text,
                                );
                            } else if st.composition.is_some() {
                                clear_composition(&ctx_owned, ec, &mut st.composition);
                            }
                            let anchor = query_anchor_rect(&ctx_owned, ec, None);
                            if let Some(ref p) = st.popup {
                                let _ = p.show_mode_toast(anchor, ascii_mode);
                            }
                        }
                        Ok(())
                    }))
                    .into_interface();
                unsafe {
                    let _ = ctx.RequestEditSession(
                        tid,
                        &edit_task,
                        TF_ES_ASYNCDONTCARE | TF_ES_READWRITE,
                    );
                }
            } else {
                self.this.show_mode_toast_fallback(ascii_mode);
            }
        }

        Ok(BOOL(0))
    }

    fn OnPreservedKey(&self, _pic: Option<&ITfContext>, _rguid: *const GUID) -> Result<BOOL> {
        Ok(BOOL(0))
    }
}

impl ITfCompositionSink_Impl for PureBoardTextService_Impl {
    fn OnCompositionTerminated(
        &self,
        _ecwrite: u32,
        _pcomposition: Option<&ITfComposition>,
    ) -> Result<()> {
        let mut st = self.this.rt.borrow_mut();
        st.composition = None;
        st.session.reset_composition();
        if let Some(ref p) = st.popup {
            p.hide();
        }
        Ok(())
    }
}

impl ITfThreadMgrEventSink_Impl for PureBoardTextService_Impl {
    fn OnInitDocumentMgr(&self, _pdim: Option<&ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }

    fn OnUninitDocumentMgr(&self, _pdim: Option<&ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }

    fn OnSetFocus(
        &self,
        pdimfocus: Option<&ITfDocumentMgr>,
        _pdimprevfocus: Option<&ITfDocumentMgr>,
    ) -> Result<()> {
        {
            let mut st = self.this.rt.borrow_mut();
            st.composition = None;
            st.session.reset_composition();
            if let Some(ref p) = st.popup {
                p.hide();
            }
            st.active_context = pdimfocus.and_then(|dm| unsafe { dm.GetTop().ok() });
        }
        self.this.sync_foreground_routing();
        Ok(())
    }

    fn OnPushContext(&self, pic: Option<&ITfContext>) -> Result<()> {
        self.this.rt.borrow_mut().active_context = pic.cloned();
        Ok(())
    }

    fn OnPopContext(&self, _pic: Option<&ITfContext>) -> Result<()> {
        Ok(())
    }
}

impl ITfCompartmentEventSink_Impl for PureBoardTextService_Impl {
    fn OnChange(&self, rguid: *const GUID) -> Result<()> {
        if rguid.is_null() {
            return Ok(());
        }
        let guid = unsafe { *rguid };
        if guid != GUID_COMPARTMENT_KEYBOARD_OPENCLOSE {
            return Ok(());
        }
        let ascii_changed = {
            let mut st = self.this.rt.borrow_mut();
            if st.syncing_compartment {
                return Ok(());
            }
            if let Some(ref tm) = st.thread_mgr {
                unsafe { read_open_close_compartment(tm) }.map(|is_open| {
                    let ascii = !is_open;
                    st.session.set_ascii_mode(ascii);
                    ascii
                })
            } else {
                None
            }
        };
        if let Some(ascii) = ascii_changed {
            self.this.show_mode_toast_fallback(ascii);
        }
        Ok(())
    }
}

unsafe fn apply_outcome_in_edit_session(
    st: &mut ServiceRuntime,
    context: &ITfContext,
    ec: u32,
    comp_sink: &ITfCompositionSink,
    outcome: KeyOutcome,
) {
    match outcome {
        KeyOutcome::UpdateComposition { preedit, view } => {
            if let Ok(anchor_rc) =
                write_composition_preedit(context, ec, &mut st.composition, comp_sink, &preedit)
            {
                if let Some(ref p) = st.popup {
                    let _ = p.show_at(anchor_rc, &view);
                }
            } else {
                let comp_range = st.composition.as_ref().and_then(|c| c.GetRange().ok());
                present_popup(st.popup.as_ref(), context, ec, comp_range.as_ref(), &view);
            }
        }
        KeyOutcome::CommitAndClear { committed } => {
            let _ = commit_text_and_end(context, ec, &mut st.composition, &committed);
            if let Some(ref p) = st.popup {
                p.hide();
            }
        }
        KeyOutcome::ClearComposition => {
            clear_composition(context, ec, &mut st.composition);
            if let Some(ref p) = st.popup {
                p.hide();
            }
        }
        KeyOutcome::ShowAssistPopup { view } => {
            present_popup(st.popup.as_ref(), context, ec, None, &view);
        }
        KeyOutcome::HideAssistPopup => {
            if let Some(ref p) = st.popup {
                p.hide();
            }
        }
        KeyOutcome::ReplaceBeforeCaret {
            expected_prefix,
            replacement,
            next_view,
        } => {
            let _ = replace_text_before_selection(context, ec, &expected_prefix, &replacement);
            if let Some(ref nv) = next_view {
                present_popup(st.popup.as_ref(), context, ec, None, nv);
            } else if let Some(ref p) = st.popup {
                p.hide();
            }
        }
        KeyOutcome::Passthrough | KeyOutcome::ConsumedNoOp | KeyOutcome::ToggleAsciiMode { .. } => {}
    }
}

unsafe fn set_open_close_compartment(
    thread_mgr: &ITfThreadMgr,
    tid: u32,
    open: bool,
) -> Result<()> {
    let cmgr: ITfCompartmentMgr = thread_mgr.cast()?;
    let comp: ITfCompartment = cmgr.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE)?;
    let var = VARIANT::from(if open { 1i32 } else { 0i32 });
    comp.SetValue(tid, &var)
}

unsafe fn read_open_close_compartment(thread_mgr: &ITfThreadMgr) -> Option<bool> {
    let cmgr: ITfCompartmentMgr = thread_mgr.cast().ok()?;
    let comp: ITfCompartment = cmgr
        .GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE)
        .ok()?;
    let var = comp.GetValue().ok()?;
    let val = i32::try_from(&var).ok()?;
    Some(val != 0)
}

fn translate_key_event(wparam: WPARAM, lparam: LPARAM) -> (u16, Option<char>, bool, bool, bool, bool, bool) {
    let vk = (wparam.0 & 0xFFFF) as u16;
    let scan = ((lparam.0 >> 16) & 0xFF) as u32;
    unsafe {
        let mut ks = [0u8; 256];
        let _ = GetKeyboardState(&mut ks);
        let shift_down = (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0
            || (ks[VK_SHIFT.0 as usize] & 0x80) != 0;
        let ctrl_down = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
        let alt_down = (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;
        let win_down = ((GetKeyState(VK_LWIN.0 as i32) | GetKeyState(VK_RWIN.0 as i32)) as u16
            & 0x8000)
            != 0;
        let caps_on = (GetKeyState(VK_CAPITAL.0 as i32) as u16 & 0x0001) != 0;
        let ctrl_alt_win = ctrl_down || alt_down || win_down;

        let ch = if ctrl_alt_win {
            None
        } else {
            let mut out = [0u16; 4];
            let n = ToUnicode(vk as u32, scan, Some(&ks), &mut out, 0);
            if n == 1 {
                char::from_u32(out[0] as u32)
            } else {
                None
            }
        };

        (vk, ch, shift_down, ctrl_down, alt_down, win_down, caps_on)
    }
}

pub fn create_text_service_unknown() -> IUnknown {
    ComObject::new(PureBoardTextService::new()).into_interface()
}

pub fn _touch_clsid() -> GUID {
    CLSID_PUREBOARD_TEXT_SERVICE
}
