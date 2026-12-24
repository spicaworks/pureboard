//! 七合一拼音拼写纠错引擎：
//! 1) QWERTY 物理邻键误触纠错（如 nihap -> nihao, hap -> hao, zem -> zen）
//! 2) 相邻双字母输入顺序颠倒（如 xainzai -> xianzai, hoa -> hao, shiu -> shui）
//! 3) 连续误重键折叠（如 niihao -> nihao, haa -> ha, shhi -> shi）
//! 4) 南方模糊音双向映射 + ue<->ve（z/zh, c/ch, s/sh, an/ang, en/eng, in/ing, ian/iang, uan/uang）
//! 5) 漏打 1 字母补全（如 she -> shen, zong -> zhong, yijng -> jing）
//! 6) 多按 1 个物理邻键删除（如 nij -> ni, mern -> men）
//! 7) 跨音节边界相邻字母换位（如 womnequchifan -> womenquchifan, zhdiaole -> zhidaole）

use crate::pinyin::{has_partial_token, segment_pinyin, static_syllable, PinyinToken};
use std::collections::HashMap;

const PENALTY_UE_VE: f64 = 1_500.0;
const PENALTY_FUZZY_SINGLE: f64 = 9_500.0;
const PENALTY_FUZZY_DOUBLE: f64 = 13_500.0;
const PENALTY_DEDUP: f64 = 10_500.0;
const PENALTY_CROSS_SWAP: f64 = 10_500.0;
const PENALTY_TRANSPOSITION: f64 = 11_000.0;
const PENALTY_MISSING_CHAR_HIGH: f64 = 11_500.0;
const PENALTY_MISSING_CHAR_LOW: f64 = 13_800.0;
const PENALTY_EXTRA_NEIGHBOR: f64 = 12_500.0;
const PENALTY_NEIGHBOR_OR_MISSING: f64 = 14_500.0;

#[inline]
fn qwerty_neighbors(ch: u8) -> &'static [u8] {
    match ch {
        b'q' => b"wa",
        b'w' => b"qesa",
        b'e' => b"wrds",
        b'r' => b"etdf",
        b't' => b"ryfg",
        b'y' => b"tugh",
        b'u' => b"yijh",
        b'i' => b"uojk",
        b'o' => b"ipkl",
        b'p' => b"ol",
        b'a' => b"qwsz",
        b's' => b"awedxz",
        b'd' => b"serfcx",
        b'f' => b"drtgvc",
        b'g' => b"ftyhbv",
        b'h' => b"gyujnb",
        b'j' => b"huikmn",
        b'k' => b"jiolm",
        b'l' => b"kop",
        b'z' => b"asx",
        b'x' => b"zsdc",
        b'c' => b"xdfv",
        b'v' => b"cfgb",
        b'b' => b"vghn",
        b'n' => b"bhjm",
        b'm' => b"njk",
        _ => b"",
    }
}

fn generate_fuzzy_nasals(base: &str) -> Vec<String> {
    let mut finals = Vec::new();
    if let Some(stem) = base.strip_suffix("iang") {
        finals.push(format!("{stem}ian"));
    } else if let Some(stem) = base.strip_suffix("ian") {
        finals.push(format!("{stem}iang"));
    } else if let Some(stem) = base.strip_suffix("uang") {
        finals.push(format!("{stem}uan"));
    } else if let Some(stem) = base.strip_suffix("uan") {
        finals.push(format!("{stem}uang"));
    } else if let Some(stem) = base.strip_suffix("ang") {
        finals.push(format!("{stem}an"));
    } else if let Some(stem) = base.strip_suffix("an") {
        finals.push(format!("{stem}ang"));
    } else if let Some(stem) = base.strip_suffix("eng") {
        finals.push(format!("{stem}en"));
    } else if let Some(stem) = base.strip_suffix("en") {
        finals.push(format!("{stem}eng"));
    } else if let Some(stem) = base.strip_suffix("ing") {
        finals.push(format!("{stem}in"));
    } else if let Some(stem) = base.strip_suffix("in") {
        finals.push(format!("{stem}ing"));
    }
    finals
}

