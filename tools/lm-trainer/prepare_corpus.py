"""PureBoard Phase 3 多源简体中文语料下载、清洗与 Token 流构建脚本。

数据源（全部公开且已核验直连 200 OK，Parquet 全程仅流式读取纯 string 列防 OOM）：
1. 中文维基清洗正文（pleisto/wikipedia-cn-20230720-filtered）
2. 知乎真实问答（wangrui6/Zhihu-KOL 分片 0 & 1）
3. 日常聊天对话（dlg_0.parquet 仅读 instruction/answer 文本列 + ruozhiba_qa.json）
4. 叠加 build_assets.py 的 DOMAIN_CORPUS（过采样 25x 确保跨领域回归基准覆盖）

产物全部输出至 tools/lm-trainer/data/（严禁放进 assets/）：
- vocab.txt: 5,120 行字符词表（0=<PAD>, 1=<UNK>, 2=<BOS>）
- train.bin: uint16 训练 token 流
- val.bin:   uint16 验证 token 流
"""

from __future__ import annotations

import json
import random
import re
from collections import Counter
from pathlib import Path
from typing import Iterable, List

import numpy as np
import pyarrow as pa
import pyarrow.parquet as pq
import requests

TRAINER_DIR = Path(__file__).resolve().parent
DATA_DIR = TRAINER_DIR / "data"
ROOT_DIR = TRAINER_DIR.parents[1]
DICT_8105 = ROOT_DIR / "tools" / "dict-builder" / "sources" / "8105.dict.yaml"
BUILD_ASSETS = ROOT_DIR / "tools" / "dict-builder" / "build_assets.py"

VOCAB_SIZE = 5120
PAD_ID = 0
UNK_ID = 1
BOS_ID = 2

TARGET_WIKI_CHARS = 40_000_000
TARGET_ZHIHU_CHARS = 44_000_000
TARGET_DLG_CHARS = 12_000_000

URLS = {
    "wiki.json": "https://huggingface.co/datasets/pleisto/wikipedia-cn-20230720-filtered/resolve/main/wikipedia-cn-20230720-filtered.json",
    "zhihu_0.parquet": "https://huggingface.co/datasets/wangrui6/Zhihu-KOL/resolve/main/data/train-00000-of-00005-a1278ede4e8c5cdb.parquet",
    "zhihu_1.parquet": "https://huggingface.co/datasets/wangrui6/Zhihu-KOL/resolve/main/data/train-00001-of-00005-1fc2da944397e9c2.parquet",
    "ruozhiba.json": "https://huggingface.co/datasets/LooksJuicy/ruozhiba/resolve/main/ruozhiba_qa.json",
}

_URL_RE = re.compile(r"https?://\S+")
_MULTI_SPACE_RE = re.compile(r"[ \t\r\f\v]+")
_HTML_TAG_RE = re.compile(r"<[^>]+>")


def download_file(filename: str, url: str) -> Path:
    dst = DATA_DIR / filename
    if dst.exists() and dst.stat().st_size > 100_000:
        print(f"[SKIP] {filename} 已存在 ({dst.stat().st_size / (1024*1024):.1f} MB)")
        return dst
    print(f"[DL] 正在下载 {filename} ...")
    with requests.get(url, stream=True, timeout=180, headers={"User-Agent": "PureBoard-Trainer"}) as r:
        r.raise_for_status()
        tmp = dst.with_suffix(dst.suffix + ".part")
        total = 0
        with tmp.open("wb") as f:
            for chunk in r.iter_content(chunk_size=1024 * 1024):
                if chunk:
                    f.write(chunk)
                    total += len(chunk)
        tmp.replace(dst)
    print(f"[OK] {filename} ({total / (1024*1024):.1f} MB)")
    return dst


def clean_paragraphs(text: str) -> List[str]:
    if not text:
        return []
    text = _URL_RE.sub("", text)
    text = _HTML_TAG_RE.sub("", text)
    out: List[str] = []
    for line in text.split("\n"):
        s = _MULTI_SPACE_RE.sub(" ", line).strip()
        if len(s) < 8:
            continue
        cjk = sum(1 for ch in s if "\u4e00" <= ch <= "\u9fff")
        if cjk < 4 or cjk / max(1, len(s)) < 0.35:
            continue
        out.append(s)
    return out


