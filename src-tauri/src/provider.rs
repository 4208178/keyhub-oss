// provider.rs — 厂商管理 + YAML recipe 加载
// 设计来源: apim-cli (recipe/mod.rs + recipe/store.rs)
// 简化版: 直接 JSON 存储, 不做 YAML 覆盖链

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::vault::{ProviderConfig, Vault};

#[derive(Clone)]
pub struct ProviderManager {
    recipes: HashMap<String, Recipe>,
}

/// 所有内置厂商 ID (禁止删除, 不持久化进 vault)
pub const BUILTIN_IDS: &[&str] = &[
    "openai",
    "deepseek",
    "anthropic",
    "siliconflow",
    "zhipu",
    "moonshot",
    "minimax",
    "openrouter",
    "nvidia",
    "github",
    "npm",
    "huggingface",
    "cloudflare",
    "gemini",
    "groq",
    "telegram",
    "xunfei_spark",
    "xunfei_maas",
];

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Recipe {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub homepage: Option<String>,
    pub auth_kind: String,
    pub health_method: String,
    pub health_url: String,
    /// 余额查询 API URL 模板 (可含 {base_url}); None = 该厂商没有余额 API
    /// (如 OpenAI 订阅制), GUI 不显示「额度」按钮 (v0.4.4)
    #[serde(alias = "balance_script")]
    pub balance_api: Option<String>,
}

impl Recipe {
    pub fn empty() -> Self {
        Recipe {
            id: String::new(),
            name: String::new(),
            base_url: String::new(),
            homepage: Some(String::new()),
            auth_kind: "bearer".into(),
            health_method: "GET".into(),
            health_url: "{base_url}/v1/models".into(),
            balance_api: None,
        }
    }

    pub fn from_config(c: &ProviderConfig) -> Self {
        Recipe {
            id: c.id.clone(),
            name: c.name.clone(),
            base_url: c.base_url.clone(),
            homepage: c.homepage.clone(),
            auth_kind: c.auth_kind.clone(),
            health_method: c.health_method.clone(),
            health_url: c.health_url.clone(),
            balance_api: c.balance_api.clone(),
        }
    }

    pub fn to_config(&self) -> ProviderConfig {
        ProviderConfig {
            id: self.id.clone(),
            name: self.name.clone(),
            base_url: self.base_url.clone(),
            homepage: self.homepage.clone(),
            auth_kind: self.auth_kind.clone(),
            health_method: self.health_method.clone(),
            health_url: self.health_url.clone(),
            balance_api: self.balance_api.clone(),
        }
    }

    /// 余额查询 URL (替换 {base_url}); None = 没有余额 API
    pub fn balance_url(&self) -> Option<String> {
        self.balance_api
            .as_ref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.replace("{base_url}", &self.base_url))
    }

    /// 模板替换: {base_url} / {token}
    pub fn replace_templates(&self, token: &str) -> (String, String) {
        let url = self
            .health_url
            .replace("{base_url}", &self.base_url)
            .replace("{token}", token);
        (url, token.to_string())
    }

    /// 鉴权 header 值
    pub fn auth_header_value(&self, token: &str) -> Option<(String, String)> {
        match self.auth_kind.as_str() {
            "bearer" => Some(("Authorization".into(), format!("Bearer {}", token))),
            "x-api-key" => Some(("x-api-key".into(), token.to_string())),
            "api-key" => Some(("api-key".into(), token.to_string())),
            "x-goog-api-key" => Some(("x-goog-api-key".into(), token.to_string())),
            _ => None,
        }
    }
}

