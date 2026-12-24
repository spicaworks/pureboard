//! PureBoard 离线端到端基准评测 (--bench) 与交互式命令行体验 (--repl)。

use pureboard_core::app_profile::ImeRoutingMode;
use pureboard_core::PureBoardEngine;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

struct BenchCase {
    id: &'static str,
    category: &'static str,
    context: &'static str,
    input: &'static str,
    expected: &'static str,
}

const BENCH_CASES: &[BenchCase] = &[
    BenchCase {
        id: "B01",
        category: "量子力学",
        context: "在表象变换中，我们需要求解哈密顿",
        input: "suanfudebenzhengzhi",
        expected: "算符的本征值",
    },
    BenchCase {
        id: "B02",
        category: "量子力学",
        context: "三维各向同性谐振子的激发态能级",
        input: "jianbingdu",
        expected: "简并度",
    },
    BenchCase {
        id: "B03",
        category: "外交新闻",
        context: "经过多轮闭门磋商，双方终于就核心条款达成",
        input: "gongshi",
        expected: "共识",
    },
    BenchCase {
        id: "B04",
        category: "热力学推导",
        context: "由理想气体状态方程，我们可以进一步推导出熵变",
        input: "gongshi",
        expected: "公式",
    },
    BenchCase {
        id: "B05",
        category: "Python开发",
        context: "为了避免阻塞主事件循环，这里注册一个",
        input: "yibuhuidiao",
        expected: "异步回调",
    },
    BenchCase {
        id: "B06",
        category: "后端排障",
        context: "上游网关频繁报504错误，初步定位是",
        input: "jiekouchaoshi",
        expected: "接口超时",
    },
    BenchCase {
        id: "B07",
        category: "日常微信",
        context: "听说这家新开的火锅味道不错，周末一起去",
        input: "shishikan",
        expected: "试试看",
    },
    BenchCase {
        id: "B08",
        category: "物理圆周",
        context: "求圆周运动轨道的",
        input: "banjing",
        expected: "半径",
    },
    BenchCase {
        id: "B09",
        category: "纯简拼",
        context: "",
        input: "jsj",
        expected: "计算机",
    },
    BenchCase {
        id: "B10",
        category: "物理符号",
        context: "约化普朗克常数",
        input: "/hbar",
        expected: "ℏ",
    },
    BenchCase {
        id: "B11",
        category: "狄拉克矢",
        context: "写出任意量子态右矢",
        input: "/ket",
        expected: "|ψ⟩",
    },
    BenchCase {
        id: "B12",
        category: "英文混输",
        context: "代码仓库托管在",
        input: "GitHub",
        expected: "GitHub",
    },
];

