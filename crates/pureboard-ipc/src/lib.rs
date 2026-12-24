//! PureBoard 进程外 Named Pipe IPC 轻量协议定义与帧编解码（零 ML/mmap 依赖）。

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};

/// 单帧最大允许载荷（256 KB），防止异常输入导致 OOM。
pub const MAX_FRAME_BYTES: usize = 256 * 1024;

/// 协议版本号。
pub const IPC_PROTOCOL_VERSION: u32 = 2;

/// 对外传输的候选词条目。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IpcCandidateItem {
    pub text: String,
    pub pinyin_key: String,
    pub score: f64,
    pub neural_score: f32,
    pub is_symbol: bool,
    pub is_english: bool,
    pub hint: String,
    pub consumed_chars: usize,
    pub syllable_count: usize,
}

/// 单次查询响应载荷。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IpcQueryResponse {
    pub raw_input: String,
    pub candidates: Vec<IpcCandidateItem>,
    pub decode_ms: f64,
    pub rerank_ms: f64,
    pub total_ms: f64,
    pub used_neural_rerank: bool,
    pub segmented_pinyin: String,
    pub first_syllable: String,
}

impl IpcQueryResponse {
    /// 守护进程暂不可用时的优雅降级结果：保留原始输入串直出，绝不阻塞宿主软件。
    pub fn fallback(raw_input: &str) -> Self {
        let len = raw_input.chars().count();
        Self {
            raw_input: raw_input.to_string(),
            candidates: if raw_input.is_empty() {
                Vec::new()
            } else {
                vec![IpcCandidateItem {
                    text: raw_input.to_string(),
                    pinyin_key: raw_input.to_string(),
                    score: 1.0,
                    neural_score: 0.0,
                    is_symbol: false,
                    is_english: true,
                    hint: String::new(),
                    consumed_chars: len,
                    syllable_count: 0,
                }]
            },
            decode_ms: 0.0,
            rerank_ms: 0.0,
            total_ms: 0.0,
            used_neural_rerank: false,
            segmented_pinyin: raw_input.to_string(),
            first_syllable: String::new(),
        }
    }
}

/// TSF 轻壳发往 `pureboard-daemon` 的请求。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum IpcRequest {
    Ping,
    Query {
        raw_input: String,
        context_before_cursor: String,
        limit: usize,
    },
    QueryEnglish {
        prefix: String,
        #[serde(default)]
        context_before_cursor: String,
        limit: usize,
    },
    Commit {
        word: String,
        pinyin_key: String,
        #[serde(default)]
        context_before_cursor: String,
    },
    RevertCommit {
        word: String,
        pinyin_key: String,
        #[serde(default)]
        context_before_cursor: String,
    },
    TrainPersonal,
    ResetPersonal,
    Shutdown,
}

/// `pureboard-daemon` 返回给 TSF 轻壳的响应。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum IpcResponse {
    Pong {
        version: u32,
        word_count: usize,
        engine_kind: String,
    },
    QueryResult(IpcQueryResponse),
    Ack,
    Error(String),
}

/// 清理用户名/标签中不宜出现在 Named Pipe 或 Mutex 名称中的字符。
pub fn sanitize_pipe_segment(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "default".to_string()
    } else {
        cleaned
    }
}

/// 获取默认命名管道路径（支持环境变量 `PUREBOARD_IPC_PIPE` 覆盖，便于隔离测试）。
pub fn default_pipe_name() -> String {
    if let Ok(custom) = std::env::var("PUREBOARD_IPC_PIPE") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "default".to_string());
    format!(r"\\.\pipe\PureBoard.Engine.v2.{}", sanitize_pipe_segment(&user))
}

