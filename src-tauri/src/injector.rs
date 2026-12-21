// injector.rs — env 注入: vault key → 客户端环境变量 (v0.7.0 客户端注入)
// 机制: Windows 用户级环境变量 (setx) — Codex / Claude Code / Hermes 均读标准变量名
// 红线: 日志/审计/账本只记变量名与来源身份, 绝不记 key 值
// 安全: 默认 dry-run; 已存在的变量拒绝覆盖 (防误杀手填值), --force 才覆盖

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// env 变量名映射 (16 家内置 + 大写兜底)
pub fn suggest_env_name(provider: &str) -> String {
    match provider.to_lowercase().as_str() {
        "openai" => "OPENAI_API_KEY".into(),
        "anthropic" => "ANTHROPIC_API_KEY".into(),
        "deepseek" => "DEEPSEEK_API_KEY".into(),
        "siliconflow" => "SILICONFLOW_API_KEY".into(),
        "zhipu" => "ZHIPU_API_KEY".into(),
        "moonshot" => "MOONSHOT_API_KEY".into(),
        "minimax" => "MINIMAX_API_KEY".into(),
        "openrouter" => "OPENROUTER_API_KEY".into(),
        "nvidia" => "NVIDIA_API_KEY".into(),
        "github" => "GITHUB_TOKEN".into(),
        "npm" => "NPM_TOKEN".into(),
        "huggingface" => "HF_TOKEN".into(),
        "cloudflare" => "CLOUDFLARE_API_TOKEN".into(),
        "gemini" => "GEMINI_API_KEY".into(),
        "groq" => "GROQ_API_KEY".into(),
        "telegram" => "TELEGRAM_BOT_TOKEN".into(),
        _ => format!("{}_API_KEY", provider.to_uppercase()),
    }
}

/// 掩码显示 (只露首尾各 4 字符)
pub fn mask_value(value: &str) -> String {
    if value.is_empty() {
        return "(空)".into();
    }
    if value.len() <= 8 {
        return "****".into();
    }
    format!("{}...{}", &value[..4], &value[value.len() - 4..])
}

/// 一条注入计划 (dry-run 的展示内容 — 不含 token 明文)
#[derive(Debug, Clone)]
pub struct InjectPlan {
    /// 目标环境变量名 (如 DEEPSEEK_API_KEY)
    pub var_name: String,
    /// 来源 vault 身份 (展示用, 不含 token)
    pub source: String,
    /// 当前变量已有值 (掩码); None = 未设置
    pub existing: Option<String>,
}

impl InjectPlan {
    /// 生成注入计划: 解析当前环境变量值 (掩码)
    pub fn build(provider: &str, alias: &str, current: Option<&str>) -> Self {
        let existing = current.filter(|v| !v.is_empty()).map(mask_value);
        InjectPlan {
            var_name: suggest_env_name(provider),
            source: format!("vault: {}.{}", provider, alias),
            existing,
        }
    }

    /// 人读计划 (dry-run 输出)
    pub fn describe(&self) -> String {
        let cur = self.existing.as_deref().unwrap_or("未设置");
        format!(
            "[计划] 写入用户环境变量:\n  变量:   {}\n  来源:   {}\n  当前值: {}",
            self.var_name, self.source, cur
        )
    }
}

/// 注入账本条目 — 只记身份, 不记 key 值
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct InjectRecord {
    pub var_name: String,
    pub provider: String,
    pub alias: String,
    /// ISO-8601 本地时间
    pub injected_at: String,
}

/// 注入账本 (app_dir/injections.json) — 用于 --list 与 --revert 定位变量名
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct InjectJournal {
    pub records: Vec<InjectRecord>,
}

impl InjectJournal {
    fn path() -> PathBuf {
        crate::app_dir().join("injections.json")
    }

    pub fn load() -> Self {
        match fs::read_to_string(Self::path()) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
            Err(_) => InjectJournal::default(),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::path();
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, &json).map_err(|e| format!("写入账本失败: {}", e))?;
        fs::rename(&tmp, &path).map_err(|e| format!("替换账本失败: {}", e))?;
        Ok(())
    }

    /// 记录一次注入 (同变量名重复注入 → 替换旧记录, 更新来源与时间)
    pub fn record(&mut self, provider: &str, alias: &str, var_name: &str) {
        self.records.retain(|r| r.var_name != var_name);
        self.records.push(InjectRecord {
            var_name: var_name.to_string(),
            provider: provider.to_string(),
            alias: alias.to_string(),
            injected_at: crate::lifecycle::today_ts(),
        });
    }

    /// 查找某个 provider 的注入记录 (可能有多把 alias 注入同 provider)
    pub fn find_by_provider(&self, provider: &str) -> Vec<&InjectRecord> {
        self.records
            .iter()
            .filter(|r| r.provider == provider)
            .collect()
    }

    /// 移除某变量的记录 (revert 后)
    pub fn remove_var(&mut self, var_name: &str) -> bool {
        let before = self.records.len();
        self.records.retain(|r| r.var_name != var_name);
        self.records.len() < before
    }
}

/// revert 计划 (dry-run 展示, 不含任何值)
#[derive(Debug, Clone)]
pub struct RevertPlan {
    pub var_name: String,
    pub source: String,
    /// 当前变量是否真的有值 (None = 已是空/未设置)
    pub current: Option<String>,
}

impl RevertPlan {
    pub fn describe(&self) -> String {
        let cur = self.current.as_deref().unwrap_or("未设置");
        format!(
            "[计划] 删除用户环境变量:\n  变量:   {}\n  来源:   {}\n  当前值: {} (删除后本机程序不再读取该 key)",
            self.var_name, self.source, cur
        )
    }
}

