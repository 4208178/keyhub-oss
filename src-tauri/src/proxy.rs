// proxy.rs — localhost 反向代理: 让 AI agent 用 API 而不持有明文 key
// 用法: agent 把 base_url 设为 http://localhost:17892/<provider>/<原路径>
//   POST http://localhost:17892/openai/v1/chat/completions
//   → keyhub 注入 Authorization: Bearer *** → 转发到 https://api.openai.com/v1/chat/completions
// 选 key: 显式 alias (X-KeyHub-Alias / 临时令牌 payload) 优先; 否则 round-robin (B2.1)
// 故障转移: 429/401/5xx 自动换下一把 key 重试 (默认 3 次, 可配; 流式不重试) (B2.2)
// 用量计量: 按 key 统计请求数/字节, 持久化 usage.json (B2.4)

use std::collections::HashMap;
use std::sync::Arc;

use axum::{
    body::Body,
    extract::State,
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    Router,
};
use tokio::sync::Mutex;

use crate::provider::ProviderManager;
use crate::vault::{Vault, VaultKey};

/// 单把 key 的当日用量 (B2.4)
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct KeyUsage {
    pub requests: u64,
    pub bytes: u64,
}

/// usage.json 文件结构: {"day": "2026-12-16", "keys": {"provider.alias": {...}}}
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageStore {
    pub day: String,
    pub keys: HashMap<String, KeyUsage>,
}

/// 触发故障转移的上游状态: 429 限速 / 401 key 失效 / 5xx 上游故障
fn is_retryable(status: StatusCode) -> bool {
    let c = status.as_u16();
    c == 401 || c == 429 || (500..600).contains(&c)
}

/// 请求是否流式 (chat completions stream:true 或 SSE accept) — 流式禁重试
fn is_streaming(body: &[u8], headers: &HeaderMap) -> bool {
    if headers
        .get("accept")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.contains("text/event-stream"))
        .unwrap_or(false)
    {
        return true;
    }
    // body 里找 "stream":true (宽松匹配, 覆盖 pretty/compact JSON)
    let s = String::from_utf8_lossy(body);
    s.contains("\"stream\"") && s.contains("true")
}

pub struct ProxyState {
    pub vault: Arc<Mutex<Option<Vault>>>,
    pub pm: ProviderManager,
    /// B2.1: 每 provider 的 round-robin 游标 (无显式 alias 时选 key)
    pub rr: Arc<Mutex<HashMap<String, usize>>>,
    /// B2.4: 当日用量 (按 key 累计, 落盘 usage.json)
    pub usage: Arc<Mutex<UsageStore>>,
    /// B2.2: 同一请求最多尝试几把 key (settings.proxy_retry_max, 默认 3;
    /// KEYHUB_PROXY_MAX_ATTEMPTS 环境变量可覆盖, 兼容旧配置)
    pub retry_max: usize,
    /// B2.3: 流式透传开关 (settings.proxy_stream; 关则一律缓冲返回)
    pub stream_enabled: bool,
}

