//! 无冲突 CRDT 个人自学习词频器（支持离线记忆与双端合并）。

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// 单条可跨端 CRDT 合并的个人词条记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserDictEntry {
    /// 目标上屏文本（如 "本征值" 或自造新词）
    pub word: String,
    /// 全拼空格分隔键（如 "ben zheng zhi"）或原始字母键
    pub pinyin_key: String,
    /// 累计使用次数（LWW / 取各端相加最大值上界策略或累加日志）
    pub count: u32,
    /// 逻辑 Lamport 时间戳（单调递增）
    pub lamport_ts: u64,
    /// 最后一次更新该词条的设备标识
    pub device_id: String,
}

/// 单条可跨端 CRDT 合并的个人上下文共现（Bigram）记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserBigramEntry {
    /// 上文词尾（1~4 字纯中文）
    pub prev_word: String,
    /// 当前上屏词
    pub next_word: String,
    /// 累计共现次数
    pub count: u32,
    /// 逻辑 Lamport 时间戳
    pub lamport_ts: u64,
    /// 最后一次更新该记录的设备标识
    pub device_id: String,
}

const MAX_USER_BIGRAMS: usize = 20_000;

/// 可序列化的用户词库状态快照（用于本地落盘与 CRDT 同步载荷，向后兼容旧版无 bigrams 字段快照）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UserDictSnapshot {
    pub device_id: String,
    pub clock: u64,
    pub entries: Vec<UserDictEntry>,
    #[serde(default)]
    pub bigrams: Vec<UserBigramEntry>,
}

/// 个人动态调频、上下文 Bigram 静默学习与自造词管理器。
#[derive(Debug, Clone)]
pub struct UserDict {
    pub device_id: String,
    pub clock: u64,
    /// key: (word, pinyin_key)
    records: HashMap<(String, String), UserDictEntry>,
    /// key: (prev_word, next_word)
    bigrams: HashMap<(String, String), UserBigramEntry>,
    /// 倒排索引: pinyin_key -> [(word, boost_score)]
    by_pinyin: HashMap<String, Vec<(String, u32)>>,
    /// 首字母简拼倒排索引: abbr -> [(word, full_pinyin_key, boost_score)]
    by_abbr: HashMap<String, Vec<(String, String, u32)>>,
    /// 上下文倒排索引: prev_word -> [(next_word, boost_score)]
    by_prev_bigram: HashMap<String, Vec<(String, f64)>>,
    /// 仅存内存的短期误选回退抑制表（不持久化至 JSON，避免永久封杀常用词）
    recent_reverts: HashMap<String, u32>,
}

const MAX_RECENT_REVERTS: usize = 128;

impl UserDict {
    /// 创建一个绑定当前设备 ID 的空白个人词库。
    pub fn new(device_id: impl Into<String>) -> Self {
        Self {
            device_id: device_id.into(),
            clock: 0,
            records: HashMap::new(),
            bigrams: HashMap::new(),
            by_pinyin: HashMap::new(),
            by_abbr: HashMap::new(),
            by_prev_bigram: HashMap::new(),
            recent_reverts: HashMap::new(),
        }
    }

