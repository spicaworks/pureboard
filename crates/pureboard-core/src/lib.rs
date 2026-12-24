//! PureBoard 跨端极简输入法共享核心引擎。

pub mod app_profile;
pub mod crypto_sync;
pub mod english;
pub mod lexicon;
pub mod pinyin;
pub mod spell_correct;
pub mod symbols;
pub mod tiny_lm;
pub mod user_dict;

use crate::app_profile::{evaluate_window_routing, ImeRoutingMode};
use crate::crypto_sync::{decrypt_snapshot, encrypt_snapshot};
use crate::lexicon::BinaryLexicon;
use crate::symbols::match_symbols;
use crate::tiny_lm::TinyLmReranker;
use crate::user_dict::UserDict;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

/// 对外返回的候选词条目。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateItem {
    pub text: String,
    pub pinyin_key: String,
    pub score: f64,
    pub neural_score: f32,
    pub is_symbol: bool,
    pub is_english: bool,
    pub hint: String,
    pub consumed_chars: usize,
    pub syllable_count: usize,
}

/// 单次输入查询的完整响应与耗时遥测。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryResponse {
    pub raw_input: String,
    pub candidates: Vec<CandidateItem>,
    pub decode_ms: f64,
    pub rerank_ms: f64,
    pub total_ms: f64,
    pub used_neural_rerank: bool,
    pub segmented_pinyin: String,
    pub first_syllable: String,
}

/// PureBoard 统一核心引擎句柄。
pub struct PureBoardEngine {
    pub lexicon: BinaryLexicon,
    pub reranker: Mutex<TinyLmReranker>,
    pub user_dict: UserDict,
    user_dict_path: Option<PathBuf>,
}

impl PureBoardEngine {
    /// 加载词库资产、纯 Rust 5.1M INT8 Tiny-Transformer 模型与可选本地个人词库/LoRA 快照。
    pub fn load(
        assets_dir: &Path,
        user_dict_path: Option<&Path>,
        device_id: &str,
    ) -> Result<Self, String> {
        let pbdc_path = assets_dir.join("pureboard.pbdc");
        let pblm_path = assets_dir.join("pureboard_lm.pblm");
        let lora_path = user_dict_path
            .and_then(|p| p.parent())
            .map(|dir| dir.join("user_lora.bin"));

        let lexicon = BinaryLexicon::open(&pbdc_path)?;
        let reranker = TinyLmReranker::load(&pblm_path, lora_path.as_deref())?;
        let user_dict = match user_dict_path {
            Some(p) => UserDict::load_or_new(p, device_id),
            None => UserDict::new(device_id),
        };

        Ok(Self {
            lexicon,
            reranker: Mutex::new(reranker),
            user_dict,
            user_dict_path: user_dict_path.map(Path::to_path_buf),
        })
    }

    /// 对当前非敏感句子执行若干步个人轻量 LoRA 静默训练并落盘。
    pub fn train_personal_lora(&self, sentences: &[String], lr: f32) -> Result<(usize, f32), String> {
        let mut lm = self.reranker.lock().map_err(|_| "LM 锁异常".to_string())?;
        let mut count = 0usize;
        let mut last_loss = 0.0f32;
        for s in sentences {
            if s.chars().count() >= 4 {
                last_loss = lm.train_lora_step(s, lr);
                count += 1;
            }
        }
        if count > 0 {
            lm.save_lora()?;
        }
        Ok((count, last_loss))
    }

    /// 一键清空个人轻量 LoRA 权重。
    pub fn reset_personal_lora(&self) -> Result<(), String> {
        let mut lm = self.reranker.lock().map_err(|_| "LM 锁异常".to_string())?;
        lm.reset_lora()
    }