/// 启动代理服务器 (阻塞)
pub fn run_proxy(port: u16) -> Result<(), String> {
    let password = std::env::var("KEYHUB_PASSWORD")
        .map_err(|_| "代理需要主密码: 设置 KEYHUB_PASSWORD 环境变量后重试".to_string())?;

    // 启动时验证密码能开 vault
    let vault = Vault::open(&password)?;

    // 同步 vault 里的自定义厂商 (代理不只能跑内置 16 家)
    let mut pm = ProviderManager::new();
    pm.sync_from_vault(&vault);

    // B2.2/B2.3: 代理行为配置 (settings.json; 环境变量可覆盖, 兼容旧配置)
    let settings = crate::settings::load();
    let retry_max = std::env::var("KEYHUB_PROXY_MAX_ATTEMPTS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(settings.proxy_retry_max.max(1) as usize);
    let stream_enabled = if std::env::var("KEYHUB_PROXY_STREAM").ok().as_deref() == Some("0") {
        false
    } else {
        settings.proxy_stream
    };

    let state = Arc::new(ProxyState {
        vault: Arc::new(Mutex::new(Some(vault))),
        pm,
        rr: Arc::new(Mutex::new(HashMap::new())),
        usage: Arc::new(Mutex::new(load_usage())),
        retry_max,
        stream_enabled,
    });

    let rt = tokio::runtime::Runtime::new().map_err(|e| format!("tokio runtime: {}", e))?;
    rt.block_on(async move {
        let app = Router::new().fallback(proxy_handler).with_state(state);

        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        eprintln!(
            "[keyhub-proxy] listening on http://{}/<provider>/<path> (failover+round-robin+B2.4 用量计量)",
            addr
        );
        let listener = tokio::net::TcpListener::bind(addr)
            .await
            .map_err(|e| format!("bind: {}", e))?;
        axum::serve(listener, app)
            .await
            .map_err(|e| format!("serve: {}", e))?;
        Ok(())
    })
}

// --- B2.4 用量持久化 ---

fn usage_path() -> std::path::PathBuf {
    crate::app_dir().join("usage.json")
}

/// 加载 usage.json; 跨天自动重置 (只留当日)
pub fn load_usage() -> UsageStore {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let path = usage_path();
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(store) = serde_json::from_str::<UsageStore>(&raw) {
            if store.day == today {
                return store;
            }
        }
    }
    UsageStore {
        day: today,
        keys: HashMap::new(),
    }
}