impl ProviderManager {
    pub fn new() -> Self {
        let mut recipes = HashMap::new();
        // 内置厂商
        recipes.insert(
            "openai".into(),
            Recipe {
                id: "openai".into(),
                name: "OpenAI".into(),
                base_url: "https://api.openai.com".into(),
                homepage: Some("https://platform.openai.com".into()),
                auth_kind: "bearer".into(),
                health_method: "GET".into(),
                health_url: "{base_url}/v1/models".into(),
                balance_api: None,
            },
        );
        recipes.insert(
            "deepseek".into(),
            Recipe {
                id: "deepseek".into(),
                name: "深度求索".into(),
                base_url: "https://api.deepseek.com".into(),
                homepage: Some("https://platform.deepseek.com".into()),
                auth_kind: "bearer".into(),
                health_method: "GET".into(),
                health_url: "{base_url}/models".into(),
                balance_api: Some("{base_url}/user/balance".into()),
            },
        );
        recipes.insert(
            "anthropic".into(),
            Recipe {
                id: "anthropic".into(),
                name: "Anthropic".into(),
                base_url: "https://api.anthropic.com".into(),
                homepage: Some("https://console.anthropic.com".into()),
                auth_kind: "bearer".into(),
                health_method: "GET".into(),
                health_url: "{base_url}/v1/models".into(),
                balance_api: None,
            },
        );
        recipes.insert(
            "siliconflow".into(),
            Recipe {
                id: "siliconflow".into(),
                name: "硅基流动".into(),
                base_url: "https://api.siliconflow.cn".into(),
                homepage: Some("https://siliconflow.cn".into()),
                auth_kind: "bearer".into(),
                health_method: "GET".into(),
                health_url: "{base_url}/v1/models".into(),
                // 余额 API 已退役: /user/info 于 2026-08-14 全球下线 (410), 官方未公布替代
                // (2026-12-16 实测 api.siliconflow.cn/.com 均 410) → 不提供「额度」入口, 控制台查看
                balance_api: None,
            },
        );
        recipes.insert(
            "zhipu".into(),
            Recipe {
                id: "zhipu".into(),
                name: "智谱".into(),
                base_url: "https://open.bigmodel.cn".into(),
                homepage: Some("https://open.bigmodel.cn".into()),
                auth_kind: "bearer".into(),
                health_method: "GET".into(),
                health_url: "{base_url}/api/paas/v4/models".into(),
                balance_api: None,
            },
        );
        recipes.insert(
            "moonshot".into(),
            Recipe {
                id: "moonshot".into(),
                name: "月之暗面 Kimi".into(),
                base_url: "https://api.moonshot.cn".into(),
                homepage: Some("https://platform.moonshot.cn".into()),
                auth_kind: "bearer".into(),
                health_method: "GET".into(),
                health_url: "{base_url}/v1/models".into(),
                balance_api: Some("{base_url}/v1/users/me/balance".into()),
            },
        );
        recipes.insert(
            "minimax".into(),
            Recipe {
                id: "minimax".into(),
                name: "MiniMax".into(),
                base_url: "https://api.minimax.chat".into(),
                homepage: Some("https://www.minimax.chat".into()),
                auth_kind: "bearer".into(),
                health_method: "GET".into(),
                health_url: "{base_url}/v1/models".into(),
                balance_api: None,
            },
        );
        recipes.insert(
            "openrouter".into(),
            Recipe {
                id: "openrouter".into(),
                name: "OpenRouter".into(),
                base_url: "https://openrouter.ai/api".into(),
                homepage: Some("https://openrouter.ai".into()),
                auth_kind: "bearer".into(),
                health_method: "GET".into(),
                health_url: "{base_url}/v1/models".into(),
                balance_api: None,
            },
        );
        recipes.insert(
            "nvidia".into(),
            Recipe {
                id: "nvidia".into(),
                name: "NVIDIA NIM".into(),
                base_url: "https://integrate.api.nvidia.com/v1".into(),
                homepage: Some("https://build.nvidia.com/".into()),
                auth_kind: "bearer".into(),
                health_method: "GET".into(),
                health_url: "{base_url}/models".into(),
                balance_api: None,
            },
        );
        recipes.insert(
            "github".into(),
            Recipe {
                id: "github".into(),
                name: "GitHub".into(),
                base_url: "https://api.github.com".into(),
                homepage: Some("https://github.com/settings/tokens".into()),
                auth_kind: "bearer".into(),
                health_method: "GET".into(),
                health_url: "{base_url}/rate_limit".into(),
                balance_api: None,
            },
        );
        recipes.insert(
            "npm".into(),
            Recipe {
                id: "npm".into(),
                name: "npm".into(),
                base_url: "https://registry.npmjs.org".into(),
                homepage: Some("https://www.npmjs.com/settings/tokens".into()),
                auth_kind: "bearer".into(),
                health_method: "GET".into(),
                health_url: "{base_url}/-/whoami".into(),
                balance_api: None,
            },
        );
        recipes.insert(
            "huggingface".into(),
            Recipe {
                id: "huggingface".into(),
                name: "HuggingFace".into(),
                base_url: "https://huggingface.co/api".into(),
                homepage: Some("https://huggingface.co/settings/tokens".into()),
                auth_kind: "bearer".into(),
                health_method: "GET".into(),
                health_url: "{base_url}/whoami".into(),
                balance_api: None,
            },
        );
        recipes.insert(
            "cloudflare".into(),
            Recipe {
                id: "cloudflare".into(),
                name: "Cloudflare".into(),
                base_url: "https://api.cloudflare.com/client/v4".into(),
                homepage: Some("https://dash.cloudflare.com/profile/api-tokens".into()),
                auth_kind: "bearer".into(),
                health_method: "GET".into(),
                health_url: "{base_url}/user/tokens/verify".into(),
                balance_api: None,
            },
        );
        recipes.insert(
            "gemini".into(),
            Recipe {
                id: "gemini".into(),
                name: "Gemini".into(),
                base_url: "https://generativelanguage.googleapis.com/v1beta".into(),
                homepage: Some("https://aistudio.google.com/apikey".into()),
                auth_kind: "x-goog-api-key".into(),
                health_method: "GET".into(),
                health_url: "{base_url}/models".into(),
                balance_api: None,
            },
        );
        recipes.insert(
            "groq".into(),
            Recipe {
                id: "groq".into(),
                name: "Groq".into(),
                base_url: "https://api.groq.com/openai/v1".into(),
                homepage: Some("https://console.groq.com/keys".into()),
                auth_kind: "bearer".into(),
                health_method: "GET".into(),
                health_url: "{base_url}/models".into(),
                balance_api: None,
            },
        );
        recipes.insert(
            "telegram".into(),
            Recipe {
                id: "telegram".into(),
                name: "Telegram Bot".into(),
                base_url: "https://api.telegram.org".into(),
                homepage: Some("https://t.me/BotFather".into()),
                auth_kind: "bearer".into(),
                health_method: "GET".into(),
                health_url: "{base_url}/bot{token}/getMe".into(),
                balance_api: None,
            },
        );
        // 讯飞星火旧版 Spark (OpenAI 兼容 /v1/chat/completions)
        recipes.insert(
            "xunfei_spark".into(),
            Recipe {
                id: "xunfei_spark".into(),
                name: "讯飞星火".into(),
                base_url: "https://spark-api-open.xf-yun.com/v1".into(),
                homepage: Some("https://www.xfyun.cn".into()),
                auth_kind: "bearer".into(),
                health_method: "GET".into(),
                // Spark 没有 /models 端点, 用 chat/completions 做探活 (POST, 但 health_method 走 GET, 接受 4xx/5xx 视为存活)
                health_url: "{base_url}/chat/completions".into(),
                balance_api: None,
            },
        );
        // 讯飞星辰 MaaS 平台 (OpenAI 兼容 /v2/chat/completions, Bearer ak-...)
        recipes.insert(
            "xunfei_maas".into(),
            Recipe {
                id: "xunfei_maas".into(),
                name: "讯飞星辰 MaaS".into(),
                base_url: "https://maas-api.cn-huabei-1.xf-yun.com".into(),
                homepage: Some("https://www.xfyun.cn".into()),
                auth_kind: "bearer".into(),
                health_method: "GET".into(),
                health_url: "{base_url}/v2/models".into(),
                balance_api: None,
            },
        );
        ProviderManager { recipes }
    }

