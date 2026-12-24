//! PureBoard 单实例进程外 Named Pipe 引擎守护进程。
//! 全机仅加载一份词库、一份用户词典与一份重排模型，供所有宿主进程的轻壳 TSF DLL 共享访问。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use pureboard_core::PureBoardEngine;
use pureboard_ipc::{
    default_pipe_name, sanitize_pipe_segment, IpcCandidateItem, IpcQueryResponse, IpcRequest,
    IpcResponse, IPC_PROTOCOL_VERSION, MAX_FRAME_BYTES,
};
use std::collections::VecDeque;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_ALREADY_EXISTS, ERROR_BROKEN_PIPE,
    ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL,
    FILE_FLAG_OVERLAPPED, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING,
    PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW, PIPE_READMODE_BYTE,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Threading::CreateMutexW;
use windows_core::PCWSTR;

const SDDL_PIPE_ALLOW_SANDBOX: &str = "D:(A;;GRGW;;;AU)(A;;GRGW;;;AC)(A;;GRGW;;;S-1-15-2-2)S:(ML;;NW;;;LW)";
const MAX_TRAIN_BUFFER: usize = 256;
const IDLE_TRAIN_SECS: u64 = 180;

#[inline]
fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 隐私护栏：跳过含连续 >= 6 位数字、邮箱 @、URL 或纯 ASCII 密码特征的文本。
fn is_privacy_safe_sentence(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.chars().count() < 4 {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains('@') || lower.contains("http") || lower.contains("www.") {
        return false;
    }
    let mut digit_run = 0usize;
    let mut cjk_cnt = 0usize;
    for ch in trimmed.chars() {
        if ch.is_ascii_digit() {
            digit_run += 1;
            if digit_run >= 6 {
                return false;
            }
        } else {
            digit_run = 0;
        }
        if ('\u{4e00}'..='\u{9fff}').contains(&ch) {
            cjk_cnt += 1;
        }
    }
    cjk_cnt >= 3
}

fn is_on_ac_power() -> bool {
    let mut st = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut st) }.is_ok() {
        st.ACLineStatus == 1
    } else {
        false
    }
}

struct TrainBuffer {
    sentences: VecDeque<String>,
    pending_count: usize,
    last_activity_ts: AtomicU64,
}

impl TrainBuffer {
    fn new() -> Self {
        Self {
            sentences: VecDeque::with_capacity(MAX_TRAIN_BUFFER),
            pending_count: 0,
            last_activity_ts: AtomicU64::new(now_unix_secs()),
        }
    }

    fn touch(&self) {
        self.last_activity_ts.store(now_unix_secs(), Ordering::Release);
    }

    fn push_safe(&mut self, ctx: &str, word: &str) {
        let tail: String = ctx
            .chars()
            .rev()
            .take(24)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let combined = format!("{}{}", tail.trim_start(), word.trim());
        if !is_privacy_safe_sentence(&combined) {
            return;
        }
        if self.sentences.len() >= MAX_TRAIN_BUFFER {
            self.sentences.pop_front();
        }
        self.sentences.push_back(combined);
        self.pending_count = self.pending_count.saturating_add(1);
    }

    fn take_recent(&mut self, max_items: usize) -> Vec<String> {
        let len = self.sentences.len();
        let start = len.saturating_sub(max_items);
        self.pending_count = 0;
        self.sentences.iter().skip(start).cloned().collect()
    }

    fn clear(&mut self) {
        self.sentences.clear();
        self.pending_count = 0;
    }

    /// 退格删除刚误选词时，倒序移除最近 3 条队列中匹配的待微调语料样本。
    fn revert_last_matching(&mut self, ctx: &str, word: &str) {
        let w = word.trim();
        if w.is_empty() || self.sentences.is_empty() {
            return;
        }
        let tail: String = ctx
            .chars()
            .rev()
            .take(24)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let combined = format!("{}{}", tail.trim_start(), w);
        let len = self.sentences.len();
        let start = len.saturating_sub(3);
        let mut hit_idx = None;
        for idx in (start..len).rev() {
            let s = &self.sentences[idx];
            if s == &combined || s.ends_with(w) {
                hit_idx = Some(idx);
                break;
            }
        }
        if let Some(idx) = hit_idx {
            self.sentences.remove(idx);
            self.pending_count = self.pending_count.saturating_sub(1);
        }
    }
}