/// 原子写 usage.json (失败静默 — 计量不挡主流程)
fn save_usage(store: &UsageStore) {
    let path = usage_path();
    if let Ok(json) = serde_json::to_vec_pretty(store) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, &json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

/// 简易百分号解码 (UTF-8), 让中文 provider ID 在代理 URL 里可用
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = &s[i + 1..i + 3];
            if let Ok(b) = u8::from_str_radix(hex, 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

async fn proxy_handler(
    State(state): State<Arc<ProxyState>>,
    uri: axum::http::Uri,
    method: Method,
    headers: HeaderMap,
    body: Body,
) -> Response {
    // 从 URI 路径切分 provider 和原路径 (先百分号解码, 支持中文 ID)
    let full_path = percent_decode(uri.path().trim_start_matches('/'));
    let (provider, path) = match full_path.split_once('/') {
        Some((p, rest)) => (p.to_string(), rest.to_string()),
        None => {
            return (StatusCode::BAD_REQUEST, "URL 格式应为 /<provider>/<path>").into_response()
        }
    };

    // B1.2: 临时令牌 (Authorization: Bearer *** — 验签解 payload;
    // 过期/伪造 → 401; provider 不匹配 → 403; 通过则以令牌 alias 为准
    let mut temp_agent: Option<String> = None;
    let mut bearer_is_temp = false;
    let auth_header = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let mut token_alias: Option<String> = None;
    if let Some(a) = &auth_header {
        let token = a
            .strip_prefix("Bearer ")
            .or_else(|| a.strip_prefix("bearer "))
            .map(|s| s.trim().to_string());
        if let Some(t) = token {
            if t.starts_with("kht_") {
                bearer_is_temp = true;
                match crate::temptoken::verify(&t) {
                    Ok(p) => {
                        if p.provider != provider {
                            crate::audit::record(
                                "proxy",
                                "proxy",
                                None,
                                "fail",
                                Some(&format!(
                                    "临时令牌 provider 不匹配: 令牌={}, URL={}",
                                    p.provider, provider
                                )),
                            );
                            return (StatusCode::FORBIDDEN, "临时令牌与 URL 中的 provider 不匹配")
                                .into_response();
                        }
                        token_alias = Some(p.alias);
                        temp_agent = Some(p.agent);
                    }
                    Err(e) => {
                        crate::audit::record(
                            temp_agent.as_deref().unwrap_or("proxy"),
                            "proxy",
                            None,
                            "fail",
                            Some(&e),
                        );
                        return (StatusCode::UNAUTHORIZED, format!("临时令牌无效: {}", e))
                            .into_response();
                    }
                }
            }
        }
    }

    // 取 key (持临时令牌时以令牌 payload 的 alias 为准 = 授权范围, 防请求头越权)
    let alias = headers
        .get("x-keyhub-alias")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let alias = token_alias.or(alias);

    let vault_guard = state.vault.lock().await;
    let vault = match vault_guard.as_ref() {
        Some(v) => v,
        None => return (StatusCode::INTERNAL_SERVER_ERROR, "vault locked").into_response(),
    };

    let keys: Vec<VaultKey> = vault
        .list_keys()
        .into_iter()
        .filter(|k| k.provider == provider)
        .collect();
    if keys.is_empty() {
        return (
            StatusCode::NOT_FOUND,
            format!("厂商 {} 没有可用 key", provider),
        )
            .into_response();
    }

    // 查厂商配置拿真实 base_url
    let recipe = match state.pm.get(&provider) {
        Some(r) => r,
        None => {
            return (StatusCode::BAD_REQUEST, format!("未知厂商: {}", provider)).into_response()
        }
    };

    // 真实 URL: base_url + 原路径 (厂商 base_url 已含 /v1)
    let real_url = format!("{}/{}", recipe.base_url.trim_end_matches('/'), path);

    // 候选 key 顺序 (B2.1/B2.2):
    //   - 显式 alias (请求头或临时令牌 payload) → 只允许该 key (pin 语义, 不平摊不换 key)
    //   - 否则 → round-robin 起点, 顺序轮换 (负载均衡 + 故障转移共用这个顺序)
    let candidates: Vec<VaultKey> = match &alias {
        Some(a) => match keys.iter().find(|k| k.alias == *a) {
            Some(k) => vec![k.clone()],
            None => {
                return (
                    StatusCode::NOT_FOUND,
                    format!("key 不存在: {}.{}", provider, a),
                )
                    .into_response()
            }
        },
        None => {
            let start = {
                let mut rr = state.rr.lock().await;
                let n = rr.get(&provider).copied().unwrap_or(0);
                rr.insert(provider.clone(), n + 1);
                n
            };
            let len = keys.len();
            (0..len).map(|i| keys[(start + i) % len].clone()).collect()
        }
    };

    // 透传请求头 (排除 host 和 keyhub 自定义头), 预先转成 Vec 供多次尝试复用
    let mut header_template: Vec<(HeaderName, HeaderValue)> = Vec::new();
    for (name, value) in headers.iter() {
        let n = name.as_str().to_lowercase();
        if n == "host" || n.starts_with("x-keyhub") {
            continue;
        }
        // B1.2: 临时令牌不透传 (会被注入的真 key 覆盖, 或泄漏到上游)
        if bearer_is_temp && n == "authorization" {
            continue;
        }
        if let (Ok(hn), Ok(hv)) = (
            axum::http::HeaderName::try_from(name.as_str()),
            HeaderValue::try_from(value.as_bytes()),
        ) {
            header_template.push((hn, hv));
        }
    }

    // body 先读完 (多次尝试复用; 也用于流式判断)
    let body_bytes = match axum::body::to_bytes(body, usize::MAX).await {
        Ok(b) => b,
        Err(_) => return (StatusCode::BAD_REQUEST, "body read error").into_response(),
    };

    // 流式透传开关 (settings.proxy_stream): 关则一律缓冲返回, 不尝试透传
    let streaming = state.stream_enabled && is_streaming(&body_bytes, &headers);
    // 重试次数: 流式只发一次 (流式中途无法安全重试); 显式 pin 单 key 也不重试
    let max_attempts = if streaming || alias.is_some() {
        1
    } else {
        state.retry_max.min(candidates.len()).max(1)
    };

    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(300))
        .build()
    {
        Ok(c) => c,
        Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, "http client error").into_response(),
    };

    let audit_actor = temp_agent.clone().unwrap_or_else(|| "proxy".to_string());
    let temp_mark = if temp_agent.is_some() {
        " (temp-token)"
    } else {
        ""
    };

    // B2.2 故障转移循环: 依次换 key 重试; 成功/非重试状态/最后一次 → 返回
    let mut last_err_response: Option<Response> = None;
    for (attempt, key) in candidates.iter().take(max_attempts).enumerate() {
        let key_id = format!("{}.{}", provider, key.alias);
        let mut req = client.request(method.clone(), &real_url);
        for (hn, hv) in &header_template {
            req = req.header(hn, hv);
        }
        // 注入鉴权头
        match recipe.auth_kind.as_str() {
            "bearer" => {
                req = req.header("authorization", format!("Bearer {}", key.token));
            }
            "x-api-key" => {
                req = req.header("x-api-key", &key.token);
            }
            "api-key" => {
                req = req.header("api-key", &key.token);
            }
            "x-goog-api-key" => {
                req = req.header("x-goog-api-key", &key.token);
            }
            _ => {
                req = req.header("authorization", format!("Bearer {}", key.token));
            }
        }
        if !body_bytes.is_empty() {
            req = req.body(body_bytes.clone());
        }

        let attempt_mark = if max_attempts > 1 {
            format!(" [attempt {}/{}]", attempt + 1, max_attempts)
        } else {
            String::new()
        };

        match req.send().await {
            Ok(resp) => {
                let status = resp.status();
                let retryable = is_retryable(status);
                crate::audit::record(
                    &audit_actor,
                    "proxy",
                    Some(&key_id),
                    if status.is_success() { "ok" } else { "fail" },
                    Some(&format!(
                        "HTTP {}{}{}",
                        status.as_u16(),
                        attempt_mark,
                        temp_mark
                    )),
                );
                if status.is_success() || !retryable || attempt + 1 >= max_attempts {
                    let resp_headers: HashMap<String, String> = resp
                        .headers()
                        .iter()
                        .map(|(k, v)| {
                            (k.as_str().to_string(), v.to_str().unwrap_or("").to_string())
                        })
                        .collect();
                    let mut response = Response::builder().status(status.as_u16());
                    for (k, v) in &resp_headers {
                        if let Ok(name) = axum::http::HeaderName::try_from(k.clone()) {
                            if let Ok(value) = axum::http::HeaderValue::try_from(v.clone()) {
                                response = response.header(name, value);
                            }
                        }
                    }
                    if streaming {
                        // B2.3: 流式透传 — chunk 不经代理缓冲, 直接流回 agent;
                        // 上游断连表现为流中的错误项, 由 axum 正确终止响应体
                        // (流式的响应字节不计量, 只计请求字节 — 透传不拦截)
                        meter(&state, &key_id, body_bytes.len() as u64).await;
                        return response
                            .body(Body::from_stream(resp.bytes_stream()))
                            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
                    }
                    let resp_body = resp.bytes().await.unwrap_or_default();
                    meter(&state, &key_id, (body_bytes.len() + resp_body.len()) as u64).await;
                    return response
                        .body(Body::from(resp_body))
                        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
                }
                // 可重试状态 → 保存这个响应, 换下一把 key (全失败时返回最后错误)
                let resp_headers: HashMap<String, String> = resp
                    .headers()
                    .iter()
                    .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
                    .collect();
                let resp_body = resp.bytes().await.unwrap_or_default();
                let mut response = Response::builder().status(status.as_u16());
                for (k, v) in resp_headers {
                    if let Ok(name) = axum::http::HeaderName::try_from(k) {
                        if let Ok(value) = axum::http::HeaderValue::try_from(v) {
                            response = response.header(name, value);
                        }
                    }
                }
                last_err_response = Some(
                    response
                        .body(Body::from(resp_body))
                        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
                );
            }
            Err(e) => {
                crate::audit::record(
                    &audit_actor,
                    "proxy",
                    Some(&key_id),
                    "fail",
                    Some(&format!("{}{}{}", e, attempt_mark, temp_mark)),
                );
                if attempt + 1 >= max_attempts {
                    return (StatusCode::BAD_GATEWAY, format!("upstream error: {}", e))
                        .into_response();
                }
                // 网络错误也换 key 继续
                last_err_response = None;
            }
        }
    }

    // 全部尝试都是可重试状态 → 返回最后那个错误响应 (验收: 全失效返回最后错误)
    if let Some(r) = last_err_response {
        return r;
    }
    (StatusCode::BAD_GATEWAY, "all attempts failed").into_response()
}

