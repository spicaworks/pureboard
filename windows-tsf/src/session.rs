//! PureBoard 桌面端纯 Rust 搜狗标准手感按键会话状态机：
//! - 每页 5 项候选，词组与单字自然混排（彻底取消强拆与 Tab 单字模式）
//! - 组词态 `,`/`-`/`PgUp` 上一页、`.`/`=`/`PgDn` 下一页；其余中文标点自动将当前高亮候选上屏并附加中文标点
//! - 组词态 `1..=5` 选词、`6..=9`/`0` 自动上屏首选并附加数字
//! - 组词态支持 `←`/`→`/`Home`/`End`/`Backspace`/`Delete` 移动编辑光标修改拼音，`↑`/`↓`/`Tab` 移动候选高亮
//! - 空闲态单 `/` 100% 直通，改用 `u/`（或 `U/`）进入物理/数学符号面板
//! - 空闲态 `CapsLock` 大写直出；中文态 `Shift+A-Z` 进入大写起手临时英文组词模式（如 `GitHub`、`github.com`）
//! - 解除全屏死锁，仅终端首入默认英文且随时可 `Shift` 切回中文

use crate::ipc_client::EngineClient;
use crate::win_routing::ImeRoutingMode;
use pureboard_ipc::IpcCandidateItem;

pub const PAGE_SIZE: usize = 5;

