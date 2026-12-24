//! 端到端加密（AES-256-GCM）CRDT 个人词库同步载荷编解码器。

use crate::user_dict::UserDictSnapshot;
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const SYNC_MAGIC: &str = "PB_SYNC_E2EE_V1";
const PBKDF_SALT: &[u8] = b"PureBoard::E2EE::CRDT::Salt::v1";

/// 传输到云端或导出的纯密文同步信封（服务端无法窥探任何词条明文）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedSyncEnvelope {
    pub magic: String,
    pub version: u32,
    /// 96-bit 随机 Nonce (Base64)
    pub nonce_b64: String,
    /// AES-256-GCM 密文与 Auth Tag (Base64)
    pub ciphertext_b64: String,
}

/// 从用户主同步口令派生 256-bit 对称密钥（多轮 SHA-256 拉伸以保持跨端极轻量且高强度）。
fn derive_key(passphrase: &str) -> [u8; 32] {
    let mut state = [0u8; 32];
    let mut h = Sha256::new();
    h.update(PBKDF_SALT);
    h.update(passphrase.as_bytes());
    state.copy_from_slice(&h.finalize());

    for round in 0u32..4096 {
        let mut r = Sha256::new();
        r.update(state);
        r.update(round.to_le_bytes());
        r.update(PBKDF_SALT);
        state.copy_from_slice(&r.finalize());
    }
    state
}

/// 将个人词库快照加密为可安全上传至任意公网/WebDAV 的密文 JSON 字符串。
pub fn encrypt_snapshot(snapshot: &UserDictSnapshot, passphrase: &str) -> Result<String, String> {
    if passphrase.trim().len() < 4 {
        return Err("同步口令过短（至少需要 4 个字符）".to_string());
    }
    let key_bytes = derive_key(passphrase);
    let cipher = Aes256Gcm::new_from_slice(&key_bytes)
        .map_err(|e| format!("初始化 AES-256-GCM 失败: {e}"))?;

    let mut nonce_bytes = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);

    let plaintext = serde_json::to_vec(snapshot)
        .map_err(|e| format!("序列化快照失败: {e}"))?;
    let ciphertext = cipher
        .encrypt(nonce, plaintext.as_slice())
        .map_err(|e| format!("加密同步载荷失败: {e}"))?;

    let env = EncryptedSyncEnvelope {
        magic: SYNC_MAGIC.to_string(),
        version: 1,
        nonce_b64: B64.encode(nonce_bytes),
        ciphertext_b64: B64.encode(ciphertext),
    };
    serde_json::to_string(&env).map_err(|e| format!("序列化密文信封失败: {e}"))
}

/// 使用用户主同步口令解密并验证远程密文信封完整性。
pub fn decrypt_snapshot(envelope_json: &str, passphrase: &str) -> Result<UserDictSnapshot, String> {
    let env: EncryptedSyncEnvelope = serde_json::from_str(envelope_json)
        .map_err(|e| format!("同步密文信封 JSON 格式无效: {e}"))?;
    if env.magic != SYNC_MAGIC {
        return Err("同步信封 Magic 不匹配".to_string());
    }

    let nonce_bytes = B64
        .decode(env.nonce_b64.as_bytes())
        .map_err(|e| format!("解码 Nonce 失败: {e}"))?;
    if nonce_bytes.len() != 12 {
        return Err("Nonce 长度无效".to_string());
    }
    let ciphertext = B64
        .decode(env.ciphertext_b64.as_bytes())
        .map_err(|e| format!("解码密文失败: {e}"))?;

    let key_bytes = derive_key(passphrase);
    let cipher = Aes256Gcm::new_from_slice(&key_bytes)
        .map_err(|e| format!("初始化解密器失败: {e}"))?;
    let plaintext = cipher
        .decrypt(Nonce::from_slice(&nonce_bytes), ciphertext.as_slice())
        .map_err(|_| "AES-256-GCM 解密校验失败（口令错误或数据已被篡改）".to_string())?;

    serde_json::from_slice::<UserDictSnapshot>(&plaintext)
        .map_err(|e| format!("反序列化同步快照失败: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::user_dict::UserDict;

    #[test]
    fn test_e2ee_roundtrip_and_tamper_detection() {
        let mut src = UserDict::new("win-pc");
        src.record_commit("薛定谔方程", "xue ding e fang cheng");
        let snap = src.export_snapshot();

        let sealed = encrypt_snapshot(&snap, "my-secret-passphrase").unwrap();
        // 密文中绝不能包含明文词条
        assert!(!sealed.contains("薛定谔"));

        // 错误口令必须被 AEAD Tag 拒绝
        assert!(decrypt_snapshot(&sealed, "wrong-pass").is_err());

        // 正确口令无损还原
        let restored = decrypt_snapshot(&sealed, "my-secret-passphrase").unwrap();
        assert_eq!(restored.entries.len(), 1);
        assert_eq!(restored.entries[0].word, "薛定谔方程");
    }
}
