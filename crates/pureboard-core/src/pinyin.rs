//! 纯全拼切分引擎：支持全拼、首字母简拼、全简混拼与英文大小写感知直通。

/// 标准汉语拼音全拼合法音节集合（含常用零声母与鼻韵母，按字典序排列以便二分查找）。
const VALID_SYLLABLES_SORTED: &[&str] = &[
    "a", "ai", "an", "ang", "ao", "ba", "bai", "ban", "bang", "bao", "bei", "ben", "beng", "bi",
    "bian", "biao", "bie", "bin", "bing", "bo", "bu", "ca", "cai", "can", "cang", "cao", "ce",
    "cen", "ceng", "cha", "chai", "chan", "chang", "chao", "che", "chen", "cheng", "chi", "chong",
    "chou", "chu", "chua", "chuai", "chuan", "chuang", "chui", "chun", "chuo", "ci", "cong", "cou",
    "cu", "cuan", "cui", "cun", "cuo", "da", "dai", "dan", "dang", "dao", "de", "dei", "den",
    "deng", "di", "dia", "dian", "diao", "die", "ding", "diu", "dong", "dou", "du", "duan", "dui",
    "dun", "duo", "e", "ei", "en", "eng", "er", "fa", "fan", "fang", "fei", "fen", "feng", "fo",
    "fou", "fu", "ga", "gai", "gan", "gang", "gao", "ge", "gei", "gen", "geng", "gong", "gou",
    "gu", "gua", "guai", "guan", "guang", "gui", "gun", "guo", "ha", "hai", "han", "hang", "hao",
    "he", "hei", "hen", "heng", "hong", "hou", "hu", "hua", "huai", "huan", "huang", "hui", "hun",
    "huo", "ji", "jia", "jian", "jiang", "jiao", "jie", "jin", "jing", "jiong", "jiu", "ju", "juan",
    "jue", "jun", "ka", "kai", "kan", "kang", "kao", "ke", "kei", "ken", "keng", "kong", "kou",
    "ku", "kua", "kuai", "kuan", "kuang", "kui", "kun", "kuo", "la", "lai", "lan", "lang", "lao",
    "le", "lei", "leng", "li", "lia", "lian", "liang", "liao", "lie", "lin", "ling", "liu", "lo",
    "long", "lou", "lu", "luan", "lun", "luo", "lv", "lve", "ma", "mai", "man", "mang", "mao",
    "me", "mei", "men", "meng", "mi", "mian", "miao", "mie", "min", "ming", "miu", "mo", "mou",
    "mu", "na", "nai", "nan", "nang", "nao", "ne", "nei", "nen", "neng", "ni", "nian", "niang",
    "niao", "nie", "nin", "ning", "niu", "nong", "nou", "nu", "nuan", "nuo", "nv", "nve", "o",
    "ou", "pa", "pai", "pan", "pang", "pao", "pei", "pen", "peng", "pi", "pian", "piao", "pie",
    "pin", "ping", "po", "pou", "pu", "qi", "qia", "qian", "qiang", "qiao", "qie", "qin", "qing",
    "qiong", "qiu", "qu", "quan", "que", "qun", "ran", "rang", "rao", "re", "ren", "reng", "ri",
    "rong", "rou", "ru", "rua", "ruan", "rui", "run", "ruo", "sa", "sai", "san", "sang", "sao",
    "se", "sen", "seng", "sha", "shai", "shan", "shang", "shao", "she", "shei", "shen", "sheng",
    "shi", "shou", "shu", "shua", "shuai", "shuan", "shuang", "shui", "shun", "shuo", "si",
    "song", "sou", "su", "suan", "sui", "sun", "suo", "ta", "tai", "tan", "tang", "tao", "te",
    "teng", "ti", "tian", "tiao", "tie", "ting", "tong", "tou", "tu", "tuan", "tui", "tun", "tuo",
    "wa", "wai", "wan", "wang", "wei", "wen", "weng", "wo", "wu", "xi", "xia", "xian", "xiang",
    "xiao", "xie", "xin", "xing", "xiong", "xiu", "xu", "xuan", "xue", "xun", "ya", "yan", "yang",
    "yao", "ye", "yi", "yin", "ying", "yo", "yong", "you", "yu", "yuan", "yue", "yun", "za", "zai",
    "zan", "zang", "zao", "ze", "zei", "zen", "zeng", "zha", "zhai", "zhan", "zhang", "zhao",
    "zhe", "zhei", "zhen", "zheng", "zhi", "zhong", "zhou", "zhu", "zhua", "zhuai", "zhuan",
    "zhuang", "zhui", "zhun", "zhuo", "zi", "zong", "zou", "zu", "zuan", "zui", "zun", "zuo",
];

/// 判断字符串是否为标准完整音节。
#[inline]
pub fn is_valid_syllable(s: &str) -> bool {
    VALID_SYLLABLES_SORTED.binary_search(&s).is_ok()
}

