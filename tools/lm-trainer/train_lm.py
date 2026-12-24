"""PureBoard Phase 3 5.1M 因果 Tiny-Transformer（RoPE + SwiGLU + Pre-RMSNorm）GPU 训练与 INT8 .pblm 导出脚本。

模型规格（严格与纯 Rust crates/pureboard-core/src/tiny_lm.rs 对齐）：
- vocab_size  = 5120
- d_model     = 256
- n_layers    = 5
- n_heads     = 4 (head_dim = 64)
- d_ff        = 640
- max_seq_len = 128
- rope_theta  = 10000.0（半切配对 RoPE: [:32] 与 [32:]）
- Tied Embedding / LM-Head，无 bias
"""

from __future__ import annotations

import json
import math
import struct
import time
from pathlib import Path
from typing import Dict, List, Tuple

import numpy as np
import torch
import torch.nn as nn
import torch.nn.functional as F

TRAINER_DIR = Path(__file__).resolve().parent
DATA_DIR = TRAINER_DIR / "data"
ROOT_DIR = TRAINER_DIR.parents[1]
ASSETS_DIR = ROOT_DIR / "assets"

VOCAB_SIZE = 5120
D_MODEL = 256
N_LAYERS = 5
N_HEADS = 4
HEAD_DIM = D_MODEL // N_HEADS  # 64
D_FF = 640
MAX_SEQ_LEN = 128
ROPE_THETA = 10000.0
RMS_EPS = 1e-5
BOS_ID = 2
UNK_ID = 1

TOTAL_STEPS = 4500
BATCH_SIZE = 128
EVAL_EVERY = 500
WARMUP_STEPS = 200
MAX_LR = 1.5e-3
MIN_LR = 1.5e-4
WEIGHT_DECAY = 0.05

# 核心输入法语义判别探针：(上文, 更合理的候选, 干扰候选)
SEMANTIC_PROBES: List[Tuple[str, str, str]] = [
    ("不过设计美学还是", "不如", "不读"),
    ("我觉得这样", "不行", "不想"),
    ("经过多轮磋商双方终于达成", "共识", "公式"),
    ("由理想气体状态方程推导出", "公式", "共识"),
    ("上游网关报504定位是", "接口超时", "借口超市"),
    ("在表象变换中我们需要求解哈密顿", "算符的本征值", "酸腐的本质知"),
]


class RMSNorm(nn.Module):
    def __init__(self, dim: int, eps: float = RMS_EPS) -> None:
        super().__init__()
        self.eps = eps
        self.weight = nn.Parameter(torch.ones(dim))

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        rms = torch.rsqrt(x.pow(2).mean(dim=-1, keepdim=True) + self.eps)
        return x * rms * self.weight


def build_rope_cache(max_seq_len: int, head_dim: int, theta: float = ROPE_THETA) -> Tuple[torch.Tensor, torch.Tensor]:
    half = head_dim // 2
    freqs = 1.0 / (theta ** (torch.arange(0, half, dtype=torch.float32) / half))
    pos = torch.arange(0, max_seq_len, dtype=torch.float32)
    angles = torch.outer(pos, freqs)  # [max_seq_len, half]
    return torch.cos(angles), torch.sin(angles)


def apply_rope(x: torch.Tensor, cos: torch.Tensor, sin: torch.Tensor) -> torch.Tensor:
    """半切配对 RoPE：x[..., :half] 与 x[..., half:] 配对旋转。"""
    seq_len = x.size(2)
    c = cos[:seq_len].unsqueeze(0).unsqueeze(0)  # [1, 1, T, half]
    s = sin[:seq_len].unsqueeze(0).unsqueeze(0)
    half = x.size(-1) // 2
    x1 = x[..., :half]
    x2 = x[..., half:]
    return torch.cat([x1 * c - x2 * s, x1 * s + x2 * c], dim=-1)


class CausalSelfAttention(nn.Module):
    def __init__(self) -> None:
        super().__init__()
        self.wq = nn.Linear(D_MODEL, D_MODEL, bias=False)
        self.wk = nn.Linear(D_MODEL, D_MODEL, bias=False)
        self.wv = nn.Linear(D_MODEL, D_MODEL, bias=False)
        self.wo = nn.Linear(D_MODEL, D_MODEL, bias=False)

    def forward(self, x: torch.Tensor, cos: torch.Tensor, sin: torch.Tensor) -> torch.Tensor:
        b, t, _ = x.shape
        q = self.wq(x).view(b, t, N_HEADS, HEAD_DIM).transpose(1, 2)
        k = self.wk(x).view(b, t, N_HEADS, HEAD_DIM).transpose(1, 2)
        v = self.wv(x).view(b, t, N_HEADS, HEAD_DIM).transpose(1, 2)
        q = apply_rope(q, cos, sin)
        k = apply_rope(k, cos, sin)
        out = F.scaled_dot_product_attention(q, k, v, is_causal=True)
        out = out.transpose(1, 2).contiguous().view(b, t, D_MODEL)
        return self.wo(out)


