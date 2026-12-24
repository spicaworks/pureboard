//! PureBoard 英文预测辅助模块：高频英文下一词 Bigram 搭配表、上下文尾词提取与智能大小写镜像。

/// 高频英文 2-gram 搭配表（覆盖日常沟通、职场邮件、软件工程与学术写作）。
/// 每项为 `(前词小写, &[(推荐后词, 搭配加分)])`。
const STATIC_ENGLISH_BIGRAMS: &[(&str, &[(&str, f64)])] = &[
    ("i", &[("am", 18000.0), ("have", 16000.0), ("will", 15000.0), ("think", 14500.0), ("would", 14000.0)]),
    ("you", &[("can", 17000.0), ("are", 16500.0), ("have", 15000.0), ("want", 14000.0), ("need", 13500.0)]),
    ("we", &[("are", 17000.0), ("can", 16500.0), ("have", 15500.0), ("will", 15000.0), ("need", 14000.0)]),
    ("it", &[("is", 19000.0), ("was", 15500.0), ("will", 15000.0), ("works", 14000.0), ("should", 13500.0)]),
    ("this", &[("is", 19000.0), ("will", 15000.0), ("one", 14000.0), ("issue", 13500.0), ("way", 13000.0)]),
    ("that", &[("is", 18500.0), ("was", 15500.0), ("will", 14500.0), ("we", 13500.0), ("you", 13000.0)]),
    ("thank", &[("you", 26000.0), ("everyone", 15000.0), ("God", 13000.0)]),
    ("thanks", &[("for", 24000.0), ("a", 16000.0), ("so", 15000.0), ("again", 14000.0)]),
    ("looking", &[("forward", 26000.0), ("for", 19000.0), ("at", 18000.0), ("good", 14000.0)]),
    ("forward", &[("to", 26000.0)]),
    ("in", &[("the", 19500.0), ("order", 16500.0), ("addition", 15500.0), ("fact", 15000.0), ("this", 14000.0)]),
    ("for", &[("the", 19000.0), ("example", 17000.0), ("you", 16000.0), ("this", 15000.0), ("your", 14500.0)]),
    ("to", &[("the", 18500.0), ("be", 17000.0), ("do", 15000.0), ("make", 14500.0), ("get", 14000.0)]),
    ("of", &[("the", 20000.0), ("course", 17500.0), ("this", 15000.0), ("all", 14500.0), ("a", 14000.0)]),
    ("on", &[("the", 19500.0), ("this", 15000.0), ("my", 14000.0), ("your", 13500.0), ("time", 13000.0)]),
    ("at", &[("the", 19500.0), ("least", 17500.0), ("first", 16000.0), ("all", 15000.0), ("this", 13500.0)]),
    ("as", &[("well", 19500.0), ("soon", 18000.0), ("a", 17000.0), ("an", 15000.0), ("the", 14500.0)]),
    ("by", &[("the", 19000.0), ("default", 15500.0), ("design", 14000.0)]),
    ("with", &[("the", 19000.0), ("a", 16000.0), ("this", 15000.0), ("you", 14500.0)]),
    ("from", &[("the", 19500.0), ("this", 15000.0), ("my", 14000.0), ("now", 13500.0)]),
    ("would", &[("like", 22000.0), ("be", 19000.0), ("you", 17500.0), ("love", 14500.0)]),
    ("could", &[("you", 21000.0), ("be", 18000.0), ("not", 15000.0)]),
    ("should", &[("be", 22000.0), ("have", 16500.0), ("not", 15500.0)]),
    ("will", &[("be", 22000.0), ("have", 15500.0), ("not", 15000.0), ("make", 14000.0)]),
    ("can", &[("be", 20000.0), ("you", 17000.0), ("also", 15000.0), ("use", 14500.0)]),
    ("make", &[("sure", 25000.0), ("it", 17000.0), ("a", 16000.0), ("sense", 15500.0)]),
    ("let", &[("me", 25000.0), ("us", 21000.0), ("it", 14000.0)]),
    ("me", &[("know", 23000.0), ("check", 15000.0), ("a", 14000.0)]),
    ("please", &[("let", 21000.0), ("check", 18500.0), ("note", 18000.0), ("find", 16500.0), ("help", 15500.0)]),
    ("based", &[("on", 26000.0)]),
    ("according", &[("to", 26000.0)]),
    ("due", &[("to", 25000.0)]),
    ("instead", &[("of", 25000.0)]),
    ("because", &[("of", 21000.0), ("the", 16000.0), ("it", 15000.0)]),
    ("kind", &[("of", 24000.0)]),
    ("sort", &[("of", 24000.0)]),
    ("lot", &[("of", 25000.0)]),
    ("out", &[("of", 22000.0), ("there", 15000.0)]),
    ("up", &[("to", 21000.0), ("with", 16000.0)]),
    ("want", &[("to", 25000.0)]),
    ("need", &[("to", 25000.0)]),
    ("have", &[("to", 22000.0), ("a", 19000.0), ("been", 18000.0), ("the", 15500.0)]),
    ("going", &[("to", 25000.0)]),
    ("trying", &[("to", 25000.0)]),
    ("able", &[("to", 26000.0)]),
    ("used", &[("to", 23000.0), ("for", 19000.0), ("in", 17000.0)]),
    ("how", &[("to", 22000.0), ("are", 18500.0), ("about", 17000.0), ("do", 15500.0)]),
    ("what", &[("is", 22000.0), ("are", 18000.0), ("about", 16500.0), ("do", 15500.0)]),
    ("where", &[("is", 22000.0), ("are", 18000.0), ("to", 15500.0)]),
    ("when", &[("you", 19000.0), ("the", 18000.0), ("it", 16000.0)]),
    ("why", &[("is", 20000.0), ("not", 19000.0), ("are", 17000.0)]),
    ("good", &[("morning", 20000.0), ("afternoon", 17000.0), ("evening", 16500.0), ("idea", 16000.0), ("job", 15000.0)]),
    ("best", &[("regards", 22000.0), ("practices", 19000.0), ("way", 17000.0)]),
    ("no", &[("problem", 23000.0), ("worries", 19000.0), ("longer", 17000.0), ("matter", 16000.0)]),
    ("not", &[("only", 19500.0), ("sure", 18500.0), ("found", 17500.0), ("working", 16000.0)]),
    ("so", &[("far", 19000.0), ("much", 17500.0), ("that", 16500.0), ("good", 14500.0)]),
    ("very", &[("good", 19000.0), ("much", 18500.0), ("nice", 16500.0), ("important", 16000.0)]),
    ("more", &[("than", 22000.0), ("information", 17000.0), ("details", 16500.0)]),
    ("feel", &[("free", 24000.0), ("like", 19000.0)]),
    ("free", &[("to", 23000.0), ("and", 14000.0)]),
    ("machine", &[("learning", 26000.0)]),
    ("deep", &[("learning", 25000.0), ("dive", 17000.0)]),
    ("neural", &[("network", 25000.0), ("networks", 22000.0)]),
    ("natural", &[("language", 25000.0)]),
    ("language", &[("model", 24000.0), ("models", 21000.0), ("processing", 19000.0)]),
    ("large", &[("language", 22000.0), ("scale", 18000.0)]),
    ("open", &[("source", 25000.0), ("the", 16000.0)]),
    ("pull", &[("request", 26000.0), ("requests", 19000.0)]),
    ("merge", &[("request", 22000.0), ("conflict", 20000.0)]),
    ("input", &[("method", 25000.0), ("data", 16000.0)]),
    ("real", &[("time", 24000.0), ("world", 19000.0)]),
    ("user", &[("experience", 22000.0), ("interface", 21500.0), ("input", 17000.0)]),
    ("command", &[("line", 25000.0)]),
    ("operating", &[("system", 25000.0)]),
    ("source", &[("code", 25000.0)]),
    ("version", &[("control", 22000.0), ("number", 16500.0)]),
    ("unit", &[("test", 24000.0), ("tests", 21000.0)]),
    ("memory", &[("leak", 22000.0), ("usage", 21000.0), ("safety", 17000.0)]),
    ("error", &[("message", 22000.0), ("handling", 21000.0), ("code", 19000.0)]),
    ("first", &[("time", 19000.0), ("of", 17500.0), ("step", 16000.0)]),
    ("next", &[("step", 22000.0), ("time", 19500.0), ("week", 18000.0), ("word", 16500.0)]),
    ("last", &[("time", 20000.0), ("week", 18500.0), ("night", 17500.0)]),
    ("right", &[("now", 24000.0), ("away", 19500.0), ("click", 16500.0)]),
    ("high", &[("quality", 21000.0), ("level", 19500.0), ("performance", 18500.0)]),
    ("low", &[("latency", 23000.0), ("level", 20000.0)]),
    ("front", &[("end", 24000.0)]),
    ("back", &[("end", 22000.0), ("to", 19000.0)]),
    ("full", &[("stack", 21000.0), ("screen", 20000.0), ("path", 17000.0)]),
    ("get", &[("started", 21000.0), ("the", 17500.0), ("a", 16000.0)]),
    ("see", &[("you", 22000.0), ("the", 17000.0)]),
    ("talk", &[("to", 23000.0), ("soon", 19000.0)]),
    ("take", &[("a", 21000.0), ("care", 20000.0), ("effect", 16500.0)]),
    ("keep", &[("in", 20000.0), ("going", 18500.0), ("it", 17000.0)]),
    ("looks", &[("good", 24000.0), ("like", 22000.0), ("great", 19500.0)]),
    ("sounds", &[("good", 24000.0), ("great", 22000.0), ("like", 19000.0)]),
    ("hello", &[("world", 22000.0), ("everyone", 17000.0)]),
    ("well", &[("done", 22000.0), ("as", 19000.0)]),
    ("don't", &[("know", 22000.0), ("have", 19500.0), ("want", 18000.0), ("worry", 17500.0)]),
    ("i'm", &[("not", 20000.0), ("going", 18500.0), ("sure", 17000.0)]),
    ("it's", &[("a", 20000.0), ("not", 19000.0), ("been", 16500.0)]),
    ("let's", &[("go", 21000.0), ("see", 19000.0), ("try", 18000.0)]),
];