/// 列出账本的展示文本
pub fn describe_journal(j: &InjectJournal) -> String {
    if j.records.is_empty() {
        return "注入账本为空。`keyhub inject <provider> [alias]` 写入第一个环境变量。".into();
    }
    let mut out = format!("注入账本 ({} 条):\n", j.records.len());
    out.push_str(&format!("{:<28} {:<24} {}\n", "变量", "来源", "注入时间"));
    out.push_str(&"-".repeat(84));
    out.push('\n');
    for r in &j.records {
        out.push_str(&format!(
            "{:<28} {:<24} {}\n",
            r.var_name,
            format!("{}.{}", r.provider, r.alias),
            r.injected_at
        ));
    }
    out
}

/// 从 reg query 输出解析某个变量的值 (纯函数, 可测)
/// 输出形如:
/// ```text
/// HKEY_CURRENT_USER\Environment
///     DEEPSEEK_API_KEY    REG_SZ    sk-xxx
/// ```
pub fn parse_reg_value(output: &str, var: &str) -> Option<String> {
    for line in output.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix(var) {
            // 防前缀误配 (FOO vs FOOBAR): var 后必须是空白
            if !rest.starts_with(char::is_whitespace) {
                continue;
            }
            let rest = rest.trim_start();
            let value = match rest
                .strip_prefix("REG_SZ")
                .or_else(|| rest.strip_prefix("REG_EXPAND_SZ"))
            {
                Some(v) => v,
                None => continue, // 其他类型 (DWORD 等) 跳过
            };
            let v = value.trim();
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

/// 读用户级环境变量的权威值 (reg query, 不受调用方 shell 环境块新旧影响)
/// setx 写的是注册表; 从 bash 等旧 shell 起的子进程 env 块是快照, 不可靠
pub fn read_user_env(var_name: &str) -> Option<String> {
    let out = std::process::Command::new("reg")
        .args(["query", "HKCU\\Environment", "/v", var_name])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_reg_value(&String::from_utf8_lossy(&out.stdout), var_name).filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_name_maps_known_providers() {
        assert_eq!(suggest_env_name("openai"), "OPENAI_API_KEY");
        assert_eq!(suggest_env_name("DeepSeek"), "DEEPSEEK_API_KEY");
        assert_eq!(suggest_env_name("nvidia"), "NVIDIA_API_KEY");
        assert_eq!(suggest_env_name("github"), "GITHUB_TOKEN");
        assert_eq!(suggest_env_name("telegram"), "TELEGRAM_BOT_TOKEN");
        // 未知厂商 → 大写兜底
        assert_eq!(suggest_env_name("myai"), "MYAI_API_KEY");
    }

    #[test]
    fn mask_hides_middle() {
        assert_eq!(mask_value("sk-1234567890abcd"), "sk-1...abcd");
        assert_eq!(mask_value("short"), "****");
        assert_eq!(mask_value(""), "(空)");
    }

    #[test]
    fn plan_detects_existing_value() {
        let p = InjectPlan::build("deepseek", "main", None);
        assert_eq!(p.var_name, "DEEPSEEK_API_KEY");
        assert_eq!(p.source, "vault: deepseek.main");
        assert!(p.existing.is_none());
        assert!(p.describe().contains("当前值: 未设置"));

        let p2 = InjectPlan::build("deepseek", "main", Some("sk-existing1234"));
        assert_eq!(p2.existing.as_deref(), Some("sk-e...1234"));
        assert!(p2.describe().contains("sk-e...1234"));
    }

    #[test]
    fn journal_roundtrip_and_dedup() {
        let mut j = InjectJournal::default();
        j.record("deepseek", "main", "DEEPSEEK_API_KEY");
        j.record("deepseek", "backup", "DEEPSEEK_API_KEY"); // 同变量 → 替换
        assert_eq!(j.records.len(), 1);
        assert_eq!(j.records[0].alias, "backup");
        assert_eq!(j.find_by_provider("deepseek").len(), 1);
        assert!(j.find_by_provider("openai").is_empty());

        let json = serde_json::to_string(&j).unwrap();
        let back: InjectJournal = serde_json::from_str(&json).unwrap();
        assert_eq!(back.records[0].var_name, "DEEPSEEK_API_KEY");

        assert!(j.remove_var("DEEPSEEK_API_KEY"));
        assert!(j.records.is_empty());
        assert!(!j.remove_var("NOPE"));
    }

    #[test]
    fn parse_reg_value_extracts_regsz() {
        let out =
            "\r\nHKEY_CURRENT_USER\\Environment\r\n    DEEPSEEK_API_KEY    REG_SZ    ***\r\n\r\n";
        assert_eq!(
            parse_reg_value(out, "DEEPSEEK_API_KEY").as_deref(),
            Some("***")
        );
        // 未设置的变量 (reg query 失败时输出为空)
        assert!(parse_reg_value("", "NOPE").is_none());
        // 前缀不能误配 (FOO 不能匹配 FOOBAR 行)
        let out2 = "    FOOBAR    REG_SZ    x";
        assert!(parse_reg_value(out2, "FOO").is_none());
        // 其他类型跳过
        let out3 = "    PATH    REG_EXPAND_SZ    %USERPROFILE%\\bin";
        assert_eq!(
            parse_reg_value(out3, "PATH").as_deref(),
            Some("%USERPROFILE%\\bin")
        );
    }
}
