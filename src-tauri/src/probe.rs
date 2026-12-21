// probe.rs — 探活 + 额度查询
// 设计来源: apim-cli (probe/mod.rs + probe/script.rs)
// 简化版: 只 HTTP 探活, 额度通过脚本查询

use std::time::Instant;

use reqwest::{Client, Method};

use crate::provider::Recipe;
use crate::vault::VaultKey;

#[derive(Debug, Clone, serde::Serialize)]
pub struct ProbeResult {
    pub key_id: String,
    pub health: String, // "live" / "down" / "unknown"
    pub latency_ms: u64,
    pub error: Option<String>,
}

pub async fn probe_key(client: &Client, recipe: &Recipe, key: &VaultKey) -> ProbeResult {
    let id = format!("{}.{}", key.provider, key.alias);

    // 非模型厂商或无健康检查配置 → unknown
    if recipe.health_url.is_empty() {
        return ProbeResult {
            key_id: id,
            health: "unknown".into(),
            latency_ms: 0,
            error: None,
        };
    }

    let (url, _) = recipe.replace_templates(&key.token);

    let method = Method::from_bytes(recipe.health_method.as_bytes()).unwrap_or(Method::GET);

    let start = Instant::now();
    let mut request = client.request(method, &url);

    if let Some((header_name, header_value)) = recipe.auth_header_value(&key.token) {
        request = request.header(&header_name, &header_value);
    }

    match request.send().await {
        Ok(resp) => {
            let ms = start.elapsed().as_millis() as u64;
            let status = resp.status();
            if status.is_success() {
                ProbeResult {
                    key_id: id,
                    health: "live".into(),
                    latency_ms: ms,
                    error: None,
                }
            } else {
                ProbeResult {
                    key_id: id,
                    health: "down".into(),
                    latency_ms: ms,
                    error: Some(format!("HTTP {}", status.as_u16())),
                }
            }
        }
        Err(e) => ProbeResult {
            key_id: id,
            health: "down".into(),
            latency_ms: 0,
            error: Some(e.to_string()),
        },
    }
}

pub async fn probe_all(recipe: &Recipe, keys: &[VaultKey]) -> Vec<ProbeResult> {
    let client = Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent("keyhub/0.1")
        .build()
        .ok();

    let client = match client {
        Some(c) => c,
        None => {
            return keys
                .iter()
                .map(|k| ProbeResult {
                    key_id: format!("{}.{}", k.provider, k.alias),
                    health: "unknown".into(),
                    latency_ms: 0,
                    error: Some("无法创建 HTTP client".into()),
                })
                .collect()
        }
    };

    let futures: Vec<_> = keys.iter().map(|k| probe_key(&client, recipe, k)).collect();

    futures::future::join_all(futures).await
}

pub struct SimpleProbe {
    pub ok: bool,
    pub detail: String,
}
/// 同步探活 (在后台线程中用 tokio runtime 调用 async probe_key)
pub fn probe_key_blocking(client: &Client, recipe: &Recipe, key: &VaultKey) -> SimpleProbe {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(_) => {
            return SimpleProbe {
                ok: false,
                detail: "no runtime".into(),
            }
        }
    };
    let r = rt.block_on(probe_key(client, recipe, key));
    SimpleProbe {
        ok: r.health == "live",
        detail: r.error.unwrap_or_else(|| r.health.clone()),
    }
}
