// mcp.rs — MCP Server over stdio (JSON-RPC 2.0)
// 让 AI agent (Claude Code / Hermes / Codex) 按需获取 API key
// 协议: Model Context Protocol, newline-delimited JSON
// B1.3 (v0.5.0): 敏感 key 审批流 — sensitive key 的 get/run 需审批后才释放明文
// B1.1 (v0.5.0): agent 身份 (initialize clientInfo.name) + scope 白名单见 agents.rs

use std::io::{BufRead, Write};

use serde_json::{json, Value};

use crate::provider::ProviderManager;
use crate::vault::{Vault, VaultKey};

const PROTOCOL_VERSION: &str = "2024-11-05";

/// MCP tool 定义
fn tool_definitions() -> Value {
    json!([
        {
            "name": "keyhub_list",
            "description": "列出 vault 中所有可用的 API key (脱敏显示, 不含明文 token)",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "provider": { "type": "string", "description": "可选, 只列某厂商" }
                }
            }
        },
        {
            "name": "keyhub_get",
            "description": "获取指定 key 的明文 token (用于调用 API). 会记录审计日志. 敏感 key 首次返回 {status:\"pending\", request_id} (需人工审批), 审批通过后带同一 request_id 再取即返回明文",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "provider": { "type": "string", "description": "厂商 id (如 openai)" },
                    "alias": { "type": "string", "description": "key 别名" },
                    "request_id": { "type": "string", "description": "敏感 key 审批通过后, 带上之前返回的 request_id 再取" }
                },
                "required": ["provider", "alias"]
            }
        },
        {
            "name": "keyhub_health",
            "description": "探活所有 key (HTTP 健康检查), 返回哪些有效哪些失效",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "keyhub_run",
            "description": "注入 key 到环境变量并运行命令, 明文不经过 agent 上下文. 敏感 key 同样需审批 (同 keyhub_get 的 request_id 流程)",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "provider": { "type": "string" },
                    "alias": { "type": "string" },
                    "command": { "type": "string", "description": "要执行的命令" },
                    "request_id": { "type": "string", "description": "敏感 key 审批通过后带上" }
                },
                "required": ["provider", "alias", "command"]
            }
        },
        {
            "name": "keyhub_providers",
            "description": "列出支持的厂商 (内置 + 自定义)",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "keyhub_mint_temp_key",
            "description": "为指定 key 签发临时令牌 (kht_ 前缀, 默认 15 分钟过期). agent 持令牌走 localhost 代理等价于真 key, 到期代理返回 401. 敏感 key 同需审批 (request_id 流程同 keyhub_get)",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "provider": { "type": "string" },
                    "alias": { "type": "string" },
                    "ttl_seconds": { "type": "integer", "description": "有效期 (秒), 默认 900, 最大 86400" },
                    "request_id": { "type": "string", "description": "敏感 key 审批通过后带上" }
                },
                "required": ["provider", "alias"]
            }
        }
    ])
}

pub fn run_mcp() -> Result<(), String> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();

    // vault 懒加载: 第一次需要 key 的操作时才提示解锁
    let mut vault: Option<Vault> = None;
    let pm = ProviderManager::new();
    // agent 身份: initialize 时 clientInfo.name 声明 (默认 unknown)
    let mut agent_id = "unknown".to_string();

    eprintln!("[keyhub-mcp] server started, waiting for JSON-RPC on stdin");

    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        if line.trim().is_empty() {
            continue;
        }

        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":format!("parse error: {}", e)}});
                let _ = writeln!(out, "{}", err);
                let _ = out.flush();
                continue;
            }
        };

        // 通知 (no id) 不回复
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");

        let response = match method {
            "initialize" => {
                // B1.3/B1.1: 捕获 agent 身份 (session 内生效, 审计 actor 用它)
                if let Some(name) = req
                    .pointer("/params/clientInfo/name")
                    .and_then(|n| n.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                {
                    agent_id = name;
                    eprintln!("[keyhub-mcp] agent id: {}", agent_id);
                }
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": PROTOCOL_VERSION,
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": "keyhub", "version": env!("CARGO_PKG_VERSION") }
                    }
                }))
            }
            "notifications/initialized" => None, // 通知, 无回复
            "tools/list" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tool_definitions() }
            })),
            "tools/call" => {
                let params = req.get("params").cloned().unwrap_or(json!({}));
                let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                let result = call_tool(name, &args, &mut vault, &pm, &agent_id);
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": result }]
                    }
                }))
            }
            "ping" => Some(json!({ "jsonrpc": "2.0", "id": id, "result": {} })),
            _ => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("method not found: {}", method) }
            })),
        };

        if let Some(resp) = response {
            let _ = writeln!(out, "{}", resp);
            let _ = out.flush();
        }
    }

    eprintln!("[keyhub-mcp] stdin closed, shutting down");
    Ok(())
}