def iter_wiki(path: Path, max_chars: int) -> List[str]:
    print(f"[PARSE] 解析中文维基 {path.name} ...")
    data = json.loads(path.read_text(encoding="utf-8", errors="ignore"))
    rng = random.Random(42)
    rng.shuffle(data)
    paras: List[str] = []
    acc = 0
    for item in data:
        if not isinstance(item, dict):
            continue
        txt = str(item.get("completion") or item.get("text") or "")
        for p in clean_paragraphs(txt):
            paras.append(p)
            acc += len(p) + 1
            if acc >= max_chars:
                print(f"  维基收集: {len(paras)} 段, {acc:,} 字符")
                return paras
    print(f"  维基收集: {len(paras)} 段, {acc:,} 字符")
    return paras


def iter_json_qa(path: Path, label: str) -> List[str]:
    if not path.exists():
        return []
    print(f"[PARSE] 解析 {label} {path.name} ...")
    raw = json.loads(path.read_text(encoding="utf-8", errors="ignore"))
    paras: List[str] = []
    acc = 0
    if isinstance(raw, list):
        for item in raw:
            if isinstance(item, dict):
                for k in ("instruction", "input", "output", "question", "answer", "text"):
                    val = item.get(k)
                    if isinstance(val, str):
                        for p in clean_paragraphs(val):
                            paras.append(p)
                            acc += len(p) + 1
    print(f"  {label} 收集: {len(paras)} 段, {acc:,} 字符")
    return paras


def iter_parquet_string_cols(paths: Iterable[Path], max_chars: int, label: str, prefer_cols: List[str] | None = None) -> List[str]:
    """流式按 row_group 仅读取纯字符串列，严禁加载任何音频/二进制列以防止 OOM。"""
    paras: List[str] = []
    acc = 0
    for p in paths:
        if not p.exists():
            continue
        print(f"[PARSE] 流式解析 {label} {p.name} ...")
        pf = pq.ParquetFile(p)
        schema = pf.schema_arrow
        str_cols = [
            field.name
            for field in schema
            if pa.types.is_string(field.type) or pa.types.is_large_string(field.type)
        ]
        if prefer_cols:
            selected = [c for c in prefer_cols if c in str_cols]
        else:
            selected = [c for c in str_cols if c.upper() in ("INSTRUCTION", "RESPONSE", "TEXT", "CONTENT", "QUESTION", "ANSWER")]
        if not selected:
            selected = str_cols
        if not selected:
            continue
        print(f"  读取文本列: {selected} (row_groups={pf.num_row_groups})")
        for rg in range(pf.num_row_groups):
            tbl = pf.read_row_group(rg, columns=selected)
            py_cols = {c: tbl[c].to_pylist() for c in selected}
            for i in range(tbl.num_rows):
                for c in selected:
                    val = py_cols[c][i]
                    if isinstance(val, str):
                        for para in clean_paragraphs(val):
                            paras.append(para)
                            acc += len(para) + 1
                    if acc >= max_chars:
                        print(f"  {label} 收集: {len(paras)} 段, {acc:,} 字符")
                        return paras
    print(f"  {label} 收集: {len(paras)} 段, {acc:,} 字符")
    return paras


def load_domain_corpus() -> List[str]:
    if not BUILD_ASSETS.exists():
        return []
    ns: dict = {}
    src = BUILD_ASSETS.read_text(encoding="utf-8")
    m = re.search(r"DOMAIN_CORPUS.*?=\s*\[(.*?)\n\]", src, re.S)
    if not m:
        return []
    try:
        exec("DOMAIN_CORPUS = [" + m.group(1) + "\n]", ns)
        return [s for s, _ in ns.get("DOMAIN_CORPUS", []) if isinstance(s, str)]
    except Exception as e:
        print(f"[WARN] 读取 DOMAIN_CORPUS 失败: {e}")
        return []