/// 判断字符串是否为干净的英文单词（长度 2..=32，全 ASCII 字母/连字符/撇号且至少含 2 个字母）。
#[inline]
pub fn is_clean_english_word(s: &str) -> bool {
    let len = s.len();
    if !(2..=32).contains(&len) {
        return false;
    }
    let bytes = s.as_bytes();
    if !bytes[0].is_ascii_alphabetic() {
        return false;
    }
    let mut alpha_cnt = 0usize;
    for &b in bytes {
        if b.is_ascii_alphabetic() {
            alpha_cnt += 1;
        } else if b != b'\'' && b != b'-' {
            return false;
        }
    }
    alpha_cnt >= 2
}

/// 从光标前文本提取最后一个纯英文词（小写）；紧贴句末标点或非英文字符则返回 `None`。
pub fn extract_last_english_word(context: &str) -> Option<String> {
    let trimmed = context.trim_end_matches(|c: char| c == ' ' || c == '\t');
    let last_ch = trimmed.chars().next_back()?;
    if !last_ch.is_ascii_alphabetic() && last_ch != '\'' && last_ch != '-' {
        return None;
    }
    let mut chars_rev: Vec<char> = Vec::with_capacity(24);
    for ch in trimmed.chars().rev() {
        if ch.is_ascii_alphabetic() || ch == '\'' || ch == '-' {
            chars_rev.push(ch);
            if chars_rev.len() >= 32 {
                break;
            }
        } else if ch.is_ascii_digit() || matches!(ch, '/' | '\\' | '.' | '@' | '_') {
            // 位于 URL / 路径 / 邮箱 / 变量名末尾时不做英文下一词预测
            return None;
        } else {
            break;
        }
    }
    if chars_rev.is_empty() {
        return None;
    }
    chars_rev.reverse();
    let word: String = chars_rev.into_iter().collect();
    // 兼容单字母代词 "i" / "a"
    if word.eq_ignore_ascii_case("i") || word.eq_ignore_ascii_case("a") || is_clean_english_word(&word) {
        Some(word.to_ascii_lowercase())
    } else {
        None
    }
}