/// B2.4: 累计一把 key 的当日用量并持久化
async fn meter(state: &Arc<ProxyState>, key_id: &str, bytes: u64) {
    {
        let mut usage = state.usage.lock().await;
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        if usage.day != today {
            // 跨天重置
            usage.day = today;
            usage.keys.clear();
        }
        let entry = usage.keys.entry(key_id.to_string()).or_default();
        entry.requests += 1;
        entry.bytes += bytes;
        save_usage(&usage);
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retryable_statuses() {
        // 验收: 429 限速 / 401 key 失效 / 5xx 上游故障 → 换 key 重试
        assert!(is_retryable(StatusCode::UNAUTHORIZED));
        assert!(is_retryable(StatusCode::TOO_MANY_REQUESTS));
        assert!(is_retryable(StatusCode::INTERNAL_SERVER_ERROR));
        assert!(is_retryable(StatusCode::BAD_GATEWAY));
        assert!(is_retryable(StatusCode::SERVICE_UNAVAILABLE));
        // 非重试: 请求本身有问题, 换 key 也没用
        assert!(!is_retryable(StatusCode::BAD_REQUEST));
        assert!(!is_retryable(StatusCode::FORBIDDEN));
        assert!(!is_retryable(StatusCode::NOT_FOUND));
        assert!(!is_retryable(StatusCode::OK));
    }

    #[test]
    fn streaming_detection() {
        let mut h = HeaderMap::new();
        // SSE accept 头
        h.insert("accept", "text/event-stream".parse().unwrap());
        assert!(is_streaming(b"{}", &h));
        // body 里 stream:true (compact + pretty)
        let h2 = HeaderMap::new();
        assert!(is_streaming(br#"{"model":"x","stream":true}"#, &h2));
        assert!(is_streaming(b"{\n  \"stream\": true\n}", &h2));
        // 非流式
        assert!(!is_streaming(br#"{"model":"x","stream":false}"#, &h2));
        assert!(!is_streaming(b"{}", &h2));
    }

    #[test]
    fn usage_roundtrip_and_day_reset() {
        let dir = std::env::temp_dir().join(format!("keyhub-usage-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("usage.json");
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();

        let mut store = UsageStore {
            day: today.clone(),
            keys: HashMap::new(),
        };
        store
            .keys
            .entry("deepseek.k1".to_string())
            .or_default()
            .requests += 1;
        store
            .keys
            .entry("deepseek.k1".to_string())
            .or_default()
            .bytes += 512;
        let json = serde_json::to_string_pretty(&store).unwrap();
        std::fs::write(&path, &json).unwrap();

        let loaded: UsageStore =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(loaded.day, today);
        assert_eq!(loaded.keys["deepseek.k1"].requests, 1);
        assert_eq!(loaded.keys["deepseek.k1"].bytes, 512);

        // 昨天 → 解析出的 day 不等于今天, load_usage 语义上应重置 (此处只验结构)
        let stale = UsageStore {
            day: "2020-01-01".to_string(),
            keys: HashMap::new(),
        };
        let stale_json = serde_json::to_string(&stale).unwrap();
        let back: UsageStore = serde_json::from_str(&stale_json).unwrap();
        assert_ne!(back.day, today);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
