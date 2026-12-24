//! PureBoard TSF 轻壳 Named Pipe IPC 客户端。
//! 负责与单实例 `pureboard-daemon.exe` 通信，支持长连接复用、断线自动重连、节流拉起守护进程与零阻塞降级。

use pureboard_ipc::{
    default_pipe_name, encode_frame, IpcQueryResponse, IpcRequest, IpcResponse, MAX_FRAME_BYTES,
};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_PIPE_BUSY, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING,
};
use windows::Win32::System::Pipes::WaitNamedPipeW;
use windows_core::PCWSTR;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const SPAWN_COOLDOWN: Duration = Duration::from_secs(3);

/// 输入法引擎客户端抽象（便于纯 Rust 单元测试注入本地 Mock / 真实核心引擎）。
pub trait EngineClient {
    fn query(&mut self, raw_input: &str, context_before_cursor: &str, limit: usize) -> IpcQueryResponse;
    fn query_english(
        &mut self,
        prefix: &str,
        _context_before_cursor: &str,
        _limit: usize,
    ) -> IpcQueryResponse {
        IpcQueryResponse::fallback(prefix)
    }
    fn commit(&mut self, word: &str, pinyin_key: &str);
    fn commit_with_context(&mut self, word: &str, pinyin_key: &str, _context_before_cursor: &str) {
        self.commit(word, pinyin_key);
    }
    fn revert_commit_with_context(
        &mut self,
        _word: &str,
        _pinyin_key: &str,
        _context_before_cursor: &str,
    ) {
    }
}

fn to_wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 基于 Windows Named Pipe 的进程外引擎客户端。
pub struct NamedPipeEngineClient {
    pipe_name: String,
    handle: Option<HANDLE>,
    last_spawn_attempt: Option<Instant>,
}

// HANDLE 仅为内核对象句柄，外层由 Mutex 串行保护跨线程访问
unsafe impl Send for NamedPipeEngineClient {}

impl NamedPipeEngineClient {
    pub fn new(pipe_name: String) -> Self {
        Self {
            pipe_name,
            handle: None,
            last_spawn_attempt: None,
        }
    }

    pub fn new_default() -> Self {
        Self::new(default_pipe_name())
    }

    fn disconnect(&mut self) {
        if let Some(h) = self.handle.take() {
            unsafe {
                let _ = CloseHandle(h);
            }
        }
    }

    fn try_connect(&mut self) -> Result<HANDLE, String> {
        if let Some(h) = self.handle {
            return Ok(h);
        }
        let wide = to_wide_z(&self.pipe_name);
        let h = unsafe {
            match CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                HANDLE::default(),
            ) {
                Ok(handle) => handle,
                Err(_) => {
                    let err = GetLastError().0;
                    if err == ERROR_PIPE_BUSY.0 {
                        let _ = WaitNamedPipeW(PCWSTR(wide.as_ptr()), 15);
                        CreateFileW(
                            PCWSTR(wide.as_ptr()),
                            FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                            FILE_SHARE_NONE,
                            None,
                            OPEN_EXISTING,
                            FILE_ATTRIBUTE_NORMAL,
                            HANDLE::default(),
                        )
                        .map_err(|e| format!("管道繁忙超时: {e:?}"))?
                    } else {
                        return Err(format!("管道不可达 (err={err})"));
                    }
                }
            }
        };
        self.handle = Some(h);
        Ok(h)
    }

    fn maybe_spawn_daemon(&mut self) {
        let now = Instant::now();
        if let Some(last) = self.last_spawn_attempt {
            if now.duration_since(last) < SPAWN_COOLDOWN {
                return;
            }
        }
        self.last_spawn_attempt = Some(now);

        let mut candidates = Vec::new();
        let hmod_val = crate::GLOBAL_HINSTANCE.load(Ordering::Relaxed);
        if hmod_val != 0 {
            if let Ok(dll_path) =
                crate::register::query_dll_path(windows::Win32::Foundation::HMODULE(hmod_val as *mut _))
            {
                if let Some(parent) = PathBuf::from(dll_path).parent() {
                    candidates.push(parent.join("pureboard-daemon.exe"));
                }
            }
        }
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            candidates.push(PathBuf::from(local_app).join("PureBoard").join("pureboard-daemon.exe"));
        }

        if let Some(exe) = candidates.into_iter().find(|p| p.is_file()) {
            let mut cmd = Command::new(exe);
            cmd.creation_flags(CREATE_NO_WINDOW);
            if self.pipe_name != default_pipe_name() {
                cmd.arg("--pipe").arg(&self.pipe_name);
            }
            let _ = cmd.spawn();
        }
    }

    fn send_and_recv_once(&mut self, req: &IpcRequest) -> Result<IpcResponse, String> {
        let handle = self.try_connect()?;
        let frame = encode_frame(req)?;
        let mut offset = 0usize;
        while offset < frame.len() {
            let mut written = 0u32;
            let ok = unsafe { WriteFile(handle, Some(&frame[offset..]), Some(&mut written), None) };
            if ok.is_err() || written == 0 {
                self.disconnect();
                return Err("IPC WriteFile 失败".to_string());
            }
            offset += written as usize;
        }

        let mut len_buf = [0u8; 4];
        if !read_exact_pipe(handle, &mut len_buf) {
            self.disconnect();
            return Err("IPC 读取响应长度失败".to_string());
        }
        let len = u32::from_le_bytes(len_buf) as usize;
        if len > MAX_FRAME_BYTES {
            self.disconnect();
            return Err(format!("IPC 响应长度越界: {len}"));
        }

        let mut body = vec![0u8; len];
        if !read_exact_pipe(handle, &mut body) {
            self.disconnect();
            return Err("IPC 读取响应体失败".to_string());
        }

        serde_json::from_slice(&body).map_err(|e| format!("IPC 响应反序列化失败: {e}"))
    }

    /// 仅尝试向已运行的守护进程发送一次请求，失败时不自动拉起守护进程（供 deploy/uninstall/status 使用）。
    pub fn request_no_spawn(&mut self, req: &IpcRequest) -> Result<IpcResponse, String> {
        match self.send_and_recv_once(req) {
            Ok(resp) => Ok(resp),
            Err(err) => {
                self.disconnect();
                Err(err)
            }
        }
    }

    pub fn request(&mut self, req: &IpcRequest) -> Result<IpcResponse, String> {
        match self.send_and_recv_once(req) {
            Ok(resp) => Ok(resp),
            Err(_) => {
                // 断线自动重连 1 次；若仍不可达则节流拉起守护进程并立刻降级返回
                self.disconnect();
                if let Ok(resp) = self.send_and_recv_once(req) {
                    return Ok(resp);
                }
                self.maybe_spawn_daemon();
                Err("守护进程暂不可用".to_string())
            }
        }
    }
}

