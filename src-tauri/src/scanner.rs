// scanner.rs — 扫描本机散落的 API Key
// 扫描目标: .env 文件, Claude/Codex 配置, 系统环境变量

use std::path::PathBuf;

use crate::vault::VaultKey;

pub struct FoundKey {
    pub provider: String,
    pub alias: String,
    pub token: String,
    pub source: String,           // 发现位置描述
    pub confidence: &'static str, // "high" / "medium"
}

/// 从 env 变量名推断厂商
fn provider_from_env_name(name: &str) -> Option<&'static str> {
    let n = name.to_uppercase();
    if n.contains("OPENAI") || n == "OAI_KEY" {
        return Some("openai");
    }
    if n.contains("DEEPSEEK") {
        return Some("deepseek");
    }
    if n.contains("ANTHROPIC") || n.contains("CLAUDE") {
        return Some("anthropic");
    }
    if n.contains("SILICONFLOW") || n.contains("SILICON") {
        return Some("siliconflow");
    }
    if n.contains("ZHIPU") || n.contains("BIGMODEL") || n.contains("GLM") {
        return Some("zhipu");
    }
    if n.contains("MOONSHOT") || n.contains("KIMI") {
        return Some("moonshot");
    }
    if n.contains("MINIMAX") {
        return Some("minimax");
    }
    if n.contains("OPENROUTER") {
        return Some("openrouter");
    }
    if n.contains("NVIDIA") || n.contains("NIM") {
        return Some("nvidia");
    }
    if n.contains("GEMINI") || n.contains("GOOGLE") {
        return Some("gemini");
    }
    None
}

/// 从文件名 (如 hermes_nvidia_api_key) 推断厂商: 按 _ 分段找第一个认识的厂商段
fn provider_from_filename(name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    for seg in lower.split(|c| c == '_' || c == '-' || c == '.') {
        match seg {
            "openai" | "deepseek" | "anthropic" | "claude" | "siliconflow" | "silicon"
            | "zhipu" | "bigmodel" | "moonshot" | "kimi" | "minimax" | "openrouter" | "nvidia"
            | "nim" | "gemini" | "google" => return provider_from_env_name(seg),
            _ => {}
        }
    }
    None
}

/// 扫描 ~/.openclaw/ 目录: hermes_nvidia_api_key 这类文件名即密钥文件
fn scan_openclaw_dir() -> Vec<FoundKey> {
    let dir = dirs_home().join(".openclaw");
    let mut found = Vec::new();
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(_) => return found,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let fname = match path.file_name().and_then(|n| n.to_str()) {
            Some(n) => n.to_string(),
            None => continue,
        };
        let lower = fname.to_lowercase();
        // 只认 *api_key* / *apikey* / *_key 命名
        if !(lower.contains("api_key") || lower.contains("apikey") || lower.ends_with("_key")) {
            continue;
        }
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(_) => continue,
        };
        let token = content.trim().to_string();
        if !looks_like_token(&token) {
            continue;
        }
        let provider = match provider_from_filename(&fname) {
            Some(p) => p.to_string(),
            None => continue, // 不认识的厂商跳过 (导入也没法用)
        };
        found.push(FoundKey {
            provider,
            alias: fname.clone(),
            token,
            source: format!("文件 {}", path.display()),
            confidence: "high",
        });
    }
    found
}

/// token 是否像真的 API key (长度 + 字符集)
fn looks_like_token(value: &str) -> bool {
    let v = value.trim();
    if v.len() < 20 || v.len() > 200 {
        return false;
    }
    // 排除占位符
    let lower = v.to_lowercase();
    if lower.contains("your_")
        || lower.contains("xxx")
        || lower.contains("placeholder")
        || lower.contains("changeme")
        || lower == "sk-1234"
        || lower.starts_with("test-")
    {
        return false;
    }
    v.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// 扫描 .env 风格文件内容
fn scan_env_content(content: &str, source: &str) -> Vec<FoundKey> {
    let mut found = Vec::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (k, v) = match line.split_once('=') {
            Some((k, v)) => (k.trim(), v.trim().trim_matches('"').trim_matches('\'')),
            None => continue,
        };
        if v.is_empty() {
            continue;
        }
        if let Some(provider) = provider_from_env_name(k) {
            if looks_like_token(v) {
                found.push(FoundKey {
                    provider: provider.into(),
                    alias: format!("{}-import", provider),
                    token: v.to_string(),
                    source: source.to_string(),
                    confidence: "high",
                });
            }
        }
    }
    found
}

