//! PureBoard 零拷贝二进制词典加载与 Bigram 束搜索解码引擎。

use crate::pinyin::{
    format_segmented_pinyin, has_partial_token, segment_pinyin, syllables_with_prefix, PinyinToken,
};
use crate::spell_correct::segment_typo_paths;
use crate::user_dict::UserDict;
use memmap2::Mmap;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::Path;

const PBDC_MAGIC: &[u8; 8] = b"PBDC0001";
const HEADER_SIZE: usize = 96;
const WORD_ENTRY_SIZE: usize = 12;
const KEY_ENTRY_SIZE: usize = 12;
const BIGRAM_ENTRY_SIZE: usize = 12;

pub const FLAG_CHINESE: u8 = 1 << 0;
pub const FLAG_ENGLISH: u8 = 1 << 1;

#[inline]
fn read_u16(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

#[inline]
fn read_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn read_u64(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}

/// 解析后的词条元数据。
#[derive(Debug, Clone)]
pub struct WordMeta<'a> {
    pub word_id: u32,
    pub text: &'a str,
    pub flags: u8,
    pub syllable_len: u8,
    pub base_freq: u16,
}

/// 解码后产出的一条候选结果。
#[derive(Debug, Clone)]
pub struct DecodedCandidate {
    pub text: String,
    pub pinyin_key: String,
    pub base_score: f64,
    pub last_word_id: Option<u32>,
    pub is_english: bool,
    pub consumed_chars: usize,
    pub syllable_count: usize,
    pub is_exact_whole_word: bool,
    pub step_count: usize,
}

/// 词库多路径解码完整输出包（含整串解码、前缀词/首音节单字列表与切分提示）。
#[derive(Debug, Clone)]
pub struct DecodeBundle {
    pub full_candidates: Vec<DecodedCandidate>,
    pub prefix_and_single_candidates: Vec<DecodedCandidate>,
    pub segmented_pinyin: String,
    pub first_syllable: String,
    pub is_multi_syllable: bool,
}

/// 基于 `memmap2` 的零拷贝二进制词典读取器。
pub struct BinaryLexicon {
    mmap: Mmap,
    word_count: usize,
    full_key_count: usize,
    abbr_key_count: usize,
    bigram_count: usize,
    off_word: usize,
    off_full: usize,
    off_abbr: usize,
    off_post: usize,
    off_bi: usize,
    off_pool: usize,
    /// 快速中文词 -> word_id 反查表（用于识别上文末尾词以触发 Bigram）
    word_id_index: HashMap<String, u32>,
    /// 常见英文词汇（小写键 -> (原词, base_freq, word_id)）
    english_words: HashMap<String, (String, u16, u32)>,
    /// 按小写键字典序排序的英文词表（供 O(log N) 二分前缀补全）
    english_sorted: Vec<(String, String, u16)>,
}