class SwiGLU(nn.Module):
    def __init__(self) -> None:
        super().__init__()
        self.w_gate = nn.Linear(D_MODEL, D_FF, bias=False)
        self.w_up = nn.Linear(D_MODEL, D_FF, bias=False)
        self.w_down = nn.Linear(D_FF, D_MODEL, bias=False)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        return self.w_down(F.silu(self.w_gate(x)) * self.w_up(x))


class TransformerBlock(nn.Module):
    def __init__(self) -> None:
        super().__init__()
        self.norm1 = RMSNorm(D_MODEL)
        self.attn = CausalSelfAttention()
        self.norm2 = RMSNorm(D_MODEL)
        self.ffn = SwiGLU()

    def forward(self, x: torch.Tensor, cos: torch.Tensor, sin: torch.Tensor) -> torch.Tensor:
        x = x + self.attn(self.norm1(x), cos, sin)
        x = x + self.ffn(self.norm2(x))
        return x


class TinyTransformerLM(nn.Module):
    def __init__(self) -> None:
        super().__init__()
        self.tok_emb = nn.Embedding(VOCAB_SIZE, D_MODEL)
        self.blocks = nn.ModuleList([TransformerBlock() for _ in range(N_LAYERS)])
        self.final_norm = RMSNorm(D_MODEL)
        cos, sin = build_rope_cache(MAX_SEQ_LEN, HEAD_DIM, ROPE_THETA)
        self.register_buffer("rope_cos", cos, persistent=False)
        self.register_buffer("rope_sin", sin, persistent=False)
        self.apply(self._init_weights)

    @staticmethod
    def _init_weights(m: nn.Module) -> None:
        if isinstance(m, nn.Linear):
            nn.init.normal_(m.weight, mean=0.0, std=0.02)
        elif isinstance(m, nn.Embedding):
            nn.init.normal_(m.weight, mean=0.0, std=0.02)

    def forward(self, idx: torch.Tensor) -> torch.Tensor:
        x = self.tok_emb(idx)
        for blk in self.blocks:
            x = blk(x, self.rope_cos, self.rope_sin)
        x = self.final_norm(x)
        return F.linear(x, self.tok_emb.weight)


def encode_text(text: str, char_to_id: Dict[str, int]) -> List[int]:
    return [char_to_id.get(ch, UNK_ID) for ch in text]


@torch.no_grad()
def score_candidate_sum(
    model: TinyTransformerLM,
    char_to_id: Dict[str, int],
    ctx: str,
    cand: str,
    device: torch.device,
) -> float:
    ctx_ids = ([BOS_ID] + encode_text(ctx, char_to_id))[-49:]
    cand_ids = encode_text(cand, char_to_id)
    seq = ctx_ids + cand_ids
    seq = seq[-MAX_SEQ_LEN:]
    inp = torch.tensor([seq[:-1]], dtype=torch.long, device=device)
    tgt = torch.tensor([seq[1:]], dtype=torch.long, device=device)
    logits = model(inp)
    log_probs = F.log_softmax(logits[0].float(), dim=-1)
    start = len(ctx_ids) - 1
    total = 0.0
    for i in range(len(cand_ids)):
        total += float(log_probs[start + i, tgt[0, start + i]].item())
    return total


@torch.no_grad()
def eval_probes(model: TinyTransformerLM, char_to_id: Dict[str, int], device: torch.device) -> Tuple[int, List[str]]:
    model.eval()
    passed = 0
    details = []
    for ctx, good, bad in SEMANTIC_PROBES:
        sg = score_candidate_sum(model, char_to_id, ctx, good, device)
        sb = score_candidate_sum(model, char_to_id, ctx, bad, device)
        ok = sg > sb
        if ok:
            passed += 1
        mark = "PASS" if ok else "FAIL"
        details.append(f"[{mark}] ({ctx}) {good}={sg:.2f} vs {bad}={sb:.2f}")
    return passed, details


def get_batch(data: np.memmap, batch_size: int, seq_len: int, device: torch.device) -> Tuple[torch.Tensor, torch.Tensor]:
    max_start = len(data) - seq_len - 1
    ix = np.random.randint(0, max_start, size=batch_size)
    x = np.stack([data[i : i + seq_len] for i in ix]).astype(np.int64)
    y = np.stack([data[i + 1 : i + 1 + seq_len] for i in ix]).astype(np.int64)
    return torch.from_numpy(x).to(device, non_blocking=True), torch.from_numpy(y).to(device, non_blocking=True)