/// 审批门结果
enum Gate {
    /// 放行 (非敏感 key, 或已审批)
    Proceed,
    /// 挂起: 返回 pending JSON (新建的或已存在未决的)
    Pending(String),
    /// 拒绝: 返回错误文本
    Denied(String),
}

/// 敏感 key 审批门 (B1.3): get/run/mint 取 key 前统一过这道门
/// - 非敏感: 直接放行
/// - args 无 request_id: 创建审批请求 → Pending(新 id)
/// - args 带 request_id: Approved → Proceed; Pending → Pending(同 id);
///   Rejected → Denied; 不存在/与 key 不匹配 → Denied
/// 每次状态变迁都写审计 (actor = agent id)
fn approval_gate(
    args: &Value,
    provider: &str,
    alias: &str,
    agent_id: &str,
    sensitive: bool,
) -> Gate {
    if !sensitive {
        return Gate::Proceed;
    }
    let key_id = format!("{}.{}", provider, alias);
    let req_id = args.get("request_id").and_then(|r| r.as_str());
    match req_id {
        None => Gate::Pending(create_request(provider, alias, agent_id, &key_id)),
        Some(id) if id.trim().is_empty() => {
            // 空 request_id 等同没带
            Gate::Pending(create_request(provider, alias, agent_id, &key_id))
        }
        Some(id) => match crate::approval::get(id) {
            None => {
                crate::audit::record(
                    agent_id,
                    "get",
                    Some(&key_id),
                    "fail",
                    Some(&format!("request_id 不存在: {}", id)),
                );
                Gate::Denied(format!("request_id 不存在 (或已被清理): {}", id))
            }
            Some(r) if r.provider != provider || r.alias != alias => {
                crate::audit::record(
                    agent_id,
                    "get",
                    Some(&key_id),
                    "fail",
                    Some("request_id 与请求的 key 不匹配"),
                );
                Gate::Denied(format!(
                    "request_id {} 对应的是 {}.{}, 与请求的 {}.{} 不匹配",
                    id, r.provider, r.alias, provider, alias
                ))
            }
            Some(r) => match r.status {
                crate::approval::ApprovalStatus::Approved => {
                    crate::audit::record(
                        agent_id,
                        "get",
                        Some(&key_id),
                        "ok",
                        Some(&format!("approval {} 释放", id)),
                    );
                    Gate::Proceed
                }
                crate::approval::ApprovalStatus::Rejected => {
                    crate::audit::record(
                        agent_id,
                        "get",
                        Some(&key_id),
                        "fail",
                        Some(&format!("approval {} 已拒绝", id)),
                    );
                    Gate::Denied(format!(
                        "审批被拒绝: {}.{} (request_id={})",
                        provider, alias, id
                    ))
                }
                crate::approval::ApprovalStatus::Pending => Gate::Pending(id.to_string()),
            },
        },
    }
}

fn create_request(provider: &str, alias: &str, agent_id: &str, key_id: &str) -> String {
    let id = crate::approval::create(provider, alias, agent_id);
    crate::audit::record(
        agent_id,
        "approval_request",
        Some(key_id),
        "ok",
        Some(&format!("request_id={}", id)),
    );
    id
}

/// B1.1: scope 检查 + 越权审计 (fail-closed; 未授权 agent 连 key 存在性都探不到)
/// Ok = 放行; Err(原因) = 拒绝 (调用方直接返回原因文本)
fn scope_or_deny(agent_id: &str, provider: &str, alias: &str, action: &str) -> Result<(), String> {
    match crate::agents::check(agent_id, provider, alias) {
        Ok(()) => Ok(()),
        Err(reason) => {
            crate::audit::record(
                agent_id,
                action,
                Some(&format!("{}.{}", provider, alias)),
                "fail",
                Some(&reason),
            );
            Err(reason)
        }
    }
}

fn pending_json(request_id: &str) -> String {
    serde_json::to_string(&json!({ "status": "pending", "request_id": request_id })).unwrap_or_else(
        |_| {
            format!(
                "{{\"status\":\"pending\",\"request_id\":\"{}\"}}",
                request_id
            )
        },
    )
}

