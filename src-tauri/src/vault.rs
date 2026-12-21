// vault.rs — 加密存储层 (AES-256-GCM + PBKDF2-HMAC-SHA256)
// 设计来源: ApiVault-3 + api-key-vault (Web Crypto API 移植)
// 密钥派生: PBKDF2-HMAC-SHA256, 210000 iterations
// 存储: vault.json, 可便携 (放 exe 旁边)

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use pbkdf2::pbkdf2_hmac;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;

const VAULT_FILE: &str = "vault.json";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const KDF_ITERS: u32 = 210_000;

lazy_static::lazy_static! {
    static ref VAULT_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
}

pub struct Crypto {
    key: [u8; 32],
}

impl Crypto {
    pub fn new(master_password: &str) -> Self {
        let salt = Self::load_or_create_salt();
        let key = Self::derive_key(master_password, &salt);
        Crypto { key }
    }

    fn load_or_create_salt() -> Vec<u8> {
        let path = Self::salt_path();
        if path.exists() {
            let data = fs::read(&path).unwrap_or_default();
            if data.len() >= SALT_LEN {
                return data[..SALT_LEN].to_vec();
            }
        }
        let mut salt = vec![0u8; SALT_LEN];
        rand::thread_rng().fill_bytes(&mut salt);
        let _ = fs::write(&path, &salt);
        salt
    }

    fn salt_path() -> PathBuf {
        crate::app_dir().join(".keyhub_salt")
    }