/// 为单个字母片段生成可能的纠错或模糊音合法音节、惩罚权重以及是否属于纯模糊音。
pub fn typo_syllable_variants(sub: &str) -> Vec<(&'static str, f64, bool)> {
    let len = sub.len();
    if len == 0 || len > 7 || !sub.bytes().all(|b| b.is_ascii_lowercase()) {
        return Vec::new();
    }

    let mut hits: HashMap<&'static str, (f64, bool)> = HashMap::new();
    let record = |map: &mut HashMap<&'static str, (f64, bool)>, cand: &str, penalty: f64, is_fuzzy: bool| {
        if let Some(static_syl) = static_syllable(cand) {
            map.entry(static_syl)
                .and_modify(|old| {
                    if penalty < old.0 {
                        *old = (penalty, is_fuzzy);
                    }
                })
                .or_insert((penalty, is_fuzzy));
        }
    };

    // 1. ue <-> ve 兼容 (lue/nue -> lve/nve)
    if let Some(stem) = sub.strip_suffix("ue") {
        if matches!(stem, "l" | "n") {
            record(&mut hits, &format!("{stem}ve"), PENALTY_UE_VE, true);
        }
    }

    // 2. 平翘舌 (z/zh, c/ch, s/sh) 与前后鼻音 (an/ang, en/eng, in/ing, ian/iang, uan/uang) 双向模糊
    let toggled_initial = if sub.starts_with("zh") || sub.starts_with("ch") || sub.starts_with("sh") {
        let mut s = String::with_capacity(len);
        s.push_str(&sub[..1]);
        s.push_str(&sub[2..]);
        Some(s)
    } else if sub.starts_with('z') || sub.starts_with('c') || sub.starts_with('s') {
        let mut s = String::with_capacity(len + 1);
        s.push_str(&sub[..1]);
        s.push('h');
        s.push_str(&sub[1..]);
        Some(s)
    } else {
        None
    };

    if let Some(ref init_swapped) = toggled_initial {
        record(&mut hits, init_swapped, PENALTY_FUZZY_SINGLE, true);
        for dbl in generate_fuzzy_nasals(init_swapped) {
            record(&mut hits, &dbl, PENALTY_FUZZY_DOUBLE, true);
        }
    }
    for nasal_swapped in generate_fuzzy_nasals(sub) {
        record(&mut hits, &nasal_swapped, PENALTY_FUZZY_SINGLE, true);
    }

    let bytes = sub.as_bytes();

    // 3. 连续重键折叠 (nii -> ni, haa -> ha, shhi -> shi)
    if len >= 3 {
        for i in 0..(len - 1) {
            if bytes[i] == bytes[i + 1] {
                let mut cand = Vec::with_capacity(len - 1);
                cand.extend_from_slice(&bytes[..i]);
                cand.extend_from_slice(&bytes[(i + 1)..]);
                if let Ok(s) = std::str::from_utf8(&cand) {
                    record(&mut hits, s, PENALTY_DEDUP, false);
                }
            }
        }
    }

    // 4. 相邻双字母顺序颠倒 (shiu -> shui, xain -> xian, hoa -> hao, jinag -> jiang, hsui -> shui)
    if len >= 2 {
        for i in 0..(len - 1) {
            if bytes[i] != bytes[i + 1] {
                let mut cand = bytes.to_vec();
                cand.swap(i, i + 1);
                if let Ok(s) = std::str::from_utf8(&cand) {
                    record(&mut hits, s, PENALTY_TRANSPOSITION, false);
                }
            }
        }
    }

    // 5. 漏打 1 字母补全 (she -> shen, zong -> zhong, jng -> jing, sho -> shuo)
    if (2..=5).contains(&len) {
        let inserts: &[(u8, f64)] = if len >= 3 {
            &[
                (b'n', PENALTY_MISSING_CHAR_HIGH),
                (b'g', PENALTY_MISSING_CHAR_HIGH),
                (b'h', PENALTY_MISSING_CHAR_HIGH),
                (b'i', PENALTY_MISSING_CHAR_LOW),
                (b'u', PENALTY_MISSING_CHAR_LOW),
                (b'a', PENALTY_MISSING_CHAR_LOW),
                (b'e', PENALTY_MISSING_CHAR_LOW),
                (b'o', PENALTY_MISSING_CHAR_LOW),
            ]
        } else {
            &[
                (b'n', PENALTY_MISSING_CHAR_HIGH),
                (b'g', PENALTY_MISSING_CHAR_HIGH),
                (b'h', PENALTY_MISSING_CHAR_HIGH),
            ]
        };
        for &(ins, pen) in inserts {
            for pos in 1..=len {
                let mut cand = Vec::with_capacity(len + 1);
                cand.extend_from_slice(&bytes[..pos]);
                cand.push(ins);
                cand.extend_from_slice(&bytes[pos..]);
                if let Ok(s) = std::str::from_utf8(&cand) {
                    record(&mut hits, s, pen, false);
                }
            }
        }
    }

    // 6. 多按 1 个物理邻键删除 (nij -> ni, mern -> men)
    if (3..=7).contains(&len) {
        for i in 0..len {
            let cur = bytes[i];
            let adj_prev = i > 0 && qwerty_neighbors(bytes[i - 1]).contains(&cur);
            let adj_next = i + 1 < len && qwerty_neighbors(bytes[i + 1]).contains(&cur);
            if adj_prev || adj_next {
                let mut cand = Vec::with_capacity(len - 1);
                cand.extend_from_slice(&bytes[..i]);
                cand.extend_from_slice(&bytes[(i + 1)..]);
                if let Ok(s) = std::str::from_utf8(&cand) {
                    record(&mut hits, s, PENALTY_EXTRA_NEIGHBOR, false);
                }
            }
        }
    }

    // 7. QWERTY 物理邻键替换 (hap -> hao, no -> ni, zem -> zen) 及常见 ung -> uang/ong 漏字母
    if len >= 2 {
        for i in 0..len {
            for &nb in qwerty_neighbors(bytes[i]) {
                let mut cand = bytes.to_vec();
                cand[i] = nb;
                if let Ok(s) = std::str::from_utf8(&cand) {
                    record(&mut hits, s, PENALTY_NEIGHBOR_OR_MISSING, false);
                }
            }
        }
    }
    if let Some(stem) = sub.strip_suffix("ung") {
        record(&mut hits, &format!("{stem}uang"), PENALTY_NEIGHBOR_OR_MISSING, false);
        record(&mut hits, &format!("{stem}ong"), PENALTY_NEIGHBOR_OR_MISSING, false);
    }

    hits.remove(sub);

    let mut out: Vec<(&'static str, f64, bool)> = hits
        .into_iter()
        .map(|(syl, (pen, is_fuzzy))| (syl, pen, is_fuzzy))
        .collect();
    out.sort_by(|a, b| {
        a.1.partial_cmp(&b.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(b.0))
    });
    out
}