impl BinaryLexicon {
    /// 内存映射加载 `pureboard.pbdc`。
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("打开词库文件失败 ({}): {e}", path.display()))?;
        // 安全说明：文件为构建生成的只读二进制资产，在进程生命周期内不被截断
        let mmap = unsafe { Mmap::map(&file) }
            .map_err(|e| format!("memmap 映射词库失败: {e}"))?;

        if mmap.len() < HEADER_SIZE {
            return Err("词库文件过小，Header 损坏".to_string());
        }
        if &mmap[0..8] != PBDC_MAGIC {
            return Err("词库 Magic 不匹配，非 PBDC0001 格式".to_string());
        }

        let version = read_u32(&mmap, 8);
        if version != 1 {
            return Err(format!("不支持的词库版本: {version}"));
        }

        let word_count = read_u32(&mmap, 16) as usize;
        let full_key_count = read_u32(&mmap, 20) as usize;
        let abbr_key_count = read_u32(&mmap, 24) as usize;
        let bigram_count = read_u32(&mmap, 28) as usize;

        let off_word = read_u64(&mmap, 32) as usize;
        let off_full = read_u64(&mmap, 40) as usize;
        let off_abbr = read_u64(&mmap, 48) as usize;
        let off_post = read_u64(&mmap, 56) as usize;
        let off_bi = read_u64(&mmap, 64) as usize;
        let off_pool = read_u64(&mmap, 72) as usize;

        // 边界完整性校验
        if off_word + word_count * WORD_ENTRY_SIZE > mmap.len()
            || off_full + full_key_count * KEY_ENTRY_SIZE > mmap.len()
            || off_abbr + abbr_key_count * KEY_ENTRY_SIZE > mmap.len()
            || off_bi + bigram_count * BIGRAM_ENTRY_SIZE > mmap.len()
            || off_pool > mmap.len()
        {
            return Err("词库段偏移越界".to_string());
        }

        let mut lex = Self {
            mmap,
            word_count,
            full_key_count,
            abbr_key_count,
            bigram_count,
            off_word,
            off_full,
            off_abbr,
            off_post,
            off_bi,
            off_pool,
            word_id_index: HashMap::with_capacity(word_count / 2),
            english_words: HashMap::with_capacity(256),
            english_sorted: Vec::new(),
        };
        lex.build_fast_lookup();
        Ok(lex)
    }

    /// 获取已加载总词条数。
    pub fn word_count(&self) -> usize {
        self.word_count
    }

    /// 获取 Bigram 条目数。
    pub fn bigram_count(&self) -> usize {
        self.bigram_count
    }

    fn build_fast_lookup(&mut self) {
        let mut eng = HashMap::new();
        let mut wid_map = HashMap::with_capacity(self.word_count);
        for wid in 0..self.word_count as u32 {
            if let Some(meta) = self.word_meta(wid) {
                if (meta.flags & FLAG_ENGLISH) != 0 {
                    let lower = meta.text.to_ascii_lowercase();
                    eng.entry(lower)
                        .and_modify(|old: &mut (String, u16, u32)| {
                            if meta.base_freq > old.1 {
                                *old = (meta.text.to_string(), meta.base_freq, wid);
                            }
                        })
                        .or_insert_with(|| (meta.text.to_string(), meta.base_freq, wid));
                } else {
                    wid_map.insert(meta.text.to_string(), wid);
                }
            }
        }
        let mut eng_sorted: Vec<(String, String, u16)> = eng
            .iter()
            .map(|(k, (canon, freq, _))| (k.clone(), canon.clone(), *freq))
            .collect();
        eng_sorted.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        self.english_words = eng;
        self.english_sorted = eng_sorted;
        self.word_id_index = wid_map;
    }

    /// 获取已加载英文词条数。
    pub fn english_word_count(&self) -> usize {
        self.english_sorted.len()
    }

    /// O(1) 读取任意 `word_id` 的零拷贝元数据。
    #[inline]
    pub fn word_meta(&self, word_id: u32) -> Option<WordMeta<'_>> {
        let idx = word_id as usize;
        if idx >= self.word_count {
            return None;
        }
        let base = self.off_word + idx * WORD_ENTRY_SIZE;
        let s_off = read_u32(&self.mmap, base) as usize;
        let s_len = read_u16(&self.mmap, base + 4) as usize;
        let flags = self.mmap[base + 6];
        let syllable_len = self.mmap[base + 7];
        let base_freq = read_u16(&self.mmap, base + 8);

        let abs_start = self.off_pool + s_off;
        let abs_end = abs_start + s_len;
        if abs_end > self.mmap.len() {
            return None;
        }
        let text = std::str::from_utf8(&self.mmap[abs_start..abs_end]).ok()?;
        Some(WordMeta {
            word_id,
            text,
            flags,
            syllable_len,
            base_freq,
        })
    }

    #[inline]
    fn key_slice(&self, table_off: usize, idx: usize) -> Option<(&str, u16, u32)> {
        let base = table_off + idx * KEY_ENTRY_SIZE;
        let k_off = read_u32(&self.mmap, base) as usize;
        let k_len = read_u16(&self.mmap, base + 4) as usize;
        let post_count = read_u16(&self.mmap, base + 6);
        let post_start = read_u32(&self.mmap, base + 8);
        let abs_start = self.off_pool + k_off;
        let abs_end = abs_start + k_len;
        if abs_end > self.mmap.len() {
            return None;
        }
        let key = std::str::from_utf8(&self.mmap[abs_start..abs_end]).ok()?;
        Some((key, post_count, post_start))
    }

    fn binary_search_key_table(&self, table_off: usize, count: usize, query: &str) -> &[u8] {
        let mut lo = 0usize;
        let mut hi = count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if let Some((k, post_count, post_start)) = self.key_slice(table_off, mid) {
                match k.as_bytes().cmp(query.as_bytes()) {
                    std::cmp::Ordering::Less => lo = mid + 1,
                    std::cmp::Ordering::Greater => hi = mid,
                    std::cmp::Ordering::Equal => {
                        let start_byte = self.off_post + (post_start as usize) * 4;
                        let end_byte = start_byte + (post_count as usize) * 4;
                        if end_byte <= self.mmap.len() {
                            return &self.mmap[start_byte..end_byte];
                        }
                        return &[];
                    }
                }
            } else {
                return &[];
            }
        }
        &[]
    }

    /// 在有序 `full_key_table` 中查找第一个 >= prefix 的位置（用于全拼+尾字首字母前缀匹配）。
    fn lower_bound_full_key(&self, prefix: &str) -> usize {
        let mut lo = 0usize;
        let mut hi = self.full_key_count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if let Some((k, _, _)) = self.key_slice(self.off_full, mid) {
                if k.as_bytes() < prefix.as_bytes() {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            } else {
                break;
            }
        }
        lo
    }

    /// 查找完整全拼键对应的候选 word_id 列表。
    pub fn lookup_full_ids(&self, pinyin_key: &str) -> Vec<u32> {
        let bytes = self.binary_search_key_table(self.off_full, self.full_key_count, pinyin_key);
        let count = bytes.len() / 4;
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            out.push(read_u32(bytes, i * 4));
        }
        out
    }

    /// 查找首字母简拼键对应的候选 word_id 列表。
    pub fn lookup_abbr_ids(&self, abbr: &str) -> Vec<u32> {
        let bytes = self.binary_search_key_table(self.off_abbr, self.abbr_key_count, abbr);
        let count = bytes.len() / 4;
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            out.push(read_u32(bytes, i * 4));
        }
        out
    }

    /// 按声母或半截前缀直接检索合法音节对应的单字，规避多音节词 key 对有序表扫描的遮挡。
    fn lookup_single_prefix_chars(&self, prefix: &str, max_hits: usize) -> Vec<(u32, String, String, u16)> {
        let mut collected: Vec<(u32, String, String, u16)> = Vec::new();
        let mut seen_wid: HashSet<u32> = HashSet::new();
        for syl in syllables_with_prefix(prefix) {
            for &wid in self.lookup_full_ids(syl).iter().take(12) {
                if !seen_wid.insert(wid) {
                    continue;
                }
                if let Some(meta) = self.word_meta(wid) {
                    if (meta.flags & FLAG_CHINESE) != 0 && meta.text.chars().count() == 1 {
                        collected.push((wid, meta.text.to_string(), syl.to_string(), meta.base_freq));
                    }
                }
            }
        }
        collected.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| a.1.cmp(&b.1)));
        collected.truncate(max_hits);
        collected
    }

    /// 针对混拼切片（如 `["suan", "f"]`），从有序全拼索引二分出满足全拼+末音节前缀的词条。
    fn lookup_mixed_prefix_ids(&self, tokens: &[PinyinToken], max_hits: usize) -> Vec<(u32, String)> {
        if tokens.is_empty() {
            return Vec::new();
        }
        if tokens.len() == 1 && !tokens[0].is_full_syllable {
            return self
                .lookup_single_prefix_chars(&tokens[0].text, max_hits)
                .into_iter()
                .map(|(wid, _, key, _)| (wid, key))
                .collect();
        }
        let mut prefix_buf = String::new();
        for (i, t) in tokens.iter().enumerate() {
            if i > 0 {
                prefix_buf.push(' ');
            }
            prefix_buf.push_str(&t.text);
        }

        let mut idx = self.lower_bound_full_key(&prefix_buf);
        let mut collected: Vec<(u32, u16, String)> = Vec::new();
        let mut scanned = 0usize;

        while idx < self.full_key_count && scanned < 64 {
            let Some((k, post_count, post_start)) = self.key_slice(self.off_full, idx) else {
                break;
            };
            if !k.starts_with(&prefix_buf) {
                break;
            }
            let parts: Vec<&str> = k.split(' ').collect();
            if parts.len() == tokens.len()
                && parts
                    .iter()
                    .zip(tokens.iter())
                    .all(|(p, tok)| {
                        if tok.is_full_syllable {
                            *p == tok.text
                        } else {
                            p.starts_with(&tok.text)
                        }
                    })
            {
                let start_byte = self.off_post + (post_start as usize) * 4;
                for i in 0..(post_count as usize).min(4) {
                    let wid = read_u32(&self.mmap, start_byte + i * 4);
                    if let Some(meta) = self.word_meta(wid) {
                        collected.push((wid, meta.base_freq, k.to_string()));
                    }
                }
            }
            idx += 1;
            scanned += 1;
        }

        collected.sort_by(|a, b| b.1.cmp(&a.1));
        collected
            .into_iter()
            .take(max_hits)
            .map(|(wid, _, key)| (wid, key))
            .collect()
    }

    /// 二分查找 Bigram 搭配加分。
    #[inline]
    pub fn lookup_bigram(&self, prev_id: u32, next_id: u32) -> u16 {
        let target = ((prev_id as u64) << 32) | (next_id as u64);
        let mut lo = 0usize;
        let mut hi = self.bigram_count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let base = self.off_bi + mid * BIGRAM_ENTRY_SIZE;
            let p = read_u32(&self.mmap, base) as u64;
            let n = read_u32(&self.mmap, base + 4) as u64;
            let key = (p << 32) | n;
            match key.cmp(&target) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return read_u16(&self.mmap, base + 8),
            }
        }
        0
    }

    /// 扫描 Bigram 有序表中所有以 `prev_id` 开头的后续搭配条目。
    fn scan_bigrams_from(&self, prev_id: u32) -> Vec<(u32, u16)> {
        if self.bigram_count == 0 {
            return Vec::new();
        }
        let mut lo = 0usize;
        let mut hi = self.bigram_count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let base = self.off_bi + mid * BIGRAM_ENTRY_SIZE;
            let p = read_u32(&self.mmap, base);
            if p < prev_id {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let mut out = Vec::new();
        let mut idx = lo;
        while idx < self.bigram_count && out.len() < 96 {
            let base = self.off_bi + idx * BIGRAM_ENTRY_SIZE;
            let p = read_u32(&self.mmap, base);
            if p != prev_id {
                break;
            }
            let next_id = read_u32(&self.mmap, base + 4);
            let bonus = read_u16(&self.mmap, base + 8);
            out.push((next_id, bonus));
            idx += 1;
        }
        out
    }

    #[inline]
    fn is_cjk_char(ch: char) -> bool {
        ('\u{4e00}'..='\u{9fff}').contains(&ch)
    }

    /// 提取光标前多粒度上下文信号：`(最长前驱词ID, 末尾单字ID, 紧贴光标连续汉字尾串[最多3字])`。
    pub fn extract_context_signals(&self, context_before_cursor: &str) -> (Option<u32>, Option<u32>, String) {
        // 1. 紧贴光标连续汉字尾串（绝不跨越任何标点与空格）
        let mut raw_tail_chars: Vec<char> = Vec::with_capacity(3);
        for ch in context_before_cursor.chars().rev() {
            if Self::is_cjk_char(ch) {
                raw_tail_chars.push(ch);
                if raw_tail_chars.len() >= 3 {
                    break;
                }
            } else {
                break;
            }
        }
        raw_tail_chars.reverse();
        let adj_cn_tail: String = raw_tail_chars.into_iter().collect();

        // 2. 跳过空格与常见句内标点后提取最长词 ID 及末尾单字 ID（若紧贴句终标点 。？！ 则视为断句不联想）
        let trimmed_inline = context_before_cursor.trim_end_matches(|ch: char| {
            ch.is_whitespace() || matches!(ch, ',' | '，' | '、' | ';' | '；' | ':' | '：' | '“' | '”' | '‘' | '’' | '"' | '\'')
        });
        if trimmed_inline.is_empty() {
            return (None, None, adj_cn_tail);
        }
        let chars: Vec<char> = trimmed_inline.chars().collect();
        let len = chars.len();
        let mut ctx_long_wid = None;
        for span in (1..=5.min(len)).rev() {
            let tail: String = chars[len - span..].iter().collect();
            if let Some(&wid) = self.word_id_index.get(&tail) {
                ctx_long_wid = Some(wid);
                break;
            }
        }
        let last_ch_str = chars[len - 1].to_string();
        let ctx_char_wid = self.word_id_index.get(&last_ch_str).copied();
        (ctx_long_wid, ctx_char_wid, adj_cn_tail)
    }

    /// 跨光标拼接成词加分：若光标前 `"不好"` + 候选 `"意思"` 拼成 `"不好意思"` 在词库中高频存在，给予强烈加分。
    #[inline]
    pub fn compound_tail_bonus(&self, adj_cn_tail: &str, cand_word: &str) -> f64 {
        if adj_cn_tail.is_empty() {
            return 0.0;
        }
        let cand_len = cand_word.chars().count();
        if cand_len == 0 || cand_len > 3 {
            return 0.0;
        }
        let tail_chars: Vec<char> = adj_cn_tail.chars().collect();
        let mut best = 0.0f64;
        for take in 1..=tail_chars.len() {
            let mut joined = String::with_capacity(take * 3 + cand_word.len());
            for &c in &tail_chars[tail_chars.len() - take..] {
                joined.push(c);
            }
            joined.push_str(cand_word);
            if let Some(&wid) = self.word_id_index.get(&joined) {
                if let Some(meta) = self.word_meta(wid) {
                    if (meta.flags & FLAG_CHINESE) != 0 && meta.base_freq >= 34_000 {
                        let bonus = 85_000.0 + (meta.base_freq as f64) * 0.95;
                        if bonus > best {
                            best = bonus;
                        }
                    }
                }
            }
        }
        best
    }

    #[inline]
    fn best_bigram_bonus(&self, prev_long: Option<u32>, prev_char: Option<u32>, next_id: Option<u32>) -> f64 {
        let Some(nw) = next_id else {
            return 0.0;
        };
        let b_long = match prev_long {
            Some(pw) => (self.lookup_bigram(pw, nw) as f64) * 4.2,
            None => 0.0,
        };
        let b_char = match prev_char {
            Some(pc) if prev_char != prev_long => (self.lookup_bigram(pc, nw) as f64) * 3.2,
            Some(pc) if prev_long.is_none() => (self.lookup_bigram(pc, nw) as f64) * 3.2,
            _ => 0.0,
        };
        b_long.max(b_char)
    }

    /// 根据光标前文本末尾提取最近匹配词条 ID（兼容外部直接调用）。
    pub fn extract_tail_word_id(&self, context_before_cursor: &str) -> Option<u32> {
        self.extract_context_signals(context_before_cursor).0
    }

    /// 空输入（刚选词上屏或点击已有文字输入框）时的下一词上下文智能联想预测。
    pub fn predict_next_words(
        &self,
        context_before_cursor: &str,
        user_dict: &UserDict,
        limit: usize,
    ) -> Vec<DecodedCandidate> {
        if limit == 0 {
            return Vec::new();
        }
        let trimmed = context_before_cursor.trim_end();
        let Some(last_ch) = trimmed.chars().next_back() else {
            return Vec::new();
        };
        // 若光标前不是中文汉字（例如句号、问号、英文等），静默不弹出无关联想
        if !Self::is_cjk_char(last_ch) {
            return Vec::new();
        }

        let (ctx_long_wid, ctx_char_wid, adj_cn_tail) = self.extract_context_signals(trimmed);
        let mut merged: HashMap<String, f64> = HashMap::new();

        // 1. 优先查用户个人自造词续写（例如光标前为 "哈基" -> 推荐 "米"）
        for (cont, score) in user_dict.find_prefix_continuations(&adj_cn_tail) {
            let s = 220_000.0 + (score as f64);
            merged
                .entry(cont)
                .and_modify(|old| {
                    if s > *old {
                        *old = s;
                    }
                })
                .or_insert(s);
        }

        // 1.5 叠加个人 Bigram 实时静默联想
        for (next_w, u_score) in user_dict.predict_next_by_bigram(trimmed) {
            let s = 180_000.0 + u_score;
            merged
                .entry(next_w)
                .and_modify(|old| {
                    if s > *old {
                        *old = s;
                    }
                })
                .or_insert(s);
        }

        // 2. 基于最长前驱词（2..5字）查 Bigram 后继词
        if let Some(wl) = ctx_long_wid {
            for (next_id, bonus) in self.scan_bigrams_from(wl) {
                if let Some(meta) = self.word_meta(next_id) {
                    if (meta.flags & FLAG_CHINESE) != 0 {
                        let s = (bonus as f64) * 5.0 + (meta.base_freq as f64) * 0.25;
                        merged
                            .entry(meta.text.to_string())
                            .and_modify(|old| {
                                if s > *old {
                                    *old = s;
                                }
                            })
                            .or_insert(s);
                    }
                }
            }
        }

        // 3. 基于末尾单字补充 Bigram 后继词（如 "这" -> "个/样/是/么/里"）
        if let Some(wc) = ctx_char_wid {
            if Some(wc) != ctx_long_wid {
                for (next_id, bonus) in self.scan_bigrams_from(wc) {
                    if let Some(meta) = self.word_meta(next_id) {
                        if (meta.flags & FLAG_CHINESE) != 0 {
                            let s = (bonus as f64) * 3.4 + (meta.base_freq as f64) * 0.2;
                            merged
                                .entry(meta.text.to_string())
                                .and_modify(|old| {
                                    if s > *old {
                                        *old = s;
                                    }
                                })
                                .or_insert(s);
                        }
                    }
                }
            }
        }

        let mut list: Vec<DecodedCandidate> = merged
            .into_iter()
            .map(|(text, base_score)| DecodedCandidate {
                last_word_id: self.word_id_of(&text),
                text,
                pinyin_key: String::new(),
                base_score,
                is_english: false,
                consumed_chars: 0,
                syllable_count: 0,
                is_exact_whole_word: false,
                step_count: 1,
            })
            .collect();
        list.sort_by(|a, b| {
            b.base_score
                .partial_cmp(&a.base_score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.text.cmp(&b.text))
        });
        list.truncate(limit);
        list
    }

    /// 根据汉字文本查找内部 `word_id`。
    pub fn word_id_of(&self, word: &str) -> Option<u32> {
        self.word_id_index.get(word).copied()
    }

    /// 查询英文混输精确/前缀候选。
    pub fn lookup_english_candidates(
        &self,
        raw_alpha: &str,
        limit: usize,
        total_chars: usize,
    ) -> Vec<DecodedCandidate> {
        let lower = raw_alpha.to_ascii_lowercase();
        if lower.len() < 2 {
            return Vec::new();
        }
        let has_upper = raw_alpha.chars().any(|c| c.is_ascii_uppercase());
        let mut hits: Vec<(String, f64)> = Vec::new();

        if let Some((canonical, freq, _)) = self.english_words.get(&lower) {
            let display = if has_upper {
                raw_alpha.to_string()
            } else {
                canonical.clone()
            };
            // 若用户主动输入大写字母（如 GitHub / API），将英文词权重显著提升至极前排
            let boost = if has_upper { 350_000.0 } else { 42_000.0 + *freq as f64 };
            hits.push((display, boost));
        } else if has_upper {
            // 用户主动敲出大小写英文词（即使不在内置英文表）直接保底透传
            hits.push((raw_alpha.to_string(), 320_000.0));
        } else if lower.len() >= 3 {
            // 基于有序英文索引 O(log N) 二分扫描前缀联想（替代 O(N) 全表遍历）
            let start = self
                .english_sorted
                .partition_point(|(k, _, _)| k.as_str() < lower.as_str());
            let mut prefix_matches: Vec<(&str, u16)> = Vec::new();
            for (k, canon, freq) in self.english_sorted[start..].iter().take(192) {
                if !k.starts_with(&lower) {
                    break;
                }
                prefix_matches.push((canon.as_str(), *freq));
            }
            prefix_matches.sort_by(|a, b| b.1.cmp(&a.1));
            for (canon, freq) in prefix_matches.into_iter().take(limit) {
                hits.push((canon.to_string(), 28_000.0 + freq as f64));
            }
        }

        // 若用户输入全小写英文字母但完全不是合法拼音（如 "vscode"），提高原词兜底分
        hits.into_iter()
            .take(limit)
            .map(|(text, base_score)| DecodedCandidate {
                text,
                pinyin_key: lower.clone(),
                base_score,
                last_word_id: None,
                is_english: true,
                consumed_chars: total_chars,
                syllable_count: 0,
                is_exact_whole_word: true,
                step_count: 1,
            })
            .collect()
    }

    /// 面向纯英文态伴随预测与临时英文补全的高速引擎（< 0.5 ms）：
    /// - 空前缀：基于光标前最后一个英文词返回 Bigram 下一词预测（个人记忆 + 静态高频搭配）；
    /// - 非空前缀：O(log N) 二分前缀补全 + 个人专有词 + 1 步 Damerau-Levenshtein 拼写纠错。
    pub fn predict_english(
        &self,
        raw_prefix: &str,
        context_before_cursor: &str,
        user_dict: &UserDict,
        limit: usize,
    ) -> Vec<DecodedCandidate> {
        if limit == 0 {
            return Vec::new();
        }
        let prev_lower = crate::english::extract_last_english_word(context_before_cursor);
        let trimmed = raw_prefix.trim();

        // 1. 空前缀：空格后下一词预测
        if trimmed.is_empty() {
            let Some(ref prev) = prev_lower else {
                return Vec::new();
            };
            let mut merged: HashMap<String, (String, f64)> = HashMap::new();
            for (word, u_score) in user_dict.english_bigram_next_words(prev) {
                let lower = word.to_ascii_lowercase();
                let sc = 120_000.0 + u_score - user_dict.revert_penalty_for(&word);
                merged
                    .entry(lower)
                    .and_modify(|old| {
                        if sc > old.1 {
                            *old = (word.clone(), sc);
                        }
                    })
                    .or_insert((word, sc));
            }
            for &(next_word, bonus) in crate::english::static_english_next_words(prev) {
                let lower = next_word.to_ascii_lowercase();
                let sc = 60_000.0 + bonus - user_dict.revert_penalty_for(next_word);
                merged
                    .entry(lower)
                    .and_modify(|old| {
                        if sc > old.1 {
                            *old = (next_word.to_string(), sc);
                        }
                    })
                    .or_insert((next_word.to_string(), sc));
            }
            let mut out: Vec<DecodedCandidate> = merged
                .into_iter()
                .map(|(lower, (display, score))| DecodedCandidate {
                    text: display,
                    pinyin_key: lower,
                    base_score: score,
                    last_word_id: None,
                    is_english: true,
                    consumed_chars: 0,
                    syllable_count: 0,
                    is_exact_whole_word: true,
                    step_count: 1,
                })
                .collect();
            out.sort_by(|a, b| {
                b.base_score
                    .partial_cmp(&a.base_score)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.text.cmp(&b.text))
            });
            out.truncate(limit);
            return out;
        }

        if trimmed.len() < 2
            || !trimmed
                .bytes()
                .all(|b| b.is_ascii_alphabetic() || b == b'\'' || b == b'-')
        {
            return Vec::new();
        }
        let lower = trimmed.to_ascii_lowercase();
        let total_chars = trimmed.chars().count();
        let mut merged: HashMap<String, (String, f64)> = HashMap::new();

        let upsert = |map: &mut HashMap<String, (String, f64)>,
                      key_lower: &str,
                      display: String,
                      score: f64| {
            map.entry(key_lower.to_string())
                .and_modify(|old| {
                    if score > old.1 {
                        *old = (display.clone(), score);
                    }
                })
                .or_insert((display, score));
        };

        // 2. O(log N) 二分前缀扫描（最多 512 项）
        let start = self
            .english_sorted
            .partition_point(|(k, _, _)| k.as_str() < lower.as_str());
        let mut exact_hit = false;
        let mut strong_prefix_cnt = 0usize;
        for (k, canon, freq) in self.english_sorted[start..].iter().take(512) {
            if !k.starts_with(&lower) {
                break;
            }
            if k == &lower {
                exact_hit = true;
            }
            if *freq >= 36_000 {
                strong_prefix_cnt += 1;
            }
            let display = crate::english::apply_case_style(trimmed, canon);
            let bg_bonus = prev_lower
                .as_deref()
                .map(|p| crate::english::static_english_bigram_bonus(p, k))
                .unwrap_or(0.0);
            let u_boost = user_dict.boost_for(&display, k) as f64
                + user_dict.boost_for(canon, k) as f64 * 0.5;
            let len_bonus = if k.len() == lower.len() {
                2_500.0
            } else {
                -((k.len() - lower.len()).min(12) as f64) * 320.0
            };
            let revert_pen = user_dict.revert_penalty_for(&display);
            let score = (*freq as f64) + bg_bonus + u_boost + len_bonus - revert_pen;
            upsert(&mut merged, k, display, score);
        }

        // 3. 个人英文专有词/变量名补充
        for (u_word, u_boost) in user_dict.lookup_english_prefix(&lower, 12) {
            let u_lower = u_word.to_ascii_lowercase();
            let display = crate::english::apply_case_style(trimmed, &u_word);
            let revert_pen = user_dict.revert_penalty_for(&display);
            let score = 56_000.0 + (u_boost as f64) - revert_pen;
            upsert(&mut merged, &u_lower, display, score);
        }

        // 4. 1 步 Damerau-Levenshtein 拼写纠错（未精确命中或高质量前缀不足时触发）
        if lower.len() >= 3 && (!exact_hit || strong_prefix_cnt < 3) {
            let b = lower.as_bytes();
            let n = b.len();
            let mut probe = |cand_bytes: &[u8], penalty: f64| {
                if let Ok(cand_str) = std::str::from_utf8(cand_bytes) {
                    if cand_str == lower {
                        return;
                    }
                    if let Some((canon, freq, _)) = self.english_words.get(cand_str) {
                        if *freq >= 36_000 {
                            let display = crate::english::apply_case_style(trimmed, canon);
                            let bg_bonus = prev_lower
                                .as_deref()
                                .map(|p| crate::english::static_english_bigram_bonus(p, cand_str))
                                .unwrap_or(0.0);
                            let revert_pen = user_dict.revert_penalty_for(&display);
                            let score = (*freq as f64) + bg_bonus - penalty - revert_pen;
                            upsert(&mut merged, cand_str, display, score);
                        }
                    }
                }
            };

            // (a) 相邻双字母换位（如 teh -> the, recieve -> receive, transfromer -> transformer）
            for i in 0..(n - 1) {
                if b[i] != b[i + 1] {
                    let mut tmp = b.to_vec();
                    tmp.swap(i, i + 1);
                    probe(&tmp, 1_800.0);
                }
            }
            // (b) 多按 1 个字母删除
            if n >= 4 {
                for i in 0..n {
                    let mut tmp = Vec::with_capacity(n - 1);
                    tmp.extend_from_slice(&b[..i]);
                    tmp.extend_from_slice(&b[i + 1..]);
                    probe(&tmp, 3_200.0);
                }
            }
            // (c) QWERTY 物理邻键替换
            for i in 0..n {
                for &nb in crate::english::qwerty_neighbors(b[i]) {
                    let mut tmp = b.to_vec();
                    tmp[i] = nb;
                    probe(&tmp, 3_800.0);
                }
            }
            // (d) 漏打 1 个高频字母插入
            if n <= 16 {
                for &ins in b"eariotnslch" {
                    for pos in 1..=n {
                        let mut tmp = Vec::with_capacity(n + 1);
                        tmp.extend_from_slice(&b[..pos]);
                        tmp.push(ins);
                        tmp.extend_from_slice(&b[pos..]);
                        probe(&tmp, 4_200.0);
                    }
                }
            }
        }

        let mut out: Vec<DecodedCandidate> = merged
            .into_iter()
            .map(|(k, (display, score))| DecodedCandidate {
                text: display,
                pinyin_key: k,
                base_score: score,
                last_word_id: None,
                is_english: true,
                consumed_chars: total_chars,
                syllable_count: 0,
                is_exact_whole_word: true,
                step_count: 1,
            })
            .collect();
        out.sort_by(|a, b| {
            b.base_score
                .partial_cmp(&a.base_score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.text.cmp(&b.text))
        });
        out.truncate(limit);
        out
    }

    /// 兼容调用的整串解码入口。
    pub fn decode(
        &self,
        raw_input: &str,
        context_before_cursor: &str,
        user_dict: &UserDict,
        top_k: usize,
    ) -> Vec<DecodedCandidate> {
        self.decode_bundle(raw_input, context_before_cursor, user_dict, top_k, 0)
            .full_candidates
    }

    /// 核心全拼/简拼/混拼多路径束搜索解码 + 四合一拼写纠错 + 跨光标成词 + 前缀词与首音节单字召回。
    pub fn decode_bundle(
        &self,
        raw_input: &str,
        context_before_cursor: &str,
        user_dict: &UserDict,
        full_top_k: usize,
        max_singles: usize,
    ) -> DecodeBundle {
        let total_chars = raw_input.chars().count();
        let (ctx_long_wid, ctx_char_wid, adj_cn_tail) = self.extract_context_signals(context_before_cursor);
        let paths = segment_pinyin(raw_input, 6);
        let typo_paths = segment_typo_paths(raw_input, 10);
        let exact_is_clean = paths.iter().any(|p| !has_partial_token(p));
        let has_clean_typo = !typo_paths.is_empty();
        let segmented_pinyin = paths
            .first()
            .map(|p| format_segmented_pinyin(p))
            .or_else(|| typo_paths.first().map(|(_, _, p)| format_segmented_pinyin(p)))
            .unwrap_or_default();
        let first_syllable = paths
            .first()
            .and_then(|p| p.first())
            .map(|t| t.text.clone())
            .unwrap_or_default();
        let is_multi_syllable = paths.iter().map(|p| p.len()).max().unwrap_or(0) >= 2;

        let mut merged: HashMap<String, DecodedCandidate> = HashMap::new();

        // 1. 混入英文混输候选
        let alpha_only: String = raw_input.chars().filter(|c| c.is_ascii_alphabetic()).collect();
        for eng in self.lookup_english_candidates(&alpha_only, 3, total_chars) {
            Self::upsert_candidate(&mut merged, eng);
        }

        if paths.is_empty() && typo_paths.is_empty() {
            // 若完全切不出拼音且无容错音节，按英文原样透传兜底
            if !alpha_only.is_empty() && !merged.contains_key(&alpha_only) {
                Self::upsert_candidate(
                    &mut merged,
                    DecodedCandidate {
                        text: alpha_only.clone(),
                        pinyin_key: alpha_only.to_ascii_lowercase(),
                        base_score: 50_000.0,
                        last_word_id: None,
                        is_english: true,
                        consumed_chars: total_chars,
                        syllable_count: 0,
                        is_exact_whole_word: true,
                        step_count: 1,
                    },
                );
            }
        } else {
            // 2. 精确全拼/简拼/混拼路径解码
            if !paths.is_empty() {
                let min_tokens = paths.iter().map(|p| p.len()).min().unwrap_or(1);
                for path in &paths {
                    // 多切音节路径强先验惩罚：防止 shijian(2) 被冷门词 shi'ji'an(3: 四级铵) 凭借 span 立方奖励压死
                    let path_penalty = ((path.len().saturating_sub(min_tokens)) as f64) * 320_000.0;
                    // 若未切出全拼而出现“残缺声母 + 孤立单字母元音(a/o/e)”拆分（如 hoa -> h'o'a），压制多词碎片拼接以便让位给纠错音节
                    let has_broken_partial_vowel_mix = has_partial_token(path)
                        && path.iter().any(|t| t.is_full_syllable && t.text.len() == 1);
                    let is_mixed_partial_noise = has_partial_token(path)
                        && !path.iter().all(|t| t.text.len() == 1)
                        && !Self::is_clean_trailing_prefix(path)
                        && has_clean_typo;
                    let beams = self.beam_decode_path(
                        path,
                        total_chars,
                        context_before_cursor,
                        ctx_long_wid,
                        ctx_char_wid,
                        &adj_cn_tail,
                        user_dict,
                        40,
                        true,
                    );
                    let partial_count = path.iter().filter(|t| !t.is_full_syllable).count();
                    let is_heavy_partial_noise = is_mixed_partial_noise && partial_count >= 2;
                    for mut cand in beams {
                        cand.base_score -= path_penalty;
                        if is_heavy_partial_noise {
                            cand.base_score -= 320_000.0;
                        } else if (has_broken_partial_vowel_mix || is_mixed_partial_noise)
                            && !cand.is_exact_whole_word
                        {
                            cand.base_score -= 130_000.0;
                        }
                        Self::upsert_candidate(&mut merged, cand);
                    }
                }
            }

            // 检查精确路径中是否已经命中高频真实整词或高置信度多音节词组合，
            // 用于根治物理手误纠错把正常高频词/组合反杀（buru -> 不读、buxing -> 不想、bugouzhun -> 不过纯）
            let exact_has_strong_result = exact_is_clean
                && merged.values().any(|cand| {
                    if cand.is_english {
                        return false;
                    }
                    let strong_whole = cand.is_exact_whole_word
                        && cand
                            .last_word_id
                            .and_then(|wid| self.word_meta(wid))
                            .map(|m| m.base_freq >= 36_000)
                            .unwrap_or(false);
                    let strong_combo = cand.syllable_count >= 3
                        && cand.step_count < cand.syllable_count
                        && cand.base_score >= 210_000.0;
                    strong_whole || strong_combo
                });

            // 3. 七合一拼写纠错 + 南方模糊音路径解码（放开整句多词纠错）
            let min_ref_tokens = paths.iter().map(|p| p.len()).min();
            let has_exact_single_syllable = paths
                .iter()
                .any(|p| p.len() == 1 && p[0].is_full_syllable);
            let has_single_typo_path = !exact_is_clean
                && typo_paths
                    .iter()
                    .any(|(pen, _, p)| p.len() == 1 && *pen <= 11_000.0);
            let mut single_typo_added = 0usize;

            for (typo_penalty, is_fuzzy_only, t_path) in typo_paths {
                let extra_split_penalty = match min_ref_tokens {
                    Some(min_rt) if t_path.len() > min_rt => {
                        ((t_path.len() - min_rt) as f64) * 320_000.0
                    }
                    _ => {
                        if has_single_typo_path && t_path.len() >= 2 {
                            320_000.0
                        } else {
                            0.0
                        }
                    }
                };
                // 精确整词/强组合命中时的保守护栏：物理手误 +85,000（根治误纠反杀）；南方模糊音仅 +12,000（保留 beijin->北京）
                let strong_word_guard = if exact_has_strong_result {
                    if is_fuzzy_only {
                        12_000.0
                    } else {
                        85_000.0
                    }
                } else {
                    0.0
                };
                let beams = self.beam_decode_path(
                    &t_path,
                    total_chars,
                    context_before_cursor,
                    ctx_long_wid,
                    ctx_char_wid,
                    &adj_cn_tail,
                    user_dict,
                    24,
                    is_fuzzy_only,
                );
                if t_path.len() >= 2 {
                    let mut multi_word_kept = 0usize;
                    for mut cand in beams {
                        let c_bonus = self.compound_tail_bonus(&adj_cn_tail, &cand.text);
                        if cand.is_exact_whole_word || c_bonus > 0.0 {
                            cand.base_score -= typo_penalty + extra_split_penalty + strong_word_guard;
                            Self::upsert_candidate(&mut merged, cand);
                        } else if multi_word_kept < 3 {
                            // 多词整句纠错：原串已干净时加保守护栏惩罚，避免误纠正常词汇
                            let guardrail = if exact_is_clean { 32_000.0 } else { 0.0 };
                            cand.base_score -=
                                typo_penalty + extra_split_penalty + strong_word_guard + guardrail;
                            Self::upsert_candidate(&mut merged, cand);
                            multi_word_kept += 1;
                        }
                    }
                } else if !has_exact_single_syllable && single_typo_added < 12 {
                    // 仅当换位/去重/模糊音（penalty <= 11,000）命中单音节纠错（如 laing->liang）时才给予跨度补偿，
                    // 防止误伤 yijng->ying 删键反压 2 音节漏键纠错 yijing(已经)
                    let single_boost = if !exact_is_clean && typo_penalty <= 11_000.0 {
                        260_000.0
                    } else {
                        0.0
                    };
                    for mut cand in beams.into_iter().take(12) {
                        cand.base_score = cand.base_score - typo_penalty + single_boost;
                        Self::upsert_candidate(&mut merged, cand);
                        single_typo_added += 1;
                        if single_typo_added >= 12 {
                            break;
                        }
                    }
                }
            }
        }

        let mut list: Vec<DecodedCandidate> = merged.into_values().collect();
        list.sort_by(|a, b| {
            b.base_score
                .partial_cmp(&a.base_score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.text.cmp(&b.text))
        });
        list.truncate(full_top_k);

        let prefix_and_single_candidates = if is_multi_syllable && max_singles > 0 {
            self.lookup_prefix_and_single_candidates(
                &paths,
                total_chars,
                ctx_long_wid,
                ctx_char_wid,
                &adj_cn_tail,
                user_dict,
                max_singles,
            )
        } else {
            Vec::new()
        };

        DecodeBundle {
            full_candidates: list,
            prefix_and_single_candidates,
            segmented_pinyin,
            first_syllable,
            is_multi_syllable,
        }
    }

    /// 针对多音节输入（如 `hajimi`），补充检索真实存在的前缀词与首音节全量单字表以支持渐进分步选词。
    #[allow(clippy::too_many_arguments)]
    pub fn lookup_prefix_and_single_candidates(
        &self,
        paths: &[Vec<PinyinToken>],
        total_chars: usize,
        ctx_long_wid: Option<u32>,
        ctx_char_wid: Option<u32>,
        adj_cn_tail: &str,
        user_dict: &UserDict,
        max_singles: usize,
    ) -> Vec<DecodedCandidate> {
        let mut out: Vec<DecodedCandidate> = Vec::new();
        let mut seen: HashSet<(String, usize)> = HashSet::new();

        // 1. 真实多音节前缀词（仅直接查词库，叠加跨光标与前驱上下文加分）
        if let Some(best_path) = paths.first() {
            let n = best_path.len();
            if n >= 2 {
                let max_k = (n - 1).min(4);
                for k in (2..=max_k).rev() {
                    let slice = &best_path[0..k];
                    let consumed = slice[k - 1].raw_end;
                    if consumed == 0 || consumed >= total_chars {
                        continue;
                    }
                    let all_full = slice.iter().all(|t| t.is_full_syllable);
                    let all_single_alpha = slice.iter().all(|t| t.text.len() == 1);
                    let mut span_hits: Vec<(String, String, f64, Option<u32>)> = Vec::new();

                    if all_full {
                        let key: String = slice.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" ");
                        for (u_word, u_boost) in user_dict.lookup(&key) {
                            if u_word.chars().count() >= 2 {
                                let wid = self.word_id_of(u_word);
                                let ctx_b = self.best_bigram_bonus(ctx_long_wid, ctx_char_wid, wid) * 0.8
                                    + self.compound_tail_bonus(adj_cn_tail, u_word) * 0.5;
                                span_hits.push((
                                    u_word.clone(),
                                    key.clone(),
                                    160_000.0 + (*u_boost as f64) + ctx_b,
                                    wid,
                                ));
                            }
                        }
                        for &wid in self.lookup_full_ids(&key).iter().take(6) {
                            if let Some(meta) = self.word_meta(wid) {
                                if (meta.flags & FLAG_CHINESE) != 0 && meta.text.chars().count() >= 2 {
                                    let ctx_b = self.best_bigram_bonus(ctx_long_wid, ctx_char_wid, Some(wid)) * 0.8
                                        + self.compound_tail_bonus(adj_cn_tail, meta.text) * 0.5;
                                    span_hits.push((
                                        meta.text.to_string(),
                                        key.clone(),
                                        100_000.0 + (k as f64) * 5_000.0 + (meta.base_freq as f64) * 0.1 + ctx_b,
                                        Some(wid),
                                    ));
                                }
                            }
                        }
                    } else if all_single_alpha {
                        let abbr: String = slice.iter().map(|t| t.text.as_str()).collect();
                        for (u_word, u_key, u_boost) in user_dict.lookup_abbr(&abbr) {
                            if u_word.chars().count() >= 2 {
                                let wid = self.word_id_of(u_word);
                                span_hits.push((
                                    u_word.clone(),
                                    u_key.clone(),
                                    155_000.0 + (*u_boost as f64),
                                    wid,
                                ));
                            }
                        }
                        for &wid in self.lookup_abbr_ids(&abbr).iter().take(6) {
                            if let Some(meta) = self.word_meta(wid) {
                                if (meta.flags & FLAG_CHINESE) != 0 && meta.text.chars().count() >= 2 {
                                    let ctx_b = self.best_bigram_bonus(ctx_long_wid, ctx_char_wid, Some(wid)) * 0.8
                                        + self.compound_tail_bonus(adj_cn_tail, meta.text) * 0.5;
                                    span_hits.push((
                                        meta.text.to_string(),
                                        abbr.clone(),
                                        95_000.0 + (k as f64) * 4_500.0 + (meta.base_freq as f64) * 0.1 + ctx_b,
                                        Some(wid),
                                    ));
                                }
                            }
                        }
                    } else if slice[0].is_full_syllable {
                        for (wid, matched_key) in self.lookup_mixed_prefix_ids(slice, 5) {
                            if let Some(meta) = self.word_meta(wid) {
                                if (meta.flags & FLAG_CHINESE) != 0 && meta.text.chars().count() >= 2 {
                                    let ctx_b = self.best_bigram_bonus(ctx_long_wid, ctx_char_wid, Some(wid)) * 0.8
                                        + self.compound_tail_bonus(adj_cn_tail, meta.text) * 0.5;
                                    span_hits.push((
                                        meta.text.to_string(),
                                        matched_key,
                                        92_000.0 + (k as f64) * 4_500.0 + (meta.base_freq as f64) * 0.1 + ctx_b,
                                        Some(wid),
                                    ));
                                }
                            }
                        }
                    }

                    span_hits.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
                    let mut kept_for_span = 0usize;
                    for (text, pk, score, wid) in span_hits {
                        if seen.insert((text.clone(), consumed)) {
                            out.push(DecodedCandidate {
                                text,
                                pinyin_key: pk,
                                base_score: score,
                                last_word_id: wid,
                                is_english: false,
                                consumed_chars: consumed,
                                syllable_count: k,
                                is_exact_whole_word: false,
                                step_count: 1,
                            });
                            kept_for_span += 1;
                            if kept_for_span >= 3 {
                                break;
                            }
                        }
                    }
                }
            }
        }

        // 2. 首音节全量单字表（融合跨光标/Bigram 重排单字优先排位）
        let mut seen_first_tokens: HashSet<(String, usize, bool)> = HashSet::new();
        let mut single_items: Vec<DecodedCandidate> = Vec::new();
        for path in paths {
            let Some(first_tok) = path.first() else {
                continue;
            };
            let key_tuple = (
                first_tok.text.clone(),
                first_tok.raw_end,
                first_tok.is_full_syllable,
            );
            if !seen_first_tokens.insert(key_tuple) || first_tok.raw_end == 0 {
                continue;
            }
            let consumed = first_tok.raw_end.min(total_chars);

            if first_tok.is_full_syllable {
                for (u_word, u_boost) in user_dict.lookup(&first_tok.text) {
                    if u_word.chars().count() == 1 && seen.insert((u_word.clone(), consumed)) {
                        let wid = self.word_id_of(u_word);
                        let ctx_b = self.best_bigram_bonus(ctx_long_wid, ctx_char_wid, wid) * 0.5
                            + self.compound_tail_bonus(adj_cn_tail, u_word) * 0.5;
                        single_items.push(DecodedCandidate {
                            text: u_word.clone(),
                            pinyin_key: first_tok.text.clone(),
                            base_score: 88_000.0 + (*u_boost as f64) * 0.1 + ctx_b,
                            last_word_id: wid,
                            is_english: false,
                            consumed_chars: consumed,
                            syllable_count: 1,
                            is_exact_whole_word: false,
                            step_count: 1,
                        });
                    }
                }

                for (rank, &wid) in self.lookup_full_ids(&first_tok.text).iter().enumerate() {
                    if single_items.len() >= max_singles {
                        break;
                    }
                    if let Some(meta) = self.word_meta(wid) {
                        if (meta.flags & FLAG_CHINESE) != 0 && meta.text.chars().count() == 1 {
                            let text = meta.text.to_string();
                            if seen.insert((text.clone(), consumed)) {
                                let ctx_b = self.best_bigram_bonus(ctx_long_wid, ctx_char_wid, Some(wid)) * 0.5
                                    + self.compound_tail_bonus(adj_cn_tail, &text) * 0.5;
                                single_items.push(DecodedCandidate {
                                    text,
                                    pinyin_key: first_tok.text.clone(),
                                    base_score: 80_000.0 - (rank as f64) * 10.0 + ctx_b,
                                    last_word_id: Some(wid),
                                    is_english: false,
                                    consumed_chars: consumed,
                                    syllable_count: 1,
                                    is_exact_whole_word: false,
                                    step_count: 1,
                                });
                            }
                        }
                    }
                }
            } else {
                for (rank, (wid, text, resolved_syl, _)) in self
                    .lookup_single_prefix_chars(&first_tok.text, 48)
                    .into_iter()
                    .enumerate()
                {
                    if single_items.len() >= max_singles {
                        break;
                    }
                    if seen.insert((text.clone(), consumed)) {
                        let ctx_b = self.best_bigram_bonus(ctx_long_wid, ctx_char_wid, Some(wid)) * 0.5
                            + self.compound_tail_bonus(adj_cn_tail, &text) * 0.5;
                        single_items.push(DecodedCandidate {
                            text,
                            pinyin_key: resolved_syl,
                            base_score: 70_000.0 - (rank as f64) * 10.0 + ctx_b,
                            last_word_id: Some(wid),
                            is_english: false,
                            consumed_chars: consumed,
                            syllable_count: 1,
                            is_exact_whole_word: false,
                            step_count: 1,
                        });
                    }
                }
            }
        }

        single_items.sort_by(|a, b| {
            b.base_score
                .partial_cmp(&a.base_score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.text.cmp(&b.text))
        });
        out.extend(single_items);
        out
    }

    /// 判定路径是否为干净的「前序全拼 + 末尾 1 字符声母前缀」（如 guo'duo'l）。
    #[inline]
    fn is_clean_trailing_prefix(path: &[PinyinToken]) -> bool {
        path.len() >= 2
            && path[..path.len() - 1].iter().all(|t| t.is_full_syllable)
            && !path[path.len() - 1].is_full_syllable
            && path[path.len() - 1].text.len() == 1
    }

    fn upsert_candidate(map: &mut HashMap<String, DecodedCandidate>, cand: DecodedCandidate) {
        match map.get_mut(&cand.text) {
            Some(existing) if cand.base_score > existing.base_score => *existing = cand,
            None => {
                map.insert(cand.text.clone(), cand);
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn beam_decode_path(
        &self,
        tokens: &[PinyinToken],
        raw_len: usize,
        context_before_cursor: &str,
        ctx_long_wid: Option<u32>,
        ctx_char_wid: Option<u32>,
        adj_cn_tail: &str,
        user_dict: &UserDict,
        beam_width: usize,
        apply_user_boost: bool,
    ) -> Vec<DecodedCandidate> {
        #[derive(Clone)]
        struct BeamState {
            text: String,
            pinyin_acc: String,
            score: f64,
            last_wid: Option<u32>,
            step_count: usize,
        }

        struct StepItem {
            wid: Option<u32>,
            word: String,
            key: String,
            base_freq: u16,
            is_custom_new_word: bool,
            user_boost: u32,
        }

        let n = tokens.len();
        let mut beams: Vec<Vec<BeamState>> = vec![Vec::new(); n + 1];
        beams[0].push(BeamState {
            text: String::new(),
            pinyin_acc: String::new(),
            score: 0.0,
            last_wid: ctx_long_wid,
            step_count: 0,
        });

        let single_char_limit = if n == 1 { 80 } else if n == 2 { 5 } else { 4 };

        for pos in 0..n {
            if beams[pos].is_empty() {
                continue;
            }
            beams[pos].sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
            beams[pos].truncate(beam_width);
            let current_states = beams[pos].clone();

            let max_end = (pos + 10).min(n);
            for end in pos..max_end {
                let slice = &tokens[pos..=end];
                let span = slice.len();
                let all_full = slice.iter().all(|t| t.is_full_syllable);
                let all_single_alpha = slice.iter().all(|t| t.text.len() == 1);

                let mut step_items: Vec<StepItem> = Vec::new();
                let mut seen_words: HashSet<String> = HashSet::new();

                if all_full {
                    let key: String = slice.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" ");
                    let wids = self.lookup_full_ids(&key);
                    let limit = if span >= 2 { 10 } else { single_char_limit };
                    for &wid in wids.iter().take(limit) {
                        if let Some(meta) = self.word_meta(wid) {
                            if (meta.flags & FLAG_CHINESE) == 0 {
                                continue;
                            }
                            let w = meta.text.to_string();
                            if seen_words.insert(w.clone()) {
                                step_items.push(StepItem {
                                    wid: Some(wid),
                                    word: w,
                                    key: key.clone(),
                                    base_freq: meta.base_freq,
                                    is_custom_new_word: false,
                                    user_boost: 0,
                                });
                            }
                        }
                    }
                    // 仅在精确路径/纯模糊音路径叠加用户个人词库词条（避免物理手误路径白嫖历史词频反杀精确词）
                    if apply_user_boost {
                        for (u_word, u_boost) in user_dict.lookup(&key) {
                            if !seen_words.insert(u_word.clone()) {
                                continue;
                            }
                            let wid = self.word_id_of(u_word);
                            let (real_freq, is_custom) = match wid.and_then(|id| self.word_meta(id)) {
                                Some(meta) => (meta.base_freq, false),
                                None => (48_000, true),
                            };
                            step_items.push(StepItem {
                                wid,
                                word: u_word.clone(),
                                key: key.clone(),
                                base_freq: real_freq,
                                is_custom_new_word: is_custom,
                                user_boost: *u_boost,
                            });
                        }
                    }
                } else {
                    // 简拼或全简混拼切片（优先叠加系统词库，再补用户自造词首字母简拼索引）
                    if span >= 2 && all_single_alpha {
                        let abbr: String = slice.iter().map(|t| t.text.as_str()).collect();
                        for &wid in self.lookup_abbr_ids(&abbr).iter().take(8) {
                            if let Some(meta) = self.word_meta(wid) {
                                let w = meta.text.to_string();
                                if seen_words.insert(w.clone()) {
                                    step_items.push(StepItem {
                                        wid: Some(wid),
                                        word: w,
                                        key: abbr.clone(),
                                        base_freq: meta.base_freq,
                                        is_custom_new_word: false,
                                        user_boost: 0,
                                    });
                                }
                            }
                        }
                        if apply_user_boost {
                            for (u_word, u_full_key, u_boost) in user_dict.lookup_abbr(&abbr) {
                                if !seen_words.insert(u_word.clone()) {
                                    continue;
                                }
                                let wid = self.word_id_of(u_word);
                                let (real_freq, is_custom) = match wid.and_then(|id| self.word_meta(id)) {
                                    Some(meta) => (meta.base_freq, false),
                                    None => (48_000, true),
                                };
                                step_items.push(StepItem {
                                    wid,
                                    word: u_word.clone(),
                                    key: u_full_key.clone(),
                                    base_freq: real_freq,
                                    is_custom_new_word: is_custom,
                                    user_boost: *u_boost,
                                });
                            }
                        }
                    }
                    if span >= 2 && slice[0].is_full_syllable {
                        for (wid, matched_key) in self.lookup_mixed_prefix_ids(slice, 6) {
                            if let Some(meta) = self.word_meta(wid) {
                                let w = meta.text.to_string();
                                if seen_words.insert(w.clone()) {
                                    step_items.push(StepItem {
                                        wid: Some(wid),
                                        word: w,
                                        key: matched_key,
                                        base_freq: meta.base_freq,
                                        is_custom_new_word: false,
                                        user_boost: 0,
                                    });
                                }
                            }
                        }
                    } else if span == 1 && !slice[0].is_full_syllable && end + 1 == n {
                        // 仅在输入末尾允许单声母 / 半截前缀兜底单字，防止中间残缺辅音与后续音节误拼
                        let limit = if n == 1 { 48 } else { 8 };
                        for (wid, word, resolved_syl, freq) in self.lookup_single_prefix_chars(&slice[0].text, limit) {
                            if seen_words.insert(word.clone()) {
                                step_items.push(StepItem {
                                    wid: Some(wid),
                                    word,
                                    key: resolved_syl,
                                    base_freq: freq,
                                    is_custom_new_word: false,
                                    user_boost: 0,
                                });
                            }
                        }
                    }
                }

                if step_items.is_empty() {
                    continue;
                }

                let target_pos = end + 1;
                let span_f = span as f64;
                // 成词奖励（兼容 6..10 音节长作品名）+ 高频压制单字分裂
                let span_bonus = if span >= 6 {
                    125.0 * 14_000.0 + (span_f - 5.0) * 420_000.0
                } else if span >= 2 {
                    span_f.powi(3) * 14_000.0
                } else {
                    -12_000.0
                };
                // 全拼匹配天然优于简拼猜词；干净「全拼+末尾单声母」仅施轻度惩罚以正常召回 过多了 等词
                let is_trailing_single_initial = span == 1
                    && !slice[0].is_full_syllable
                    && end + 1 == n
                    && Self::is_clean_trailing_prefix(tokens);
                let partial_penalty = if !has_partial_token(slice) {
                    0.0
                } else if is_trailing_single_initial {
                    3_000.0
                } else {
                    18_000.0
                };

                for (rank, item) in step_items.into_iter().enumerate() {
                    let effective_user_boost = if !apply_user_boost {
                        0.0
                    } else if item.user_boost > 0 {
                        item.user_boost as f64
                    } else {
                        user_dict.boost_for(&item.word, &item.key) as f64
                    };
                    let user_boost = if !apply_user_boost {
                        0.0
                    } else if n >= 2 && span == 1 {
                        // 多音节内部对单字个人词频严格封顶，防止选过几次单字（如 "时"）后时+时反杀真实双字词
                        effective_user_boost.min(20_000.0) * 0.25
                    } else if n == 1 {
                        effective_user_boost * 1.6
                    } else if item.is_custom_new_word {
                        // 真正自造新词（系统词库无此词）保持强置顶确保全拼/简拼 Top 1
                        effective_user_boost * 1.8 + 42_000.0
                    } else {
                        // 多音节真实词：允许用户主动选过的词合理升权（如 明日方舟+理智），且绝不影响单字封顶与物理手误屏蔽
                        effective_user_boost * 2.8
                    };
                    let revert_pen = user_dict.revert_penalty_for(&item.word);
                    let compound_b = if pos == 0 {
                        self.compound_tail_bonus(adj_cn_tail, &item.word)
                    } else {
                        0.0
                    };
                    let static_step = span_bonus
                        + (item.base_freq as f64) * span_f
                        + user_boost
                        + compound_b
                        - partial_penalty
                        - revert_pen
                        - (rank as f64) * if span == 1 && n > 2 { 5_500.0 } else { 240.0 };

                    for prev in &current_states {
                        let bigram_bonus = if pos == 0 {
                            self.best_bigram_bonus(prev.last_wid, ctx_char_wid, item.wid)
                                + user_dict.bigram_boost_for_context(context_before_cursor, &item.word)
                        } else {
                            match (prev.last_wid, item.wid) {
                                (Some(pw), Some(nw)) => (self.lookup_bigram(pw, nw) as f64) * 3.8,
                                _ => 0.0,
                            }
                        };
                        let new_score = prev.score + static_step + bigram_bonus;
                        let mut new_text = String::with_capacity(prev.text.len() + item.word.len());
                        new_text.push_str(&prev.text);
                        new_text.push_str(&item.word);
                        let new_py = if prev.pinyin_acc.is_empty() {
                            item.key.clone()
                        } else {
                            format!("{} {}", prev.pinyin_acc, item.key)
                        };

                        beams[target_pos].push(BeamState {
                            text: new_text,
                            pinyin_acc: new_py,
                            score: new_score,
                            last_wid: item.wid,
                            step_count: prev.step_count + 1,
                        });
                    }
                }
            }
        }

        // 去重保留每个最终文本的最高分状态
        let mut dedup: HashMap<String, BeamState> = HashMap::new();
        for st in beams.pop().unwrap_or_default() {
            match dedup.get_mut(&st.text) {
                Some(old) if st.score > old.score => *old = st,
                None => {
                    dedup.insert(st.text.clone(), st);
                }
                _ => {}
            }
        }

        let mut out: Vec<DecodedCandidate> = dedup
            .into_values()
            .map(|st| {
                let whole_revert_pen = if st.step_count > 1 {
                    user_dict.revert_penalty_for(&st.text)
                } else {
                    0.0
                };
                DecodedCandidate {
                    text: st.text,
                    pinyin_key: st.pinyin_acc,
                    base_score: st.score - whole_revert_pen,
                    last_word_id: st.last_wid,
                    is_english: false,
                    consumed_chars: raw_len,
                    syllable_count: n,
                    is_exact_whole_word: st.step_count == 1,
                    step_count: st.step_count,
                }
            })
            .collect();
        out.sort_by(|a, b| b.base_score.partial_cmp(&a.base_score).unwrap_or(std::cmp::Ordering::Equal));
        out
    }
}