impl Drop for NamedPipeEngineClient {
    fn drop(&mut self) {
        self.disconnect();
    }
}

impl EngineClient for NamedPipeEngineClient {
    fn query(
        &mut self,
        raw_input: &str,
        context_before_cursor: &str,
        limit: usize,
    ) -> IpcQueryResponse {
        let req = IpcRequest::Query {
            raw_input: raw_input.to_string(),
            context_before_cursor: context_before_cursor.to_string(),
            limit,
        };
        match self.request(&req) {
            Ok(IpcResponse::QueryResult(qr)) => qr,
            _ => IpcQueryResponse::fallback(raw_input),
        }
    }

    fn query_english(
        &mut self,
        prefix: &str,
        context_before_cursor: &str,
        limit: usize,
    ) -> IpcQueryResponse {
        let req = IpcRequest::QueryEnglish {
            prefix: prefix.to_string(),
            context_before_cursor: context_before_cursor.to_string(),
            limit,
        };
        match self.request(&req) {
            Ok(IpcResponse::QueryResult(qr)) => qr,
            _ => IpcQueryResponse::fallback(prefix),
        }
    }

    fn commit(&mut self, word: &str, pinyin_key: &str) {
        self.commit_with_context(word, pinyin_key, "");
    }

    fn commit_with_context(&mut self, word: &str, pinyin_key: &str, context_before_cursor: &str) {
        let req = IpcRequest::Commit {
            word: word.to_string(),
            pinyin_key: pinyin_key.to_string(),
            context_before_cursor: context_before_cursor.to_string(),
        };
        let _ = self.request(&req);
    }

    fn revert_commit_with_context(
        &mut self,
        word: &str,
        pinyin_key: &str,
        context_before_cursor: &str,
    ) {
        let req = IpcRequest::RevertCommit {
            word: word.to_string(),
            pinyin_key: pinyin_key.to_string(),
            context_before_cursor: context_before_cursor.to_string(),
        };
        let _ = self.request(&req);
    }
}

fn read_exact_pipe(handle: HANDLE, buf: &mut [u8]) -> bool {
    let mut offset = 0usize;
    while offset < buf.len() {
        let mut got = 0u32;
        let ok = unsafe { ReadFile(handle, Some(&mut buf[offset..]), Some(&mut got), None) };
        if ok.is_err() || got == 0 {
            return false;
        }
        offset += got as usize;
    }
    true
}