def load_8105_chars(limit: int = 4600) -> List[str]:
    if not DICT_8105.exists():
        return []
    best: dict[str, int] = {}
    in_hdr = False
    for line in DICT_8105.read_text(encoding="utf-8", errors="ignore").splitlines():
        st = line.strip()
        if st == "---":
            in_hdr = True
            continue
        if st == "...":
            in_hdr = False
            continue
        if in_hdr or not st or st.startswith("#"):
            continue
        parts = line.split("\t")
        if parts and len(parts[0]) == 1 and "\u4e00" <= parts[0] <= "\u9fff":
            w = int(parts[2].strip()) if len(parts) >= 3 and parts[2].strip().isdigit() else 1
            if w > best.get(parts[0], -1):
                best[parts[0]] = w
    return [ch for ch, _ in sorted(best.items(), key=lambda x: -x[1])[:limit]]


def main() -> None:
    DATA_DIR.mkdir(parents=True, exist_ok=True)
    downloaded = {name: download_file(name, url) for name, url in URLS.items()}

    wiki_paras = iter_wiki(downloaded["wiki.json"], TARGET_WIKI_CHARS)
    zhihu_paras = iter_parquet_string_cols(
        [downloaded["zhihu_0.parquet"], downloaded["zhihu_1.parquet"]],
        TARGET_ZHIHU_CHARS,
        "知乎问答",
        prefer_cols=["INSTRUCTION", "RESPONSE"],
    )
    dlg_paras = iter_parquet_string_cols(
        [DATA_DIR / "dlg_0.parquet"],
        TARGET_DLG_CHARS,
        "日常对话(dlg_0)",
        prefer_cols=["instruction", "answer"],
    )
    ruozhiba_paras = iter_json_qa(downloaded["ruozhiba.json"], "日常口语问答")
    domain_paras = load_domain_corpus()
    print(f"  领域核心语料: {len(domain_paras)} 句 (将过采样 25x)")

    all_paras = wiki_paras + zhihu_paras + dlg_paras + ruozhiba_paras + domain_paras * 25
    rng = random.Random(2026)
    rng.shuffle(all_paras)

    print("[VOCAB] 正在构建 5,120 字符级词表 ...")
    counter: Counter[str] = Counter()
    for p in all_paras[:200_000]:
        counter.update(p)

    vocab: List[str] = ["<PAD>", "<UNK>", "<BOS>"]
    seen = set(vocab)

    def add_char(ch: str) -> None:
        if len(vocab) >= VOCAB_SIZE or ch in seen or ch in ("\n", "\r", "\x00"):
            return
        seen.add(ch)
        vocab.append(ch)

    for ch in "，。？！、；：“”‘’（）《》【】—…·,.?!;:()[]{}'\"-+=*/%@#&_\\|~`^$<>0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ ":
        add_char(ch)
    for ch in load_8105_chars(4600):
        add_char(ch)
    for ch, _ in counter.most_common():
        add_char(ch)
        if len(vocab) >= VOCAB_SIZE:
            break

    assert len(vocab) == VOCAB_SIZE, f"词表不足: {len(vocab)}"
    char_to_id = {ch: idx for idx, ch in enumerate(vocab)}

    vocab_path = DATA_DIR / "vocab.txt"
    vocab_path.write_text("\n".join(vocab) + "\n", encoding="utf-8")
    print(f"[VOCAB] 已写出 {vocab_path} ({len(vocab)} tokens)")

    print("[ENCODE] 正在编码 token 流 ...")
    split_idx = int(len(all_paras) * 0.98)
    for split_name, paras in [("train", all_paras[:split_idx]), ("val", all_paras[split_idx:])]:
        buf: List[int] = []
        unk_cnt = 0
        total_cnt = 0
        for p in paras:
            buf.append(BOS_ID)
            for ch in p:
                tid = char_to_id.get(ch, UNK_ID)
                buf.append(tid)
                total_cnt += 1
                if tid == UNK_ID:
                    unk_cnt += 1
        arr = np.array(buf, dtype=np.uint16)
        out_path = DATA_DIR / f"{split_name}.bin"
        arr.tofile(out_path)
        unk_pct = (unk_cnt / max(1, total_cnt)) * 100.0
        print(f"[OK] {out_path.name}: {len(arr):,} tokens ({out_path.stat().st_size / (1024*1024):.1f} MB) | UNK={unk_pct:.2f}%")


if __name__ == "__main__":
    main()