def get_lr(step: int) -> float:
    if step < WARMUP_STEPS:
        return MAX_LR * (step + 1) / WARMUP_STEPS
    ratio = (step - WARMUP_STEPS) / max(1, TOTAL_STEPS - WARMUP_STEPS)
    coeff = 0.5 * (1.0 + math.cos(math.pi * min(1.0, ratio)))
    return MIN_LR + coeff * (MAX_LR - MIN_LR)


def quantize_per_row_i8(weight: np.ndarray) -> Tuple[np.ndarray, np.ndarray]:
    """Per-Row 对称 INT8 量化：返回 (scales[rows] f32, q[rows, cols] i8)。"""
    w = weight.astype(np.float32)
    max_abs = np.max(np.abs(w), axis=1)
    scales = np.where(max_abs > 1e-12, max_abs / 127.0, 1.0).astype(np.float32)
    q = np.clip(np.round(w / scales[:, None]), -127, 127).astype(np.int8)
    return scales, q


def write_quant_matrix(buf: bytearray, tensor: torch.Tensor) -> np.ndarray:
    scales, q = quantize_per_row_i8(tensor.detach().cpu().numpy())
    buf.extend(scales.astype("<f4").tobytes())
    buf.extend(q.tobytes())
    return q.astype(np.float32) * scales[:, None]