/// 扫描 JSON 文件里的 key (Claude/Codex 风格)
fn scan_json_content(content: &str, source: &str) -> Vec<FoundKey> {
    let mut found = Vec::new();
    let json: serde_json::Value = match serde_json::from_str(content) {
        Ok(j) => j,
        Err(_) => return found,
    };
    // 递归查找所有含 api_key/token 的字段
    fn walk(val: &serde_json::Value, path: &str, out: &mut Vec<(String, String)>) {
        match val {
            serde_json::Value::Object(map) => {
                for (k, v) in map {
                    let v_str = match v {
                        serde_json::Value::String(s) => s.clone(),
                        _ => {
                            walk(v, &format!("{}.{}", path, k), out);
                            continue;
                        }
                    };
                    let kl = k.to_lowercase();
                    if (kl.contains("api_key") || kl.contains("apikey") || kl == "token")
                        && looks_like_token(&v_str)
                    {
                        out.push((format!("{}.{}", path, k), v_str));
                    } else {
                        walk(v, &format!("{}.{}", path, k), out);
                    }
                }
            }
            serde_json::Value::Array(arr) => {
                for (i, v) in arr.iter().enumerate() {
                    walk(v, &format!("{}[{}]", path, i), out);
                }
            }
            _ => {}
        }
    }
    let mut hits = Vec::new();
    walk(&json, "", &mut hits);
    for (path, token) in hits {
        // 从 path 猜厂商
        let provider = provider_from_env_name(&path).unwrap_or("openai");
        let alias = path.rsplit('.').next().unwrap_or("imported").to_string();
        found.push(FoundKey {
            provider: provider.into(),
            alias,
            token,
            source: source.to_string(),
            confidence: "medium",
        });
    }
    found
}

pub fn scan_all() -> Vec<FoundKey> {
    let mut found = Vec::new();
    let home = dirs_home();

    // 0. OpenClaw 风格密钥文件 (~/.openclaw/hermes_nvidia_api_key 等)
    found.extend(scan_openclaw_dir());

    // 1. 系统环境变量
    for (k, v) in std::env::vars() {
        if let Some(provider) = provider_from_env_name(&k) {
            if looks_like_token(&v) {
                found.push(FoundKey {
                    provider: provider.into(),
                    alias: "env".into(),
                    token: v,
                    source: format!("环境变量 {}", k),
                    confidence: "high",
                });
            }
        }
    }

    // 2. .env 文件 (常见位置)
    let env_targets: Vec<PathBuf> = vec![
        home.join(".env"),
        home.join(".claude/.env"),
        home.join(".codex/.env"),
        home.join("AppData/Roaming/npm/.env"),
    ];
    for path in env_targets {
        if let Ok(content) = std::fs::read_to_string(&path) {
            let src = format!("文件 {}", path.display());
            found.extend(scan_env_content(&content, &src));
        }
    }

    // 3. Claude 配置
    let claude_json = home.join(".claude.json");
    if let Ok(content) = std::fs::read_to_string(&claude_json) {
        found.extend(scan_json_content(
            &content,
            &format!("文件 {}", claude_json.display()),
        ));
    }
    let claude_settings = home.join(".claude/settings.json");
    if let Ok(content) = std::fs::read_to_string(&claude_settings) {
        found.extend(scan_json_content(
            &content,
            &format!("文件 {}", claude_settings.display()),
        ));
    }

    // 4. Codex 配置
    let codex_auth = home.join(".codex/auth.json");
    if let Ok(content) = std::fs::read_to_string(&codex_auth) {
        found.extend(scan_json_content(
            &content,
            &format!("文件 {}", codex_auth.display()),
        ));
    }

    // 5. 当前目录和 .env
    for name in [".env", ".env.local", ".env.production"] {
        if let Ok(content) = std::fs::read_to_string(name) {
            found.extend(scan_env_content(&content, &format!("./{}", name)));
        }
    }

    // 去重 (同 token 只留第一条)
    let mut seen = std::collections::HashSet::new();
    found.retain(|f| seen.insert(f.token.clone()));

    found
}