struct DaemonArgs {
    assets_dir: Option<PathBuf>,
    user_dict_path: Option<PathBuf>,
    pipe_name: String,
    mode_status: bool,
    mode_stop: bool,
}

fn parse_args() -> DaemonArgs {
    let mut args = env::args().skip(1);
    let mut assets_dir = None;
    let mut user_dict_path = None;
    let mut pipe_name = default_pipe_name();
    let mut mode_status = false;
    let mut mode_stop = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--assets" => {
                if let Some(v) = args.next() {
                    assets_dir = Some(PathBuf::from(v));
                }
            }
            "--user-dict" => {
                if let Some(v) = args.next() {
                    user_dict_path = Some(PathBuf::from(v));
                }
            }
            "--pipe" => {
                if let Some(v) = args.next() {
                    pipe_name = v;
                }
            }
            "--status" => mode_status = true,
            "--stop" => mode_stop = true,
            _ => {}
        }
    }

    DaemonArgs {
        assets_dir,
        user_dict_path,
        pipe_name,
        mode_status,
        mode_stop,
    }
}

fn to_wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn append_log(msg: &str) {
    let base = env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| env::temp_dir());
    let dir = base.join("PureBoard").join("data");
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("daemon.log"))
    {
        let _ = writeln!(f, "[{ts}] {msg}");
    }
}

fn resolve_paths(args: &DaemonArgs) -> (PathBuf, Option<PathBuf>) {
    let mut asset_candidates = Vec::new();
    if let Some(ref p) = args.assets_dir {
        asset_candidates.push(p.clone());
    }
    if let Ok(env_assets) = env::var("PUREBOARD_ASSETS_DIR") {
        if !env_assets.trim().is_empty() {
            asset_candidates.push(PathBuf::from(env_assets));
        }
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(parent) = exe.parent() {
            asset_candidates.push(parent.join("assets"));
        }
    }
    if let Ok(local_app) = env::var("LOCALAPPDATA") {
        asset_candidates.push(PathBuf::from(&local_app).join("PureBoard").join("assets"));
    }
    asset_candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("assets"));

    let assets_dir = asset_candidates
        .into_iter()
        .find(|p| p.join("pureboard.pbdc").exists())
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("assets"));

    let user_dict_path = if let Some(ref p) = args.user_dict_path {
        Some(p.clone())
    } else if let Ok(env_ud) = env::var("PUREBOARD_USER_DICT") {
        if env_ud.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(env_ud))
        }
    } else if let Ok(local_app) = env::var("LOCALAPPDATA") {
        let data_dir = PathBuf::from(&local_app).join("PureBoard").join("data");
        if fs::create_dir_all(&data_dir).is_ok() {
            Some(data_dir.join("user_dict.json"))
        } else {
            None
        }
    } else {
        None
    };

    (assets_dir, user_dict_path)
}

/// 通过 Win32 API 对管道句柄写入全部字节。
fn pipe_write_all(handle: HANDLE, bytes: &[u8]) -> Result<(), String> {
    let mut offset = 0usize;
    while offset < bytes.len() {
        let mut written = 0u32;
        let ok = unsafe { WriteFile(handle, Some(&bytes[offset..]), Some(&mut written), None) };
        if let Err(e) = ok {
            return Err(format!("WriteFile 失败: {e:?}"));
        }
        if written == 0 {
            return Err("WriteFile 写入 0 字节".to_string());
        }
        offset += written as usize;
    }
    Ok(())
}

/// 通过 Win32 API 从管道句柄读取恰好 `buf.len()` 字节。
fn pipe_read_exact(handle: HANDLE, buf: &mut [u8]) -> Result<(), u32> {
    let mut offset = 0usize;
    while offset < buf.len() {
        let mut read = 0u32;
        let ok = unsafe { ReadFile(handle, Some(&mut buf[offset..]), Some(&mut read), None) };
        if ok.is_err() {
            let err = unsafe { GetLastError().0 };
            return Err(err);
        }
        if read == 0 {
            return Err(ERROR_BROKEN_PIPE.0);
        }
        offset += read as usize;
    }
    Ok(())
}