/// 将任意可序列化消息编码为 `4 字节小端长度前缀 + UTF-8 JSON` 字节帧。
pub fn encode_frame<T: Serialize>(msg: &T) -> Result<Vec<u8>, String> {
    let body = serde_json::to_vec(msg).map_err(|e| format!("IPC 序列化失败: {e}"))?;
    if body.len() > MAX_FRAME_BYTES {
        return Err(format!(
            "IPC 消息超过上限 ({} > {} bytes)",
            body.len(),
            MAX_FRAME_BYTES
        ));
    }
    let mut frame = Vec::with_capacity(4 + body.len());
    frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
    frame.extend_from_slice(&body);
    Ok(frame)
}

/// 从带长度前缀的字节切片中解码单帧 JSON 消息。
pub fn decode_frame<T: for<'de> Deserialize<'de>>(frame: &[u8]) -> Result<T, String> {
    if frame.len() < 4 {
        return Err("IPC 帧过短，缺少 4 字节长度头".to_string());
    }
    let len = u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(format!("IPC 帧声明长度越界: {len}"));
    }
    if frame.len() < 4 + len {
        return Err(format!(
            "IPC 帧数据不完整: 需要 {} 字节，实际 {} 字节",
            4 + len,
            frame.len()
        ));
    }
    serde_json::from_slice(&frame[4..4 + len]).map_err(|e| format!("IPC 反序列化失败: {e}"))
}

/// 从任意 `Read` 流中读取并反序列化一帧消息。
pub fn read_frame<R: Read, T: for<'de> Deserialize<'de>>(reader: &mut R) -> std::io::Result<T> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf)?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("IPC 帧长度超出限制: {len}"),
        ));
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    serde_json::from_slice(&body)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))
}

/// 将一帧消息写入任意 `Write` 流并立即刷新。
pub fn write_frame<W: Write, T: Serialize>(writer: &mut W, msg: &T) -> std::io::Result<()> {
    let frame = encode_frame(msg)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    writer.write_all(&frame)?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_frame_roundtrip_and_limits() {
        let req = IpcRequest::Query {
            raw_input: "nihao".to_string(),
            context_before_cursor: "今天".to_string(),
            limit: 40,
        };
        let encoded = encode_frame(&req).unwrap();
        let decoded: IpcRequest = decode_frame(&encoded).unwrap();
        assert_eq!(req, decoded);

        let mut cursor = std::io::Cursor::new(Vec::new());
        let resp = IpcResponse::Pong {
            version: IPC_PROTOCOL_VERSION,
            word_count: 1024,
            engine_kind: "pbdc+pmi-svd".to_string(),
        };
        write_frame(&mut cursor, &resp).unwrap();
        cursor.set_position(0);
        let decoded_resp: IpcResponse = read_frame(&mut cursor).unwrap();
        assert_eq!(resp, decoded_resp);

        // 截断帧拒绝
        assert!(decode_frame::<IpcRequest>(&encoded[..3]).is_err());
        assert!(decode_frame::<IpcRequest>(&encoded[..encoded.len() - 1]).is_err());

        // RevertCommit 编解码校验
        let rev = IpcRequest::RevertCommit {
            word: "不过纯".to_string(),
            pinyin_key: "bu guo chun".to_string(),
            context_before_cursor: "有时候还是".to_string(),
        };
        let rev_encoded = encode_frame(&rev).unwrap();
        let rev_decoded: IpcRequest = decode_frame(&rev_encoded).unwrap();
        assert_eq!(rev, rev_decoded);

        // QueryEnglish 编解码校验
        let qe = IpcRequest::QueryEnglish {
            prefix: "transf".to_string(),
            context_before_cursor: "using a ".to_string(),
            limit: 5,
        };
        let qe_encoded = encode_frame(&qe).unwrap();
        let qe_decoded: IpcRequest = decode_frame(&qe_encoded).unwrap();
        assert_eq!(qe, qe_decoded);
    }

    #[test]
    fn test_sanitize_and_fallback() {
        assert_eq!(sanitize_pipe_segment("user.name\\pc"), "user_name_pc");
        let fb = IpcQueryResponse::fallback("GitHub");
        assert_eq!(fb.candidates.len(), 1);
        assert_eq!(fb.candidates[0].text, "GitHub");
        assert!(fb.candidates[0].is_english);
    }
}