/// 查询指定英文前词（小写）的静态高频下一词预测列表。
#[inline]
pub fn static_english_next_words(prev_lower: &str) -> &'static [(&'static str, f64)] {
    for &(prev, nexts) in STATIC_ENGLISH_BIGRAMS {
        if prev == prev_lower {
            return nexts;
        }
    }
    &[]
}

/// 查询指定英文二元搭配 `(prev_lower, cand_lower)` 的固定加分。
#[inline]
pub fn static_english_bigram_bonus(prev_lower: &str, cand_lower: &str) -> f64 {
    for &(next_word, bonus) in static_english_next_words(prev_lower) {
        if next_word.eq_ignore_ascii_case(cand_lower) {
            return bonus;
        }
    }
    0.0
}

/// 根据用户输入前缀的大小写风格镜像词典规范词：
/// - 若 `canonical` 含内部大写（如 `GitHub`、`macOS`、`TypeScript`、`PyTorch`、`API`），原样保留品牌/缩写大小写；
/// - 否则若前缀全大写（长度 >= 2），输出全大写；若首字母大写，输出首字母大写；若全小写，输出小写。
pub fn apply_case_style(input_prefix: &str, canonical: &str) -> String {
    if canonical.is_empty() {
        return String::new();
    }
    let has_inner_upper = canonical.chars().skip(1).any(|c| c.is_ascii_uppercase());
    if has_inner_upper {
        return canonical.to_string();
    }
    let prefix_chars: Vec<char> = input_prefix.chars().collect();
    if prefix_chars.is_empty() {
        return canonical.to_string();
    }
    let all_upper = prefix_chars.len() >= 2
        && prefix_chars
            .iter()
            .filter(|c| c.is_ascii_alphabetic())
            .all(|c| c.is_ascii_uppercase());
    if all_upper {
        return canonical.to_ascii_uppercase();
    }
    let first_upper = prefix_chars[0].is_ascii_uppercase();
    if first_upper {
        let mut chars = canonical.chars();
        if let Some(first) = chars.next() {
            let mut out = String::with_capacity(canonical.len());
            out.push(first.to_ascii_uppercase());
            out.extend(chars);
            return out;
        }
    }
    canonical.to_string()
}

/// 返回 ASCII 小写字母在 QWERTY 键盘上的邻键集合（供 1 步英文拼写纠错使用）。
#[inline]
pub fn qwerty_neighbors(ch: u8) -> &'static [u8] {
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