fn pipe_send_response(handle: HANDLE, resp: &IpcResponse) -> Result<(), String> {
    let frame = pureboard_ipc::encode_frame(resp)?;
    pipe_write_all(handle, &frame)
}

fn pipe_recv_request(handle: HANDLE) -> Result<IpcRequest, u32> {
    let mut len_buf = [0u8; 4];
    pipe_read_exact(handle, &mut len_buf)?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(ERROR_BROKEN_PIPE.0);
    }
    let mut body = vec![0u8; len];
    pipe_read_exact(handle, &mut body)?;
    serde_json::from_slice(&body).map_err(|_| ERROR_BROKEN_PIPE.0)
}

/// 向已运行的守护进程发送单个控制请求（供 `--status` / `--stop` / 唤醒停机使用）。
fn send_one_shot(pipe_name: &str, req: &IpcRequest, timeout_ms: u32) -> Result<IpcResponse, String> {
    let wide = to_wide_z(pipe_name);
    let handle = unsafe {
        match CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            HANDLE::default(),
        ) {
            Ok(h) => h,
            Err(_) => {
                let err = GetLastError().0;
                if err == ERROR_PIPE_BUSY.0 {
                    let _ = WaitNamedPipeW(PCWSTR(wide.as_ptr()), timeout_ms);
                    CreateFileW(
                        PCWSTR(wide.as_ptr()),
                        FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                        FILE_SHARE_NONE,
                        None,
                        OPEN_EXISTING,
                        FILE_ATTRIBUTE_NORMAL,
                        HANDLE::default(),
                    )
                    .map_err(|e| format!("无法连接管道 {pipe_name}: {e:?}"))?
                } else {
                    return Err(format!("管道未就绪 ({pipe_name}, err={err})"));
                }
            }
        }
    };

    let res = (|| {
        let req_frame = pureboard_ipc::encode_frame(req)?;
        pipe_write_all(handle, &req_frame)?;
        let mut len_buf = [0u8; 4];
        pipe_read_exact(handle, &mut len_buf).map_err(|e| format!("读取响应头失败: err={e}"))?;
        let len = u32::from_le_bytes(len_buf) as usize;
        if len > MAX_FRAME_BYTES {
            return Err(format!("响应帧过长: {len}"));
        }
        let mut body = vec![0u8; len];
        pipe_read_exact(handle, &mut body).map_err(|e| format!("读取响应体失败: err={e}"))?;
        serde_json::from_slice::<IpcResponse>(&body).map_err(|e| format!("解析响应失败: {e}"))
    })();

    unsafe {
        let _ = CloseHandle(handle);
    }
    res
}

fn wake_listener_pipe(pipe_name: &str) {
    let wide = to_wide_z(pipe_name);
    unsafe {
        if let Ok(h) = CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            HANDLE::default(),
        ) {
            let _ = CloseHandle(h);
        }
    }
}

/// 创建允许普通进程与 AppContainer/Low Integrity 沙箱进程连接的命名管道安全描述符。
fn create_pipe_instance(pipe_name: &str) -> Result<HANDLE, String> {
    let wide_pipe = to_wide_z(pipe_name);
    let wide_sddl = to_wide_z(SDDL_PIPE_ALLOW_SANDBOX);
    let mut sd = PSECURITY_DESCRIPTOR::default();

    let sd_ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(wide_sddl.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .is_ok()
    };

    let sa = if sd_ok && !sd.0.is_null() {
        Some(SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        })
    } else {
        append_log("SDDL 安全描述符构造失败，回退默认管道安全属性");
        None
    };

    let handle_res = unsafe {
        CreateNamedPipeW(
            PCWSTR(wide_pipe.as_ptr()),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            PIPE_UNLIMITED_INSTANCES,
            64 * 1024,
            64 * 1024,
            500,
            sa.as_ref().map(|s| s as *const SECURITY_ATTRIBUTES),
        )
    };

    if sd_ok && !sd.0.is_null() {
        unsafe {
            let _ = LocalFree(HLOCAL(sd.0));
        }
    }

    if handle_res == INVALID_HANDLE_VALUE {
        let err = unsafe { GetLastError().0 };
        return Err(format!("CreateNamedPipeW 失败: err={err}"));
    }
    Ok(handle_res)
}

