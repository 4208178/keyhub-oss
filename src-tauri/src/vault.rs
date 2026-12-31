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
        Self::new_in(&crate::app_dir(), master_password)
    }

    /// 指定目录派生密钥（盐文件也在该目录）
    pub fn new_in(dir: &std::path::Path, master_password: &str) -> Self {
        let salt = Self::load_or_create_salt_in(dir);
        let key = Self::derive_key(master_password, &salt);
        Crypto { key }
    }

    fn load_or_create_salt_in(dir: &std::path::Path) -> Vec<u8> {
        let path = dir.join(".keyhub_salt");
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
    /// vault.json 绝对路径（便携/自定义目录下可能与 exe 邻居不同）
    path: PathBuf,
}

impl Vault {
    pub fn open(master_password: &str) -> Result<Self, String> {
        Self::open_with_dir(&crate::app_dir(), master_password)
    }

    /// 指定目录打开（测试/自定义路径用）
    pub fn open_with_dir(dir: &std::path::Path, master_password: &str) -> Result<Self, String> {
        let crypto = Crypto::new_in(dir, master_password);
        let path = dir.join(VAULT_FILE);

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
            path,
        })
    }

    pub fn lock(&mut self) {
        if self.dirty {
            self.save().ok();
        }
    }

    pub fn save(&mut self) -> Result<(), String> {
        let tmp = self.path.with_extension("json.tmp");
        let json = serde_json::to_vec(&self.data).map_err(|e| format!("序列化失败: {}", e))?;
        let encrypted = self.crypto.encrypt(&json);

        // Atomic write
        fs::write(&tmp, &encrypted).map_err(|e| format!("写入临时文件失败: {}", e))?;
        fs::rename(&tmp, &self.path).map_err(|e| {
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
        let chars: Vec<char> = t.chars().collect();
        if chars.len() <= 8 {
            "****".to_string()
        } else {
            // 按字符截取（不能用字节切片，中文等多字节会在中间切开 panic）
            let head: String = chars[..4].iter().collect();
            let tail: String = chars[chars.len() - 4..].iter().collect();
            format!("{}...{}", head, tail)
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

    /// 修改/重命名自定义厂商 (id 变了会同步重映射该厂商下所有 key 的 provider)
    /// 内置厂商以代码为准, 禁止修改 (与 sync_from_vault 保持一致)
    pub fn update_provider(&mut self, old_id: &str, new: ProviderConfig) -> Result<(), String> {
        if crate::provider::BUILTIN_IDS.contains(&old_id) {
            return Err("内置厂商不能修改 (以代码为准)".into());
        }
        let idx = self
            .data
            .providers
            .iter()
            .position(|p| p.id == old_id)
            .ok_or_else(|| format!("厂商不存在: {}", old_id))?;
        if new.id != old_id {
            if crate::provider::BUILTIN_IDS.contains(&new.id.as_str()) {
                return Err(format!("不能改成内置厂商 ID: {}", new.id));
            }
            if self.data.providers.iter().any(|p| p.id == new.id) {
                return Err(format!("厂商 ID 已存在: {}", new.id));
            }
            for k in self.data.keys.iter_mut() {
                if k.provider == old_id {
                    k.provider = new.id.clone();
                }
            }
        }
        self.data.providers[idx] = new;
        self.dirty = true;
        Ok(())
    }

    /// 删除自定义厂商; cascade_keys=false 时若有 key 会拒绝 (避免孤儿 key)
    /// 返回被删除的 key 数 (cascade 时含该厂商全部 key)
    pub fn remove_provider(&mut self, id: &str, cascade_keys: bool) -> Result<usize, String> {
        if crate::provider::BUILTIN_IDS.contains(&id) {
            return Err("内置厂商不能删除".into());
        }
        if !self.data.providers.iter().any(|p| p.id == id) {
            return Err(format!("厂商不存在: {}", id));
        }
        let key_count = self.data.keys.iter().filter(|k| k.provider == id).count();
        if !cascade_keys && key_count > 0 {
            return Err(format!(
                "厂商 {} 有 {} 条密钥, 未选“一并删除”无法删除 (先删除 key 或勾选一并删除)",
                id,
                key_count
            ));
        }
        self.data.providers.retain(|p| p.id != id);
        if cascade_keys {
            self.data.keys.retain(|k| k.provider != id);
        }
        self.dirty = true;
        Ok(key_count)
    }

    /// 修改主密码: 验证旧密码 (用旧密钥解密磁盘 vault.json), 再用新密码重加密整份 vault (salt 不变, 密钥重算)
    pub fn change_password(&mut self, old_pw: &str, new_pw: &str) -> Result<(), String> {
        if new_pw.trim().is_empty() {
            return Err("新密码不能为空".into());
        }
        if new_pw == old_pw {
            return Err("新密码不能和旧密码一样".into());
        }
        let path = self.path.clone();
        let dir = path.parent().unwrap_or_else(|| std::path::Path::new("."));
        let raw = std::fs::read(&path).map_err(|e| format!("读取 vault.json 失败: {}", e))?;
        let old_crypto = Crypto::new_in(dir, old_pw);
        if old_crypto.decrypt(&raw).is_empty() {
            return Err("当前密码错误".into());
        }
        let json = serde_json::to_vec(&self.data).map_err(|e| format!("序列化失败: {}", e))?;
        let new_crypto = Crypto::new_in(dir, new_pw);
        let encrypted = new_crypto.encrypt(&json);
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, &encrypted).map_err(|e| format!("写入临时文件失败: {}", e))?;
        std::fs::rename(&tmp, &path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("替换 vault.json 失败: {}", e)
        })?;
        self.crypto = new_crypto;
        self.dirty = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_password_roundtrip_cli_flow() {
        // 模拟 CLI: 设置 KEYHUB_CONFIG_DIR + Vault::open(app_dir) + change_password + 重新 open
        let dir = std::env::temp_dir().join(format!("kh_pw_cli_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: 单测/串行环境设置 env
        std::env::set_var("KEYHUB_CONFIG_DIR", &dir);
        let mut v = Vault::open("old1").unwrap();
        v.add_key(VaultKey {
            provider: "p1".into(),
            alias: "k".into(),
            token: "tok1".into(),
            group: None,
            note: None,
            created_at: "1".into(),
            sensitive: false,
            expires_at: None,
        })
        .unwrap();
        v.save().unwrap();

        v.change_password("old1", "new1").unwrap();

        // 重新 open(app_dir) 用新密码
        let v2 = Vault::open("new1").expect("CLI 流程: 新密码应能打开");
        assert_eq!(v2.list_keys().len(), 1);
        assert_eq!(v2.list_keys()[0].token, "tok1");
        // 旧密码应失败
        assert!(Vault::open("old1").is_err(), "旧密码不应能打开");

        // 模拟 main.rs: run_cli 后 vault.lock() 再存盘, 验证不破坏
        let mut v3 = Vault::open("new1").unwrap();
        v3.lock();
        let v4 = Vault::open("new1").expect("lock 后新密码应仍能打开");
        assert_eq!(v4.list_keys()[0].token, "tok1");

        let _ = std::env::remove_var("KEYHUB_CONFIG_DIR");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn change_password_roundtrip() {
        // 用临时目录构造 vault, 改密码后旧失败新成功
        let dir = std::env::temp_dir().join(format!("kh_pw_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // 通过 app_dir 指向该目录: 这里直接测 Crypto 层逻辑
        let mut v = Vault::open_with_dir(&dir, "old1").unwrap();
        v.add_key(VaultKey {
            provider: "p1".into(),
            alias: "k".into(),
            token: "tok1".into(),
            group: None,
            note: None,
            created_at: "1".into(),
            sensitive: false,
            expires_at: None,
        })
        .unwrap();
        v.save().unwrap();

        // 改密
        v.change_password("old1", "new1").unwrap();

        // 旧密码应失败
        assert!(Vault::open_with_dir(&dir, "old1").is_err(), "旧密码仍能打开");
        // 新密码应能打开且数据完整
        let v2 = Vault::open_with_dir(&dir, "new1").expect("新密码应能打开");
        assert_eq!(v2.list_keys().len(), 1);
        assert_eq!(v2.list_keys()[0].token, "tok1");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_vault_without_sensitive_defaults_false() {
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
            path: std::path::PathBuf::from("vault.json"),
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