/// 在仅包含小写字母且长度在 2..=32 的连续输入上搜索含 `1..=2` 处纠错（含跨音节换位）的完整全拼音节切分路径。
/// 返回 `(总惩罚, 是否纯南方模糊音/ue-ve, 音节序列)`。
pub fn segment_typo_paths(raw: &str, max_paths: usize) -> Vec<(f64, bool, Vec<PinyinToken>)> {
    if max_paths == 0 {
        return Vec::new();
    }
    if !raw.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Vec::new();
    }
    let lower = raw.to_ascii_lowercase();
    let n = lower.len();
    if !(2..=32).contains(&n) {
        return Vec::new();
    }

    #[derive(Clone)]
    struct DpPath {
        typo_count: u8,
        all_fuzzy: bool,
        penalty: f64,
        tokens: Vec<PinyinToken>,
    }

    let mut cross_swap_hits: Vec<DpPath> = Vec::new();
    // 优先执行跨音节边界相邻字母换位探测（极速救回 womnequchifan / jintaintianqi / zhdiaole / kyei）
    if n >= 4 {
        let b = lower.as_bytes();
        for i in 0..(n - 1) {
            if b[i] == b[i + 1] {
                continue;
            }
            let mut swapped_bytes = b.to_vec();
            swapped_bytes.swap(i, i + 1);
            if let Ok(swapped) = std::str::from_utf8(&swapped_bytes) {
                let valid: Vec<Vec<PinyinToken>> = segment_pinyin(swapped, 2)
                    .into_iter()
                    .filter(|toks| !has_partial_token(toks) && toks.iter().all(|t| t.is_full_syllable))
                    .collect();
                if let Some(min_toks) = valid.iter().map(|t| t.len()).min() {
                    for toks in valid {
                        if toks.len() == min_toks {
                            cross_swap_hits.push(DpPath {
                                typo_count: 1,
                                all_fuzzy: false,
                                penalty: PENALTY_CROSS_SWAP,
                                tokens: toks,
                            });
                        }
                    }
                }
            }
        }
    }

    // dp[pos] 按 typo_count (0, 1, 2) 分别保留若干最优前驱状态
    let mut dp: Vec<Vec<DpPath>> = vec![Vec::new(); n + 1];
    dp[0].push(DpPath {
        typo_count: 0,
        all_fuzzy: true,
        penalty: 0.0,
        tokens: Vec::new(),
    });

    for pos in 0..n {
        if dp[pos].is_empty() {
            continue;
        }
        // 对每个 pos 先剪枝避免组合爆炸（每种 typo_count 最多保留 6 条最紧凑路径）
        dp[pos].sort_by(|a, b| {
            a.penalty
                .partial_cmp(&b.penalty)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.tokens.len().cmp(&b.tokens.len()))
        });
        let mut current_states = Vec::new();
        let mut counts = [0usize; 3];
        for st in dp[pos].drain(..) {
            let tc = st.typo_count as usize;
            if tc <= 2 && counts[tc] < 6 {
                counts[tc] += 1;
                current_states.push(st);
            }
        }

        // 1. 尝试精确全拼切片（无额外惩罚）
        let max_exact_end = (pos + 6).min(n);
        for end in (pos + 1..=max_exact_end).rev() {
            let sub = &lower[pos..end];
            if let Some(syl) = static_syllable(sub) {
                for prev in &current_states {
                    let mut next_tokens = prev.tokens.clone();
                    next_tokens.push(PinyinToken {
                        text: syl.to_string(),
                        is_full_syllable: true,
                        raw_end: end,
                    });
                    dp[end].push(DpPath {
                        typo_count: prev.typo_count,
                        all_fuzzy: prev.all_fuzzy,
                        penalty: prev.penalty,
                        tokens: next_tokens,
                    });
                }
            }
        }

        // 2. 若当前已容错次数 < 2，尝试该片段的拼写/模糊音容错切片
        let max_typo_end = (pos + 7).min(n);
        for end in (pos + 2..=max_typo_end).rev() {
            let sub = &lower[pos..end];
            let variants = typo_syllable_variants(sub);
            if variants.is_empty() {
                continue;
            }
            // 每个切片保留前 5 个最有可能的音节变体，控制搜索分支
            for (syl, step_pen, is_fuzzy) in variants.into_iter().take(5) {
                for prev in &current_states {
                    if prev.typo_count >= 2 {
                        continue;
                    }
                    let mut next_tokens = prev.tokens.clone();
                    next_tokens.push(PinyinToken {
                        text: syl.to_string(),
                        is_full_syllable: true,
                        raw_end: end,
                    });
                    dp[end].push(DpPath {
                        typo_count: prev.typo_count + 1,
                        all_fuzzy: prev.all_fuzzy && is_fuzzy,
                        penalty: prev.penalty + step_pen,
                        tokens: next_tokens,
                    });
                }
            }
        }
    }

    let mut finished: Vec<DpPath> = dp
        .pop()
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.typo_count >= 1)
        .collect();
    finished.extend(cross_swap_hits);

    finished.sort_by(|a, b| {
        a.penalty
            .partial_cmp(&b.penalty)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.tokens.len().cmp(&b.tokens.len()))
    });

    let mut out: Vec<(f64, bool, Vec<PinyinToken>)> = Vec::new();
    for item in finished {
        let already = out.iter().any(|(_, _, existing)| {
            existing.len() == item.tokens.len()
                && existing
                    .iter()
                    .zip(item.tokens.iter())
                    .all(|(x, y)| x.text == y.text)
        });
        if !already {
            out.push((item.penalty, item.all_fuzzy, item.tokens));
            if out.len() >= max_paths {
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_typo_variants_coverage() {
        let nihap = segment_typo_paths("nihap", 6);
        assert!(nihap.iter().any(|(_, fz, p)| !fz && p.iter().map(|t| t.text.as_str()).collect::<Vec<_>>() == vec!["ni", "hao"]));

        let xainzai = segment_typo_paths("xainzai", 6);
        assert!(xainzai.iter().any(|(_, _, p)| p.iter().map(|t| t.text.as_str()).collect::<Vec<_>>() == vec!["xian", "zai"]));

        let niihao = segment_typo_paths("niihao", 6);
        assert!(niihao.iter().any(|(_, _, p)| p.iter().map(|t| t.text.as_str()).collect::<Vec<_>>() == vec!["ni", "hao"]));

        let beijin = segment_typo_paths("beijin", 6);
        assert!(beijin.iter().any(|(_, fz, p)| *fz && p.iter().map(|t| t.text.as_str()).collect::<Vec<_>>() == vec!["bei", "jing"]));

        let zidao = segment_typo_paths("zidao", 6);
        assert!(zidao.iter().any(|(_, fz, p)| *fz && p.iter().map(|t| t.text.as_str()).collect::<Vec<_>>() == vec!["zhi", "dao"]));

        let hoa = segment_typo_paths("hoa", 6);
        assert!(hoa.iter().any(|(_, _, p)| p.iter().map(|t| t.text.as_str()).collect::<Vec<_>>() == vec!["hao"]));

        // 漏键纠错（sheme -> shen me, yijng -> yi jing, sho -> shuo）
        let sheme = segment_typo_paths("sheme", 8);
        assert!(sheme.iter().any(|(_, _, p)| p.iter().map(|t| t.text.as_str()).collect::<Vec<_>>() == vec!["shen", "me"]));
        let yijng = segment_typo_paths("yijng", 8);
        assert!(yijng.iter().any(|(_, _, p)| p.iter().map(|t| t.text.as_str()).collect::<Vec<_>>() == vec!["yi", "jing"]));
        let sho = segment_typo_paths("sho", 8);
        assert!(sho.iter().any(|(_, _, p)| p.iter().map(|t| t.text.as_str()).collect::<Vec<_>>() == vec!["shuo"]));

        // 多按物理邻键删除（nijhao -> ni hao, womern -> wo men）
        let nijhao = segment_typo_paths("nijhao", 8);
        assert!(nijhao.iter().any(|(_, _, p)| p.iter().map(|t| t.text.as_str()).collect::<Vec<_>>() == vec!["ni", "hao"]));
        let womern = segment_typo_paths("womern", 8);
        assert!(womern.iter().any(|(_, _, p)| p.iter().map(|t| t.text.as_str()).collect::<Vec<_>>() == vec!["wo", "men"]));

        // 跨音节边界换位整句（womnequchifan / jintaintianqi / zhdiaole）
        let womne = segment_typo_paths("womnequchifan", 8);
        assert!(womne.iter().any(|(_, _, p)| p.iter().map(|t| t.text.as_str()).collect::<Vec<_>>() == vec!["wo", "men", "qu", "chi", "fan"]));
        let jintain = segment_typo_paths("jintaintianqi", 8);
        assert!(jintain.iter().any(|(_, _, p)| p.iter().map(|t| t.text.as_str()).collect::<Vec<_>>() == vec!["jin", "tian", "tian", "qi"]));
        let zhdiaole = segment_typo_paths("zhdiaole", 8);
        assert!(zhdiaole.iter().any(|(_, _, p)| p.iter().map(|t| t.text.as_str()).collect::<Vec<_>>() == vec!["zhi", "dao", "le"]));

        // 单音节换位 laing -> 只保留最紧凑 ["liang"]，不再拆出 ["li", "ang"]
        let laing = segment_typo_paths("laing", 8);
        assert!(laing.iter().any(|(_, _, p)| p.iter().map(|t| t.text.as_str()).collect::<Vec<_>>() == vec!["liang"]));
        assert!(!laing.iter().any(|(_, _, p)| p.iter().map(|t| t.text.as_str()).collect::<Vec<_>>() == vec!["li", "ang"]));
    }
}