    /// 对当前输入串与光标前上文执行毫秒级离线解码 + INT8 神经上下文重排 + 渐进选单字 + 空输入下一词联想。
    pub fn query(&self, raw_input: &str, context_before_cursor: &str, limit: usize) -> QueryResponse {
        let t_total = Instant::now();
        let total_chars = raw_input.chars().count();
        let max_items = limit.max(1);

        // 0. 空输入时触发上下文下一词智能联想（根据输入框前文 Bigram + INT8 微调）
        if raw_input.is_empty() {
            let t_pred = Instant::now();
            let preds = self.lexicon.predict_next_words(
                context_before_cursor,
                &self.user_dict,
                max_items.max(16),
            );
            let decode_ms = t_pred.elapsed().as_secs_f64() * 1000.0;
            if preds.is_empty() {
                return QueryResponse {
                    raw_input: String::new(),
                    candidates: Vec::new(),
                    decode_ms,
                    rerank_ms: 0.0,
                    total_ms: t_total.elapsed().as_secs_f64() * 1000.0,
                    used_neural_rerank: false,
                    segmented_pinyin: String::new(),
                    first_syllable: String::new(),
                };
            }

            let nn_count = preds.len().min(8);
            let mut rerank_ms = 0.0;
            let mut used_neural = false;
            let mut neural_scores = vec![0.0f32; nn_count];

            if nn_count > 1 && !context_before_cursor.trim().is_empty() {
                let t_nn = Instant::now();
                let refs: Vec<&str> = preds[..nn_count].iter().map(|c| c.text.as_str()).collect();
                if let Ok(mut lm) = self.reranker.lock() {
                    let scores = lm.score_candidates(context_before_cursor, &refs);
                    if scores.len() == nn_count {
                        let mean = scores.iter().sum::<f32>() / (nn_count as f32);
                        neural_scores = scores.into_iter().map(|s| s - mean).collect();
                        used_neural = true;
                    }
                }
                rerank_ms = t_nn.elapsed().as_secs_f64() * 1000.0;
            }

            let mut pred_items: Vec<CandidateItem> = Vec::with_capacity(max_items);
            for (i, cand) in preds.into_iter().take(max_items).enumerate() {
                let n_score = if i < nn_count { neural_scores[i] } else { 0.0 };
                pred_items.push(CandidateItem {
                    text: cand.text,
                    pinyin_key: cand.pinyin_key,
                    score: cand.base_score + (n_score as f64) * 12_000.0,
                    neural_score: n_score,
                    is_symbol: false,
                    is_english: false,
                    hint: String::new(),
                    consumed_chars: 0,
                    syllable_count: 0,
                });
            }
            pred_items.sort_by(|a, b| {
                b.score
                    .partial_cmp(&a.score)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.text.cmp(&b.text))
            });
            pred_items.truncate(max_items);
            return QueryResponse {
                raw_input: String::new(),
                candidates: pred_items,
                decode_ms,
                rerank_ms,
                total_ms: t_total.elapsed().as_secs_f64() * 1000.0,
                used_neural_rerank: used_neural,
                segmented_pinyin: String::new(),
                first_syllable: String::new(),
            };
        }

        // 1. `u/`（推荐）或兼容 `/` 引导的物理/数学符号速输分支
        if raw_input.starts_with("u/")
            || raw_input.starts_with("U/")
            || raw_input.starts_with('/')
        {
            let syms = match_symbols(raw_input, max_items);
            let cands = syms
                .into_iter()
                .map(|m| {
                    let display_cmd = format!("u{}", m.command);
                    CandidateItem {
                        text: m.symbol.to_string(),
                        pinyin_key: display_cmd.clone(),
                        score: 1_000_000.0,
                        neural_score: 0.0,
                        is_symbol: true,
                        is_english: false,
                        hint: format!("{display_cmd} · {}", m.hint),
                        consumed_chars: total_chars,
                        syllable_count: 0,
                    }
                })
                .collect();
            let elapsed = t_total.elapsed().as_secs_f64() * 1000.0;
            return QueryResponse {
                raw_input: raw_input.to_string(),
                candidates: cands,
                decode_ms: elapsed,
                rerank_ms: 0.0,
                total_ms: elapsed,
                used_neural_rerank: false,
                segmented_pinyin: raw_input.to_string(),
                first_syllable: String::new(),
            };
        }

        // 2. mmap 二进制词库 + Bigram + 个人词频 + 前缀/单字分步选词联合解码
        let t_dec = Instant::now();
        let bundle = self.lexicon.decode_bundle(
            raw_input,
            context_before_cursor,
            &self.user_dict,
            max_items.max(16),
            max_items.max(64),
        );
        let decode_ms = t_dec.elapsed().as_secs_f64() * 1000.0;

        if bundle.full_candidates.is_empty() && bundle.prefix_and_single_candidates.is_empty() {
            let total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
            return QueryResponse {
                raw_input: raw_input.to_string(),
                candidates: Vec::new(),
                decode_ms,
                rerank_ms: 0.0,
                total_ms,
                used_neural_rerank: false,
                segmented_pinyin: bundle.segmented_pinyin,
                first_syllable: bundle.first_syllable,
            };
        }

        // 3. 胶着竞争剪枝：有连续上文时放宽分差阈值与 LM 权重，提升句意适配
        let has_ctx = !context_before_cursor.trim().is_empty();
        let gap_threshold = if has_ctx { 180_000.0 } else { 120_000.0 };
        let neural_weight = if has_ctx { 38_000.0 } else { 18_000.0 };
        let mut rerank_ms = 0.0;
        let mut used_neural = false;
        let top_base = bundle.full_candidates.first().map(|c| c.base_score).unwrap_or(0.0);
        let gap_12 = if bundle.full_candidates.len() >= 2 {
            top_base - bundle.full_candidates[1].base_score
        } else {
            f64::INFINITY
        };
        let top_syllables = bundle.full_candidates.first().map(|c| c.syllable_count).unwrap_or(0);
        let nn_limit = if top_syllables >= 3 { 8 } else { 6 };
        let nn_count = if gap_12 < gap_threshold && (bundle.is_multi_syllable || has_ctx) {
            bundle
                .full_candidates
                .iter()
                .take(nn_limit)
                .take_while(|c| top_base - c.base_score <= gap_threshold)
                .count()
        } else {
            0
        };
        let mut neural_scores = vec![0.0f32; nn_count];