    fn derive_key(password: &str, salt: &[u8]) -> [u8; 32] {
        let mut key = [0u8; 32];
        pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, KDF_ITERS, &mut key);
        key
    }

    fn encrypt(&self, plaintext: &[u8]) -> Vec<u8> {
        let cipher = Aes256Gcm::new_from_slice(&self.key).expect("AES-256 key init failed");

        let mut nonce_bytes = [0u8; NONCE_LEN];
        rand::thread_rng().fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let ciphertext = cipher.encrypt(nonce, plaintext).expect("encryption failed");

        // nonce(12) + ciphertext+tag
        let mut result = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        result.extend_from_slice(&nonce_bytes);
        result.extend_from_slice(&ciphertext);
        result
    }

    fn decrypt(&self, data: &[u8]) -> Vec<u8> {
        if data.len() < NONCE_LEN {
            return Vec::new();
        }
        let nonce = Nonce::from_slice(&data[..NONCE_LEN]);
        let ciphertext = &data[NONCE_LEN..];

        let cipher = Aes256Gcm::new_from_slice(&self.key).expect("AES-256 key init failed");

        cipher.decrypt(nonce, ciphertext).unwrap_or_default()
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct VaultData {
    pub keys: Vec<VaultKey>,
    pub providers: Vec<ProviderConfig>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct VaultKey {
    pub provider: String,
    pub alias: String,
    pub token: String,
    pub group: Option<String>,
    pub note: Option<String>,
    pub created_at: String,
    /// 敏感 key: MCP keyhub_get/mint_temp_key 命中时必须经 GUI 人工审批才释放明文 (B1.3)
    /// #[serde(default)] 兼容老 vault (无此字段 → false)
    #[serde(default)]
    pub sensitive: bool,
    /// B3.2: 到期日 YYYY-MM-DD (可选; GUI 7 天内高亮, 过期也提醒轮换)
    #[serde(default)]
    pub expires_at: Option<String>,
}

impl VaultKey {
    pub fn empty() -> Self {
        VaultKey {
            provider: String::new(),
            alias: String::new(),
            token: String::new(),
            group: Some(String::new()),
            note: Some(String::new()),
            created_at: String::new(),
            sensitive: false,
            expires_at: None,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ProviderConfig {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub homepage: Option<String>,
    pub auth_kind: String,
    pub health_method: String,
    pub health_url: String,
    /// 余额查询 API URL 模板 (可含 {base_url}); None = 无余额 API (v0.4.4)
    /// alias 兼容旧 vault 的 balance_script 字段名
    #[serde(alias = "balance_script")]
    pub balance_api: Option<String>,
}

impl VaultData {
    pub fn new() -> Self {
        VaultData {
            keys: Vec::new(),
            providers: Vec::new(),
        }
    }
}

pub struct Vault {
    crypto: Crypto,
    pub(crate) data: VaultData,
    dirty: bool,
}

impl Vault {
    pub fn open(master_password: &str) -> Result<Self, String> {
        let crypto = Crypto::new(master_password);
        let path = crate::app_dir().join(VAULT_FILE);

        let data = if path.exists() {
            let raw = fs::read(&path).map_err(|e| format!("读取 vault.json 失败: {}", e))?;
            let encrypted = crypto.decrypt(&raw);
            if encrypted.is_empty() {
                return Err("vault 解密失败 (密码错误或文件损坏)".into());
            }
            serde_json::from_slice(&encrypted).map_err(|e| format!("解析 vault 数据失败: {}", e))?
        } else {
            VaultData::new()
        };

        Ok(Vault {
            crypto,
            data,
            dirty: false,
        })
    }

    pub fn lock(&mut self) {
        if self.dirty {
            self.save().ok();
        }
    }

    pub fn save(&mut self) -> Result<(), String> {
        let path = crate::app_dir().join(VAULT_FILE);
        let json = serde_json::to_vec(&self.data).map_err(|e| format!("序列化失败: {}", e))?;
        let encrypted = self.crypto.encrypt(&json);

        // Atomic write
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, &encrypted).map_err(|e| format!("写入临时文件失败: {}", e))?;
        fs::rename(&tmp, &path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("替换 vault.json 失败: {}", e)
        })?;
        self.dirty = false;
        Ok(())
    }

    // --- Key CRUD ---
    pub fn list_keys(&self) -> Vec<VaultKey> {
        self.data.keys.clone()
    }

    pub fn add_key(&mut self, key: VaultKey) -> Result<(), String> {
        let id = format!("{}.{}", key.provider, key.alias);
        if self
            .data
            .keys
            .iter()
            .any(|k| format!("{}.{}", k.provider, k.alias) == id)
        {
            return Err(format!("密钥已存在: {}", id));
        }
        self.data.keys.push(key);
        self.dirty = true;
        Ok(())
    }

    /// 更新 key 内容; provider/alias 传新值即重命名 (身份冲突时报错)
    pub fn rename_or_update_key(
        &mut self,
        old_provider: &str,
        old_alias: &str,
        new_provider: &str,
        new_alias: &str,
        updates: VaultKey,
    ) -> Result<(), String> {
        let new_alias = new_alias.trim();
        if new_alias.is_empty() {
            return Err("别名不能为空".into());
        }
        if new_alias.chars().any(|c| c.is_whitespace()) {
            return Err("别名不能含空白字符".into());
        }
        let idx = self
            .data
            .keys
            .iter()
            .position(|k| k.provider == old_provider && k.alias == old_alias)
            .ok_or_else(|| format!("密钥不存在: {}.{}", old_provider, old_alias))?;
        // 身份变化时检查目标未占用
        if (new_provider != old_provider || new_alias != old_alias)
            && self
                .data
                .keys
                .iter()
                .any(|k| k.provider == new_provider && k.alias == new_alias)
        {
            return Err(format!("目标密钥已存在: {}.{}", new_provider, new_alias));
        }
        let k = &mut self.data.keys[idx];
        k.provider = new_provider.to_string();
        k.alias = new_alias.to_string();
        k.token = updates.token;
        k.group = updates.group;
        k.note = updates.note;
        k.sensitive = updates.sensitive;
        k.expires_at = updates.expires_at;
        self.dirty = true;
        Ok(())
    }

    /// 切换 key 的敏感标记 (B1.3; GUI 勾选/CLI sensitive 命令共用)
    pub fn set_sensitive(
        &mut self,
        provider: &str,
        alias: &str,
        sensitive: bool,
    ) -> Result<(), String> {
        let k = self
            .data
            .keys
            .iter_mut()
            .find(|k| k.provider == provider && k.alias == alias)
            .ok_or_else(|| format!("密钥不存在: {}.{}", provider, alias))?;
        k.sensitive = sensitive;
        self.dirty = true;
        Ok(())
    }

    /// B3.2: 设置/清除 key 到期日 (Some("YYYY-MM-DD") / None 清空)
    pub fn set_expires_at(
        &mut self,
        provider: &str,
        alias: &str,
        expires_at: Option<String>,
    ) -> Result<(), String> {
        let k = self
            .data
            .keys
            .iter_mut()
            .find(|k| k.provider == provider && k.alias == alias)
            .ok_or_else(|| format!("密钥不存在: {}.{}", provider, alias))?;
        k.expires_at = expires_at;
        self.dirty = true;
        Ok(())
    }

    pub fn delete_key(&mut self, provider: &str, alias: &str) -> Result<(), String> {
        let id = format!("{}.{}", provider, alias);
        let before = self.data.keys.len();
        self.data
            .keys
            .retain(|k| format!("{}.{}", k.provider, k.alias) != id);
        if self.data.keys.len() < before {
            self.dirty = true;
            Ok(())
        } else {
            Err(format!("密钥不存在: {}", id))
        }
    }

    pub fn find_key(&self, provider: &str, alias: &str) -> Option<&VaultKey> {
        self.data
            .keys
            .iter()
            .find(|k| k.provider == provider && k.alias == alias)
    }

    pub fn masked_token(key: &VaultKey) -> String {
        let t = &key.token;
        if t.len() <= 8 {
            "****".to_string()
        } else {
            format!("{}...{}", &t[..4], &t[t.len() - 4..])
        }
    }

    // --- Provider CRUD ---
    pub fn list_providers(&self) -> Vec<ProviderConfig> {
        self.data.providers.clone()
    }

    pub fn add_provider(&mut self, p: ProviderConfig) -> Result<(), String> {
        if self.data.providers.iter().any(|x| x.id == p.id) {
            return Err(format!("厂商已存在: {}", p.id));
        }
        self.data.providers.push(p);
        self.dirty = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_vault_without_sensitive_defaults_false() {
        // 老 vault (v0.5.0 之前) 的 VaultKey JSON 没有 sensitive 字段
        let json = r#"{"provider":"deepseek","alias":"main","token":"sk-x","group":null,"note":null,"created_at":"1"}"#;
        let k: VaultKey = serde_json::from_str(json).unwrap();
        assert!(!k.sensitive);
    }

    #[test]
    fn sensitive_roundtrip() {
        let mut k = VaultKey::empty();
        assert!(!k.sensitive);
        k.sensitive = true;
        let json = serde_json::to_string(&k).unwrap();
        assert!(json.contains("\"sensitive\":true"));
        let back: VaultKey = serde_json::from_str(&json).unwrap();
        assert!(back.sensitive);
    }

    #[test]
    fn set_sensitive_toggles() {
        let mut v = Vault {
            crypto: Crypto::new("pw"),
            data: VaultData::new(),
            dirty: false,
        };
        v.add_key(VaultKey {
            provider: "openai".into(),
            alias: "main".into(),
            token: "sk-x".into(),
            group: None,
            note: None,
            created_at: "1".into(),
            sensitive: false,
            expires_at: None,
        })
        .unwrap();
        v.set_sensitive("openai", "main", true).unwrap();
        assert!(v.find_key("openai", "main").unwrap().sensitive);
        v.set_sensitive("openai", "main", false).unwrap();
        assert!(!v.find_key("openai", "main").unwrap().sensitive);
        assert!(v.set_sensitive("openai", "nope", true).is_err());
    }
}
