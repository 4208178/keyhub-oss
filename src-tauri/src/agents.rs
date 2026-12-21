// agents.rs — agent 身份 + scope 白名单 (B1.1)
// 配置: app_dir()/agents.json
//   {"agents": {"<agent_id>": {"allow": [["provider","alias"], ...]}}}
// alias 支持 "*" 通配 (该 provider 下所有 key); provider 精确匹配
// fail-closed: agent 未在配置中 → 拒绝一切 get/run/mint 并提示去配置
// agent id 来源: MCP initialize 时 params.clientInfo.name (默认 "unknown")

use std::fs;

use serde::{Deserialize, Serialize};

const AGENTS_FILE: &str = "agents.json";

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct AgentsConfig {
    #[serde(default)]
    pub agents: std::collections::HashMap<String, AgentEntry>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct AgentEntry {
    /// (provider, alias) 白名单; alias 可用 "*"
    #[serde(default)]
    pub allow: Vec<[String; 2]>,
}

impl AgentsConfig {
    /// 该 agent 是否允许访问 (provider, alias)
    pub fn is_allowed(&self, agent_id: &str, provider: &str, alias: &str) -> bool {
        match self.agents.get(agent_id) {
            Some(entry) => entry
                .allow
                .iter()
                .any(|pair| pair[0] == provider && (pair[1] == "*" || pair[1] == alias)),
            None => false, // fail-closed
        }
    }
}

fn agents_path() -> std::path::PathBuf {
    crate::app_dir().join(AGENTS_FILE)
}

/// 读取配置; 文件不存在/损坏 → 空配置 (等价于拒绝一切, fail-closed)
pub fn load() -> AgentsConfig {
    match fs::read(agents_path()) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => AgentsConfig::default(),
    }
}

/// 配置模板 (给用户复制; CLI `agents` 命令和越权错误提示共用)
pub fn template() -> String {
    serde_json::to_string_pretty(&serde_json::json!({
        "agents": {
            "claude-code": {
                "allow": [["deepseek", "main"], ["openai", "*"]]
            }
        }
    }))
    .unwrap()
}

/// scope 检查: Ok = 放行; Err(原因) = 拒绝 (调用方记审计 + 返回错误文本)
pub fn check(agent_id: &str, provider: &str, alias: &str) -> Result<(), String> {
    let cfg = load();
    if cfg.agents.is_empty() {
        return Err(format!(
            "scope 拒绝: agents.json 未配置 (fail-closed)。请在 {} 添加 agent 白名单, 模板:\n{}",
            agents_path().display(),
            template()
        ));
    }
    if cfg.is_allowed(agent_id, provider, alias) {
        Ok(())
    } else {
        Err(format!(
            "scope 拒绝: agent '{}' 不在 {}.{} 的白名单中。请编辑 {} 添加 [\"{}\", \"{}\"]",
            agent_id,
            provider,
            alias,
            agents_path().display(),
            provider,
            alias
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(json: &str) -> AgentsConfig {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn exact_match() {
        let c = cfg(r#"{"agents":{"a":{"allow":[["deepseek","main"]]}}}"#);
        assert!(c.is_allowed("a", "deepseek", "main"));
        assert!(!c.is_allowed("a", "deepseek", "other"));
        assert!(!c.is_allowed("a", "openai", "main"));
    }

    #[test]
    fn wildcard_alias() {
        let c = cfg(r#"{"agents":{"a":{"allow":[["openai","*"]]}}}"#);
        assert!(c.is_allowed("a", "openai", "main"));
        assert!(c.is_allowed("a", "openai", "backup"));
        assert!(!c.is_allowed("a", "deepseek", "main"));
    }

    #[test]
    fn unknown_agent_denied() {
        let c = cfg(r#"{"agents":{"a":{"allow":[["openai","*"]]}}}"#);
        assert!(!c.is_allowed("ghost", "openai", "main"));
    }

    #[test]
    fn empty_config_denies_all() {
        let c = AgentsConfig::default();
        assert!(!c.is_allowed("anyone", "openai", "main"));
    }

    #[test]
    fn provider_no_wildcard() {
        // provider 不支持 "*" (只在 alias 位)
        let c = cfg(r#"{"agents":{"a":{"allow":[["*","*"]]}}}"#);
        assert!(!c.is_allowed("a", "openai", "main"));
    }
}