    /// 从本地 JSON 快照文件恢复（若文件不存在则新建）。
    pub fn load_or_new(path: &Path, device_id: impl Into<String>) -> Self {
        let dev = device_id.into();
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(snap) = serde_json::from_str::<UserDictSnapshot>(&raw) {
                let mut dict = Self::new(if snap.device_id.is_empty() { dev } else { snap.device_id });
                dict.clock = snap.clock;
                for entry in snap.entries {
                    let key = (entry.word.clone(), entry.pinyin_key.clone());
                    dict.records.insert(key, entry);
                }
                for bg in snap.bigrams {
                    let key = (bg.prev_word.clone(), bg.next_word.clone());
                    dict.bigrams.insert(key, bg);
                }
                dict.rebuild_index();
                return dict;
            }
        }
        Self::new(dev)
    }

    /// 持久化个人词库至本地 JSON 文件。
    pub fn save_to_file(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建用户词库目录失败: {e}"))?;
        }
        let json = serde_json::to_string_pretty(&self.export_snapshot())
            .map_err(|e| format!("序列化用户词库失败: {e}"))?;
        fs::write(path, json).map_err(|e| format!("写入用户词库失败: {e}"))
    }

    /// 记录一次成功上屏，自增词频并更新 Lamport 时钟。
    pub fn record_commit(&mut self, word: &str, pinyin_key: &str) {
        self.record_commit_with_context(word, pinyin_key, "");
    }

    /// 记录一次带光标前上文的上屏：同步更新个人词频与个人 Bigram 上下文共现记忆。
    pub fn record_commit_with_context(
        &mut self,
        word: &str,
        pinyin_key: &str,
        context_before_cursor: &str,
    ) {
        let w = word.trim();
        let pk = pinyin_key.trim().to_ascii_lowercase();
        if w.is_empty() || pk.is_empty() {
            return;
        }
        // 正常重新选中该词时，自动解除先前的短期误选抑制
        self.recent_reverts.remove(w);
        self.clock = self.clock.saturating_add(1);
        let ts = self.clock;
        let key = (w.to_string(), pk.clone());
        let dev = self.device_id.clone();

        self.records
            .entry(key)
            .and_modify(|e| {
                e.count = e.count.saturating_add(1);
                e.lamport_ts = ts;
                e.device_id = dev.clone();
            })
            .or_insert_with(|| UserDictEntry {
                word: w.to_string(),
                pinyin_key: pk,
                count: 1,
                lamport_ts: ts,
                device_id: dev.clone(),
            });

        // 隐私与质量护栏：支持纯中文词与干净英文词的个人 Bigram 上下文共现记忆
        if Self::is_clean_cjk_word(w) {
            for prev_tail in Self::extract_context_tails(context_before_cursor) {
                let bg_key = (prev_tail.clone(), w.to_string());
                self.bigrams
                    .entry(bg_key)
                    .and_modify(|e| {
                        e.count = e.count.saturating_add(1);
                        e.lamport_ts = ts;
                        e.device_id = dev.clone();
                    })
                    .or_insert_with(|| UserBigramEntry {
                        prev_word: prev_tail,
                        next_word: w.to_string(),
                        count: 1,
                        lamport_ts: ts,
                        device_id: dev.clone(),
                    });
            }
            if self.bigrams.len() > MAX_USER_BIGRAMS {
                self.evict_old_bigrams();
            }
        } else if crate::english::is_clean_english_word(w) && !Self::has_sensitive_context(context_before_cursor) {
            if let Some(prev_en) = crate::english::extract_last_english_word(context_before_cursor) {
                let bg_key = (prev_en.clone(), w.to_string());
                self.bigrams
                    .entry(bg_key)
                    .and_modify(|e| {
                        e.count = e.count.saturating_add(1);
                        e.lamport_ts = ts;
                        e.device_id = dev.clone();
                    })
                    .or_insert_with(|| UserBigramEntry {
                        prev_word: prev_en,
                        next_word: w.to_string(),
                        count: 1,
                        lamport_ts: ts,
                        device_id: dev.clone(),
                    });
                if self.bigrams.len() > MAX_USER_BIGRAMS {
                    self.evict_old_bigrams();
                }
            }
        }
        self.rebuild_index();
    }

    /// 退格删除刚误选的词条时回退个人词频、个人 Bigram 并施加短期内存降权抑制。
    pub fn revert_commit_with_context(
        &mut self,
        word: &str,
        pinyin_key: &str,
        context_before_cursor: &str,
    ) -> bool {
        let w = word.trim();
        let pk = pinyin_key.trim().to_ascii_lowercase();
        if w.is_empty() {
            return false;
        }

        let mut changed = false;
        if !pk.is_empty() {
            let key = (w.to_string(), pk);
            let remove_entry = if let Some(entry) = self.records.get_mut(&key) {
                self.clock = self.clock.saturating_add(1);
                if entry.count <= 1 {
                    true
                } else {
                    entry.count -= 1;
                    entry.lamport_ts = self.clock;
                    entry.device_id = self.device_id.clone();
                    false
                }
            } else {
                false
            };
            if remove_entry {
                self.records.remove(&key);
                changed = true;
            } else if self.records.contains_key(&key) {
                changed = true;
            }
        }

        if Self::is_clean_cjk_word(w) {
            for prev_tail in Self::extract_context_tails(context_before_cursor) {
                let bg_key = (prev_tail, w.to_string());
                let remove_bg = if let Some(bg) = self.bigrams.get_mut(&bg_key) {
                    if bg.count <= 1 {
                        true
                    } else {
                        bg.count -= 1;
                        bg.lamport_ts = self.clock;
                        bg.device_id = self.device_id.clone();
                        false
                    }
                } else {
                    false
                };
                if remove_bg {
                    self.bigrams.remove(&bg_key);
                    changed = true;
                } else if self.bigrams.contains_key(&bg_key) {
                    changed = true;
                }
            }
        } else if crate::english::is_clean_english_word(w) {
            if let Some(prev_en) = crate::english::extract_last_english_word(context_before_cursor) {
                let bg_key = (prev_en, w.to_string());
                let remove_bg = if let Some(bg) = self.bigrams.get_mut(&bg_key) {
                    if bg.count <= 1 {
                        true
                    } else {
                        bg.count -= 1;
                        bg.lamport_ts = self.clock;
                        bg.device_id = self.device_id.clone();
                        false
                    }
                } else {
                    false
                };
                if remove_bg {
                    self.bigrams.remove(&bg_key);
                    changed = true;
                } else if self.bigrams.contains_key(&bg_key) {
                    changed = true;
                }
            }
        }

        if self.recent_reverts.len() >= MAX_RECENT_REVERTS && !self.recent_reverts.contains_key(w) {
            self.recent_reverts.clear();
        }
        self.recent_reverts
            .entry(w.to_string())
            .and_modify(|cnt| *cnt = cnt.saturating_add(1).min(3))
            .or_insert(1);

        if changed {
            self.rebuild_index();
        }
        changed
    }

    /// 返回针对刚删除误选词的短期内存降权惩罚（单次 `-45,000`，封顶 `-135,000`）。
    #[inline]
    pub fn revert_penalty_for(&self, word: &str) -> f64 {
        self.recent_reverts
            .get(word)
            .map(|cnt| (*cnt as f64) * 45_000.0)
            .unwrap_or(0.0)
    }

    #[inline]
    fn is_clean_cjk_word(s: &str) -> bool {
        let len = s.chars().count();
        (1..=10).contains(&len) && s.chars().all(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
    }

    /// 提取光标前紧贴的 2 字与 3/4 字纯中文词尾（跳过数字/隐私串与标点）。
    fn extract_context_tails(context_before_cursor: &str) -> Vec<String> {
        let trimmed = context_before_cursor.trim_end();
        if trimmed.is_empty() {
            return Vec::new();
        }
        // 若光标前包含连续 >= 6 位数字（疑似手机号/验证码/账号）则跳过记录
        let mut digit_run = 0usize;
        for ch in trimmed.chars().rev().take(24) {
            if ch.is_ascii_digit() {
                digit_run += 1;
                if digit_run >= 6 {
                    return Vec::new();
                }
            } else {
                digit_run = 0;
            }
        }
        let mut tail_rev: Vec<char> = Vec::with_capacity(4);
        for ch in trimmed.chars().rev() {
            if ('\u{4e00}'..='\u{9fff}').contains(&ch) {
                tail_rev.push(ch);
                if tail_rev.len() >= 4 {
                    break;
                }
            } else {
                break;
            }
        }
        tail_rev.reverse();
        let mut out = Vec::new();
        if tail_rev.len() >= 2 {
            out.push(tail_rev[tail_rev.len() - 2..].iter().collect());
        }
        if tail_rev.len() >= 4 {
            out.push(tail_rev.iter().collect());
        } else if tail_rev.len() == 3 {
            out.push(tail_rev.iter().collect());
        }
        out
    }

    fn evict_old_bigrams(&mut self) {
        let mut items: Vec<((String, String), (u32, u64))> = self
            .bigrams
            .iter()
            .map(|(k, v)| (k.clone(), (v.count, v.lamport_ts)))
            .collect();
        items.sort_by(|a, b| a.1.cmp(&b.1));
        let drop_n = items.len().saturating_sub(MAX_USER_BIGRAMS * 9 / 10);
        for (k, _) in items.into_iter().take(drop_n) {
            self.bigrams.remove(&k);
        }
    }

    #[inline]
    fn has_sensitive_context(context_before_cursor: &str) -> bool {
        let lower = context_before_cursor.to_ascii_lowercase();
        if lower.contains('@') || lower.contains("http") || lower.contains("www.") {
            return true;
        }
        let mut digit_run = 0usize;
        for ch in context_before_cursor.chars().rev().take(24) {
            if ch.is_ascii_digit() {
                digit_run += 1;
                if digit_run >= 6 {
                    return true;
                }
            } else {
                digit_run = 0;
            }
        }
        false
    }

    /// 按小写前缀查询用户曾提交过的干净英文词（用于个人专有词/变量名补全）。
    pub fn lookup_english_prefix(&self, prefix_lower: &str, limit: usize) -> Vec<(String, u32)> {
        if prefix_lower.len() < 2 || limit == 0 || self.records.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(String, u32)> = self
            .records
            .values()
            .filter(|e| {
                crate::english::is_clean_english_word(&e.word)
                    && e.word.to_ascii_lowercase().starts_with(prefix_lower)
            })
            .map(|e| (e.word.clone(), Self::calc_boost(e.count)))
            .collect();
        hits.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        hits.truncate(limit);
        hits
    }

    /// 查询指定英文前词（小写）对应的个人 Bigram 下一词预测列表。
    pub fn english_bigram_next_words(&self, prev_lower: &str) -> Vec<(String, f64)> {
        let Some(list) = self.by_prev_bigram.get(prev_lower) else {
            return Vec::new();
        };
        list.iter()
            .filter(|(w, _)| crate::english::is_clean_english_word(w))
            .cloned()
            .collect()
    }

    /// 根据光标前上下文查询当前候选词的个人 Bigram 加分（单次 +18,000，封顶 +75,000）。
    pub fn bigram_boost_for_context(&self, context_before_cursor: &str, next_word: &str) -> f64 {
        if self.bigrams.is_empty() || context_before_cursor.is_empty() {
            return 0.0;
        }
        let mut best = 0.0f64;
        for tail in Self::extract_context_tails(context_before_cursor) {
            if let Some(bg) = self.bigrams.get(&(tail, next_word.to_string())) {
                let s = Self::calc_bigram_boost(bg.count);
                if s > best {
                    best = s;
                }
            }
        }
        best
    }

    /// 空输入时根据个人 Bigram 记忆联想下一词。
    pub fn predict_next_by_bigram(&self, context_before_cursor: &str) -> Vec<(String, f64)> {
        if self.by_prev_bigram.is_empty() || context_before_cursor.is_empty() {
            return Vec::new();
        }
        let mut merged: HashMap<String, f64> = HashMap::new();
        for tail in Self::extract_context_tails(context_before_cursor) {
            let tail_bonus = (tail.chars().count() as f64) * 2_000.0;
            if let Some(list) = self.by_prev_bigram.get(&tail) {
                for (next_w, sc) in list.iter().take(8) {
                    let total = *sc + tail_bonus;
                    merged
                        .entry(next_w.clone())
                        .and_modify(|old| {
                            if total > *old {
                                *old = total;
                            }
                        })
                        .or_insert(total);
                }
            }
        }
        let mut out: Vec<(String, f64)> = merged.into_iter().collect();
        out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.0.cmp(&b.0)));
        out
    }

    /// 查询指定全拼键下用户曾学习过的词条及加分（用于直接升频与自造词插入）。
    pub fn lookup(&self, pinyin_key: &str) -> &[(String, u32)] {
        self.by_pinyin
            .get(pinyin_key)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// 查询指定首字母简拼下用户曾学习过的词条：(词条, 完整拼音键, 加分)。
    pub fn lookup_abbr(&self, abbr: &str) -> &[(String, String, u32)] {
        self.by_abbr
            .get(abbr)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// 查询指定词条与拼音键的动态加分。
    pub fn boost_for(&self, word: &str, pinyin_key: &str) -> u32 {
        let key = (word.to_string(), pinyin_key.to_string());
        self.records
            .get(&key)
            .map(|e| Self::calc_boost(e.count))
            .unwrap_or(0)
    }

    /// 查找以当前光标前缀（如 `"哈基"`）开头的个人自造词续写后缀（如 `"米"`）。
    pub fn find_prefix_continuations(&self, adj_tail: &str) -> Vec<(String, u32)> {
        if adj_tail.is_empty() || self.records.is_empty() {
            return Vec::new();
        }
        let chars: Vec<char> = adj_tail.chars().collect();
        let mut best_by_suffix: HashMap<String, u32> = HashMap::new();
        for start in 0..chars.len() {
            let prefix: String = chars[start..].iter().collect();
            let prefix_len = chars.len() - start;
            for entry in self.records.values() {
                if entry.word.len() > prefix.len() && entry.word.starts_with(&prefix) {
                    let cont = entry.word[prefix.len()..].to_string();
                    if cont.chars().all(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) {
                        let score = Self::calc_boost(entry.count) + (prefix_len as u32) * 10_000;
                        best_by_suffix
                            .entry(cont)
                            .and_modify(|old| {
                                if score > *old {
                                    *old = score;
                                }
                            })
                            .or_insert(score);
                    }
                }
            }
        }
        let mut out: Vec<(String, u32)> = best_by_suffix.into_iter().collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        out
    }

    /// 导出可同步的 CRDT 状态快照。
    pub fn export_snapshot(&self) -> UserDictSnapshot {
        let mut entries: Vec<UserDictEntry> = self.records.values().cloned().collect();
        entries.sort_by(|a, b| a.word.cmp(&b.word).then(a.pinyin_key.cmp(&b.pinyin_key)));
        let mut bigrams: Vec<UserBigramEntry> = self.bigrams.values().cloned().collect();
        bigrams.sort_by(|a, b| a.prev_word.cmp(&b.prev_word).then(a.next_word.cmp(&b.next_word)));
        UserDictSnapshot {
            device_id: self.device_id.clone(),
            clock: self.clock,
            entries,
            bigrams,
        }
    }

    /// 以无冲突 CRDT 规则合并来自另一台设备的快照（满足交换律、结合律与幂等性）。
    pub fn merge_snapshot(&mut self, remote: &UserDictSnapshot) -> usize {
        self.clock = self.clock.max(remote.clock);
        let mut changed = 0usize;

        for r_entry in &remote.entries {
            let key = (r_entry.word.clone(), r_entry.pinyin_key.clone());
            match self.records.get_mut(&key) {
                Some(local) => {
                    // CRDT 状态合并：count 取两者上界（Grow-only Max），元信息遵循最新 (lamport_ts, device_id) LWW
                    let new_count = local.count.max(r_entry.count);
                    let remote_newer = (r_entry.lamport_ts, &r_entry.device_id)
                        > (local.lamport_ts, &local.device_id);
                    if new_count != local.count || remote_newer {
                        local.count = new_count;
                        if remote_newer {
                            local.lamport_ts = r_entry.lamport_ts;
                            local.device_id = r_entry.device_id.clone();
                        }
                        changed += 1;
                    }
                }
                None => {
                    self.records.insert(key, r_entry.clone());
                    changed += 1;
                }
            }
        }

        for r_bg in &remote.bigrams {
            let key = (r_bg.prev_word.clone(), r_bg.next_word.clone());
            match self.bigrams.get_mut(&key) {
                Some(local) => {
                    let new_count = local.count.max(r_bg.count);
                    let remote_newer = (r_bg.lamport_ts, &r_bg.device_id)
                        > (local.lamport_ts, &local.device_id);
                    if new_count != local.count || remote_newer {
                        local.count = new_count;
                        if remote_newer {
                            local.lamport_ts = r_bg.lamport_ts;
                            local.device_id = r_bg.device_id.clone();
                        }
                        changed += 1;
                    }
                }
                None => {
                    self.bigrams.insert(key, r_bg.clone());
                    changed += 1;
                }
            }
        }

        if changed > 0 {
            self.rebuild_index();
        }
        changed
    }

    #[inline]
    fn calc_boost(count: u32) -> u32 {
        // 渐近封顶的用户加分（单次即有显著提升，避免无限膨胀压倒合理语法）
        (count.min(30)) * 2800 + 8000
    }

    #[inline]
    fn calc_bigram_boost(count: u32) -> f64 {
        // 单次共现 +18,000，随频次渐近封顶 +75,000
        (18_000.0 + (count.saturating_sub(1) as f64) * 9_500.0).min(75_000.0)
    }

    fn rebuild_index(&mut self) {
        self.by_pinyin.clear();
        self.by_abbr.clear();
        self.by_prev_bigram.clear();
        for entry in self.records.values() {
            let boost = Self::calc_boost(entry.count);
            self.by_pinyin
                .entry(entry.pinyin_key.clone())
                .or_default()
                .push((entry.word.clone(), boost));

            // 对多音节词条构建首字母简拼索引（例如 "ha ji mi" -> "hjm"）
            let abbr: String = entry
                .pinyin_key
                .split(' ')
                .filter(|s| !s.is_empty())
                .filter_map(|p| p.chars().next())
                .collect();
            let syl_count = entry
                .pinyin_key
                .split(' ')
                .filter(|s| !s.is_empty())
                .count();
            if syl_count >= 2 && abbr.len() >= 2 {
                self.by_abbr
                    .entry(abbr)
                    .or_default()
                    .push((entry.word.clone(), entry.pinyin_key.clone(), boost));
            }
        }
        for bg in self.bigrams.values() {
            self.by_prev_bigram
                .entry(bg.prev_word.clone())
                .or_default()
                .push((bg.next_word.clone(), Self::calc_bigram_boost(bg.count)));
        }
        for list in self.by_pinyin.values_mut() {
            list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        }
        for list in self.by_abbr.values_mut() {
            list.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        }
        for list in self.by_prev_bigram.values_mut() {
            list.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.0.cmp(&b.0)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_crdt_merge_idempotent_and_commutative() {
        let mut win = UserDict::new("win-desktop");
        win.record_commit("本征值", "ben zheng zhi");
        win.record_commit("算符", "suan fu");

        let mut android = UserDict::new("android-mobile");
        android.record_commit("绝绝子", "jue jue zi");
        android.record_commit("算符", "suan fu");
        android.record_commit("算符", "suan fu");

        let snap_a = android.export_snapshot();
        let changed = win.merge_snapshot(&snap_a);
        assert!(changed >= 2);
        // 幂等校验：重复合并同一快照应不再产生变更
        assert_eq!(win.merge_snapshot(&snap_a), 0);
        assert!(win.boost_for("绝绝子", "jue jue zi") > 0);
        assert_eq!(win.records.get(&("算符".into(), "suan fu".into())).unwrap().count, 2);
    }

    #[test]
    fn test_revert_commit_and_temporary_suppression() {
        let mut dict = UserDict::new("win-revert-test");
        dict.record_commit_with_context("不过纯", "bu guo chun", "有时候还是");
        dict.record_commit_with_context("试词", "shi ci", "我再");
        dict.record_commit_with_context("试词", "shi ci", "我再");

        assert!(dict.boost_for("不过纯", "bu guo chun") > 0);
        assert!(dict.bigram_boost_for_context("有时候还是", "不过纯") > 0.0);

        // 单次误选词回退后彻底删除词条与 Bigram，并挂载短期降权惩罚
        assert!(dict.revert_commit_with_context("不过纯", "bu guo chun", "有时候还是"));
        assert_eq!(dict.boost_for("不过纯", "bu guo chun"), 0);
        assert_eq!(dict.bigram_boost_for_context("有时候还是", "不过纯"), 0.0);
        assert_eq!(dict.revert_penalty_for("不过纯"), 45_000.0);

        // 多次词回退后 count 减 1（从 2 降为 1）
        assert!(dict.revert_commit_with_context("试词", "shi ci", "我再"));
        assert_eq!(dict.records.get(&("试词".into(), "shi ci".into())).unwrap().count, 1);
        assert_eq!(dict.bigrams.get(&("我再".into(), "试词".into())).unwrap().count, 1);

        // 重新选中后自动解除短期降权抑制
        dict.record_commit_with_context("不过纯", "bu guo chun", "有时候还是");
        assert_eq!(dict.revert_penalty_for("不过纯"), 0.0);
    }
}