fn handle_client(
    pipe_raw: usize,
    engine: Arc<Mutex<PureBoardEngine>>,
    train_buf: Arc<Mutex<TrainBuffer>>,
    stop_flag: Arc<AtomicBool>,
    pipe_name: String,
) {
    let handle = HANDLE(pipe_raw as *mut _);
    loop {
        if stop_flag.load(Ordering::Acquire) {
            break;
        }
        let req = match pipe_recv_request(handle) {
            Ok(r) => r,
            Err(err) => {
                if err != ERROR_BROKEN_PIPE.0 && err != ERROR_NO_DATA.0 {
                    let _ = err;
                }
                break;
            }
        };

        let mut should_stop = false;
        let resp = match req {
            IpcRequest::Ping => match engine.lock() {
                Ok(eng) => IpcResponse::Pong {
                    version: IPC_PROTOCOL_VERSION,
                    word_count: eng.lexicon.word_count(),
                    engine_kind: "pbdc+tiny-transformer-5m-q8".to_string(),
                },
                Err(_) => IpcResponse::Error("引擎锁异常".to_string()),
            },
            IpcRequest::Query {
                raw_input,
                context_before_cursor,
                limit,
            } => {
                if let Ok(tb) = train_buf.lock() {
                    tb.touch();
                }
                match engine.lock() {
                    Ok(eng) => {
                        let qr = eng.query(&raw_input, &context_before_cursor, limit.clamp(1, 128));
                        let candidates = qr
                            .candidates
                            .into_iter()
                            .map(|c| IpcCandidateItem {
                                text: c.text,
                                pinyin_key: c.pinyin_key,
                                score: c.score,
                                neural_score: c.neural_score,
                                is_symbol: c.is_symbol,
                                is_english: c.is_english,
                                hint: c.hint,
                                consumed_chars: c.consumed_chars,
                                syllable_count: c.syllable_count,
                            })
                            .collect();
                        IpcResponse::QueryResult(IpcQueryResponse {
                            raw_input: qr.raw_input,
                            candidates,
                            decode_ms: qr.decode_ms,
                            rerank_ms: qr.rerank_ms,
                            total_ms: qr.total_ms,
                            used_neural_rerank: qr.used_neural_rerank,
                            segmented_pinyin: qr.segmented_pinyin,
                            first_syllable: qr.first_syllable,
                        })
                    }
                    Err(_) => IpcResponse::Error("引擎锁异常".to_string()),
                }
            }
            IpcRequest::QueryEnglish {
                prefix,
                context_before_cursor,
                limit,
            } => {
                if let Ok(tb) = train_buf.lock() {
                    tb.touch();
                }
                match engine.lock() {
                    Ok(eng) => {
                        let qr = eng.query_english(
                            &prefix,
                            &context_before_cursor,
                            limit.clamp(1, 32),
                        );
                        let candidates = qr
                            .candidates
                            .into_iter()
                            .map(|c| IpcCandidateItem {
                                text: c.text,
                                pinyin_key: c.pinyin_key,
                                score: c.score,
                                neural_score: c.neural_score,
                                is_symbol: c.is_symbol,
                                is_english: c.is_english,
                                hint: c.hint,
                                consumed_chars: c.consumed_chars,
                                syllable_count: c.syllable_count,
                            })
                            .collect();
                        IpcResponse::QueryResult(IpcQueryResponse {
                            raw_input: qr.raw_input,
                            candidates,
                            decode_ms: qr.decode_ms,
                            rerank_ms: qr.rerank_ms,
                            total_ms: qr.total_ms,
                            used_neural_rerank: qr.used_neural_rerank,
                            segmented_pinyin: qr.segmented_pinyin,
                            first_syllable: qr.first_syllable,
                        })
                    }
                    Err(_) => IpcResponse::Error("引擎锁异常".to_string()),
                }
            }
            IpcRequest::Commit {
                word,
                pinyin_key,
                context_before_cursor,
            } => {
                if let Ok(mut tb) = train_buf.lock() {
                    tb.touch();
                    tb.push_safe(&context_before_cursor, &word);
                }
                match engine.lock() {
                    Ok(mut eng) => match eng.commit_with_context(&word, &pinyin_key, &context_before_cursor) {
                        Ok(_) => IpcResponse::Ack,
                        Err(e) => IpcResponse::Error(e),
                    },
                    Err(_) => IpcResponse::Error("引擎锁异常".to_string()),
                }
            }
            IpcRequest::RevertCommit {
                word,
                pinyin_key,
                context_before_cursor,
            } => {
                if let Ok(mut tb) = train_buf.lock() {
                    tb.touch();
                    tb.revert_last_matching(&context_before_cursor, &word);
                }
                match engine.lock() {
                    Ok(mut eng) => match eng.revert_commit_with_context(&word, &pinyin_key, &context_before_cursor) {
                        Ok(_) => IpcResponse::Ack,
                        Err(e) => IpcResponse::Error(e),
                    },
                    Err(_) => IpcResponse::Error("引擎锁异常".to_string()),
                }
            }
            IpcRequest::TrainPersonal => {
                let batch = train_buf
                    .lock()
                    .map(|mut tb| tb.take_recent(16))
                    .unwrap_or_default();
                match engine.lock() {
                    Ok(eng) => match eng.train_personal_lora(&batch, 0.015) {
                        Ok((n, loss)) => {
                            append_log(&format!("手动触发 LoRA 训练完成: {n} 句, loss={loss:.4}"));
                            IpcResponse::Ack
                        }
                        Err(e) => IpcResponse::Error(e),
                    },
                    Err(_) => IpcResponse::Error("引擎锁异常".to_string()),
                }
            }
            IpcRequest::ResetPersonal => {
                if let Ok(mut tb) = train_buf.lock() {
                    tb.clear();
                }
                match engine.lock() {
                    Ok(eng) => match eng.reset_personal_lora() {
                        Ok(_) => {
                            append_log("已清空个人轻量 LoRA 权重与缓存");
                            IpcResponse::Ack
                        }
                        Err(e) => IpcResponse::Error(e),
                    },
                    Err(_) => IpcResponse::Error("引擎锁异常".to_string()),
                }
            }
            IpcRequest::Shutdown => {
                should_stop = true;
                stop_flag.store(true, Ordering::Release);
                IpcResponse::Ack
            }
        };

        if pipe_send_response(handle, &resp).is_err() {
            break;
        }
        if should_stop {
            unsafe {
                let _ = FlushFileBuffers(handle);
            }
            wake_listener_pipe(&pipe_name);
            // 给客户端 30ms 读取 Ack，然后立即退出进程，防止其他宿主长连接的阻塞 ReadFile 拖死停机
            thread::sleep(Duration::from_millis(30));
            append_log("守护进程收到停机指令，正在立即退出");
            std::process::exit(0);
        }
    }

    unsafe {
        let _ = FlushFileBuffers(handle);
        let _ = DisconnectNamedPipe(handle);
        let _ = CloseHandle(handle);
    }
}

