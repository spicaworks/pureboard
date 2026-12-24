//! 以 `/` 引导的物理、量子力学、希腊字母与常用数学符号速输表。

/// 单条符号映射定义：(触发指令, 符号文本, 说明标签)
const SYMBOL_TABLE: &[(&str, &str, &str)] = &[
    // 希腊字母（小写 / 大写）
    ("/psi", "ψ", "小写 Psi (波函数)"),
    ("/Psi", "Ψ", "大写 Psi (波函数)"),
    ("/phi", "φ", "小写 Phi"),
    ("/Phi", "Φ", "大写 Phi"),
    ("/alpha", "α", "Alpha (精细结构常数)"),
    ("/beta", "β", "Beta"),
    ("/gamma", "γ", "Gamma"),
    ("/Gamma", "Γ", "大写 Gamma"),
    ("/delta", "δ", "小写 Delta"),
    ("/Delta", "Δ", "大写 Delta (增量/拉普拉斯)"),
    ("/eps", "ε", "Epsilon"),
    ("/theta", "θ", "Theta"),
    ("/Theta", "Θ", "大写 Theta"),
    ("/lambda", "λ", "Lambda (波长/本征值)"),
    ("/Lambda", "Λ", "大写 Lambda"),
    ("/mu", "μ", "Mu (微/磁矩)"),
    ("/nu", "ν", "Nu (频率)"),
    ("/xi", "ξ", "Xi"),
    ("/pi", "π", "Pi"),
    ("/Pi", "Π", "连乘/大写 Pi"),
    ("/rho", "ρ", "Rho (密度矩阵)"),
    ("/sigma", "σ", "Sigma (泡利矩阵/标准差)"),
    ("/Sigma", "Σ", "大写 Sigma"),
    ("/tau", "τ", "Tau"),
    ("/chi", "χ", "Chi"),
    ("/omega", "ω", "Omega (角频率)"),
    ("/Omega", "Ω", "大写 Omega (欧姆/立体角)"),
    // 量子力学 / 狄拉克符号与算符
    ("/hbar", "ℏ", "约化普朗克常数"),
    ("/ket", "|ψ⟩", "右矢 Ket"),
    ("/bra", "⟨ψ|", "左矢 Bra"),
    ("/braket", "⟨φ|ψ⟩", "内积 Bra-Ket"),
    ("/dag", "†", "厄米共轭 Dagger"),
    ("/otimes", "⊗", "张量积"),
    ("/oplus", "⊕", "直和"),
    ("/hat", "Ĥ", "哈密顿算符 Hat"),
    // 微积分 / 矢量 / 数学通用
    ("/nabla", "∇", "Nabla 梯度算子"),
    ("/lap", "∇²", "拉普拉斯算子"),
    ("/partial", "∂", "偏导数"),
    ("/int", "∫", "积分号"),
    ("/iint", "∬", "二重积分"),
    ("/oint", "∮", "环路积分"),
    ("/sum", "∑", "求和"),
    ("/prod", "∏", "连乘"),
    ("/sqrt", "√", "根号"),
    ("/inf", "∞", "无穷大"),
    ("/to", "→", "趋于/映射箭头"),
    ("/maps", "↦", "映射"),
    ("/iff", "⇔", "等价双箭头"),
    ("/implies", "⇒", "蕴含箭头"),
    ("/pm", "±", "正负号"),
    ("/mp", "∓", "负正号"),
    ("/times", "×", "叉乘/乘号"),
    ("/cdot", "·", "点乘"),
    ("/approx", "≈", "约等于"),
    ("/equiv", "≡", "恒等于"),
    ("/neq", "≠", "不等于"),
    ("/leq", "≤", "小于等于"),
    ("/geq", "≥", "大于等于"),
    ("/propto", "∝", "正比于"),
    ("/in", "∈", "属于"),
    ("/forall", "∀", "任意"),
    ("/exists", "∃", "存在"),
    ("/deg", "°", "角度/摄氏度前缀"),
];

/// 符号候选输出结构。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolMatch {
    pub command: &'static str,
    pub symbol: &'static str,
    pub hint: &'static str,
}

/// 根据 `u/`（推荐）、`U/` 或兼容 `/` 前缀查询匹配的物理与数学符号列表（精确匹配置顶，随后按前缀匹配）。
pub fn match_symbols(raw_input: &str, limit: usize) -> Vec<SymbolMatch> {
    let normalized_query = if let Some(rest) = raw_input
        .strip_prefix("u/")
        .or_else(|| raw_input.strip_prefix("U/"))
    {
        format!("/{rest}")
    } else if raw_input.starts_with('/') {
        raw_input.to_string()
    } else {
        return Vec::new();
    };
    let query = normalized_query.trim();
    if query == "/" {
        return SYMBOL_TABLE
            .iter()
            .take(limit)
            .map(|&(command, symbol, hint)| SymbolMatch {
                command,
                symbol,
                hint,
            })
            .collect();
    }

    let query_lower = query.to_ascii_lowercase();
    let mut exact_case = Vec::new();
    let mut exact_ci = Vec::new();
    let mut prefix_case = Vec::new();
    let mut prefix_ci = Vec::new();

    for &(command, symbol, hint) in SYMBOL_TABLE {
        let cmd_lower = command.to_ascii_lowercase();
        if command == query {
            exact_case.push(SymbolMatch { command, symbol, hint });
        } else if cmd_lower == query_lower {
            exact_ci.push(SymbolMatch { command, symbol, hint });
        } else if command.starts_with(query) {
            prefix_case.push(SymbolMatch { command, symbol, hint });
        } else if cmd_lower.starts_with(&query_lower) {
            prefix_ci.push(SymbolMatch { command, symbol, hint });
        }
    }

    let mut out = Vec::with_capacity(limit);
    for bucket in [exact_case, exact_ci, prefix_case, prefix_ci] {
        for item in bucket {
            if !out.iter().any(|existing: &SymbolMatch| existing.symbol == item.symbol) {
                out.push(item);
                if out.len() >= limit {
                    return out;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_physical_symbol_lookup() {
        let hbar = match_symbols("/hbar", 6);
        assert_eq!(hbar.first().map(|m| m.symbol), Some("ℏ"));

        let hbar_u = match_symbols("u/hbar", 6);
        assert_eq!(hbar_u.first().map(|m| m.symbol), Some("ℏ"));

        let psi_u = match_symbols("u/psi", 6);
        assert_eq!(psi_u[0].symbol, "ψ");
        assert_eq!(psi_u[1].symbol, "Ψ");

        let list_u = match_symbols("u/", 6);
        assert_eq!(list_u.len(), 6);

        let ket = match_symbols("/ket", 6);
        assert_eq!(ket.first().map(|m| m.symbol), Some("|ψ⟩"));

        let psi_lower = match_symbols("/psi", 6);
        assert_eq!(psi_lower[0].symbol, "ψ");
        assert_eq!(psi_lower[1].symbol, "Ψ");

        let partial = match_symbols("/ps", 6);
        assert!(partial.iter().any(|m| m.symbol == "ψ"));
    }
}