fn dirs_home() -> PathBuf {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
}

/// 扫描结果 → 可导入的 VaultKey 列表 (去重: 跳过 vault 已有的)
pub fn to_vault_keys(found: &[FoundKey], existing: &[VaultKey]) -> Vec<VaultKey> {
    let existing_tokens: std::collections::HashSet<&str> =
        existing.iter().map(|k| k.token.as_str()).collect();
    let mut keys = Vec::new();
    let mut used_alias = std::collections::HashSet::new();
    for f in found {
        if existing_tokens.contains(f.token.as_str()) {
            continue;
        }
        let mut alias = f.alias.clone();
        // 别名去重
        let mut n = 1;
        while used_alias.contains(&format!("{}.{}", f.provider, alias)) {
            n += 1;
            alias = format!("{}-{}", f.alias, n);
        }
        used_alias.insert(format!("{}.{}", f.provider, alias));
        keys.push(VaultKey {
            provider: f.provider.clone(),
            alias,
            token: f.token.clone(),
            group: Some("import".into()),
            note: Some(format!("来自: {}", f.source)),
            created_at: crate::cli::chrono_like_now(),
            // 扫描导入的 key 默认非敏感 (批量导入场景, 人工逐个标记代价高)
            sensitive: false,
            // 扫描无法得知到期日, 留空 (GUI 可后续设置)
            expires_at: None,
        });
    }
    keys
}

/// 扫描用户指定目录 (GUI 「扫描指定文件夹」用)
/// 边界: 递归 3 层, 跳过 node_modules/.git/target 等噪音目录, 单文件 <1MB, 最多 2000 个文件
/// 识别: .env* 风格文件 + *.json 文件
pub fn scan_dir(root: &str) -> Result<Vec<FoundKey>, String> {
    let root_path = std::path::Path::new(root);
    if !root_path.is_dir() {
        return Err(format!("目录不存在: {}", root));
    }
    let mut found = Vec::new();
    let mut file_count = 0usize;
    scan_dir_recursive(root_path, root_path, 0, &mut found, &mut file_count)?;
    Ok(found)
}

fn scan_dir_recursive(
    root: &std::path::Path,
    dir: &std::path::Path,
    depth: usize,
    found: &mut Vec<FoundKey>,
    file_count: &mut usize,
) -> Result<(), String> {
    if depth > 3 || *file_count > 2000 || found.len() > 200 {
        return Ok(());
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => {
            // 根目录读不了算错误; 子目录无权访问 (如 Windows 保护目录) 跳过不中断
            if depth == 0 {
                return Err(format!("读取目录失败 {}: {}", dir.display(), e));
            }
            return Ok(());
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            // 跳过噪音/超大目录
            let skip = matches!(
                name.as_str(),
                "node_modules"
                    | ".git"
                    | "target"
                    | "dist"
                    | "build"
                    | ".venv"
                    | "__pycache__"
                    | "vendor"
                    | ".cache"
                    | "AppData"
            ) || name.starts_with("venv");
            if !skip {
                scan_dir_recursive(root, &path, depth + 1, found, file_count)?;
            }
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let lower = name.to_lowercase();
        let is_env = lower == ".env" || lower.starts_with(".env.");
        let is_json = lower.ends_with(".json");
        if !is_env && !is_json {
            continue;
        }
        // 大小限制
        let meta = match std::fs::metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.len() > 1_000_000 {
            continue;
        }
        *file_count += 1;
        let rel = path.strip_prefix(root).unwrap_or(&path);
        let source = format!("文件 {}", rel.display());
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(_) => continue,
        };
        if is_env {
            found.extend(scan_env_content(&content, &source));
        } else {
            found.extend(scan_json_content(&content, &source));
        }
    }
    Ok(())
}