// Win32 Virtual-Key 常量，避免在纯单元测试里直接依赖窗口消息指针
pub const VK_BACK: u16 = 0x08;
pub const VK_TAB: u16 = 0x09;
pub const VK_RETURN: u16 = 0x0D;
pub const VK_SHIFT: u16 = 0x10;
pub const VK_CAPITAL: u16 = 0x14;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_SPACE: u16 = 0x20;
pub const VK_PRIOR: u16 = 0x21; // PageUp
pub const VK_NEXT: u16 = 0x22; // PageDown
pub const VK_END: u16 = 0x23;
pub const VK_HOME: u16 = 0x24;
pub const VK_LEFT: u16 = 0x25;
pub const VK_UP: u16 = 0x26;
pub const VK_RIGHT: u16 = 0x27;
pub const VK_DOWN: u16 = 0x28;
pub const VK_DELETE: u16 = 0x2E;
pub const VK_LSHIFT: u16 = 0xA0;
pub const VK_RSHIFT: u16 = 0xA1;
pub const VK_OEM_PLUS: u16 = 0xBB; // = / +
pub const VK_OEM_COMMA: u16 = 0xBC; // , / <
pub const VK_OEM_MINUS: u16 = 0xBD; // - / _
pub const VK_OEM_PERIOD: u16 = 0xBE; // . / >
pub const VK_OEM_2: u16 = 0xBF; // / / ?

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedSegment {
    pub text: String,
    pub pinyin_key: String,
    pub raw_chunk: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageCandidate {
    pub index_label: u8,
    pub global_index: usize,
    pub text: String,
    pub hint: String,
    pub is_highlighted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateViewModel {
    pub pinyin_header: String,
    pub mode_badge: Option<String>,
    pub page_items: Vec<PageCandidate>,
    pub page_index: usize,
    pub total_pages: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyOutcome {
    Passthrough,
    ConsumedNoOp,
    UpdateComposition {
        preedit: String,
        view: CandidateViewModel,
    },
    CommitAndClear {
        committed: String,
    },
    ClearComposition,
    ToggleAsciiMode {
        ascii_mode: bool,
        commit_raw: Option<String>,
    },
    /// 透明伴随预测：仅更新/显示浮窗，绝不创建或改动 TSF Composition 预编辑串。
    ShowAssistPopup {
        view: CandidateViewModel,
    },
    /// 仅隐藏伴随预测浮窗。
    HideAssistPopup,
    /// 采纳伴随预测：优先零删除追加后缀，仅在大小写变换/纠错时安全回读替换。
    ReplaceBeforeCaret {
        expected_prefix: String,
        replacement: String,
        next_view: Option<CandidateViewModel>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevertCommitEvent {
    pub word: String,
    pub pinyin_key: String,
    pub context_before_cursor: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LastCommittedTrack {
    word: String,
    pinyin_key: String,
    context_before: String,
    remaining_chars_to_erase: usize,
    word_char_len: usize,
}

#[derive(Debug, Clone)]
pub struct DesktopSession {
    composing_raw: String,
    /// `composing_raw` 内的字符级编辑光标位置（0..=composing_raw.chars().count()）。
    caret_pos: usize,
    selected_segments: Vec<SelectedSegment>,
    context_before_cursor: String,
    recent_commits: Vec<LastCommittedTrack>,
    ascii_mode: bool,
    /// 纯英文态透明伴随预测：当前正在连续输入的单词前缀。
    ascii_word_buf: String,
    /// 纯英文态透明伴随预测：当前可见候选（空表示浮窗未显示）。
    ascii_suggestions: Vec<IpcCandidateItem>,
    /// 纯英文态透明伴随预测：当前高亮索引。
    ascii_highlight: usize,
    /// 当前词段若含数字/URL/路径/邮箱/下划线则抑制伴随预测，直至遇到空白符重置。
    ascii_in_dirty_token: bool,
    /// 大写起手临时英文组词态（如中文态按 `Shift+G` 开始连打 `GitHub`、`github.com`）。
    english_temp_mode: bool,
    candidates: Vec<IpcCandidateItem>,
    segmented_pinyin: String,
    page_index: usize,
    highlight_in_page: usize,
    routing_mode: ImeRoutingMode,
    last_routed_hwnd: isize,
    auto_switched_english_for_terminal: bool,
    last_committed_ascii_digit: bool,
    open_double_quote: bool,
    open_single_quote: bool,
    pending_shift_tap: bool,
}

impl Default for DesktopSession {
    fn default() -> Self {
        Self::new()
    }
}

impl DesktopSession {
    pub fn new() -> Self {
        Self {
            composing_raw: String::new(),
            caret_pos: 0,
            selected_segments: Vec::new(),
            context_before_cursor: String::new(),
            recent_commits: Vec::new(),
            ascii_mode: false,
            ascii_word_buf: String::new(),
            ascii_suggestions: Vec::new(),
            ascii_highlight: 0,
            ascii_in_dirty_token: false,
            english_temp_mode: false,
            candidates: Vec::new(),
            segmented_pinyin: String::new(),
            page_index: 0,
            highlight_in_page: 0,
            routing_mode: ImeRoutingMode::ChineseComposition,
            last_routed_hwnd: 0,
            auto_switched_english_for_terminal: false,
            last_committed_ascii_digit: false,
            open_double_quote: false,
            open_single_quote: false,
            pending_shift_tap: false,
        }
    }

    pub fn is_composing(&self) -> bool {
        !self.composing_raw.is_empty() || !self.selected_segments.is_empty()
    }

    pub fn is_ascii_mode(&self) -> bool {
        self.ascii_mode
    }

    pub fn set_ascii_mode(&mut self, ascii: bool) {
        self.ascii_mode = ascii;
        self.auto_switched_english_for_terminal = false;
        self.clear_ascii_assist();
        if ascii {
            self.reset_composition();
        }
    }

    pub fn has_ascii_suggestions(&self) -> bool {
        self.ascii_mode && !self.is_composing() && !self.ascii_suggestions.is_empty()
    }

    pub fn clear_ascii_assist(&mut self) {
        self.ascii_word_buf.clear();
        self.ascii_suggestions.clear();
        self.ascii_highlight = 0;
        self.ascii_in_dirty_token = false;
    }

    pub fn dismiss_ascii_suggestions(&mut self) -> KeyOutcome {
        self.ascii_suggestions.clear();
        self.ascii_highlight = 0;
        KeyOutcome::HideAssistPopup
    }

    pub fn routing_mode(&self) -> ImeRoutingMode {
        self.routing_mode
    }

    pub fn set_context_before_cursor(&mut self, ctx: &str) {
        self.context_before_cursor = tail_chars(ctx, 36);
        if let Some(last) = self.context_before_cursor.chars().last() {
            self.last_committed_ascii_digit = last.is_ascii_digit();
        }
    }

    /// 根据当前前景窗口判定更新路由模式（仅终端首入默认英文且随时可切回中文，解除全屏死锁）。
    pub fn apply_window_routing(&mut self, hwnd: isize, routing: ImeRoutingMode) {
        self.routing_mode = routing;
        if hwnd == self.last_routed_hwnd {
            return;
        }
        self.last_routed_hwnd = hwnd;
        self.context_before_cursor.clear();
        self.recent_commits.clear();
        self.clear_ascii_assist();
        self.last_committed_ascii_digit = false;
        match routing {
            ImeRoutingMode::DefaultEnglishSwitchable => {
                if !self.ascii_mode {
                    self.ascii_mode = true;
                    self.auto_switched_english_for_terminal = true;
                    self.reset_composition();
                }
            }
            ImeRoutingMode::ChineseComposition => {
                if self.auto_switched_english_for_terminal {
                    self.ascii_mode = false;
                    self.auto_switched_english_for_terminal = false;
                }
            }
        }
    }

    /// 供 `OnTestKeyDown` 调用：严格只读，绝不推进状态或修改候选池。
    pub fn will_consume_key(
        &self,
        vk: u16,
        ch: Option<char>,
        shift_down: bool,
        ctrl_alt_win_down: bool,
        caps_lock_on: bool,
    ) -> bool {
        if ctrl_alt_win_down || is_shift_vk(vk) || vk == VK_CAPITAL {
            return false;
        }

        if self.is_composing() {
            if matches!(
                vk,
                0x41..=0x5A
                    | 0x30..=0x39
                    | VK_SPACE
                    | VK_RETURN
                    | VK_BACK
                    | VK_DELETE
                    | VK_ESCAPE
                    | VK_TAB
                    | VK_HOME
                    | VK_END
                    | VK_OEM_PLUS
                    | VK_OEM_COMMA
                    | VK_OEM_MINUS
                    | VK_OEM_PERIOD
                    | VK_OEM_2
                    | VK_PRIOR
                    | VK_NEXT
                    | VK_LEFT
                    | VK_UP
                    | VK_RIGHT
                    | VK_DOWN
            ) {
                return true;
            }
            if let Some(c) = ch {
                return c.is_ascii_alphanumeric()
                    || c == '\''
                    || c == '/'
                    || c == '_'
                    || c == '-'
                    || is_chinese_punctuation_trigger(c);
            }
            return false;
        }

        if self.ascii_mode {
            // 纯英文态仅在浮窗可见时允许 Tab 采纳或 Esc 关闭，其余所有按键 100% 透传零打扰
            if !self.ascii_suggestions.is_empty()
                && self.routing_mode != ImeRoutingMode::DefaultEnglishSwitchable
            {
                return (vk == VK_TAB && !shift_down) || vk == VK_ESCAPE;
            }
            return false;
        }

        // CapsLock 开启时大写字母直接直出，不抢入中文组词
        if caps_lock_on && matches!(vk, 0x41..=0x5A) {
            return false;
        }

        if let Some(c) = ch {
            // 空闲态单 `/` 100% 放行（网址/日期/A/B 表达不再被打断）
            if c == '/' {
                return false;
            }
            // 数字后的半角 `.` / `:` 直接放行以保障 3.14 或 12:30
            if matches!(c, '.' | ':') && self.in_numeric_context() {
                return false;
            }
            if is_chinese_punctuation_trigger(c) {
                return true;
            }
        }

        // 中文空闲态：无论小写还是 Shift+大写起手（CapsLock 关）均进入组词（后者进临时英文模式）
        matches!(vk, 0x41..=0x5A) && (shift_down || !caps_lock_on)
    }

    /// 供 `OnTestKeyDown` 在纯英文态放行按键时追踪单词前缀与透明伴随预测（终端全静默）。
    pub fn observe_ascii_passthrough<C: EngineClient + ?Sized>(
        &mut self,
        client: &mut C,
        vk: u16,
        ch: Option<char>,
        ctrl_alt_win_down: bool,
        caps_lock_on: bool,
    ) -> (Option<RevertCommitEvent>, Option<KeyOutcome>) {
        if self.is_composing() || is_shift_vk(vk) || vk == VK_CAPITAL {
            return (None, None);
        }
        let allow_assist =
            self.ascii_mode && self.routing_mode != ImeRoutingMode::DefaultEnglishSwitchable;
        if !allow_assist {
            let had_popup = !self.ascii_suggestions.is_empty();
            self.clear_ascii_assist();
            let ev = self.observe_test_key_idle(vk, ch, ctrl_alt_win_down);
            return (ev, if had_popup { Some(KeyOutcome::HideAssistPopup) } else { None });
        }

        if ctrl_alt_win_down {
            let had_popup = !self.ascii_suggestions.is_empty();
            self.clear_ascii_assist();
            let ev = self.observe_test_key_idle(vk, ch, true);
            return (ev, if had_popup { Some(KeyOutcome::HideAssistPopup) } else { None });
        }

        if vk == VK_BACK {
            let ev = self.consume_idle_backspace();
            if self.ascii_word_buf.pop().is_none() {
                self.ascii_in_dirty_token = false;
            }
            if !self.ascii_in_dirty_token && self.ascii_word_buf.len() >= 2 {
                let outcome = self.refresh_ascii_suggestions(client);
                return (ev, Some(outcome));
            }
            let had_popup = !self.ascii_suggestions.is_empty();
            self.ascii_suggestions.clear();
            self.ascii_highlight = 0;
            return (ev, if had_popup { Some(KeyOutcome::HideAssistPopup) } else { None });
        }

        if vk == VK_SPACE {
            self.recent_commits.clear();
            self.append_context(" ");
            self.last_committed_ascii_digit = false;
            let prev_clean = !self.ascii_in_dirty_token && !self.ascii_word_buf.is_empty();
            self.ascii_word_buf.clear();
            self.ascii_in_dirty_token = false;
            if prev_clean {
                let outcome = self.refresh_ascii_next_word(client);
                return (None, Some(outcome));
            }
            let had_popup = !self.ascii_suggestions.is_empty();
            self.ascii_suggestions.clear();
            self.ascii_highlight = 0;
            return (None, if had_popup { Some(KeyOutcome::HideAssistPopup) } else { None });
        }

        if matches!(
            vk,
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_DELETE | VK_RETURN
        ) {
            self.recent_commits.clear();
            if vk == VK_RETURN {
                self.context_before_cursor.clear();
                self.last_committed_ascii_digit = false;
            }
            let had_popup = !self.ascii_suggestions.is_empty();
            self.clear_ascii_assist();
            return (None, if had_popup { Some(KeyOutcome::HideAssistPopup) } else { None });
        }

        if let Some(c) = ch {
            if !c.is_control() {
                self.recent_commits.clear();
                self.append_context(&c.to_string());
                self.last_committed_ascii_digit = c.is_ascii_digit();
                if c.is_ascii_digit() || matches!(c, '/' | '\\' | '.' | '@' | '_' | ':') {
                    self.ascii_in_dirty_token = true;
                    self.ascii_word_buf.clear();
                    let had_popup = !self.ascii_suggestions.is_empty();
                    self.ascii_suggestions.clear();
                    self.ascii_highlight = 0;
                    return (None, if had_popup { Some(KeyOutcome::HideAssistPopup) } else { None });
                }
                if c.is_ascii_alphabetic() || c == '\'' || c == '-' {
                    if caps_lock_on || self.ascii_in_dirty_token {
                        let had_popup = !self.ascii_suggestions.is_empty();
                        self.ascii_suggestions.clear();
                        return (None, if had_popup { Some(KeyOutcome::HideAssistPopup) } else { None });
                    }
                    if self.ascii_word_buf.len() < 32 {
                        self.ascii_word_buf.push(c);
                    }
                    if self.ascii_word_buf.len() >= 2 {
                        let outcome = self.refresh_ascii_suggestions(client);
                        return (None, Some(outcome));
                    }
                    let had_popup = !self.ascii_suggestions.is_empty();
                    self.ascii_suggestions.clear();
                    return (None, if had_popup { Some(KeyOutcome::HideAssistPopup) } else { None });
                }
                // 其余标点重置当前单词缓冲区
                let had_popup = !self.ascii_suggestions.is_empty();
                self.clear_ascii_assist();
                return (None, if had_popup { Some(KeyOutcome::HideAssistPopup) } else { None });
            }
        }
        (None, None)
    }

    fn refresh_ascii_suggestions<C: EngineClient + ?Sized>(
        &mut self,
        client: &mut C,
    ) -> KeyOutcome {
        // 去掉刚打进 context_before_cursor 的当前前缀，提取真正的前一个词作为上下文
        let ctx_len = self.context_before_cursor.len();
        let prefix_len = self.ascii_word_buf.len();
        let prev_ctx = if ctx_len >= prefix_len && self.context_before_cursor.ends_with(&self.ascii_word_buf) {
            self.context_before_cursor[..ctx_len - prefix_len].to_string()
        } else {
            self.context_before_cursor.clone()
        };
        let resp = client.query_english(&self.ascii_word_buf, &prev_ctx, 6);
        let filtered: Vec<IpcCandidateItem> = resp
            .candidates
            .into_iter()
            .filter(|c| c.text != self.ascii_word_buf)
            .take(PAGE_SIZE)
            .collect();
        if filtered.is_empty() {
            self.ascii_suggestions.clear();
            self.ascii_highlight = 0;
            return KeyOutcome::HideAssistPopup;
        }
        self.ascii_suggestions = filtered;
        self.ascii_highlight = 0;
        KeyOutcome::ShowAssistPopup {
            view: self.build_ascii_view_model(),
        }
    }

    fn refresh_ascii_next_word<C: EngineClient + ?Sized>(
        &mut self,
        client: &mut C,
    ) -> KeyOutcome {
        let resp = client.query_english("", &self.context_before_cursor, PAGE_SIZE);
        if resp.candidates.is_empty() {
            self.ascii_suggestions.clear();
            self.ascii_highlight = 0;
            return KeyOutcome::HideAssistPopup;
        }
        self.ascii_suggestions = resp.candidates;
        self.ascii_highlight = 0;
        KeyOutcome::ShowAssistPopup {
            view: self.build_ascii_view_model(),
        }
    }

    fn build_ascii_view_model(&self) -> CandidateViewModel {
        let page_items = self
            .ascii_suggestions
            .iter()
            .enumerate()
            .map(|(i, item)| PageCandidate {
                index_label: (i + 1) as u8,
                global_index: i,
                text: item.text.clone(),
                hint: if i == self.ascii_highlight {
                    "Tab".to_string()
                } else {
                    String::new()
                },
                is_highlighted: i == self.ascii_highlight,
            })
            .collect();
        CandidateViewModel {
            pinyin_header: self.ascii_word_buf.clone(),
            mode_badge: Some("EN".to_string()),
            page_items,
            page_index: 0,
            total_pages: 1,
        }
    }

    /// 采纳纯英文态伴随预测列表中的第 `slot (0..5)` 项。
    pub fn accept_ascii_suggestion<C: EngineClient + ?Sized>(
        &mut self,
        client: &mut C,
        slot: usize,
    ) -> KeyOutcome {
        let Some(chosen) = self.ascii_suggestions.get(slot).cloned() else {
            return KeyOutcome::HideAssistPopup;
        };
        let expected_prefix = self.ascii_word_buf.clone();
        let ctx_len = self.context_before_cursor.len();
        let ctx_before = if !expected_prefix.is_empty()
            && ctx_len >= expected_prefix.len()
            && self.context_before_cursor.ends_with(&expected_prefix)
        {
            self.context_before_cursor[..ctx_len - expected_prefix.len()].to_string()
        } else {
            self.context_before_cursor.clone()
        };

        client.commit_with_context(&chosen.text, &chosen.pinyin_key, &ctx_before);
        self.push_recent_commit(&chosen.text, &chosen.pinyin_key, &ctx_before, &chosen.text);
        self.context_before_cursor = ctx_before;
        self.append_context(&chosen.text);
        self.ascii_word_buf.clear();
        self.ascii_suggestions.clear();
        self.ascii_highlight = 0;
        self.ascii_in_dirty_token = false;

        KeyOutcome::ReplaceBeforeCaret {
            expected_prefix,
            replacement: chosen.text,
            next_view: None,
        }
    }

    /// 清空待回退的最近上屏追踪栈（如失焦或切窗时调用）。
    pub fn clear_recent_commits(&mut self) {
        self.recent_commits.clear();
    }

    /// 供 `OnTestKeyDown` 放行按键后幂等追踪空闲态上下文与退格回退权重事件。
    pub fn observe_test_key_idle(
        &mut self,
        vk: u16,
        ch: Option<char>,
        ctrl_alt_win_down: bool,
    ) -> Option<RevertCommitEvent> {
        if self.is_composing() || is_shift_vk(vk) || vk == VK_CAPITAL {
            return None;
        }
        if ctrl_alt_win_down {
            self.recent_commits.clear();
            return None;
        }
        if vk == VK_BACK {
            return self.consume_idle_backspace();
        }
        if matches!(
            vk,
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_DELETE | VK_RETURN
        ) {
            self.recent_commits.clear();
            if vk == VK_RETURN {
                self.last_committed_ascii_digit = false;
            }
            return None;
        }
        if let Some(c) = ch {
            if !c.is_control() {
                self.recent_commits.clear();
                self.append_context(&c.to_string());
                self.last_committed_ascii_digit = c.is_ascii_digit();
            }
        }
        None
    }

    fn consume_idle_backspace(&mut self) -> Option<RevertCommitEvent> {
        self.context_before_cursor.pop();
        self.last_committed_ascii_digit = self
            .context_before_cursor
            .chars()
            .last()
            .map(|c| c.is_ascii_digit())
            .unwrap_or(false);
        let should_pop = if let Some(top) = self.recent_commits.last_mut() {
            top.remaining_chars_to_erase = top.remaining_chars_to_erase.saturating_sub(1);
            top.remaining_chars_to_erase == 0
        } else {
            false
        };
        if should_pop {
            let popped = self.recent_commits.pop()?;
            return Some(RevertCommitEvent {
                word: popped.word,
                pinyin_key: popped.pinyin_key,
                context_before_cursor: popped.context_before,
            });
        }
        None
    }

    fn push_recent_commit(
        &mut self,
        word: &str,
        pinyin_key: &str,
        context_before: &str,
        committed_text: &str,
    ) {
        if word.is_empty() || pinyin_key.is_empty() {
            return;
        }
        let word_char_len = word.chars().count();
        let remaining_chars_to_erase = committed_text.chars().count();
        if self.recent_commits.len() >= 3 {
            self.recent_commits.remove(0);
        }
        self.recent_commits.push(LastCommittedTrack {
            word: word.to_string(),
            pinyin_key: pinyin_key.to_string(),
            context_before: context_before.to_string(),
            remaining_chars_to_erase,
            word_char_len,
        });
    }

    fn flush_partial_commit_revert_on_new_input<C: EngineClient + ?Sized>(&mut self, client: &mut C) {
        let should_flush = self
            .recent_commits
            .last()
            .map(|top| top.remaining_chars_to_erase < top.word_char_len)
            .unwrap_or(false);
        if should_flush {
            if let Some(top) = self.recent_commits.pop() {
                if top.remaining_chars_to_erase > 0 {
                    client.revert_commit_with_context(&top.word, &top.pinyin_key, &top.context_before);
                }
            }
            self.recent_commits.clear();
        }
    }

    /// 追踪独立 Shift 按键以防组合键（如 `Shift+G` / `Ctrl+Shift`）误触发中英切换。
    pub fn observe_key_down_for_shift(&mut self, vk: u16, ctrl_alt_win_down: bool) {
        if ctrl_alt_win_down {
            self.pending_shift_tap = false;
            return;
        }
        self.pending_shift_tap = is_shift_vk(vk);
    }

    /// 供 `OnKeyUp` 调用：独立单击 Shift 抬起时切换中/英态（如有未上屏原始串则先原样提交）。
    pub fn on_key_up(&mut self, vk: u16, ctrl_alt_win_down: bool) -> KeyOutcome {
        if !is_shift_vk(vk) {
            return KeyOutcome::Passthrough;
        }
        let was_tap = self.pending_shift_tap && !ctrl_alt_win_down;
        self.pending_shift_tap = false;
        if !was_tap {
            return KeyOutcome::Passthrough;
        }

        self.ascii_mode = !self.ascii_mode;
        self.auto_switched_english_for_terminal = false;
        let commit_raw = if self.ascii_mode && self.is_composing() {
            let mut raw = self.selected_prefix();
            raw.push_str(&self.composing_raw);
            self.append_context(&raw);
            self.reset_composition();
            Some(raw)
        } else {
            self.reset_composition();
            None
        };

        KeyOutcome::ToggleAsciiMode {
            ascii_mode: self.ascii_mode,
            commit_raw,
        }
    }

    /// 供 `OnKeyDown` 调用：推进组词、选字、搜狗翻页、标点上屏、光标编辑与临时英文模式。
    pub fn handle_key_down<C: EngineClient + ?Sized>(
        &mut self,
        client: &mut C,
        vk: u16,
        ch: Option<char>,
        shift_down: bool,
        ctrl_alt_win_down: bool,
        caps_lock_on: bool,
    ) -> KeyOutcome {
        self.observe_key_down_for_shift(vk, ctrl_alt_win_down);
        if is_shift_vk(vk) || vk == VK_CAPITAL || ctrl_alt_win_down {
            return KeyOutcome::Passthrough;
        }

        // --- 空闲态 ---
        if !self.is_composing() {
            if self.ascii_mode {
                if !self.ascii_suggestions.is_empty()
                    && self.routing_mode != ImeRoutingMode::DefaultEnglishSwitchable
                {
                    if vk == VK_TAB && !shift_down {
                        return self.accept_ascii_suggestion(client, self.ascii_highlight);
                    }
                    if vk == VK_ESCAPE {
                        return self.dismiss_ascii_suggestions();
                    }
                }
                return KeyOutcome::Passthrough;
            }
            if !self.ascii_mode {
                if let Some(c) = ch {
                    if c == '/' {
                        self.append_context("/");
                        self.last_committed_ascii_digit = false;
                        return KeyOutcome::Passthrough;
                    }
                    if matches!(c, '.' | ':') && self.in_numeric_context() {
                        self.append_context(&c.to_string());
                        self.last_committed_ascii_digit = false;
                        return KeyOutcome::Passthrough;
                    }
                    if let Some(mapped) = self.map_chinese_punctuation(c) {
                        self.append_context(&mapped);
                        self.last_committed_ascii_digit = false;
                        return KeyOutcome::CommitAndClear { committed: mapped };
                    }
                }

                // CapsLock 开启时直接透传大写字母
                if caps_lock_on && matches!(vk, 0x41..=0x5A) {
                    if let Some(c) = ch {
                        self.append_context(&c.to_string());
                    }
                    return KeyOutcome::Passthrough;
                }

                if matches!(vk, 0x41..=0x5A) {
                    if shift_down {
                        // 搜狗风格：中文态 Shift + 字母进入大写起手临时英文组词模式
                        self.flush_partial_commit_revert_on_new_input(client);
                        let upper = ((b'A' + (vk - 0x41) as u8) as char).to_string();
                        self.english_temp_mode = true;
                        self.composing_raw = upper;
                        self.caret_pos = 1;
                        return self.emit_english_temp(client);
                    }
                    self.flush_partial_commit_revert_on_new_input(client);
                    let lower = ((b'a' + (vk - 0x41) as u8) as char).to_string();
                    self.english_temp_mode = false;
                    self.composing_raw = lower;
                    self.caret_pos = 1;
                    return self.requery_and_emit(client);
                }
            }

            if vk == VK_BACK {
                if let Some(ev) = self.consume_idle_backspace() {
                    client.revert_commit_with_context(
                        &ev.word,
                        &ev.pinyin_key,
                        &ev.context_before_cursor,
                    );
                }
            } else if vk == VK_RETURN {
                self.recent_commits.clear();
                self.context_before_cursor.clear();
                self.last_committed_ascii_digit = false;
            } else if matches!(
                vk,
                VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_DELETE
            ) {
                self.recent_commits.clear();
            } else if let Some(c) = ch {
                if !c.is_control() {
                    self.recent_commits.clear();
                    self.append_context(&c.to_string());
                }
            }
            return KeyOutcome::Passthrough;
        }

        // --- 临时英文组词模式（如 GitHub、v1.0、github.com） ---
        if self.english_temp_mode {
            return self.handle_english_temp_key(client, vk, ch, shift_down);
        }

        // --- 普通中文 / `u/` 符号组词态 ---
        match vk {
            VK_ESCAPE => {
                self.reset_composition();
                KeyOutcome::ClearComposition
            }
            VK_RETURN => {
                let mut raw = self.selected_prefix();
                raw.push_str(&self.composing_raw);
                self.append_context(&raw);
                self.reset_composition();
                KeyOutcome::CommitAndClear { committed: raw }
            }
            VK_BACK => {
                if self.caret_pos == 0 {
                    if let Some(popped) = self.selected_segments.pop() {
                        let popped_len = popped.raw_chunk.chars().count();
                        self.composing_raw = format!("{}{}", popped.raw_chunk, self.composing_raw);
                        self.caret_pos = popped_len;
                        return self.requery_and_emit(client);
                    }
                    return KeyOutcome::ConsumedNoOp;
                }
                self.delete_char_before_caret();
                if self.composing_raw.is_empty() && self.selected_segments.is_empty() {
                    self.reset_composition();
                    return KeyOutcome::ClearComposition;
                }
                self.requery_and_emit(client)
            }
            VK_DELETE => {
                let len = self.composing_raw.chars().count();
                if self.caret_pos < len {
                    self.delete_char_at_caret();
                    if self.composing_raw.is_empty() && self.selected_segments.is_empty() {
                        self.reset_composition();
                        return KeyOutcome::ClearComposition;
                    }
                    return self.requery_and_emit(client);
                }
                KeyOutcome::ConsumedNoOp
            }
            VK_LEFT => self.move_highlight(-1),
            VK_RIGHT => self.move_highlight(1),
            VK_HOME => {
                self.caret_pos = 0;
                KeyOutcome::UpdateComposition {
                    preedit: self.build_preedit(),
                    view: self.build_view_model(),
                }
            }
            VK_END => {
                self.caret_pos = self.composing_raw.chars().count();
                KeyOutcome::UpdateComposition {
                    preedit: self.build_preedit(),
                    view: self.build_view_model(),
                }
            }
            VK_DOWN => self.turn_page(1),
            VK_UP => self.turn_page(-1),
            VK_TAB => self.cycle_highlight_in_page(),
            VK_SPACE => {
                let global_idx = self.page_index * PAGE_SIZE + self.highlight_in_page;
                self.select_candidate_at(client, global_idx)
            }
            0x31..=0x35 => {
                let slot = (vk - 0x31) as usize;
                let global_idx = self.page_index * PAGE_SIZE + slot;
                if global_idx < self.candidates.len() {
                    self.select_candidate_at(client, global_idx)
                } else {
                    KeyOutcome::ConsumedNoOp
                }
            }
            // 搜狗习惯：越界数字 6..=9/0 自动上屏当前高亮候选并追加数字
            0x36..=0x39 | 0x30 => {
                let digit = ((vk as u8) as char).to_string();
                self.commit_highlighted_and_append(client, &digit, false)
            }
            // 搜狗习惯：, / - / PgUp 上一页；. / = / PgDn 下一页（带 Shift 时作为标点上屏）
            VK_OEM_COMMA if !shift_down => self.turn_page(-1),
            VK_OEM_PERIOD if !shift_down => self.turn_page(1),
            VK_OEM_MINUS if !shift_down => self.turn_page(-1),
            VK_OEM_PLUS if !shift_down => self.turn_page(1),
            VK_PRIOR => self.turn_page(-1),
            VK_NEXT => self.turn_page(1),
            _ => {
                // 若正在输入 `u/` 符号指令且不是标点终止符，允许继续追加符号查询字符
                if self.is_symbol_query() {
                    if let Some(c) = ch {
                        if c.is_ascii_alphanumeric() {
                            self.insert_char_at_caret(c);
                            return self.requery_and_emit(client);
                        }
                    }
                }

                // 任意中文标点：自动上屏当前高亮候选 + 对应中文标点
                if let Some(c) = ch {
                    if c == '/' && self.composing_raw.eq_ignore_ascii_case("u") {
                        self.insert_char_at_caret('/');
                        return self.requery_and_emit(client);
                    }
                    if c == '/' {
                        return self.commit_highlighted_and_append(client, "/", false);
                    }
                    if let Some(mapped) = self.map_chinese_punctuation(c) {
                        return self.commit_highlighted_and_append(client, &mapped, true);
                    }
                    if c.is_ascii_alphabetic() || c == '\'' {
                        if self.composing_raw.chars().count() < 48 {
                            self.insert_char_at_caret(c);
                            return self.requery_and_emit(client);
                        }
                        return KeyOutcome::ConsumedNoOp;
                    }
                }

                if matches!(vk, 0x41..=0x5A) {
                    let base = if shift_down { b'A' } else { b'a' };
                    let letter = (base + (vk - 0x41) as u8) as char;
                    if self.composing_raw.chars().count() < 48 {
                        self.insert_char_at_caret(letter);
                        return self.requery_and_emit(client);
                    }
                    return KeyOutcome::ConsumedNoOp;
                }

                KeyOutcome::ConsumedNoOp
            }
        }
    }

    fn handle_english_temp_key<C: EngineClient + ?Sized>(
        &mut self,
        client: &mut C,
        vk: u16,
        ch: Option<char>,
        shift_down: bool,
    ) -> KeyOutcome {
        match vk {
            VK_ESCAPE => {
                self.reset_composition();
                KeyOutcome::ClearComposition
            }
            VK_TAB => {
                // 若存在英文补全预测项，Tab 一步采纳首选补全（第 2 项）
                if self.candidates.len() >= 2 {
                    let chosen = self.candidates[1].clone();
                    let ctx_before = self.context_before_cursor.clone();
                    client.commit_with_context(&chosen.text, &chosen.pinyin_key, &ctx_before);
                    self.push_recent_commit(&chosen.text, &chosen.pinyin_key, &ctx_before, &chosen.text);
                    self.append_context(&chosen.text);
                    self.reset_composition();
                    return KeyOutcome::CommitAndClear { committed: chosen.text };
                }
                KeyOutcome::ConsumedNoOp
            }
            VK_RIGHT => self.move_highlight(1),
            VK_LEFT => self.move_highlight(-1),
            VK_SPACE | VK_RETURN => {
                let idx = self.highlight_in_page.min(self.candidates.len().saturating_sub(1));
                let text = if idx > 0 {
                    if let Some(chosen) = self.candidates.get(idx).cloned() {
                        let ctx_before = self.context_before_cursor.clone();
                        client.commit_with_context(&chosen.text, &chosen.pinyin_key, &ctx_before);
                        self.push_recent_commit(&chosen.text, &chosen.pinyin_key, &ctx_before, &chosen.text);
                        chosen.text
                    } else {
                        self.composing_raw.clone()
                    }
                } else {
                    self.composing_raw.clone()
                };
                self.append_context(&text);
                self.reset_composition();
                KeyOutcome::CommitAndClear { committed: text }
            }
            VK_BACK => {
                if self.caret_pos > 0 {
                    self.delete_char_before_caret();
                }
                if self.composing_raw.is_empty() {
                    self.reset_composition();
                    return KeyOutcome::ClearComposition;
                }
                self.emit_english_temp(client)
            }
            VK_DELETE => {
                let len = self.composing_raw.chars().count();
                if self.caret_pos < len {
                    self.delete_char_at_caret();
                }
                if self.composing_raw.is_empty() {
                    self.reset_composition();
                    return KeyOutcome::ClearComposition;
                }
                self.emit_english_temp(client)
            }
            VK_HOME => {
                self.caret_pos = 0;
                self.emit_english_temp(client)
            }
            VK_END => {
                self.caret_pos = self.composing_raw.chars().count();
                self.emit_english_temp(client)
            }
            _ => {
                if let Some(c) = ch {
                    // 临时英文态允许直接连打域名/版本号/路径字符（如 github.com、v1.0、foo_bar）
                    if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/') {
                        if self.composing_raw.chars().count() < 64 {
                            self.insert_char_at_caret(c);
                        }
                        return self.emit_english_temp(client);
                    }
                    // 其余中文标点自动上屏临时英文串 + 中文标点并回到中文态
                    if let Some(mapped) = self.map_chinese_punctuation(c) {
                        let committed = format!("{}{}", self.composing_raw, mapped);
                        self.append_context(&committed);
                        self.last_committed_ascii_digit = false;
                        self.reset_composition();
                        return KeyOutcome::CommitAndClear { committed };
                    }
                }
                if matches!(vk, 0x41..=0x5A) {
                    let base = if shift_down { b'A' } else { b'a' };
                    let letter = (base + (vk - 0x41) as u8) as char;
                    if self.composing_raw.chars().count() < 64 {
                        self.insert_char_at_caret(letter);
                    }
                    return self.emit_english_temp(client);
                }
                KeyOutcome::ConsumedNoOp
            }
        }
    }

    fn emit_english_temp<C: EngineClient + ?Sized>(&mut self, client: &mut C) -> KeyOutcome {
        self.segmented_pinyin = self.composing_raw.clone();
        let mut cands = vec![IpcCandidateItem {
            text: self.composing_raw.clone(),
            pinyin_key: self.composing_raw.to_ascii_lowercase(),
            score: 1.0,
            neural_score: 0.0,
            is_symbol: false,
            is_english: true,
            hint: String::new(),
            consumed_chars: self.composing_raw.chars().count(),
            syllable_count: 0,
        }];
        let is_pure_alpha = self.composing_raw.len() >= 2
            && self
                .composing_raw
                .bytes()
                .all(|b| b.is_ascii_alphabetic() || b == b'\'' || b == b'-');
        if is_pure_alpha {
            let resp = client.query_english(&self.composing_raw, &self.context_before_cursor, 6);
            for item in resp.candidates {
                if item.text != self.composing_raw && cands.len() < PAGE_SIZE {
                    cands.push(item);
                }
            }
        }
        self.candidates = cands;
        self.page_index = 0;
        self.highlight_in_page = 0;
        KeyOutcome::UpdateComposition {
            preedit: self.build_preedit_with_caret(false),
            view: self.build_view_model(),
        }
    }

    /// 当光标前上下文在首次开启组词时从 TSF 编辑区真实读取后，同步刷新候选。
    /// 若编辑器（如 Electron / Chromium）返回空串或仅返回更短后缀，保留内存中累积的连续句意。
    pub fn refresh_with_context<C: EngineClient + ?Sized>(
        &mut self,
        client: &mut C,
        fresh_ctx: &str,
    ) -> KeyOutcome {
        let trimmed = fresh_ctx.trim();
        let should_keep_mem = trimmed.is_empty()
            || (self.context_before_cursor.len() > fresh_ctx.len()
                && self.context_before_cursor.ends_with(fresh_ctx));
        if !should_keep_mem {
            self.set_context_before_cursor(fresh_ctx);
        }
        if !self.is_composing() || self.english_temp_mode {
            return KeyOutcome::ConsumedNoOp;
        }
        self.requery_and_emit(client)
    }

    /// 供 `Ctrl+←/→` 调用：在组词态下移动拼音编辑光标。
    pub fn move_caret(&mut self, delta: isize) -> KeyOutcome {
        if !self.is_composing() {
            return KeyOutcome::ConsumedNoOp;
        }
        let len = self.composing_raw.chars().count();
        if delta < 0 {
            self.caret_pos = self.caret_pos.saturating_sub((-delta) as usize);
        } else {
            self.caret_pos = (self.caret_pos + delta as usize).min(len);
        }
        KeyOutcome::UpdateComposition {
            preedit: self.build_preedit_with_caret(true),
            view: self.build_view_model(),
        }
    }

    /// 鼠标点击当前页第 `slot (0..5)` 个候选词。
    pub fn select_page_slot<C: EngineClient + ?Sized>(
        &mut self,
        client: &mut C,
        slot: usize,
    ) -> KeyOutcome {
        if slot >= PAGE_SIZE {
            return KeyOutcome::ConsumedNoOp;
        }
        if !self.is_composing() && !self.ascii_suggestions.is_empty() {
            return self.accept_ascii_suggestion(client, slot);
        }
        let idx = self.page_index * PAGE_SIZE + slot;
        self.select_candidate_at(client, idx)
    }

    /// 鼠标点击翻到上一页。
    pub fn prev_page(&mut self) -> KeyOutcome {
        self.turn_page(-1)
    }

    /// 鼠标点击翻到下一页。
    pub fn next_page(&mut self) -> KeyOutcome {
        self.turn_page(1)
    }

    pub fn current_view_model(&self) -> Option<CandidateViewModel> {
        if !self.is_composing() {
            return None;
        }
        Some(self.build_view_model())
    }

    pub fn reset_composition(&mut self) {
        self.composing_raw.clear();
        self.caret_pos = 0;
        self.selected_segments.clear();
        self.english_temp_mode = false;
        self.candidates.clear();
        self.segmented_pinyin.clear();
        self.page_index = 0;
        self.highlight_in_page = 0;
    }

    fn is_symbol_query(&self) -> bool {
        self.composing_raw.starts_with("u/") || self.composing_raw.starts_with("U/")
    }

    fn requery_and_emit<C: EngineClient + ?Sized>(&mut self, client: &mut C) -> KeyOutcome {
        let resp = client.query(&self.composing_raw, &self.context_before_cursor, 96);
        self.segmented_pinyin = resp.segmented_pinyin;
        self.candidates = resp.candidates;
        self.page_index = 0;
        self.highlight_in_page = 0;

        KeyOutcome::UpdateComposition {
            preedit: self.build_preedit(),
            view: self.build_view_model(),
        }
    }

    fn commit_highlighted_and_append<C: EngineClient + ?Sized>(
        &mut self,
        client: &mut C,
        suffix: &str,
        is_punctuation: bool,
    ) -> KeyOutcome {
        let global_idx = self.page_index * PAGE_SIZE + self.highlight_in_page;
        let (base_text, full_pinyin, should_learn) =
            if let Some(item) = self.candidates.get(global_idx).cloned() {
                let mut text = self.selected_prefix();
                text.push_str(&item.text);
                let pinyin = self.compose_full_pinyin(&item.pinyin_key);
                (text, pinyin, !item.is_symbol && !item.is_english)
            } else {
                let mut text = self.selected_prefix();
                text.push_str(&self.composing_raw);
                (text, String::new(), false)
            };

        let ctx_before = self.context_before_cursor.clone();
        if should_learn && !full_pinyin.is_empty() {
            client.commit_with_context(&base_text, &full_pinyin, &ctx_before);
        }

        let committed = format!("{base_text}{suffix}");
        if should_learn && !full_pinyin.is_empty() {
            self.push_recent_commit(&base_text, &full_pinyin, &ctx_before, &committed);
        } else {
            self.recent_commits.clear();
        }
        self.append_context(&committed);
        self.last_committed_ascii_digit = if is_punctuation {
            false
        } else {
            committed
                .chars()
                .last()
                .map(|c| c.is_ascii_digit())
                .unwrap_or(false)
        };
        self.reset_composition();
        KeyOutcome::CommitAndClear { committed }
    }

    fn select_candidate_at<C: EngineClient + ?Sized>(
        &mut self,
        client: &mut C,
        global_idx: usize,
    ) -> KeyOutcome {
        let item = match self.candidates.get(global_idx).cloned() {
            Some(c) => c,
            None => {
                if self.composing_raw.is_empty() && !self.selected_segments.is_empty() {
                    let word = self.selected_prefix();
                    let pk = self.selected_pinyin_key();
                    client.commit_with_context(&word, &pk, &self.context_before_cursor);
                    self.append_context(&word);
                    self.reset_composition();
                    return KeyOutcome::CommitAndClear { committed: word };
                }
                return KeyOutcome::ConsumedNoOp;
            }
        };

        let raw_chars: Vec<char> = self.composing_raw.chars().collect();
        let effective_consumed = if item.consumed_chars == 0 {
            raw_chars.len()
        } else {
            item.consumed_chars.min(raw_chars.len())
        };

        // 部分消费（渐进分步选字）：保留已选词段，剩余拼音继续自然混排查询
        if effective_consumed < raw_chars.len() && !item.is_symbol && !self.english_temp_mode {
            let chunk: String = raw_chars[..effective_consumed].iter().collect();
            let remain: String = raw_chars[effective_consumed..].iter().collect();
            self.selected_segments.push(SelectedSegment {
                text: item.text,
                pinyin_key: item.pinyin_key,
                raw_chunk: chunk,
            });
            self.composing_raw = remain;
            self.caret_pos = self.composing_raw.chars().count();
            return self.requery_and_emit(client);
        }

        // 完整消费：拼合全部已选前缀上屏并异步/IPC 记录个人词库
        let mut final_word = self.selected_prefix();
        final_word.push_str(&item.text);

        let full_pinyin = self.compose_full_pinyin(&item.pinyin_key);
        let ctx_before = self.context_before_cursor.clone();
        if !item.is_symbol && !item.is_english && !full_pinyin.is_empty() {
            client.commit_with_context(&final_word, &full_pinyin, &ctx_before);
            self.push_recent_commit(&final_word, &full_pinyin, &ctx_before, &final_word);
        } else {
            self.recent_commits.clear();
        }
        self.append_context(&final_word);
        self.last_committed_ascii_digit = final_word
            .chars()
            .last()
            .map(|c| c.is_ascii_digit())
            .unwrap_or(false);
        self.reset_composition();

        KeyOutcome::CommitAndClear {
            committed: final_word,
        }
    }

    fn compose_full_pinyin(&self, tail_key: &str) -> String {
        if self.selected_segments.is_empty() {
            tail_key.to_string()
        } else {
            let mut parts: Vec<String> = self
                .selected_segments
                .iter()
                .map(|s| s.pinyin_key.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if !tail_key.trim().is_empty() {
                parts.push(tail_key.trim().to_string());
            }
            parts.join(" ")
        }
    }

    fn insert_char_at_caret(&mut self, ch: char) {
        let byte_idx = char_to_byte_idx(&self.composing_raw, self.caret_pos);
        self.composing_raw.insert(byte_idx, ch);
        self.caret_pos += 1;
    }

    fn delete_char_before_caret(&mut self) {
        if self.caret_pos == 0 {
            return;
        }
        let start = char_to_byte_idx(&self.composing_raw, self.caret_pos - 1);
        let end = char_to_byte_idx(&self.composing_raw, self.caret_pos);
        self.composing_raw.replace_range(start..end, "");
        self.caret_pos -= 1;
    }

    fn delete_char_at_caret(&mut self) {
        let len = self.composing_raw.chars().count();
        if self.caret_pos >= len {
            return;
        }
        let start = char_to_byte_idx(&self.composing_raw, self.caret_pos);
        let end = char_to_byte_idx(&self.composing_raw, self.caret_pos + 1);
        self.composing_raw.replace_range(start..end, "");
    }

    fn build_preedit(&self) -> String {
        self.build_preedit_with_caret(false)
    }

    fn build_preedit_with_caret(&self, show_caret: bool) -> String {
        let prefix = self.selected_prefix();
        let raw_len = self.composing_raw.chars().count();
        let body = if show_caret && self.caret_pos < raw_len {
            let mut s = String::with_capacity(self.composing_raw.len() + 1);
            for (i, ch) in self.composing_raw.chars().enumerate() {
                if i == self.caret_pos {
                    s.push('|');
                }
                s.push(ch);
            }
            s
        } else if !self.segmented_pinyin.is_empty() && !self.english_temp_mode {
            self.segmented_pinyin.clone()
        } else {
            self.composing_raw.clone()
        };
        if prefix.is_empty() {
            body
        } else {
            format!("{prefix}{body}")
        }
    }

    fn build_view_model(&self) -> CandidateViewModel {
        let total_pages = if self.candidates.is_empty() {
            1
        } else {
            self.candidates.len().div_ceil(PAGE_SIZE)
        };
        let safe_page = self.page_index.min(total_pages.saturating_sub(1));
        let start = safe_page * PAGE_SIZE;
        let end = (start + PAGE_SIZE).min(self.candidates.len());

        let page_items = self.candidates[start..end]
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let hint = if item.is_symbol && !item.hint.is_empty() {
                    item.hint
                        .split('·')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_string()
                } else {
                    String::new()
                };
                PageCandidate {
                    index_label: (i + 1) as u8,
                    global_index: start + i,
                    text: item.text.clone(),
                    hint,
                    is_highlighted: i == self.highlight_in_page,
                }
            })
            .collect();

        let prefix = self.selected_prefix();
        let raw_len = self.composing_raw.chars().count();
        let py = if self.caret_pos < raw_len {
            self.build_preedit_with_caret(true)
        } else if !self.segmented_pinyin.is_empty() {
            format!("{prefix}{}", self.segmented_pinyin)
        } else {
            format!("{prefix}{}", self.composing_raw)
        };

        let mode_badge = if self.english_temp_mode {
            Some("EN".to_string())
        } else if self.is_symbol_query() {
            Some("符号".to_string())
        } else {
            None
        };

        CandidateViewModel {
            pinyin_header: py,
            mode_badge,
            page_items,
            page_index: safe_page,
            total_pages,
        }
    }

    fn turn_page(&mut self, delta: isize) -> KeyOutcome {
        let pool_len = self.candidates.len();
        if pool_len == 0 {
            return KeyOutcome::ConsumedNoOp;
        }
        let total_pages = pool_len.div_ceil(PAGE_SIZE);
        let next = if delta > 0 {
            (self.page_index + 1).min(total_pages - 1)
        } else {
            self.page_index.saturating_sub(1)
        };
        if next != self.page_index {
            self.page_index = next;
            self.highlight_in_page = 0;
        }
        KeyOutcome::UpdateComposition {
            preedit: self.build_preedit(),
            view: self.build_view_model(),
        }
    }

    fn move_highlight(&mut self, delta: isize) -> KeyOutcome {
        let pool_len = self.candidates.len();
        if pool_len == 0 {
            return KeyOutcome::ConsumedNoOp;
        }
        let cur = self.page_index * PAGE_SIZE + self.highlight_in_page;
        let next = if delta > 0 {
            (cur + 1).min(pool_len - 1)
        } else {
            cur.saturating_sub(1)
        };
        self.page_index = next / PAGE_SIZE;
        self.highlight_in_page = next % PAGE_SIZE;
        KeyOutcome::UpdateComposition {
            preedit: self.build_preedit(),
            view: self.build_view_model(),
        }
    }

    fn cycle_highlight_in_page(&mut self) -> KeyOutcome {
        let start = self.page_index * PAGE_SIZE;
        let end = (start + PAGE_SIZE).min(self.candidates.len());
        let page_len = end.saturating_sub(start);
        if page_len == 0 {
            return KeyOutcome::ConsumedNoOp;
        }
        self.highlight_in_page = (self.highlight_in_page + 1) % page_len;
        KeyOutcome::UpdateComposition {
            preedit: self.build_preedit(),
            view: self.build_view_model(),
        }
    }

    fn selected_prefix(&self) -> String {
        self.selected_segments
            .iter()
            .map(|s| s.text.as_str())
            .collect()
    }

    fn selected_pinyin_key(&self) -> String {
        self.selected_segments
            .iter()
            .map(|s| s.pinyin_key.trim())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn append_context(&mut self, text: &str) {
        self.context_before_cursor.push_str(text);
        self.context_before_cursor = tail_chars(&self.context_before_cursor, 36);
        if let Some(last) = self.context_before_cursor.chars().last() {
            self.last_committed_ascii_digit = last.is_ascii_digit();
        }
    }

    fn in_numeric_context(&self) -> bool {
        self.last_committed_ascii_digit
            || self
                .context_before_cursor
                .chars()
                .last()
                .map(|c| c.is_ascii_digit())
                .unwrap_or(false)
    }

    fn map_chinese_punctuation(&mut self, c: char) -> Option<String> {
        let s = match c {
            ',' => "，".to_string(),
            '.' => "。".to_string(),
            '?' => "？".to_string(),
            '!' => "！".to_string(),
            ';' => "；".to_string(),
            ':' => "：".to_string(),
            '(' => "（".to_string(),
            ')' => "）".to_string(),
            '[' => "【".to_string(),
            ']' => "】".to_string(),
            '\\' => "、".to_string(),
            '<' => "《".to_string(),
            '>' => "》".to_string(),
            '~' => "～".to_string(),
            '^' => "……".to_string(),
            '_' => "——".to_string(),
            '$' => "￥".to_string(),
            '"' => {
                let q = if self.open_double_quote { "”" } else { "“" };
                self.open_double_quote = !self.open_double_quote;
                q.to_string()
            }
            '\'' => {
                let q = if self.open_single_quote { "’" } else { "‘" };
                self.open_single_quote = !self.open_single_quote;
                q.to_string()
            }
            _ => return None,
        };
        Some(s)
    }
}

fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(idx, _)| idx)
        .unwrap_or(s.len())
}

fn is_shift_vk(vk: u16) -> bool {
    matches!(vk, VK_SHIFT | VK_LSHIFT | VK_RSHIFT)
}

fn is_chinese_punctuation_trigger(c: char) -> bool {
    matches!(
        c,
        ',' | '.'
            | '?'
            | '!'
            | ';'
            | ':'
            | '('
            | ')'
            | '['
            | ']'
            | '\\'
            | '<'
            | '>'
            | '~'
            | '^'
            | '_'
            | '$'
            | '"'
            | '\''
    )
}

fn tail_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        s.chars().skip(count - max_chars).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pureboard_core::PureBoardEngine;
    use pureboard_ipc::IpcQueryResponse;
    use std::path::PathBuf;

    struct LocalTestClient {
        engine: PureBoardEngine,
        commits: Vec<(String, String)>,
        reverts: Vec<(String, String, String)>,
    }

    impl EngineClient for LocalTestClient {
        fn query(&mut self, raw_input: &str, ctx: &str, limit: usize) -> IpcQueryResponse {
            let qr = self.engine.query(raw_input, ctx, limit);
            IpcQueryResponse {
                raw_input: qr.raw_input,
                candidates: qr
                    .candidates
                    .into_iter()
                    .map(|c| IpcCandidateItem {
                        text: c.text,
                        pinyin_key: c.pinyin_key,
                        score: c.score,
                        neural_score: c.neural_score,
                        is_symbol: c.is_symbol,
                        is_english: c.is_english,
                        hint: c.hint,
                        consumed_chars: c.consumed_chars,
                        syllable_count: c.syllable_count,
                    })
                    .collect(),
                decode_ms: qr.decode_ms,
                rerank_ms: qr.rerank_ms,
                total_ms: qr.total_ms,
                used_neural_rerank: qr.used_neural_rerank,
                segmented_pinyin: qr.segmented_pinyin,
                first_syllable: qr.first_syllable,
            }
        }

        fn query_english(&mut self, prefix: &str, ctx: &str, limit: usize) -> IpcQueryResponse {
            let qr = self.engine.query_english(prefix, ctx, limit);
            IpcQueryResponse {
                raw_input: qr.raw_input,
                candidates: qr
                    .candidates
                    .into_iter()
                    .map(|c| IpcCandidateItem {
                        text: c.text,
                        pinyin_key: c.pinyin_key,
                        score: c.score,
                        neural_score: c.neural_score,
                        is_symbol: c.is_symbol,
                        is_english: c.is_english,
                        hint: c.hint,
                        consumed_chars: c.consumed_chars,
                        syllable_count: c.syllable_count,
                    })
                    .collect(),
                decode_ms: qr.decode_ms,
                rerank_ms: qr.rerank_ms,
                total_ms: qr.total_ms,
                used_neural_rerank: qr.used_neural_rerank,
                segmented_pinyin: qr.segmented_pinyin,
                first_syllable: qr.first_syllable,
            }
        }

        fn commit(&mut self, word: &str, pinyin_key: &str) {
            self.commits.push((word.to_string(), pinyin_key.to_string()));
            let _ = self.engine.commit(word, pinyin_key);
        }

        fn revert_commit_with_context(
            &mut self,
            word: &str,
            pinyin_key: &str,
            context_before_cursor: &str,
        ) {
            self.reverts.push((
                word.to_string(),
                pinyin_key.to_string(),
                context_before_cursor.to_string(),
            ));
            let _ = self
                .engine
                .revert_commit_with_context(word, pinyin_key, context_before_cursor);
        }
    }

    fn load_test_client() -> Option<LocalTestClient> {
        let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("assets");
        if !assets.join("pureboard.pbdc").exists()
            || !assets.join("pureboard_lm.pblm").exists()
        {
            return None;
        }
        let engine = PureBoardEngine::load(&assets, None, "win-session-test").ok()?;
        Some(LocalTestClient {
            engine,
            commits: Vec::new(),
            reverts: Vec::new(),
        })
    }

    fn type_chars(
        session: &mut DesktopSession,
        client: &mut LocalTestClient,
        keys: &str,
    ) -> KeyOutcome {
        let mut last = KeyOutcome::Passthrough;
        for c in keys.chars() {
            let vk = match c {
                '/' => VK_OEM_2,
                '.' => VK_OEM_PERIOD,
                ',' => VK_OEM_COMMA,
                '-' => VK_OEM_MINUS,
                '=' => VK_OEM_PLUS,
                _ => c.to_ascii_uppercase() as u16,
            };
            let shift = c.is_ascii_uppercase();
            last = session.handle_key_down(client, vk, Some(c), shift, false, false);
        }
        last
    }

    #[test]
    fn test_sogou_mixed_candidates_and_5_per_page() {
        let Some(mut client) = load_test_client() else {
            return;
        };
        let mut sess = DesktopSession::new();
        let KeyOutcome::UpdateComposition { view, .. } =
            type_chars(&mut sess, &mut client, "hajimi")
        else {
            panic!("预期进入组词态");
        };
        assert_eq!(view.page_items.len(), 5, "默认每页严格显示 5 项候选");
        assert!(view.mode_badge.is_none(), "取消冗余 Tab 单字胶囊");
        assert_eq!(view.page_items[0].text, "哈基米");
    }

    #[test]
    fn test_sogou_comma_period_paging_and_punctuation_auto_commit() {
        let Some(mut client) = load_test_client() else {
            return;
        };
        let mut sess = DesktopSession::new();
        let _ = type_chars(&mut sess, &mut client, "nihao");

        // '.' 下一页，',' 上一页
        let KeyOutcome::UpdateComposition { view: p2, .. } =
            sess.handle_key_down(&mut client, VK_OEM_PERIOD, Some('.'), false, false, false)
        else {
            panic!("句号翻下一页失败");
        };
        assert_eq!(p2.page_index, 1);

        let KeyOutcome::UpdateComposition { view: p1, .. } =
            sess.handle_key_down(&mut client, VK_OEM_COMMA, Some(','), false, false, false)
        else {
            panic!("逗号翻上一页失败");
        };
        assert_eq!(p1.page_index, 0);

        // '?' 自动上屏首选词并附中文问号
        let out = sess.handle_key_down(&mut client, VK_OEM_2, Some('?'), true, false, false);
        assert_eq!(
            out,
            KeyOutcome::CommitAndClear {
                committed: "你好？".to_string()
            }
        );
        assert!(!client.commits.is_empty());
    }

    #[test]
    fn test_out_of_range_digit_commits_with_number() {
        let Some(mut client) = load_test_client() else {
            return;
        };
        let mut sess = DesktopSession::new();
        let _ = type_chars(&mut sess, &mut client, "nihao");
        let out = sess.handle_key_down(&mut client, b'6' as u16, Some('6'), false, false, false);
        assert_eq!(
            out,
            KeyOutcome::CommitAndClear {
                committed: "你好6".to_string()
            }
        );
    }

    #[test]
    fn test_single_slash_passthrough_and_u_slash_symbols() {
        let Some(mut client) = load_test_client() else {
            return;
        };
        let mut sess = DesktopSession::new();

        // 空闲态单 '/' 100% 直通
        assert!(!sess.will_consume_key(VK_OEM_2, Some('/'), false, false, false));
        assert_eq!(
            sess.handle_key_down(&mut client, VK_OEM_2, Some('/'), false, false, false),
            KeyOutcome::Passthrough
        );

        // u/hbar 触发物理符号面板
        let KeyOutcome::UpdateComposition { view, .. } =
            type_chars(&mut sess, &mut client, "u/hbar")
        else {
            panic!("预期进入 u/ 符号模式");
        };
        assert_eq!(view.mode_badge.as_deref(), Some("符号"));
        assert_eq!(view.page_items[0].text, "ℏ");
    }

    #[test]
    fn test_caret_editing_and_highlight_navigation() {
        let Some(mut client) = load_test_client() else {
            return;
        };
        let mut sess = DesktopSession::new();
        let _ = type_chars(&mut sess, &mut client, "nihao");

        // → / ← 左右选词（支持跨页）
        let KeyOutcome::UpdateComposition { view: v_r1, .. } =
            sess.handle_key_down(&mut client, VK_RIGHT, None, false, false, false)
        else {
            panic!("右方向键选词失败");
        };
        assert!(v_r1.page_items[1].is_highlighted);

        let KeyOutcome::UpdateComposition { view: v_l1, .. } =
            sess.handle_key_down(&mut client, VK_LEFT, None, false, false, false)
        else {
            panic!("左方向键选词失败");
        };
        assert!(v_l1.page_items[0].is_highlighted);

        // ↓ / ↑ 翻页
        let KeyOutcome::UpdateComposition { view: v_p2, .. } =
            sess.handle_key_down(&mut client, VK_DOWN, None, false, false, false)
        else {
            panic!("下方向键翻页失败");
        };
        assert_eq!(v_p2.page_index, 1);

        let KeyOutcome::UpdateComposition { view: v_p1, .. } =
            sess.handle_key_down(&mut client, VK_UP, None, false, false, false)
        else {
            panic!("上方向键翻页失败");
        };
        assert_eq!(v_p1.page_index, 0);

        // Ctrl+← 左移三格到 "ni|hao" 并查看光标指示
        sess.move_caret(-1);
        sess.move_caret(-1);
        let KeyOutcome::UpdateComposition { view, .. } = sess.move_caret(-1) else {
            panic!("左移光标失败");
        };
        assert!(view.pinyin_header.contains('|'), "编辑态应展示 | 光标指示");

        // Delete 删除 'h'，Backspace 删除 'i'
        sess.handle_key_down(&mut client, VK_DELETE, None, false, false, false);
        sess.handle_key_down(&mut client, VK_BACK, None, false, false, false);
        assert_eq!(sess.composing_raw, "nao");
    }

    #[test]
    fn test_capslock_passthrough_and_temp_english_mode() {
        let Some(mut client) = load_test_client() else {
            return;
        };
        let mut sess = DesktopSession::new();

        // CapsLock 开启时直接透传大写
        assert!(!sess.will_consume_key(b'G' as u16, Some('G'), false, false, true));
        assert_eq!(
            sess.handle_key_down(&mut client, b'G' as u16, Some('G'), false, false, true),
            KeyOutcome::Passthrough
        );

        // 中文态 Shift+G 进入临时英文模式连打 GitHub.com + 空格上屏
        let out = type_chars(&mut sess, &mut client, "GitHub.com");
        let KeyOutcome::UpdateComposition { view, .. } = out else {
            panic!("预期进入临时英文组词态");
        };
        assert_eq!(view.mode_badge.as_deref(), Some("EN"));
        assert_eq!(view.page_items[0].text, "GitHub.com");

        let committed = sess.handle_key_down(&mut client, VK_SPACE, Some(' '), false, false, false);
        assert_eq!(
            committed,
            KeyOutcome::CommitAndClear {
                committed: "GitHub.com".to_string()
            }
        );
    }

    #[test]
    fn test_terminal_default_english_and_shift_toggle() {
        let Some(mut client) = load_test_client() else {
            return;
        };
        let mut sess = DesktopSession::new();

        sess.apply_window_routing(202, ImeRoutingMode::DefaultEnglishSwitchable);
        assert!(sess.is_ascii_mode());

        // Shift 单击可在终端内随时切回中文
        sess.handle_key_down(&mut client, VK_SHIFT, None, true, false, false);
        assert_eq!(
            sess.on_key_up(VK_SHIFT, false),
            KeyOutcome::ToggleAsciiMode {
                ascii_mode: false,
                commit_raw: None
            }
        );
        assert!(!sess.is_ascii_mode());

        // 切到普通或全屏窗口依然允许中文
        sess.apply_window_routing(303, ImeRoutingMode::ChineseComposition);
        assert!(!sess.is_ascii_mode());
        assert!(sess.will_consume_key(b'N' as u16, Some('n'), false, false, false));
    }

    #[test]
    fn test_decimal_and_colon_protection() {
        let Some(mut client) = load_test_client() else {
            return;
        };
        let mut sess = DesktopSession::new();
        let _ = sess.handle_key_down(&mut client, b'3' as u16, Some('3'), false, false, false);
        assert!(!sess.will_consume_key(VK_OEM_PERIOD, Some('.'), false, false, false));

        sess.set_context_before_cursor("你好");
        assert!(sess.will_consume_key(VK_OEM_PERIOD, Some('.'), false, false, false));
        assert_eq!(
            sess.handle_key_down(&mut client, VK_OEM_PERIOD, Some('.'), false, false, false),
            KeyOutcome::CommitAndClear {
                committed: "。".to_string()
            }
        );
    }

    #[test]
    fn test_backspace_reverts_miscommitted_word_and_preserves_punctuation_erase() {
        let Some(mut client) = load_test_client() else {
            return;
        };
        let mut sess = DesktopSession::new();

        // 1. 删完整个刚上屏词（nihao -> 你好，退格 2 次）触发回退
        let _ = type_chars(&mut sess, &mut client, "nihao");
        let _ = sess.handle_key_down(&mut client, VK_SPACE, Some(' '), false, false, false);
        assert_eq!(client.reverts.len(), 0);
        let _ = sess.handle_key_down(&mut client, VK_BACK, None, false, false, false);
        assert_eq!(client.reverts.len(), 0);
        let _ = sess.handle_key_down(&mut client, VK_BACK, None, false, false, false);
        assert_eq!(client.reverts.len(), 1);
        assert_eq!(client.reverts[0].0, "你好");

        // 2. 删掉词本体一半后立即重打（你好 -> 退格 1 次 -> 输入 w）触发回退
        let _ = type_chars(&mut sess, &mut client, "nihao");
        let _ = sess.handle_key_down(&mut client, VK_SPACE, Some(' '), false, false, false);
        let _ = sess.handle_key_down(&mut client, VK_BACK, None, false, false, false);
        assert_eq!(client.reverts.len(), 1);
        let _ = type_chars(&mut sess, &mut client, "w");
        assert_eq!(client.reverts.len(), 2);
        assert_eq!(client.reverts[1].0, "你好");
        let _ = sess.handle_key_down(&mut client, VK_ESCAPE, None, false, false, false);

        // 3. 仅删掉末尾标点（你好？ -> 退格 1 次 -> 重新打字）绝不误回退
        let _ = type_chars(&mut sess, &mut client, "nihao");
        let _ = sess.handle_key_down(&mut client, VK_OEM_2, Some('?'), true, false, false);
        let _ = sess.handle_key_down(&mut client, VK_BACK, None, false, false, false);
        let _ = type_chars(&mut sess, &mut client, "w");
        assert_eq!(client.reverts.len(), 2, "仅删除末尾标点不应误回退词频");
        let _ = sess.handle_key_down(&mut client, VK_ESCAPE, None, false, false, false);

        // 4. 连续上屏两词后连删两词依次回退
        let _ = type_chars(&mut sess, &mut client, "nihao");
        let _ = sess.handle_key_down(&mut client, VK_SPACE, Some(' '), false, false, false);
        let _ = type_chars(&mut sess, &mut client, "shijie");
        let _ = sess.handle_key_down(&mut client, VK_SPACE, Some(' '), false, false, false);
        for _ in 0..4 {
            let _ = sess.handle_key_down(&mut client, VK_BACK, None, false, false, false);
        }
        assert_eq!(client.reverts.len(), 4);
        assert_eq!(client.reverts[2].0, "世界");
        assert_eq!(client.reverts[3].0, "你好");
    }

    #[test]
    fn test_ascii_ghost_assist_zero_rhythm_disruption_and_temp_english_completion() {
        let Some(mut client) = load_test_client() else {
            return;
        };
        if client.engine.lexicon.english_word_count() < 10_000 {
            return;
        }
        let mut sess = DesktopSession::new();
        sess.apply_window_routing(101, ImeRoutingMode::ChineseComposition);
        sess.set_ascii_mode(true);

        // 1. 纯英文态字母/Space/Enter/1..5/方向键 100% 透传不抢键
        for c in "transf".chars() {
            let vk = c.to_ascii_uppercase() as u16;
            assert!(!sess.will_consume_key(vk, Some(c), false, false, false));
            let _ = sess.observe_ascii_passthrough(&mut client, vk, Some(c), false, false);
        }
        assert!(sess.has_ascii_suggestions(), "输入 transf 应展示英文伴随预测");
        assert!(!sess.will_consume_key(VK_SPACE, Some(' '), false, false, false));
        assert!(!sess.will_consume_key(VK_RETURN, Some('\r'), false, false, false));
        assert!(!sess.will_consume_key(b'1' as u16, Some('1'), false, false, false));
        assert!(!sess.will_consume_key(VK_RIGHT, None, false, false, false));

        // 2. 浮窗可见时按 Tab 一键采纳
        assert!(sess.will_consume_key(VK_TAB, Some('\t'), false, false, false));
        let acc = sess.handle_key_down(&mut client, VK_TAB, Some('\t'), false, false, false);
        assert!(matches!(acc, KeyOutcome::ReplaceBeforeCaret { expected_prefix, .. } if expected_prefix == "transf"));
        assert!(!sess.has_ascii_suggestions());

        // 3. 空格分隔后 thank + 空格 -> 弹出 you 下一词预测，且 Space 仍透传
        let _ = sess.observe_ascii_passthrough(&mut client, VK_SPACE, Some(' '), false, false);
        for c in "thank".chars() {
            let vk = c.to_ascii_uppercase() as u16;
            let _ = sess.observe_ascii_passthrough(&mut client, vk, Some(c), false, false);
        }
        let (_, next_opt) = sess.observe_ascii_passthrough(&mut client, VK_SPACE, Some(' '), false, false);
        assert!(matches!(next_opt, Some(KeyOutcome::ShowAssistPopup { ref view }) if view.page_items.first().map(|i| i.text.as_str()) == Some("you")));

        // 4. 终端模式全静默不弹窗、不吃 Tab
        sess.apply_window_routing(202, ImeRoutingMode::DefaultEnglishSwitchable);
        for c in "transf".chars() {
            let vk = c.to_ascii_uppercase() as u16;
            let (_, o) = sess.observe_ascii_passthrough(&mut client, vk, Some(c), false, false);
            assert!(o.is_none());
        }
        assert!(!sess.has_ascii_suggestions());
        assert!(!sess.will_consume_key(VK_TAB, Some('\t'), false, false, false));

        // 5. 中文态 Shift+T 临时英文 Transf：第 1 项锁定原样，第 2 项补全
        sess.apply_window_routing(303, ImeRoutingMode::ChineseComposition);
        sess.set_ascii_mode(false);
        let out = type_chars(&mut sess, &mut client, "Transf");
        let KeyOutcome::UpdateComposition { view, .. } = out else {
            panic!("预期进入临时英文态");
        };
        assert_eq!(view.page_items[0].text, "Transf");
        assert!(view.page_items.len() >= 2, "临时英文 Transf 应附带补全候选");
        let tab_out = sess.handle_key_down(&mut client, VK_TAB, Some('\t'), false, false, false);
        assert!(matches!(tab_out, KeyOutcome::CommitAndClear { committed } if committed.starts_with("Transf") && committed.len() > 6));
    }
}