        if nn_count > 1 {
            let t_nn = Instant::now();
            let refs: Vec<&str> = bundle.full_candidates[..nn_count]
                .iter()
                .map(|c| c.text.as_str())
                .collect();
            if let Ok(mut lm) = self.reranker.lock() {
                let scores = lm.score_candidates(context_before_cursor, &refs);
                if scores.len() == nn_count {
                    let mean = scores.iter().sum::<f32>() / (nn_count as f32);
                    neural_scores = scores.into_iter().map(|s| s - mean).collect();
                    used_neural = true;
                }
            }
            rerank_ms = t_nn.elapsed().as_secs_f64() * 1000.0;
        }

        let mut full_iter = bundle.full_candidates.into_iter();
        let mut reranked_head: Vec<(bool, CandidateItem)> = Vec::with_capacity(nn_count);
        for &n_score in &neural_scores {
            if let Some(cand) = full_iter.next() {
                let personal_bg = self
                    .user_dict
                    .bigram_boost_for_context(context_before_cursor, &cand.text);
                let neural_bonus = if cand.is_english {
                    0.0
                } else if personal_bg > 0.0 {
                    // 用户在当前上下文主动学过的词，不被通用 LM 的负分冤杀，并补足个人上下文置信度
                    ((n_score as f64) * neural_weight).max(0.0) + personal_bg
                } else {
                    (n_score as f64) * neural_weight
                };
                reranked_head.push((
                    cand.is_exact_whole_word,
                    CandidateItem {
                        text: cand.text,
                        pinyin_key: cand.pinyin_key,
                        score: cand.base_score + neural_bonus,
                        neural_score: n_score,
                        is_symbol: false,
                        is_english: cand.is_english,
                        hint: String::new(),
                        consumed_chars: cand.consumed_chars,
                        syllable_count: cand.syllable_count,
                    },
                ));
            }
        }
        reranked_head.sort_by(|a, b| {
            b.1.score
                .partial_cmp(&a.1.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.text.cmp(&b.1.text))
        });

        for cand in full_iter {
            reranked_head.push((
                cand.is_exact_whole_word,
                CandidateItem {
                    text: cand.text,
                    pinyin_key: cand.pinyin_key,
                    score: cand.base_score,
                    neural_score: 0.0,
                    is_symbol: false,
                    is_english: cand.is_english,
                    hint: String::new(),
                    consumed_chars: cand.consumed_chars,
                    syllable_count: cand.syllable_count,
                },
            ));
        }

        let items: Vec<CandidateItem> = if bundle.is_multi_syllable {
            // 按音节数分级混排首屏（5 项）：确保用户打长词句时首页即可选到前缀词与单字
            let syl_count = reranked_head
                .first()
                .map(|(_, item)| item.syllable_count)
                .unwrap_or(2);
            let full_items: Vec<CandidateItem> = reranked_head
                .into_iter()
                .map(|(_, item)| item)
                .collect();
            let mut prefix_words: Vec<CandidateItem> = Vec::new();
            let mut single_chars: Vec<CandidateItem> = Vec::new();
            for cand in bundle.prefix_and_single_candidates {
                let ci = CandidateItem {
                    text: cand.text,
                    pinyin_key: cand.pinyin_key,
                    score: cand.base_score,
                    neural_score: 0.0,
                    is_symbol: false,
                    is_english: cand.is_english,
                    hint: String::new(),
                    consumed_chars: cand.consumed_chars,
                    syllable_count: cand.syllable_count,
                };
                if ci.syllable_count >= 2 {
                    prefix_words.push(ci);
                } else {
                    single_chars.push(ci);
                }
            }

            let mut merged = Vec::with_capacity(max_items);
            let mut seen_texts: HashSet<String> = HashSet::new();
            let push_unique = |out: &mut Vec<CandidateItem>,
                               seen: &mut HashSet<String>,
                               item: CandidateItem| {
                if out.len() < max_items && seen.insert(item.text.clone()) {
                    out.push(item);
                }
            };

            let mut full_iter = full_items.into_iter().peekable();
            let mut pref_iter = prefix_words.into_iter();
            let mut single_iter = single_chars.into_iter();

            if syl_count <= 2 {
                // 2 音节：首屏前 4 整词 + 第 5 位立刻放首音节 Top1 单字
                for _ in 0..4 {
                    if let Some(it) = full_iter.next() {
                        push_unique(&mut merged, &mut seen_texts, it);
                    }
                }
                if let Some(sc) = single_iter.next() {
                    push_unique(&mut merged, &mut seen_texts, sc);
                }
            } else {
                // ≥3 音节：首屏最多前 2 高质量整串（差 > 120,000 只放 1 个）→ 1~2 前缀词 → 第 4~5 位放首音节高频单字
                let top1_score = full_iter.peek().map(|it| it.score).unwrap_or(0.0);
                let mut first_page_full = 0usize;
                if let Some(it1) = full_iter.next() {
                    push_unique(&mut merged, &mut seen_texts, it1);
                    first_page_full += 1;
                }
                if let Some(it2) = full_iter.peek() {
                    if top1_score - it2.score <= 120_000.0 {
                        if let Some(it) = full_iter.next() {
                            push_unique(&mut merged, &mut seen_texts, it);
                            first_page_full += 1;
                        }
                    }
                }
                let pref_slots = if first_page_full == 1 { 2 } else { 1 };
                for _ in 0..pref_slots {
                    if let Some(pf) = pref_iter.next() {
                        push_unique(&mut merged, &mut seen_texts, pf);
                    }
                }
                while merged.len() < 5 {
                    if let Some(sc) = single_iter.next() {
                        push_unique(&mut merged, &mut seen_texts, sc);
                    } else if let Some(pf) = pref_iter.next() {
                        push_unique(&mut merged, &mut seen_texts, pf);
                    } else if let Some(it) = full_iter.next() {
                        push_unique(&mut merged, &mut seen_texts, it);
                    } else {
                        break;
                    }
                }
            }

            // 第 2 页起依次补其余整串（上限 14 项以保证全量单字召回充足） / 前缀词 / 首音节单字
            for it in full_iter.take(10) {
                push_unique(&mut merged, &mut seen_texts, it);
            }
            for pf in pref_iter {
                push_unique(&mut merged, &mut seen_texts, pf);
            }
            for sc in single_iter {
                push_unique(&mut merged, &mut seen_texts, sc);
            }
            merged.truncate(max_items);
            merged
        } else {
            // 单音节：按重排后全量单字输出（覆盖 60~80 同音字）
            let mut out: Vec<CandidateItem> = reranked_head.into_iter().map(|(_, item)| item).collect();
            out.truncate(max_items);
            out
        };