/// 执行 tool, 返回文本结果
fn call_tool(
    name: &str,
    args: &Value,
    vault: &mut Option<Vault>,
    pm: &ProviderManager,
    agent_id: &str,
) -> String {
    match name {
        "keyhub_list" => {
            let v = match ensure_vault(vault) {
                Ok(v) => v,
                Err(e) => return e,
            };
            let provider = args.get("provider").and_then(|p| p.as_str());
            let all_keys = v.list_keys();
            let keys: Vec<&VaultKey> = all_keys
                .iter()
                .filter(|k| provider.map_or(true, |p| k.provider == p))
                .collect();
            if keys.is_empty() {
                return "vault 中没有 key".into();
            }
            let mut out = String::new();
            for k in keys {
                let sensitive_mark = if k.sensitive { " 🔒(需审批)" } else { "" };
                out.push_str(&format!(
                    "{}.{} group={} masked={} note={}{}\n",
                    k.provider,
                    k.alias,
                    k.group.as_deref().unwrap_or("-"),
                    Vault::masked_token(k),
                    k.note.as_deref().unwrap_or(""),
                    sensitive_mark
                ));
            }
            out
        }
        "keyhub_get" => {
            let v = match ensure_vault(vault) {
                Ok(v) => v,
                Err(e) => return e,
            };
            let provider = args.get("provider").and_then(|p| p.as_str()).unwrap_or("");
            let alias = args.get("alias").and_then(|a| a.as_str()).unwrap_or("");
            // B1.1: agent scope 检查 (先于取 key — 越权即拒, 不暴露 key 存在性)
            if let Err(reason) = scope_or_deny(agent_id, provider, alias, "get") {
                return reason;
            }
            match v.find_key(provider, alias) {
                Some(k) => {
                    // B1.3: 敏感 key 过审批门 (先取 bool, 避免后面 clone token 时的借用冲突)
                    let sensitive = k.sensitive;
                    match approval_gate(args, provider, alias, agent_id, sensitive) {
                        Gate::Proceed => {
                            if !sensitive {
                                crate::audit::record(
                                    agent_id,
                                    "get",
                                    Some(&format!("{}.{}", provider, alias)),
                                    "ok",
                                    None,
                                );
                            }
                            k.token.clone()
                        }
                        Gate::Pending(id) => pending_json(&id),
                        Gate::Denied(msg) => msg,
                    }
                }
                None => {
                    crate::audit::record(
                        agent_id,
                        "get",
                        Some(&format!("{}.{}", provider, alias)),
                        "fail",
                        Some("key 不存在"),
                    );
                    format!("key 不存在: {}.{}", provider, alias)
                }
            }
        }
        "keyhub_health" => {
            let v = match ensure_vault(vault) {
                Ok(v) => v,
                Err(e) => return e,
            };
            let keys = v.list_keys();
            if keys.is_empty() {
                return "vault 中没有 key".into();
            }
            let mut out = String::new();
            for key in keys {
                let recipe = match pm.get(&key.provider) {
                    Some(r) => r,
                    None => {
                        out.push_str(&format!("{}.{} ⚪ 未知厂商\n", key.provider, key.alias));
                        continue;
                    }
                };
                let client = match reqwest::Client::builder()
                    .timeout(std::time::Duration::from_secs(10))
                    .build()
                {
                    Ok(c) => c,
                    Err(_) => {
                        out.push_str(&format!("{}.{} ❌ client error\n", key.provider, key.alias));
                        continue;
                    }
                };
                let r = crate::probe::probe_key_blocking(&client, recipe, &key);
                let status = if r.ok { "✓ 正常" } else { "✗ 失败" };
                out.push_str(&format!(
                    "{}.{} {} {}\n",
                    key.provider, key.alias, status, r.detail
                ));
            }
            out
        }
        "keyhub_run" => {
            let v = match ensure_vault(vault) {
                Ok(v) => v,
                Err(e) => return e,
            };
            let provider = args.get("provider").and_then(|p| p.as_str()).unwrap_or("");
            let alias = args.get("alias").and_then(|a| a.as_str()).unwrap_or("");
            let command = args.get("command").and_then(|c| c.as_str()).unwrap_or("");
            if command.is_empty() {
                return "command 不能为空".into();
            }
            // B1.1: agent scope 检查 (run 同样受白名单约束)
            if let Err(reason) = scope_or_deny(agent_id, provider, alias, "run") {
                return reason;
            }
            match v.find_key(provider, alias) {
                Some(k) => {
                    // B1.3: 敏感 key 的 run 同样需审批 (等价于使用该 key)
                    let sensitive = k.sensitive;
                    match approval_gate(args, provider, alias, agent_id, sensitive) {
                        Gate::Proceed => {
                            let env_name = crate::injector::suggest_env_name(provider);
                            let key_id = format!("{}.{}", provider, alias);
                            let shell = if cfg!(windows) { "cmd" } else { "sh" };
                            let flag = if cfg!(windows) { "/C" } else { "-c" };
                            let result = std::process::Command::new(shell)
                                .arg(flag)
                                .arg(command)
                                .env(&env_name, &k.token)
                                .output();
                            match result {
                                Ok(o) => {
                                    crate::audit::record(
                                        agent_id,
                                        "run",
                                        Some(&key_id),
                                        "ok",
                                        None,
                                    );
                                    format!(
                                        "stdout:\n{}\nstderr:\n{}",
                                        String::from_utf8_lossy(&o.stdout),
                                        String::from_utf8_lossy(&o.stderr)
                                    )
                                }
                                Err(e) => {
                                    crate::audit::record(
                                        agent_id,
                                        "run",
                                        Some(&key_id),
                                        "fail",
                                        Some(&e.to_string()),
                                    );
                                    format!("执行失败: {}", e)
                                }
                            }
                        }
                        Gate::Pending(id) => pending_json(&id),
                        Gate::Denied(msg) => msg,
                    }
                }
                None => {
                    crate::audit::record(
                        agent_id,
                        "run",
                        Some(&format!("{}.{}", provider, alias)),
                        "fail",
                        Some("key 不存在"),
                    );
                    format!("key 不存在: {}.{}", provider, alias)
                }
            }
        }
        "keyhub_providers" => {
            let mut out = String::new();
            for r in pm.list() {
                out.push_str(&format!(
                    "{} — {} (auth: {}, health: {})\n",
                    r.id, r.name, r.auth_kind, r.health_url
                ));
            }
            out
        }
        "keyhub_mint_temp_key" => {
            // B1.2: 签发 kht_ TTL 令牌 (代理验签后注入真 key; 到期 401)
            let v = match ensure_vault(vault) {
                Ok(v) => v,
                Err(e) => return e,
            };
            let provider = args.get("provider").and_then(|p| p.as_str()).unwrap_or("");
            let alias = args.get("alias").and_then(|a| a.as_str()).unwrap_or("");
            if let Err(reason) = scope_or_deny(agent_id, provider, alias, "mint_temp_key") {
                return reason;
            }
            let ttl = args.get("ttl_seconds").and_then(|t| t.as_u64());
            let key_id = format!("{}.{}", provider, alias);
            match v.find_key(provider, alias) {
                Some(k) => {
                    let sensitive = k.sensitive;
                    match approval_gate(args, provider, alias, agent_id, sensitive) {
                        Gate::Proceed => {
                            match crate::temptoken::mint(agent_id, provider, alias, ttl) {
                                Ok(token) => {
                                    crate::audit::record(
                                        agent_id,
                                        "mint_temp_key",
                                        Some(&key_id),
                                        "ok",
                                        Some(&format!(
                                            "ttl={}s",
                                            ttl.unwrap_or(crate::temptoken::DEFAULT_TTL_SECS)
                                        )),
                                    );
                                    token
                                }
                                Err(e) => {
                                    crate::audit::record(
                                        agent_id,
                                        "mint_temp_key",
                                        Some(&key_id),
                                        "fail",
                                        Some(&e),
                                    );
                                    format!("签发失败: {}", e)
                                }
                            }
                        }
                        Gate::Pending(id) => pending_json(&id),
                        Gate::Denied(msg) => msg,
                    }
                }
                None => {
                    crate::audit::record(
                        agent_id,
                        "mint_temp_key",
                        Some(&key_id),
                        "fail",
                        Some("key 不存在"),
                    );
                    format!("key 不存在: {}.{}", provider, alias)
                }
            }
        }
        _ => format!("未知工具: {}", name),
    }
}

/// 确保 vault 已解锁 (从环境变量 KEYHUB_PASSWORD 读主密码)
fn ensure_vault(vault: &mut Option<Vault>) -> Result<&mut Vault, String> {
    if vault.is_some() {
        return Ok(vault.as_mut().unwrap());
    }
    let password = std::env::var("KEYHUB_PASSWORD")
        .map_err(|_| "vault 未解锁: 请设置 KEYHUB_PASSWORD 环境变量后重试".to_string())?;
    let v = Vault::open(&password)?;
    *vault = Some(v);
    Ok(vault.as_mut().unwrap())
}