    pub fn get(&self, id: &str) -> Option<&Recipe> {
        self.recipes.get(id)
    }

    pub fn list(&self) -> Vec<Recipe> {
        self.recipes.values().cloned().collect()
    }

    pub fn add_user(&mut self, recipe: Recipe) -> Result<(), String> {
        if self.recipes.contains_key(&recipe.id) {
            return Err(format!("厂商已存在: {}", recipe.id));
        }
        // 校验 id: 允许中文, 但不能含空白和 URL/CLI 不安全字符
        if recipe.id.is_empty()
            || recipe.id.chars().any(|c| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '/' | '\\' | '?' | '#' | '%' | ':' | '"' | '<' | '>' | '|'
                    )
            })
        {
            return Err("厂商 ID 不能含空白或 / \\ ? # % : \" < > | 等字符 (中文允许)".into());
        }
        self.recipes.insert(recipe.id.clone(), recipe);
        Ok(())
    }

    /// 移除自定义厂商 (GUI add-provider vault 落库失败时回滚用; 内置厂商禁止删)
    pub fn remove_user(&mut self, id: &str) {
        if !BUILTIN_IDS.contains(&id) {
            self.recipes.remove(id);
        }
    }

    /// 修改/重命名自定义厂商 (内存态; id 变了需要调用方重映射 key — 见 Vault::update_provider)
    pub fn update_user(&mut self, old_id: &str, recipe: Recipe) -> Result<(), String> {
        if BUILTIN_IDS.contains(&old_id) {
            return Err("内置厂商不能修改 (以代码为准)".into());
        }
        if !self.recipes.contains_key(old_id) {
            return Err(format!("厂商不存在: {}", old_id));
        }
        if recipe.id != old_id {
            if BUILTIN_IDS.contains(&recipe.id.as_str()) {
                return Err(format!("不能改成内置厂商 ID: {}", recipe.id));
            }
            if self.recipes.contains_key(&recipe.id) {
                return Err(format!("厂商 ID 已存在: {}", recipe.id));
            }
            // 复用 add_user 的 id 校验
            if recipe.id.is_empty()
                || recipe.id.chars().any(|c| {
                    c.is_whitespace()
                        || matches!(
                            c,
                            '/' | '\\' | '?' | '#' | '%' | ':' | '"' | '<' | '>' | '|'
                        )
                })
            {
                return Err("厂商 ID 不能含空白或 / \\ ? # % : \" < > | 等字符 (中文允许)".into());
            }
        }
        self.recipes.remove(old_id);
        self.recipes.insert(recipe.id.clone(), recipe);
        Ok(())
    }

    /// 从 vault 的 providers 同步用户自定义厂商
    /// 内置厂商的配置 (健康检查/余额 API) 以代码为准, 不被 vault 里的旧副本覆盖
    pub fn sync_from_vault(&mut self, vault: &Vault) {
        for p in vault.list_providers() {
            if BUILTIN_IDS.contains(&p.id.as_str()) {
                continue;
            }
            self.recipes.insert(p.id.clone(), Recipe::from_config(&p));
        }
    }

    // (sync_to_vault 已随 v0.4.6 工程债移除: 自定义厂商只经 CLI provider add 落库)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telegram_token_template() {
        let pm = ProviderManager::new();
        let r = pm.get("telegram").unwrap();
        let (url, _) = r.replace_templates("123456:ABC-DEF");
        assert_eq!(url, "https://api.telegram.org/bot123456:ABC-DEF/getMe");
    }

    #[test]
    fn gemini_auth_header() {
        let pm = ProviderManager::new();
        let r = pm.get("gemini").unwrap();
        assert_eq!(
            r.auth_header_value("KEY123"),
            Some(("x-goog-api-key".into(), "KEY123".into()))
        );
    }

    #[test]
    fn builtin_ids_match_recipes() {
        let pm = ProviderManager::new();
        for id in BUILTIN_IDS {
            assert!(pm.get(id).is_some(), "BUILTIN_IDS 有 {} 但 recipe 缺失", id);
        }
        // 每个内置 recipe 都在 BUILTIN_IDS 里
        for r in pm.list() {
            assert!(
                BUILTIN_IDS.contains(&r.id.as_str()),
                "recipe {} 不在 BUILTIN_IDS (会被误存进 vault 且可删除)",
                r.id
            );
        }
        assert_eq!(BUILTIN_IDS.len(), 18);
    }
}