        let total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
        QueryResponse {
            raw_input: raw_input.to_string(),
            candidates: items,
            decode_ms,
            rerank_ms,
            total_ms,
            used_neural_rerank: used_neural,
            segmented_pinyin: bundle.segmented_pinyin,
            first_syllable: bundle.first_syllable,
        }
    }

    /// 面向纯英文态伴随预测与临时英文补全的高速查询入口（零神经模型延迟）。
    pub fn query_english(
        &self,
        raw_prefix: &str,
        context_before_cursor: &str,
        limit: usize,
    ) -> QueryResponse {
        let t_total = Instant::now();
        let preds = self.lexicon.predict_english(
            raw_prefix,
            context_before_cursor,
            &self.user_dict,
            limit.clamp(1, 32),
        );
        let candidates = preds
            .into_iter()
            .map(|c| CandidateItem {
                text: c.text,
                pinyin_key: c.pinyin_key,
                score: c.base_score,
                neural_score: 0.0,
                is_symbol: false,
                is_english: true,
                hint: String::new(),
                consumed_chars: c.consumed_chars,
                syllable_count: 0,
            })
            .collect();
        let elapsed = t_total.elapsed().as_secs_f64() * 1000.0;
        QueryResponse {
            raw_input: raw_prefix.to_string(),
            candidates,
            decode_ms: elapsed,
            rerank_ms: 0.0,
            total_ms: elapsed,
            used_neural_rerank: false,
            segmented_pinyin: raw_prefix.to_string(),
            first_syllable: String::new(),
        }
    }

    /// 记录一次成功选词上屏并持久化个人词库（若配置了存储路径）。
    pub fn commit(&mut self, word: &str, pinyin_key: &str) -> Result<(), String> {
        self.commit_with_context(word, pinyin_key, "")
    }

    /// 记录一次带光标前上文的选词上屏：同步更新词频与个人 Bigram 静默上下文记忆。
    pub fn commit_with_context(
        &mut self,
        word: &str,
        pinyin_key: &str,
        context_before_cursor: &str,
    ) -> Result<(), String> {
        self.user_dict
            .record_commit_with_context(word, pinyin_key, context_before_cursor);
        if let Some(ref path) = self.user_dict_path {
            self.user_dict.save_to_file(path)?;
        }
        Ok(())
    }

    /// 退格删除刚误选的词条时回退个人词频与个人 Bigram 并落盘（若配置了存储路径）。
    pub fn revert_commit_with_context(
        &mut self,
        word: &str,
        pinyin_key: &str,
        context_before_cursor: &str,
    ) -> Result<bool, String> {
        let changed = self
            .user_dict
            .revert_commit_with_context(word, pinyin_key, context_before_cursor);
        if changed {
            if let Some(ref path) = self.user_dict_path {
                self.user_dict.save_to_file(path)?;
            }
        }
        Ok(changed)
    }

    /// 导出 AES-256-GCM 端到端加密的 CRDT 增量词库密文。
    pub fn export_encrypted_sync(&self, passphrase: &str) -> Result<String, String> {
        encrypt_snapshot(&self.user_dict.export_snapshot(), passphrase)
    }

    /// 解密并无冲突合并来自另一台设备的 CRDT 个人词库密文。
    pub fn import_encrypted_sync(&mut self, envelope_json: &str, passphrase: &str) -> Result<usize, String> {
        let remote = decrypt_snapshot(envelope_json, passphrase)?;
        let changed = self.user_dict.merge_snapshot(&remote);
        if changed > 0 {
            if let Some(ref path) = self.user_dict_path {
                self.user_dict.save_to_file(path)?;
            }
        }
        Ok(changed)
    }

    /// 判定给定活动窗口的按键处理模式（游戏自动直通 / 终端默认英文 / 中文输入）。
    pub fn evaluate_app_routing(
        process_name: &str,
        window_class: &str,
        is_fullscreen: bool,
    ) -> ImeRoutingMode {
        evaluate_window_routing(process_name, window_class, is_fullscreen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace_assets_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets")
    }

    #[test]
    fn test_end_to_end_engine_if_assets_present() {
        let assets = workspace_assets_dir();
        if !assets.join("pureboard.pbdc").exists() || !assets.join("pureboard_lm.pblm").exists() {
            return;
        }
        let mut engine = PureBoardEngine::load(&assets, None, "unit-test-win").unwrap();

        // 1. 量子物理上下文：suanfudebenzhengzhi -> 算符的本征值
        let q1 = engine.query("suanfudebenzhengzhi", "在表象变换中我们需要求解哈密顿", 8);
        assert_eq!(q1.candidates.first().map(|c| c.text.as_str()), Some("算符的本征值"));

        // 2. 同拼音跨语境翻转：gongshi (共识 vs 公式)
        let q_news = engine.query("gongshi", "经过多轮闭门磋商双方终于就核心条款达成", 6);
        assert_eq!(q_news.candidates.first().map(|c| c.text.as_str()), Some("共识"));

        let q_thermo = engine.query("gongshi", "由理想气体状态方程我们可以进一步推导出熵变", 6);
        assert_eq!(q_thermo.candidates.first().map(|c| c.text.as_str()), Some("公式"));

        // 3. 简拼与混拼
        let q_abbr = engine.query("jsj", "", 6);
        assert_eq!(q_abbr.candidates.first().map(|c| c.text.as_str()), Some("计算机"));

        // 4. 物理符号与英文混输
        let q_sym = engine.query("/hbar", "", 6);
        assert_eq!(q_sym.candidates.first().map(|c| c.text.as_str()), Some("ℏ"));

        let q_eng = engine.query("GitHub", "", 6);
        assert_eq!(q_eng.candidates.first().map(|c| c.text.as_str()), Some("GitHub"));

        // 5. 自学习词频 + 加密 CRDT 合并
        engine.commit("自旋算符", "zi xuan suan fu").unwrap();
        let sealed = engine.export_encrypted_sync("pureboard-test-key").unwrap();
        let mut peer = PureBoardEngine::load(&assets, None, "unit-test-android").unwrap();
        assert_eq!(peer.import_encrypted_sync(&sealed, "pureboard-test-key").unwrap(), 1);
    }

    #[test]
    fn test_progressive_single_char_selection_and_new_word_learning() {
        let assets = workspace_assets_dir();
        if !assets.join("pureboard.pbdc").exists() || !assets.join("pureboard_lm.pblm").exists() {
            return;
        }
        let mut engine = PureBoardEngine::load(&assets, None, "unit-test-single").unwrap();

        // 1. "hajimi" 首屏即包含单字 "哈"，且 consumed_chars == 2
        let q_hjm = engine.query("hajimi", "", 72);
        assert_eq!(q_hjm.segmented_pinyin, "ha'ji'mi");
        assert_eq!(q_hjm.first_syllable, "ha");
        let ha_item = q_hjm
            .candidates
            .iter()
            .find(|c| c.text == "哈")
            .expect("hajimi 候选中必须包含首字 '哈'");
        assert_eq!(ha_item.consumed_chars, 2);
        assert_eq!(ha_item.syllable_count, 1);

        // 2. 选完 "哈" 剩余 "jimi"，能够找到处于同音字靠后排位的 "基"
        let q_jimi = engine.query("jimi", "哈", 72);
        let ji_item = q_jimi
            .candidates
            .iter()
            .find(|c| c.text == "基")
            .expect("jimi 候选中必须包含首字 '基'");
        assert_eq!(ji_item.consumed_chars, 2);

        // 3. 选完 "基" 剩余 "mi"，单音节召回包含 "米"
        let q_mi = engine.query("mi", "哈基", 72);
        let mi_item = q_mi
            .candidates
            .iter()
            .find(|c| c.text == "米")
            .expect("mi 候选中必须包含 '米'");
        assert_eq!(mi_item.consumed_chars, 2);

        // 4. 分步拼接上屏记录全新自造词 "奇可米" -> 下次无论全拼 "qikemi" 还是简拼 "qkm" 均排第 1
        engine.commit("奇可米", "qi ke mi").unwrap();
        let q_full_after = engine.query("qikemi", "", 12);
        assert_eq!(
            q_full_after.candidates.first().map(|c| c.text.as_str()),
            Some("奇可米")
        );
        let q_abbr_after = engine.query("qkm", "", 12);
        assert_eq!(
            q_abbr_after.candidates.first().map(|c| c.text.as_str()),
            Some("奇可米")
        );
    }

    #[test]
    fn test_context_prediction_compound_and_typo_correction() {
        let assets = workspace_assets_dir();
        if !assets.join("pureboard.pbdc").exists() || !assets.join("pureboard_lm.pblm").exists() {
            return;
        }
        let engine = PureBoardEngine::load(&assets, None, "unit-test-ctx-typo").unwrap();

        // 1. 跨光标成词耦合
        let q_bhys = engine.query("yisi", "不好", 8);
        assert_eq!(q_bhys.candidates.first().map(|c| c.text.as_str()), Some("意思"));

        let q_xde = engine.query("e", "薛定", 8);
        assert_eq!(q_xde.candidates.first().map(|c| c.text.as_str()), Some("谔"));

        let q_zy = engine.query("yang", "这", 8);
        assert_eq!(q_zy.candidates.first().map(|c| c.text.as_str()), Some("样"));

        // 2. 空输入下一词上下文联想（且句末标点时不误弹）
        let p_today = engine.query("", "今天", 8);
        assert!(!p_today.candidates.is_empty(), "今天 后应有上下文联想");

        let p_zhe = engine.query("", "这", 8);
        assert!(!p_zhe.candidates.is_empty(), "这 后应有上下文联想");

        let p_hamilton = engine.query("", "求解哈密顿", 8);
        assert!(
            p_hamilton.candidates.iter().any(|c| c.text == "算符"),
            "求解哈密顿 后下一词联想应包含 算符: {:?}",
            p_hamilton.candidates.iter().map(|c| &c.text).collect::<Vec<_>>()
        );

        let p_punct = engine.query("", "今天。", 8);
        assert!(p_punct.candidates.is_empty(), "句号后不应弹出无关下一词联想");

        // 3. 四合一拼写纠错 + 模糊音
        assert_eq!(
            engine.query("nihap", "", 6).candidates.first().map(|c| c.text.as_str()),
            Some("你好")
        );
        assert_eq!(
            engine.query("xainzai", "", 6).candidates.first().map(|c| c.text.as_str()),
            Some("现在")
        );
        assert_eq!(
            engine.query("niihao", "", 6).candidates.first().map(|c| c.text.as_str()),
            Some("你好")
        );
        assert_eq!(
            engine.query("beijin", "", 6).candidates.first().map(|c| c.text.as_str()),
            Some("北京")
        );
        assert_eq!(
            engine.query("zidao", "我", 6).candidates.first().map(|c| c.text.as_str()),
            Some("知道")
        );
        assert_eq!(
            engine.query("hoa", "今天天气真", 6).candidates.first().map(|c| c.text.as_str()),
            Some("好")
        );
    }

    #[test]
    fn test_phase25_works_typo_and_realtime_bigram() {
        let assets = workspace_assets_dir();
        if !assets.join("pureboard.pbdc").exists() || !assets.join("pureboard_lm.pblm").exists() {
            return;
        }
        let mut engine = PureBoardEngine::load(&assets, None, "unit-test-p25").unwrap();

        // 1. 作品名覆盖测试
        for (py, expected) in [
            ("zangsongdefulilian", "葬送的芙莉莲"),
            ("mingrifangzhou", "明日方舟"),
            ("bainiangudu", "百年孤独"),
            ("xiaoshenkedejiushu", "肖申克的救赎"),
            ("xinshijifuyinzhanshi", "新世纪福音战士"),
            ("liulangdiqiu", "流浪地球"),
        ] {
            let got = engine.query(py, "", 6);
            assert_eq!(
                got.candidates.first().map(|c| c.text.as_str()),
                Some(expected),
                "作品名 {py} Top1 应为 {expected}，实际 {:?}",
                got.candidates.iter().take(5).map(|c| &c.text).collect::<Vec<_>>()
            );
        }

        // 2. 零污染防回归测试
        for (py, expected) in [
            ("nihao", "你好"),
            ("women", "我们"),
            ("jintian", "今天"),
            ("xiazai", "下载"),
            ("shijian", "时间"),
        ] {
            let got = engine.query(py, "", 6);
            assert_eq!(
                got.candidates.first().map(|c| c.text.as_str()),
                Some(expected),
                "防污染回归 {py} Top1 应为 {expected}，实际 {:?}",
                got.candidates.iter().take(5).map(|c| &c.text).collect::<Vec<_>>()
            );
        }

        // 3. 强纠错整句与单字/多词覆盖测试
        for (py, expected) in [
            ("womnequchifan", "我们去吃饭"),
            ("jintaintianqi", "今天天气"),
            ("zhdiaole", "知道了"),
            ("nihapma", "你好吗"),
            ("sheme", "什么"),
            ("yijng", "已经"),
            ("nijhao", "你好"),
            ("womern", "我们"),
        ] {
            let got = engine.query(py, "", 6);
            assert_eq!(
                got.candidates.first().map(|c| c.text.as_str()),
                Some(expected),
                "强纠错 {py} Top1 应为 {expected}，实际 {:?}",
                got.candidates.iter().take(5).map(|c| &c.text).collect::<Vec<_>>()
            );
        }

        // 4. 第一层实时静默 Bigram 学习与 CRDT 幂等合并
        engine.commit_with_context("理智", "li zhi", "明日方舟").unwrap();
        let q_ctx = engine.query("lizhi", "明日方舟", 6);
        assert_eq!(
            q_ctx.candidates.first().map(|c| c.text.as_str()),
            Some("理智"),
            "学习上下文后 明日方舟+lizhi Top1 应为 理智，实际 {:?}",
            q_ctx
                .candidates
                .iter()
                .map(|c| format!("{}({:.0}|nn={:.2})", c.text, c.score, c.neural_score))
                .collect::<Vec<_>>()
        );
        let q_next = engine.query("", "明日方舟", 10);
        assert!(
            q_next.candidates.iter().any(|c| c.text == "理智"),
            "空输入联想应包含 明日方舟 -> 理智，实际 {:?}",
            q_next.candidates.iter().take(8).map(|c| &c.text).collect::<Vec<_>>()
        );

        // 5. Phase 3 首次无误纠反杀回归（无个人词典冷启动）
        for (ctx, py, expected) in [
            ("不过设计美学还是", "buru", "不如"),
            ("我觉得这样", "buxing", "不行"),
            ("不过设计", "meixue", "美学"),
            ("不如", "changjian", "常见"),
        ] {
            let got = engine.query(py, ctx, 6);
            assert_eq!(
                got.candidates.first().map(|c| c.text.as_str()),
                Some(expected),
                "首次无误纠回归 ({ctx})+{py} Top1 应为 {expected}，实际 {:?}",
                got.candidates.iter().take(5).map(|c| &c.text).collect::<Vec<_>>()
            );
        }

        let sealed = engine.export_encrypted_sync("p25-sync-key").unwrap();
        let mut peer = PureBoardEngine::load(&assets, None, "unit-test-peer").unwrap();
        assert!(peer.import_encrypted_sync(&sealed, "p25-sync-key").unwrap() >= 2);
        assert_eq!(peer.import_encrypted_sync(&sealed, "p25-sync-key").unwrap(), 0);
    }

    #[test]
    fn test_phase35_user_feedback_regressions() {
        let assets = workspace_assets_dir();
        if !assets.join("pureboard.pbdc").exists() || !assets.join("pureboard_lm.pblm").exists() {
            return;
        }
        let engine = PureBoardEngine::load(&assets, None, "unit-test-p35").unwrap();

        // 1. 干净「全拼+末尾单声母」guoduol 应召回 过多了
        let q_gdl = engine.query("guoduol", "打长词句的时候候选词给的", 10);
        assert!(
            q_gdl.candidates.iter().take(5).any(|c| c.text == "过多了"),
            "guoduol 前 5 应含 过多了，实际 {:?}",
            q_gdl.candidates.iter().take(5).map(|c| &c.text).collect::<Vec<_>>()
        );

        // 2. 单音节换位 laing 前 3 应含 两/量，不应是 里昂/阿绫
        let q_laing = engine.query("laing", "", 8);
        let top3_laing: Vec<&str> = q_laing.candidates.iter().take(3).map(|c| c.text.as_str()).collect();
        assert!(
            top3_laing.iter().any(|w| *w == "两" || *w == "量"),
            "laing 前 3 应含 两/量，实际 {top3_laing:?}"
        );
        assert!(
            !top3_laing.iter().any(|w| *w == "里昂" || *w == "阿绫"),
            "laing 前 3 不应含 里昂/阿绫，实际 {top3_laing:?}"
        );

        // 3. daduole 前 2 应为 打多了 / 大多了，且前 5 含单字
        let q_ddl = engine.query("daduole", "另外字", 10);
        let top2_ddl: Vec<&str> = q_ddl.candidates.iter().take(2).map(|c| c.text.as_str()).collect();
        assert!(
            top2_ddl.contains(&"打多了") || top2_ddl.contains(&"大多了"),
            "daduole 前 2 应含 打多了/大多了，实际 {:?}",
            q_ddl.candidates.iter().take(5).map(|c| &c.text).collect::<Vec<_>>()
        );
        assert!(
            q_ddl.candidates.iter().take(5).any(|c| c.text.chars().count() == 1),
            "daduole 前 5 应含单字，实际 {:?}",
            q_ddl.candidates.iter().take(5).map(|c| &c.text).collect::<Vec<_>>()
        );

        // 4. 长词句 changciju 前 5 应同时包含整串与前缀词或单字（避免整页塞满长词）
        let q_ccj = engine.query("changciju", "", 10);
        let top5_ccj: Vec<&str> = q_ccj.candidates.iter().take(5).map(|c| c.text.as_str()).collect();
        assert!(
            top5_ccj.iter().any(|w| w.chars().count() >= 3),
            "changciju 前 5 应含 3 字整串，实际 {top5_ccj:?}"
        );
        assert!(
            top5_ccj.iter().any(|w| w.chars().count() == 1),
            "changciju 前 5 应含单字，实际 {top5_ccj:?}"
        );
    }

    #[test]
    fn test_phase36_user_boost_sanity_and_revert() {
        let assets = workspace_assets_dir();
        if !assets.join("pureboard.pbdc").exists() || !assets.join("pureboard_lm.pblm").exists() {
            return;
        }
        let mut engine = PureBoardEngine::load(&assets, None, "unit-test-p36").unwrap();

        // 预注入用户真实截图污染集
        for _ in 0..4 {
            engine.commit("时", "shi").unwrap();
        }
        engine.commit("是", "shi").unwrap();
        engine.commit("我", "wo").unwrap();
        engine.commit("在", "zai").unwrap();
        engine.commit("在", "zai").unwrap();
        engine.commit("不过", "bu guo").unwrap();

        // 1. shishi Top1 应为真实 2 字高频词，不应被单字 时/是 反杀
        let q_ss = engine.query("shishi", "", 10);
        let top1_ss = q_ss.candidates.first().map(|c| c.text.as_str()).unwrap_or("");
        assert!(
            matches!(top1_ss, "事实" | "实时" | "实施" | "试试"),
            "shishi Top1 应为高频双字词，实际 {:?}",
            q_ss.candidates.iter().take(5).map(|c| &c.text).collect::<Vec<_>>()
        );

        // 2. wozaishishi 前 2 应包含 我再试试/我在试试，且不应出现 我在时时/我再时时
        let q_wzss = engine.query("wozaishishi", "", 10);
        let top2_wzss: Vec<&str> = q_wzss.candidates.iter().take(2).map(|c| c.text.as_str()).collect();
        assert!(
            top2_wzss.iter().any(|w| *w == "我再试试" || *w == "我在试试"),
            "wozaishishi 前 2 应含 我再试试/我在试试，实际 {:?}",
            q_wzss.candidates.iter().take(5).map(|c| &c.text).collect::<Vec<_>>()
        );
        assert!(
            !top2_wzss.iter().any(|w| *w == "我在时时" || *w == "我再时时"),
            "wozaishishi 前 2 不应含 我在时时/我再时时，实际 {top2_wzss:?}"
        );

        // 3. bugouzhun (有时候还是) Top1 应为 不够准
        let q_bgz = engine.query("bugouzhun", "有时候还是", 10);
        assert_eq!(
            q_bgz.candidates.first().map(|c| c.text.as_str()),
            Some("不够准"),
            "bugouzhun Top1 应为 不够准，实际 {:?}",
            q_bgz.candidates.iter().take(5).map(|c| &c.text).collect::<Vec<_>>()
        );

        // 4. 误选词退格回退权重测试
        engine.commit_with_context("唱词句", "chang ci ju", "我刚才打了").unwrap();
        let q_before = engine.query("changciju", "我刚才打了", 8);
        assert_eq!(q_before.candidates.first().map(|c| c.text.as_str()), Some("唱词句"));

        assert!(engine.revert_commit_with_context("唱词句", "chang ci ju", "我刚才打了").unwrap());
        let q_after = engine.query("changciju", "我刚才打了", 8);
        assert_ne!(
            q_after.candidates.first().map(|c| c.text.as_str()),
            Some("唱词句"),
            "回退误选词后 唱词句 应降权让位，实际 {:?}",
            q_after.candidates.iter().take(5).map(|c| &c.text).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_english_prediction_correction_and_next_word() {
        let assets = workspace_assets_dir();
        if !assets.join("pureboard.pbdc").exists() || !assets.join("pureboard_lm.pblm").exists() {
            return;
        }
        let mut engine = PureBoardEngine::load(&assets, None, "unit-test-en").unwrap();
        if engine.lexicon.english_word_count() < 10_000 {
            return;
        }

        // 1. 前缀补全与智能大小写镜像
        let q_tr = engine.query_english("transf", "", 6);
        assert!(
            q_tr.candidates.iter().any(|c| c.text.eq_ignore_ascii_case("transformer") || c.text.eq_ignore_ascii_case("transfer")),
            "transf 应补全 transformer/transfer，实际 {:?}",
            q_tr.candidates.iter().map(|c| &c.text).collect::<Vec<_>>()
        );
        let q_tr_cap = engine.query_english("Transf", "", 6);
        assert!(
            q_tr_cap.candidates.iter().any(|c| c.text.starts_with('T')),
            "Transf 应镜像首字母大写，实际 {:?}",
            q_tr_cap.candidates.iter().map(|c| &c.text).collect::<Vec<_>>()
        );
        let q_gh = engine.query_english("gith", "", 6);
        assert_eq!(
            q_gh.candidates.first().map(|c| c.text.as_str()),
            Some("GitHub"),
            "gith 应优先保留品牌大小写 GitHub，实际 {:?}",
            q_gh.candidates.iter().map(|c| &c.text).collect::<Vec<_>>()
        );

        // 2. 1 步 Damerau-Levenshtein 拼写纠错
        assert!(
            engine.query_english("teh", "", 6).candidates.iter().any(|c| c.text == "the"),
            "teh 应纠错为 the"
        );
        assert!(
            engine.query_english("recieve", "", 6).candidates.iter().any(|c| c.text == "receive"),
            "recieve 应纠错为 receive"
        );

        // 3. 空格后下一词 Bigram 预测
        assert_eq!(
            engine.query_english("", "thank ", 5).candidates.first().map(|c| c.text.as_str()),
            Some("you")
        );
        assert_eq!(
            engine.query_english("", "machine ", 5).candidates.first().map(|c| c.text.as_str()),
            Some("learning")
        );
        assert!(
            engine.query_english("forw", "looking ", 5).candidates.iter().any(|c| c.text == "forward")
        );

        // 4. 英文个人学习与退格回退权重
        engine.commit_with_context("PureBoard", "pureboard", "using").unwrap();
        assert_eq!(
            engine.query_english("pureb", "using ", 5).candidates.first().map(|c| c.text.as_str()),
            Some("PureBoard")
        );
        assert!(engine.revert_commit_with_context("PureBoard", "pureboard", "using").unwrap());
    }
}