fn main() {
    let args = parse_args();
    // 消除未使用的 FILE_FLAG_OVERLAPPED 导入警告
    let _ = FILE_FLAG_OVERLAPPED;

    if args.mode_status {
        match send_one_shot(&args.pipe_name, &IpcRequest::Ping, 1000) {
            Ok(resp) => {
                println!("{}", serde_json::to_string(&resp).unwrap_or_default());
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    }

    if args.mode_stop {
        match send_one_shot(&args.pipe_name, &IpcRequest::Shutdown, 1500) {
            Ok(_) => {
                println!("STOPPED");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    }

    // 绑定管道名创建单实例命名 Mutex，避免同账户多开冲突
    let mutex_name = format!(
        "Local\\PureBoard.Daemon.{}",
        sanitize_pipe_segment(&args.pipe_name)
    );
    let wide_mutex = to_wide_z(&mutex_name);
    let mutex_handle = unsafe { CreateMutexW(None, false, PCWSTR(wide_mutex.as_ptr())) };
    let mutex_handle = match mutex_handle {
        Ok(h) => h,
        Err(e) => {
            append_log(&format!("CreateMutexW 失败: {e:?}"));
            std::process::exit(2);
        }
    };
    if unsafe { GetLastError().0 } == ERROR_ALREADY_EXISTS.0 {
        // 先探测旧实例是否仍健康响应；若旧实例已停止监听（僵尸态），尝试无缝接管
        if matches!(
            send_one_shot(&args.pipe_name, &IpcRequest::Ping, 200),
            Ok(IpcResponse::Pong { .. })
        ) {
            unsafe {
                let _ = CloseHandle(mutex_handle);
            }
            std::process::exit(0);
        }
        append_log("检测到旧守护进程 Mutex 仍存在但管道未响应，尝试接管服务");
    }

    let (assets_dir, user_dict_path) = resolve_paths(&args);
    append_log(&format!(
        "启动守护进程 pipe={} assets={} user_dict={:?}",
        args.pipe_name,
        assets_dir.display(),
        user_dict_path
    ));

    let engine = match PureBoardEngine::load(&assets_dir, user_dict_path.as_deref(), "win-daemon") {
        Ok(e) => Arc::new(Mutex::new(e)),
        Err(err) => {
            append_log(&format!("加载引擎失败: {err}"));
            unsafe {
                let _ = CloseHandle(mutex_handle);
            }
            std::process::exit(3);
        }
    };

    let stop_flag = Arc::new(AtomicBool::new(false));
    let train_buf = Arc::new(Mutex::new(TrainBuffer::new()));

    // 后台低优先级静默巡检线程：连续空闲 >=180s、积累 >=4 句且接通交流电时执行轻量 LoRA 微调
    let bg_eng = Arc::clone(&engine);
    let bg_tb = Arc::clone(&train_buf);
    let bg_stop = Arc::clone(&stop_flag);
    thread::spawn(move || {
        while !bg_stop.load(Ordering::Acquire) {
            thread::sleep(Duration::from_secs(30));
            if bg_stop.load(Ordering::Acquire) || !is_on_ac_power() {
                continue;
            }
            let batch = {
                let Ok(mut tb) = bg_tb.lock() else { continue };
                let idle = now_unix_secs().saturating_sub(tb.last_activity_ts.load(Ordering::Acquire));
                if idle < IDLE_TRAIN_SECS || tb.pending_count < 4 {
                    continue;
                }
                tb.take_recent(8)
            };
            if batch.is_empty() {
                continue;
            }
            // try_lock 绝不抢占前台按键推理锁
            if let Ok(eng) = bg_eng.try_lock() {
                if let Ok((n, loss)) = eng.train_personal_lora(&batch, 0.01) {
                    append_log(&format!("空闲静默 LoRA 训练完成: {n} 句, loss={loss:.4}"));
                }
            }
        }
    });

    let mut workers = Vec::new();

    while !stop_flag.load(Ordering::Acquire) {
        let pipe_handle = match create_pipe_instance(&args.pipe_name) {
            Ok(h) => h,
            Err(err) => {
                append_log(&err);
                thread::sleep(Duration::from_millis(100));
                continue;
            }
        };

        let connected = unsafe {
            match ConnectNamedPipe(pipe_handle, None) {
                Ok(_) => true,
                Err(_) => GetLastError().0 == ERROR_PIPE_CONNECTED.0,
            }
        };

        if !connected || stop_flag.load(Ordering::Acquire) {
            unsafe {
                let _ = CloseHandle(pipe_handle);
            }
            if stop_flag.load(Ordering::Acquire) {
                break;
            }
            continue;
        }

        let eng_clone = Arc::clone(&engine);
        let tb_clone = Arc::clone(&train_buf);
        let stop_clone = Arc::clone(&stop_flag);
        let name_clone = args.pipe_name.clone();
        let raw_h = pipe_handle.0 as usize;
        workers.push(thread::spawn(move || {
            handle_client(raw_h, eng_clone, tb_clone, stop_clone, name_clone);
        }));

        // 定期回收已完成线程句柄
        workers.retain(|h| !h.is_finished());
    }

    append_log("守护进程已安全退出");
    unsafe {
        let _ = CloseHandle(mutex_handle);
    }
}