fn resolve_assets_dir(explicit: Option<&str>) -> PathBuf {
    if let Some(p) = explicit {
        return PathBuf::from(p);
    }
    let cwd_assets = PathBuf::from("assets");
    if cwd_assets.join("pureboard.pbdc").exists() {
        return cwd_assets;
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
}

fn run_bench(assets_dir: &Path) -> i32 {
    let t0 = Instant::now();
    let mut engine = match PureBoardEngine::load(assets_dir, None, "cli-bench-win") {
        Ok(e) => e,
        Err(err) => {
            eprintln!("[ERROR] 加载 PureBoard 核心失败: {err}");
            return 1;
        }
    };
    let init_ms = t0.elapsed().as_secs_f64() * 1000.0;

    println!("=== PureBoard 离线核心引擎端到端基准测试 ===");
    println!(
        "初始化耗时: {:.2} ms | 词条数: {} | Bigram: {} | ONNX词表: {}",
        init_ms,
        engine.lexicon.word_count(),
        engine.lexicon.bigram_count(),
        engine.reranker.lock().unwrap().vocab_size()
    );

    // 预热一次 ONNX JIT/内存池
    let _ = engine.query("gongshi", "热力学推导", 6);

    let mut decode_ms_sum = 0.0;
    let mut total_ms_sum = 0.0;
    let mut hits = 0usize;

    for case in BENCH_CASES {
        let resp = engine.query(case.input, case.context, 6);
        decode_ms_sum += resp.decode_ms;
        total_ms_sum += resp.total_ms;

        let top1 = resp
            .candidates
            .first()
            .map(|c| c.text.as_str())
            .unwrap_or("<EMPTY>");
        let ok = top1 == case.expected;
        if ok {
            hits += 1;
        }
        println!(
            "[{id}|{cat:<6}] input='{inp}' -> top1='{top1}' (期望:'{exp}') | decode={dm:.3}ms rerank={rm:.3}ms total={tm:.3}ms [{st}]",
            id = case.id,
            cat = case.category,
            inp = case.input,
            top1 = top1,
            exp = case.expected,
            dm = resp.decode_ms,
            rm = resp.rerank_ms,
            tm = resp.total_ms,
            st = if ok { "OK" } else { "MISS" },
        );
    }

    // 测试动态自学习 + 加密 CRDT 合并 + 游戏直通路由
    engine.commit("纯本地零延迟", "chun ben di ling yan chi").unwrap();
    let sealed = engine.export_encrypted_sync("pureboard-sync-2026").unwrap();
    let mut peer = PureBoardEngine::load(assets_dir, None, "cli-bench-android").unwrap();
    let merged = peer
        .import_encrypted_sync(&sealed, "pureboard-sync-2026")
        .unwrap();
    let routing_game =
        PureBoardEngine::evaluate_app_routing(r"E:\Games\Endfield\Endfield.exe", "UnityWndClass", false);

    let n = BENCH_CASES.len() as f64;
    println!("\n=== 基准汇总 ===");
    println!("Top-1 准确命中 : {}/{} ({:.1}%)", hits, BENCH_CASES.len(), (hits as f64 / n) * 100.0);
    println!("平均词库解码耗时: {:.3} ms", decode_ms_sum / n);
    println!("平均端到端总耗时: {:.3} ms (含本地 INT8 ONNX 上下文重排)", total_ms_sum / n);
    println!(
        "CRDT加密同步合并: 变更 {} 条 (密文 {} bytes) | Endfield游戏路由: {:?}",
        merged,
        sealed.len(),
        routing_game
    );

    if hits == BENCH_CASES.len() && routing_game == ImeRoutingMode::ForceAsciiPassthrough && merged >= 1 {
        0
    } else {
        1
    }
}

fn run_repl(assets_dir: &Path) -> i32 {
    let mut engine = match PureBoardEngine::load(assets_dir, None, "cli-repl") {
        Ok(e) => e,
        Err(err) => {
            eprintln!("[ERROR] 加载核心失败: {err}");
            return 1;
        }
    };

    let mut context = String::new();
    println!("=== PureBoard 离线输入法交互终端 ===");
    println!("命令: /ctx <上文> | /clear | /commit <序号1..6> | /quit");
    println!("直接输入拼音、简拼（如 jsj）、混拼（如 suanfdbzz）、英文或 /psi /hbar 等物理符号。");

    let mut last_cands = Vec::new();
    let stdin = io::stdin();
    loop {
        print!("\n[上文: '{}'] > ", context);
        let _ = io::stdout().flush();
        let mut line = String::new();
        if stdin.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if matches!(trimmed, "/quit" | "/exit" | "quit" | "exit") {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix("/ctx ") {
            context = rest.to_string();
            continue;
        }
        if trimmed == "/clear" {
            context.clear();
            continue;
        }
        if let Some(idx_str) = trimmed.strip_prefix("/commit ") {
            if let Ok(idx) = idx_str.trim().parse::<usize>() {
                if idx >= 1 && idx <= last_cands.len() {
                    let (ref word, ref pk): &(String, String) = &last_cands[idx - 1];
                    let _ = engine.commit(word, pk);
                    context.push_str(word);
                    println!("已上屏并学习: '{}'", word);
                    continue;
                }
            }
            println!("无效的序号");
            continue;
        }

        let resp = engine.query(trimmed, &context, 6);
        println!(
            "解码 {:.3}ms + INT8重排 {:.3}ms = {:.3}ms (NN={})",
            resp.decode_ms, resp.rerank_ms, resp.total_ms, resp.used_neural_rerank
        );
        last_cands.clear();
        for (i, c) in resp.candidates.iter().enumerate() {
            last_cands.push((c.text.clone(), c.pinyin_key.clone()));
            let extra = if c.hint.is_empty() {
                format!("nn={:+.3}", c.neural_score)
            } else {
                c.hint.clone()
            };
            println!("  {}. {}  [{}]", i + 1, c.text, extra);
        }
    }
    0
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut explicit_assets: Option<&str> = None;
    let mut mode = "";

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--bench" => mode = "bench",
            "--repl" => mode = "repl",
            "--assets" if i + 1 < args.len() => {
                explicit_assets = Some(args[i + 1].as_str());
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }

    let assets_dir = resolve_assets_dir(explicit_assets);
    let code = match mode {
        "bench" => run_bench(&assets_dir),
        "repl" => run_repl(&assets_dir),
        _ => {
            println!("用法: pureboard-cli [--bench | --repl] [--assets <DIR>]");
            0
        }
    };
    std::process::exit(code);
}