/// 若字符串为标准完整音节，返回静态生命周期切片。
#[inline]
pub fn static_syllable(s: &str) -> Option<&'static str> {
    VALID_SYLLABLES_SORTED
        .binary_search(&s)
        .ok()
        .map(|idx| VALID_SYLLABLES_SORTED[idx])
}

/// 查找所有以指定前缀开头的合法全拼音节（用于声母简拼/半截音节单字召回）。
pub fn syllables_with_prefix(prefix: &str) -> Vec<&'static str> {
    if prefix.is_empty() {
        return Vec::new();
    }
    VALID_SYLLABLES_SORTED
        .iter()
        .copied()
        .filter(|syl| syl.starts_with(prefix))
        .collect()
}

/// 单个切分令牌，区分完整音节、半截前缀/简拼首字母以及原始输入中的消费结束字符偏移。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinyinToken {
    pub text: String,
    pub is_full_syllable: bool,
    pub raw_end: usize,
}

/// 将切分后的拼音序列格式化为带隔音符的预览串（如 `ha'ji'mi`）。
pub fn format_segmented_pinyin(tokens: &[PinyinToken]) -> String {
    tokens
        .iter()
        .map(|t| t.text.as_str())
        .collect::<Vec<_>>()
        .join("'")
}

/// 切分一段仅包含 `a-z` 与 `'` 的全拼/简拼/混拼串，返回按“全拼优先且总令牌数最少”排序的多路切分结果。
pub fn segment_pinyin(raw: &str, max_paths: usize) -> Vec<Vec<PinyinToken>> {
    let chars: Vec<char> = raw.chars().collect();
    let total_chars = chars.len();
    if total_chars == 0 {
        return Vec::new();
    }

    // 切分连续英文字母块，并将紧随每块后的 `'` 分隔符并入该块尾部偏移
    let mut chunks: Vec<(String, usize, usize)> = Vec::new();
    let mut idx = 0usize;
    while idx < total_chars {
        if !chars[idx].is_ascii_alphabetic() {
            idx += 1;
            continue;
        }
        let start = idx;
        let mut s = String::new();
        while idx < total_chars && chars[idx].is_ascii_alphabetic() {
            s.push(chars[idx].to_ascii_lowercase());
            idx += 1;
        }
        while idx < total_chars && !chars[idx].is_ascii_alphabetic() {
            idx += 1;
        }
        chunks.push((s, start, idx));
    }

    if chunks.is_empty() {
        return Vec::new();
    }

    let mut combined: Vec<Vec<PinyinToken>> = vec![Vec::new()];
    for (idx, (chunk, raw_start, end_after_seps)) in chunks.iter().enumerate() {
        let is_last = idx + 1 == chunks.len();
        let chunk_paths = segment_single_chunk(chunk, *raw_start, *end_after_seps, is_last, max_paths);
        if chunk_paths.is_empty() {
            return Vec::new();
        }
        let mut next = Vec::new();
        'outer: for prefix in &combined {
            for cp in &chunk_paths {
                let mut merged = prefix.clone();
                merged.extend(cp.iter().cloned());
                next.push(merged);
                if next.len() >= max_paths {
                    break 'outer;
                }
            }
        }
        combined = next;
    }
    combined
}

