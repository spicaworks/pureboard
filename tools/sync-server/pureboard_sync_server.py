#!/usr/bin/env python3
"""
PureBoard 零知识端到端加密 (AES-256-GCM CRDT) 跨端词频同步服务端。
100% 兼容 Android `SyncManager.syncWithRemote` 与 Windows `pureboard-win-ctl sync`：
- GET  /healthz
- GET  /pureboard/sync/<vault_id>   -> 尚无快照返回 204，有快照返回密文 JSON
- PUT  /pureboard/sync/<vault_id>   -> 校验 PB_SYNC_E2EE_V1 结构后原子落盘

服务端全程仅存储并分发客户端加密后的 AES-256-GCM 密文，零知识、无明文窥探。
"""

from __future__ import annotations

import argparse
import hmac
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import threading

VAULT_ID_RE = re.compile(r"^[A-Za-z0-9._-]{1,64}$")
SYNC_PREFIX = "/pureboard/sync/"
MAX_PAYLOAD_BYTES = 4 * 1024 * 1024  # 4 MB 安全上限


class SyncServerState:
    def __init__(self, data_dir: Path, token: str | None) -> None:
        self.data_dir = data_dir.resolve()
        self.data_dir.mkdir(parents=True, exist_ok=True)
        self.token = token.strip() if token else None
        self.lock = threading.Lock()


class PureBoardSyncHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "PureBoardSync/1.0"

    def log_message(self, format: str, *args) -> None:  # noqa: A002
        # 控制日志安静输出，不泄露任何凭据或业务正文
        pass

    def _send_json(self, code: int, obj: dict) -> None:
        body = json.dumps(obj, ensure_ascii=False).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _send_raw_json(self, code: int, body: bytes) -> None:
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _authorize(self) -> bool:
        expected = self.server.sync_state.token  # type: ignore[attr-defined]
        if not expected:
            return True
        auth = self.headers.get("Authorization", "")
        if not auth.startswith("Bearer "):
            return False
        provided = auth[len("Bearer ") :].strip()
        return hmac.compare_digest(provided.encode("utf-8"), expected.encode("utf-8"))

    def _resolve_vault_path(self) -> Path | None:
        path_only = self.path.split("?", 1)[0]
        if not path_only.startswith(SYNC_PREFIX):
            return None
        vault_id = path_only[len(SYNC_PREFIX) :]
        if not VAULT_ID_RE.match(vault_id):
            return None
        return self.server.sync_state.data_dir / f"{vault_id}.json"  # type: ignore[attr-defined]

    def do_GET(self) -> None:
        path_only = self.path.split("?", 1)[0]
        if path_only == "/healthz":
            self._send_json(200, {"status": "ok", "service": "pureboard-e2ee-sync"})
            return

        if not self._authorize():
            self._send_json(401, {"error": "unauthorized"})
            return

        vault_file = self._resolve_vault_path()
        if vault_file is None:
            self._send_json(400, {"error": "invalid vault path"})
            return

        with self.server.sync_state.lock:  # type: ignore[attr-defined]
            if not vault_file.exists():
                self.send_response(204)
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            payload = vault_file.read_bytes()

        self._send_raw_json(200, payload)

    def do_PUT(self) -> None:
        if not self._authorize():
            self._send_json(401, {"error": "unauthorized"})
            return

        vault_file = self._resolve_vault_path()
        if vault_file is None:
            self._send_json(400, {"error": "invalid vault path"})
            return

        try:
            length = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            self._send_json(400, {"error": "invalid content-length"})
            return

        if length <= 0 or length > MAX_PAYLOAD_BYTES:
            self._send_json(413 if length > MAX_PAYLOAD_BYTES else 400, {"error": "invalid payload size"})
            return

        raw = self.rfile.read(length)
        try:
            obj = json.loads(raw.decode("utf-8"))
        except Exception:
            self._send_json(400, {"error": "invalid json"})
            return

        if (
            not isinstance(obj, dict)
            or obj.get("magic") != "PB_SYNC_E2EE_V1"
            or not isinstance(obj.get("nonce_b64"), str)
            or not obj.get("nonce_b64")
            or not isinstance(obj.get("ciphertext_b64"), str)
            or not obj.get("ciphertext_b64")
        ):
            self._send_json(400, {"error": "invalid E2EE envelope schema"})
            return

        normalized = json.dumps(obj, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
        with self.server.sync_state.lock:  # type: ignore[attr-defined]
            tmp_file = vault_file.with_name(f"{vault_file.name}.tmp.{os.getpid()}")
            tmp_file.write_bytes(normalized)
            os.replace(tmp_file, vault_file)

        self._send_json(200, {"ok": True, "bytes": len(normalized)})


def main() -> int:
    parser = argparse.ArgumentParser(description="PureBoard 零知识加密 CRDT 词频同步服务端")
    parser.add_argument("--host", default="127.0.0.1", help="监听地址（默认 127.0.0.1）")
    parser.add_argument("--port", type=int, default=8325, help="监听端口（默认 8325）")
    parser.add_argument(
        "--data-dir",
        default=str(Path(__file__).resolve().parent / "vaults"),
        help="密文信封存储目录",
    )
    parser.add_argument("--token", default="", help="可选 Bearer 访问鉴权令牌")
    args = parser.parse_args()

    state = SyncServerState(Path(args.data_dir), args.token)
    httpd = ThreadingHTTPServer((args.host, args.port), PureBoardSyncHandler)
    httpd.sync_state = state  # type: ignore[attr-defined]
    print(f"[PureBoardSync] 监听 http://{args.host}:{args.port}/pureboard/sync/<vault_id> (data={state.data_dir})", flush=True)
    try:
        httpd.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        httpd.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
