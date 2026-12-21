// temptoken.rs — 临时 key (B1.2)
// 代理签发 kht_ 前缀 TTL 令牌: agent 持令牌走代理等价于真 key, 到期拒 (401)
// 格式: kht_<base64url(payload_json)>.<hmac_sha256_hex>
//   payload = {"agent":..,"provider":..,"alias":..,"exp":unix_secs}
// 签名密钥: app_dir()/.keyhub_token_key (随机 32B, 首次签发时创建)
// 红线: 令牌本身不含真 key; 代理验签通过后才注入真 key

use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine as _};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const TOKEN_KEY_FILE: &str = ".keyhub_token_key";
const TOKEN_PREFIX: &str = "kht_";
/// 默认 TTL: 15 分钟; 可配 (60s ~ 24h)
pub const DEFAULT_TTL_SECS: u64 = 900;
const MAX_TTL_SECS: u64 = 86_400;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TempPayload {
    pub agent: String,
    pub provider: String,
    pub alias: String,
    /// 过期时间 (unix 秒)
    pub exp: u64,
}

fn token_key_path() -> std::path::PathBuf {
    crate::app_dir().join(TOKEN_KEY_FILE)
}

/// 加载或创建签名密钥 (32 随机字节)
fn load_or_create_key() -> Result<Vec<u8>, String> {
    let path = token_key_path();
    if let Ok(data) = fs::read(&path) {
        if data.len() == 32 {
            return Ok(data);
        }
    }
    let mut key = vec![0u8; 32];
    rand::thread_rng().fill_bytes(&mut key);
    fs::write(&path, &key).map_err(|e| format!("写入签名密钥失败: {}", e))?;
    Ok(key)
}

/// HMAC-SHA256 (无 hmac crate, 手写; sha2 已在依赖里)
fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k.copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut inner = Sha256::new();
    inner.update(&ipad);
    inner.update(msg);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(&opad);
    outer.update(&inner);
    let out = outer.finalize();
    let mut sig = [0u8; 32];
    sig.copy_from_slice(&out);
    sig
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

/// TTL 钳制: 最小 1s, 最大 24h
fn clamp_ttl(ttl_secs: Option<u64>) -> u64 {
    ttl_secs.unwrap_or(DEFAULT_TTL_SECS).clamp(1, MAX_TTL_SECS)
}

/// 签发临时令牌
pub fn mint(
    agent: &str,
    provider: &str,
    alias: &str,
    ttl_secs: Option<u64>,
) -> Result<String, String> {
    let key = load_or_create_key()?;
    let payload = TempPayload {
        agent: agent.to_string(),
        provider: provider.to_string(),
        alias: alias.to_string(),
        exp: now_unix() + clamp_ttl(ttl_secs),
    };
    let payload_json = serde_json::to_vec(&payload).map_err(|e| format!("序列化失败: {}", e))?;
    let body = B64.encode(payload_json);
    let sig = hex::encode(hmac_sha256(&key, body.as_bytes()));
    Ok(format!("{}{}.{}", TOKEN_PREFIX, body, sig))
}

/// 验签 + 解 payload; 过期/伪造/格式错返回 Err(原因)
pub fn verify(token: &str) -> Result<TempPayload, String> {
    let rest = token
        .strip_prefix(TOKEN_PREFIX)
        .ok_or_else(|| "不是 kht_ 临时令牌".to_string())?;
    let (body, sig) = rest
        .split_once('.')
        .ok_or_else(|| "令牌格式错误 (缺签名段)".to_string())?;
    let key = load_or_create_key()?;
    let expect = hex::encode(hmac_sha256(&key, body.as_bytes()));
    if !constant_time_eq(expect.as_bytes(), sig.as_bytes()) {
        return Err("令牌签名验证失败".into());
    }
    let bytes = B64
        .decode(body)
        .map_err(|_| "令牌 payload base64 解码失败".to_string())?;
    let payload: TempPayload =
        serde_json::from_slice(&bytes).map_err(|_| "令牌 payload 解析失败".to_string())?;
    if payload.exp <= now_unix() {
        return Err(format!("临时令牌已过期 (exp={})", payload.exp));
    }
    Ok(payload)
}

/// 定长比较 (防时序侧信道; 两者长度不同直接 false)
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// .keyhub_token_key 是进程级共享文件, 测试串行
    static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn clean() {
        let _ = fs::remove_file(token_key_path());
    }

    #[test]
    fn roundtrip() {
        let _g = TEST_LOCK.lock().unwrap();
        clean();
        let t = mint("agent-a", "deepseek", "main", Some(600)).unwrap();
        assert!(t.starts_with("kht_"));
        assert_eq!(t.matches('.').count(), 1);
        let p = verify(&t).unwrap();
        assert_eq!(p.agent, "agent-a");
        assert_eq!(p.provider, "deepseek");
        assert_eq!(p.alias, "main");
        assert!(p.exp > now_unix());
        clean();
    }

    #[test]
    fn tampered_signature_rejected() {
        let _g = TEST_LOCK.lock().unwrap();
        clean();
        let t = mint("agent-a", "deepseek", "main", Some(600)).unwrap();
        // 把最后一位换成一个必定不同的字符 (原字符恰为 '0' 时改为 '1', 否则用 '0') —
        // 否则 ~1.5% 概率"篡改"结果与原 token 相同, 测试偶发失败
        let orig = *t.as_bytes().last().unwrap();
        let flipped = if orig == b'0' { b'1' } else { b'0' };
        let bad = format!("{}{}", &t[..t.len() - 1], flipped as char); // 改签名最后一位
        assert!(verify(&bad).is_err(), "篡改签名必须拒绝");
        clean();
    }

    #[test]
    fn tampered_payload_rejected() {
        let _g = TEST_LOCK.lock().unwrap();
        clean();
        let t = mint("agent-a", "deepseek", "main", Some(600)).unwrap();
        let rest = t.strip_prefix("kht_").unwrap();
        let (body, sig) = rest.split_once('.').unwrap();
        // payload 换成别的 alias, 签名不变 → 必须拒绝
        let forged =
            B64.encode(br#"{"agent":"x","provider":"openai","alias":"main","exp":9999999999}"#);
        let bad = format!("kht_{}.{}", forged, sig);
        let _ = body;
        assert!(verify(&bad).is_err(), "伪造 payload 必须拒绝");
        clean();
    }

    #[test]
    fn expired_rejected() {
        let _g = TEST_LOCK.lock().unwrap();
        clean();
        // ttl 钳制最小 1s → 无法签已过期的; 改为签 1s 后手工验签前 sleep
        let t = mint("agent-a", "deepseek", "main", Some(1)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let err = verify(&t).unwrap_err();
        assert!(err.contains("过期"), "应报过期: {}", err);
        clean();
    }

    #[test]
    fn not_a_temp_token() {
        let _g = TEST_LOCK.lock().unwrap();
        clean();
        assert!(verify("sk-realkey").is_err());
        assert!(verify("").is_err());
        clean();
    }
}