/// 对不含 `'` 的连续字母串切分，支持：
/// 1) 标准全拼切分（如 `suanfudebenzhengzhi`）
/// 2) 混拼（如 `suanfdbzz`：`suan` 全拼 + `f/d/b/z/z` 首字母简拼）
/// 3) 末尾尚未打完的前缀容错
fn segment_single_chunk(
    chunk: &str,
    raw_start: usize,
    end_after_seps: usize,
    allow_trailing_partial: bool,
    max_paths: usize,
) -> Vec<Vec<PinyinToken>> {
    let bytes = chunk.as_bytes();
    let n = bytes.len();
    // (代价分, token 序列) — 全拼音节代价远低于简拼字母，确保全拼路径始终优先
    let mut results: Vec<(i32, Vec<PinyinToken>)> = Vec::new();

    #[allow(clippy::too_many_arguments)]
    fn dfs(
        chunk: &str,
        raw_start: usize,
        end_after_seps: usize,
        pos: usize,
        n: usize,
        allow_trailing_partial: bool,
        acc: &mut Vec<PinyinToken>,
        cost: i32,
        results: &mut Vec<(i32, Vec<PinyinToken>)>,
        limit: usize,
    ) {
        if results.len() >= limit {
            return;
        }
        if pos == n {
            results.push((cost, acc.clone()));
            return;
        }

        // 1. 优先尝试 6..1 字母的完整音节匹配
        let max_end = (pos + 6).min(n);
        let mut matched_full = false;
        for end in (pos + 1..=max_end).rev() {
            let sub = &chunk[pos..end];
            if is_valid_syllable(sub) {
                matched_full = true;
                let raw_end = if end == n { end_after_seps } else { raw_start + end };
                acc.push(PinyinToken {
                    text: sub.to_string(),
                    is_full_syllable: true,
                    raw_end,
                });
                // 每个完整音节计 10 基础代价
                dfs(
                    chunk,
                    raw_start,
                    end_after_seps,
                    end,
                    n,
                    allow_trailing_partial,
                    acc,
                    cost + 10,
                    results,
                    limit,
                );
                acc.pop();
            }
        }

        // 2. 允许任意位置作为双拼声母(zh/ch/sh)或单字母简拼声母（支持全简混拼如 suanfdbzz）
        // 注意：为避免无效字母(i/u/v)误匹配，要求必须是有效拼音前缀字母
        let ch = chunk.as_bytes()[pos];
        if !matches!(ch, b'i' | b'u' | b'v') {
            // 若是末尾尚未打完的半截前缀（如 zh / ch / sh 或 gu）
            if allow_trailing_partial && !matched_full && pos + 2 <= n && n - pos <= 5 {
                let tail = &chunk[pos..];
                if VALID_SYLLABLES_SORTED.iter().any(|syl| syl.starts_with(tail)) {
                    acc.push(PinyinToken {
                        text: tail.to_string(),
                        is_full_syllable: false,
                        raw_end: end_after_seps,
                    });
                    results.push((cost + 14, acc.clone()));
                    acc.pop();
                    return;
                }
            }

            // 单声母简拼回退，加较大代价 (26)，仅在无法全拼或用户确实输入简拼/混拼时启用
            if !matched_full || n <= 8 {
                let end = pos + 1;
                let raw_end = if end == n { end_after_seps } else { raw_start + end };
                acc.push(PinyinToken {
                    text: chunk[pos..end].to_string(),
                    is_full_syllable: false,
                    raw_end,
                });
                dfs(
                    chunk,
                    raw_start,
                    end_after_seps,
                    end,
                    n,
                    allow_trailing_partial,
                    acc,
                    cost + 26,
                    results,
                    limit,
                );
                acc.pop();
            }
        }
    }

    let mut acc = Vec::with_capacity(n);
    dfs(
        chunk,
        raw_start,
        end_after_seps,
        0,
        n,
        allow_trailing_partial,
        &mut acc,
        0,
        &mut results,
        max_paths * 8,
    );

    if results.is_empty() {
        return Vec::new();
    }

    results.sort_by_key(|(cost, path)| (*cost, path.len()));
    let best_cost = results[0].0;
    // 只保留与最优代价接近的切分路径（如 fang'an 与 fan'gan 均完全同代价）
    let mut dedup: Vec<Vec<PinyinToken>> = Vec::new();
    for (cost, path) in results {
        if cost > best_cost + 16 && !dedup.is_empty() {
            break;
        }
        if !dedup.contains(&path) {
            dedup.push(path);
            if dedup.len() >= max_paths {
                break;
            }
        }
    }
    dedup
}

/// 判断给定拼音令牌序列是否包含简拼/半截声母。
pub fn has_partial_token(tokens: &[PinyinToken]) -> bool {
    tokens.iter().any(|t| !t.is_full_syllable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_full_and_ambiguous_pinyin_segmentation() {
        let paths = segment_pinyin("fangan", 6);
        let texts: Vec<Vec<&str>> = paths
            .iter()
            .map(|p| p.iter().map(|t| t.text.as_str()).collect())
            .collect();
        assert!(texts.contains(&vec!["fang", "an"]));
        assert!(texts.contains(&vec!["fan", "gan"]));
    }

    #[test]
    fn test_abbr_and_mixed_pinyin_segmentation() {
        let mixed = segment_pinyin("suanfdbzz", 4);
        assert!(!mixed.is_empty());
        assert_eq!(mixed[0][0].text, "suan");
        assert!(mixed[0][0].is_full_syllable);

        let abbr = segment_pinyin("jsj", 4);
        assert!(!abbr.is_empty());
        assert_eq!(
            abbr[0].iter().map(|t| t.text.as_str()).collect::<Vec<_>>(),
            vec!["j", "s", "j"]
        );
    }

    #[test]
    fn test_token_raw_end_and_apostrophe_consumption() {
        let hjm = segment_pinyin("hajimi", 4);
        assert_eq!(format_segmented_pinyin(&hjm[0]), "ha'ji'mi");
        let ends: Vec<usize> = hjm[0].iter().map(|t| t.raw_end).collect();
        assert_eq!(ends, vec![2, 4, 6]);

        let xian = segment_pinyin("xi'an", 4);
        assert_eq!(xian[0][0].text, "xi");
        assert_eq!(xian[0][0].raw_end, 3);
        assert_eq!(xian[0][1].text, "an");
        assert_eq!(xian[0][1].raw_end, 5);
    }
}