def export_pblm(model: TinyTransformerLM, vocab: List[str], out_path: Path, golden_path: Path) -> None:
    model.eval()
    vocab_bytes = ("\n".join(vocab)).encode("utf-8")
    pad_len = (8 - (len(vocab_bytes) % 8)) % 8

    header = struct.pack(
        "<8sIIIIIIIII20s",
        b"PBLM0001",
        1,
        VOCAB_SIZE,
        D_MODEL,
        N_LAYERS,
        N_HEADS,
        D_FF,
        MAX_SEQ_LEN,
        int(round(ROPE_THETA * 100)),
        len(vocab_bytes),
        b"\x00" * 20,
    )
    assert len(header) == 64

    buf = bytearray()
    buf.extend(header)
    buf.extend(vocab_bytes)
    buf.extend(b"\x00" * pad_len)

    # 同步用反量化后的真实 INT8 权重回填一份校验模型，导出 golden_check.json 供 Rust 单测核验零漂移
    deq_model = TinyTransformerLM()
    with torch.no_grad():
        emb_deq = write_quant_matrix(buf, model.tok_emb.weight)
        deq_model.tok_emb.weight.copy_(torch.from_numpy(emb_deq))

        for li in range(N_LAYERS):
            blk = model.blocks[li]
            dblk = deq_model.blocks[li]

            n1 = blk.norm1.weight.detach().cpu().numpy().astype("<f4")
            buf.extend(n1.tobytes())
            dblk.norm1.weight.copy_(torch.from_numpy(n1))

            for name in ("wq", "wk", "wv", "wo"):
                lin = getattr(blk.attn, name)
                dlin = getattr(dblk.attn, name)
                dlin.weight.copy_(torch.from_numpy(write_quant_matrix(buf, lin.weight)))

            n2 = blk.norm2.weight.detach().cpu().numpy().astype("<f4")
            buf.extend(n2.tobytes())
            dblk.norm2.weight.copy_(torch.from_numpy(n2))

            for name in ("w_gate", "w_up", "w_down"):
                lin = getattr(blk.ffn, name)
                dlin = getattr(dblk.ffn, name)
                dlin.weight.copy_(torch.from_numpy(write_quant_matrix(buf, lin.weight)))

        fn = model.final_norm.weight.detach().cpu().numpy().astype("<f4")
        buf.extend(fn.tobytes())
        deq_model.final_norm.weight.copy_(torch.from_numpy(fn))

    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_bytes(buf)
    print(f"[EXPORT] 已写出 {out_path} ({len(buf) / (1024*1024):.2f} MB)")

    char_to_id = {ch: idx for idx, ch in enumerate(vocab)}
    cpu = torch.device("cpu")
    deq_model.to(cpu).eval()
    golden_items = []
    for ctx, cand in [
        ("不过设计美学还是", "不如"),
        ("我觉得这样", "不行"),
        ("经过多轮磋商双方终于达成", "共识"),
    ]:
        score_sum = score_candidate_sum(deq_model, char_to_id, ctx, cand, cpu)
        golden_items.append({"ctx": ctx, "cand": cand, "sum_log_prob": score_sum})
    golden_path.write_text(json.dumps(golden_items, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"[GOLDEN] 已写出 {golden_path}: {golden_items}")

    passed, details = eval_probes(deq_model, char_to_id, cpu)
    print(f"[INT8 PROBES] {passed}/{len(SEMANTIC_PROBES)} 通过:")
    for d in details:
        print(" ", d)


def main() -> None:
    torch.manual_seed(2026)
    np.random.seed(2026)
    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    print(f"[DEVICE] {device} | CUDA={torch.cuda.is_available()}")
    if device.type == "cuda":
        print(f"  GPU: {torch.cuda.get_device_name(0)}")

    vocab = (DATA_DIR / "vocab.txt").read_text(encoding="utf-8").splitlines()
    assert len(vocab) == VOCAB_SIZE, f"词表长度异常: {len(vocab)}"
    char_to_id = {ch: idx for idx, ch in enumerate(vocab)}

    train_data = np.memmap(DATA_DIR / "train.bin", dtype=np.uint16, mode="r")
    val_data = np.memmap(DATA_DIR / "val.bin", dtype=np.uint16, mode="r")
    print(f"[DATA] train={len(train_data):,} tokens | val={len(val_data):,} tokens")

    model = TinyTransformerLM().to(device)
    n_params = sum(p.numel() for p in model.parameters())
    print(f"[MODEL] 参数量={n_params / 1e6:.2f}M (精确 {n_params:,})")

    use_bf16 = device.type == "cuda" and torch.cuda.is_bf16_supported()
    amp_dtype = torch.bfloat16 if use_bf16 else torch.float16
    scaler = torch.amp.GradScaler("cuda", enabled=(device.type == "cuda" and not use_bf16))

    optimizer = torch.optim.AdamW(
        model.parameters(), lr=MAX_LR, betas=(0.9, 0.95), weight_decay=WEIGHT_DECAY
    )

    best_score = (-1, float("inf"))  # (probe_passed, -val_loss) -> 优先 val_loss 兼顾 probe
    best_val_loss = float("inf")
    best_ckpt = TRAINER_DIR / "best_model.pt"

    t0 = time.time()
    running_loss = 0.0
    for step in range(TOTAL_STEPS):
        lr = get_lr(step)
        for pg in optimizer.param_groups:
            pg["lr"] = lr

        model.train()
        x, y = get_batch(train_data, BATCH_SIZE, MAX_SEQ_LEN, device)
        optimizer.zero_grad(set_to_none=True)

        if device.type == "cuda":
            with torch.amp.autocast("cuda", dtype=amp_dtype):
                logits = model(x)
                loss = F.cross_entropy(logits.view(-1, VOCAB_SIZE), y.view(-1))
            scaler.scale(loss).backward()
            scaler.unscale_(optimizer)
            torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
            scaler.step(optimizer)
            scaler.update()
        else:
            logits = model(x)
            loss = F.cross_entropy(logits.view(-1, VOCAB_SIZE), y.view(-1))
            loss.backward()
            torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
            optimizer.step()

        running_loss += float(loss.item())

        if (step + 1) % EVAL_EVERY == 0 or step + 1 == TOTAL_STEPS:
            avg_tr = running_loss / EVAL_EVERY if (step + 1) % EVAL_EVERY == 0 else running_loss
            running_loss = 0.0

            model.eval()
            val_losses = []
            with torch.no_grad():
                for _ in range(25):
                    vx, vy = get_batch(val_data, BATCH_SIZE, MAX_SEQ_LEN, device)
                    if device.type == "cuda":
                        with torch.amp.autocast("cuda", dtype=amp_dtype):
                            vl = F.cross_entropy(model(vx).view(-1, VOCAB_SIZE), vy.view(-1))
                    else:
                        vl = F.cross_entropy(model(vx).view(-1, VOCAB_SIZE), vy.view(-1))
                    val_losses.append(float(vl.item()))
            val_loss = sum(val_losses) / len(val_losses)
            val_ppl = math.exp(min(20.0, val_loss))
            passed, details = eval_probes(model, char_to_id, device)
            elapsed = time.time() - t0
            print(
                f"[STEP {step+1:4d}/{TOTAL_STEPS}] lr={lr:.5f} train={avg_tr:.3f} "
                f"val={val_loss:.3f} ppl={val_ppl:.2f} probes={passed}/{len(SEMANTIC_PROBES)} ({elapsed:.1f}s)"
            )
            for d in details:
                print("  ", d)

            # 优先保存验证集最优或探针通过数更高的检查点
            if val_loss < best_val_loss or (passed > best_score[0] and val_loss < best_val_loss * 1.06):
                best_val_loss = min(best_val_loss, val_loss)
                best_score = (passed, -val_loss)
                torch.save(model.state_dict(), best_ckpt)

    print(f"[DONE] 加载最佳检查点 {best_ckpt} (best_val_loss={best_val_loss:.3f})")
    model.load_state_dict(torch.load(best_ckpt, map_location=device, weights_only=True))
    export_pblm(
        model,
        vocab,
        ASSETS_DIR / "pureboard_lm.pblm",
        TRAINER_DIR / "golden_check.json",
    )


if __name__ == "__main__":
    main()
