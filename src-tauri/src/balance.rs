// balance.rs — 余额/额度查询 (v0.4.4)
// 有余额 API 的厂商: DeepSeek GET /user/balance, Moonshot GET /v1/users/me/balance
// SiliconFlow 例外: 余额 API (/user/info) 已于 2026-08-14 全球退役 (410, 无替代),
// 2026-12-16 实测 .cn/.com 均 410 → recipe.balance_api=None, 控制台查看余额
// 无余额 API 的厂商 (OpenAI 订阅制/Anthropic/NIM 等): balance_api = None →
// GUI 不显示「额度」按钮, CLI balance 命令拒绝执行, 不会发出无效请求
// 响应格式来源: 各厂商官方 API 文档 (parse_* 单测里的样例即官方文档示例)

use std::time::Duration;

use reqwest::Client;
use serde_json::Value;

use crate::provider::Recipe;
use crate::vault::VaultKey;

/// 查询后的余额快照 (GUI/CLI 共用)
#[derive(Debug, Clone)]
pub struct BalanceInfo {
    pub ok: bool,
    /// 人读摘要, 如 "¥110.00（赠金 ¥10.00 / 充值 ¥100.00）"
    pub display: String,
    pub error: Option<String>,
}

/// 解析后的余额结构
#[derive(Debug, Clone, PartialEq)]
pub struct Balance {
    pub currency: String,           // "CNY" / "USD"
    pub available: f64,             // 可用余额
    pub parts: Vec<(String, f64)>,  // 构成明细, 如 ("赠金", 10.0) ("充值", 100.0)
    pub is_available: Option<bool>, // DeepSeek 特有: 账户是否有余额可供调用
}

impl Balance {
    /// 一行式人读摘要 (GUI 底部栏 / CLI 输出共用)
    pub fn summary(&self) -> String {
        let sym = currency_symbol(&self.currency);
        let mut s = format!("{}{:.2}", sym, self.available);
        if !self.parts.is_empty() {
            let parts: Vec<String> = self
                .parts
                .iter()
                .map(|(k, v)| format!("{} {}{:.2}", k, sym, v))
                .collect();
            s.push_str(&format!("（{}）", parts.join(" / ")));
        }
        if self.is_available == Some(false) {
            s.push_str(" ⚠ 账户无可用余额");
        }
        s
    }
}

fn currency_symbol(currency: &str) -> &'static str {
    match currency {
        "USD" => "$",
        _ => "¥", // CNY 及缺省
    }
}

/// 兼容 string / number 两种 JSON 数值 ("110.00" 或 110.0)
fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn get_str<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(|x| x.as_str())
}

/// 按厂商解析余额响应; provider_id 无法识别时走通用解析 (自定义厂商也能用)
pub fn parse_response(provider_id: &str, body: &Value) -> Result<Balance, String> {
    match provider_id {
        "deepseek" => parse_deepseek(body),
        "siliconflow" => parse_siliconflow(body),
        "moonshot" => parse_moonshot(body),
        _ => parse_generic(body),
    }
}

/// DeepSeek GET /user/balance
/// {"is_available":true,"balance_infos":[{"currency":"CNY","total_balance":"110.00","granted_balance":"10.00","topped_up_balance":"100.00"}]}
fn parse_deepseek(v: &Value) -> Result<Balance, String> {
    let infos = v
        .get("balance_infos")
        .and_then(|x| x.as_array())
        .ok_or("响应缺少 balance_infos 字段")?;
    // 优先 CNY; 没有则取第一条
    let info = infos
        .iter()
        .find(|i| i.get("currency").and_then(|c| c.as_str()) == Some("CNY"))
        .or_else(|| infos.first())
        .ok_or("balance_infos 为空")?;
    let total = as_f64(info.get("total_balance").unwrap_or(&Value::Null))
        .ok_or("total_balance 缺失或不是数字")?;
    let granted = as_f64(info.get("granted_balance").unwrap_or(&Value::Null));
    let topped = as_f64(info.get("topped_up_balance").unwrap_or(&Value::Null));
    let mut parts = Vec::new();
    if let Some(g) = granted {
        parts.push(("赠金".to_string(), g));
    }
    if let Some(t) = topped {
        parts.push(("充值".to_string(), t));
    }
    Ok(Balance {
        currency: get_str(info, "currency").unwrap_or("CNY").to_string(),
        available: total,
        parts,
        is_available: v.get("is_available").and_then(|x| x.as_bool()),
    })
}

/// SiliconFlow GET /v1/user/info — 该端点 2026-08-14 全球退役 (410), 官方未公布替代
/// 解析器保留: 厂商若恢复接口, 把 provider.rs 里 siliconflow 的 balance_api 加回即可
/// {"code":20000,"status":true,"data":{"balance":"0.88","chargeBalance":"88.00","totalBalance":"88.88"}}
fn parse_siliconflow(v: &Value) -> Result<Balance, String> {
    let data = v.get("data").ok_or("响应缺少 data 字段")?;
    let total = as_f64(data.get("totalBalance").unwrap_or(&Value::Null))
        .ok_or("data.totalBalance 缺失或不是数字")?;
    let granted = as_f64(data.get("balance").unwrap_or(&Value::Null));
    let charge = as_f64(data.get("chargeBalance").unwrap_or(&Value::Null));
    let mut parts = Vec::new();
    if let Some(c) = charge {
        parts.push(("充值".to_string(), c));
    }
    if let Some(g) = granted {
        parts.push(("赠送".to_string(), g));
    }
    Ok(Balance {
        currency: "CNY".to_string(), // 国内站以人民币计
        available: total,
        parts,
        is_available: None,
    })
}

/// Moonshot GET /v1/users/me/balance (国内站 api.moonshot.cn, 单位人民币)
/// {"code":0,"data":{"available_balance":49.58894,"voucher_balance":46.58893,"cash_balance":3.00001},"status":true}
fn parse_moonshot(v: &Value) -> Result<Balance, String> {
    let data = v.get("data").ok_or("响应缺少 data 字段")?;
    let available = as_f64(data.get("available_balance").unwrap_or(&Value::Null))
        .ok_or("data.available_balance 缺失或不是数字")?;
    let voucher = as_f64(data.get("voucher_balance").unwrap_or(&Value::Null));
    let cash = as_f64(data.get("cash_balance").unwrap_or(&Value::Null));
    let mut parts = Vec::new();
    if let Some(v) = voucher {
        parts.push(("代金券".to_string(), v));
    }
    if let Some(c) = cash {
        parts.push(("现金".to_string(), c));
    }
    Ok(Balance {
        currency: "CNY".to_string(),
        available,
        parts,
        is_available: None,
    })
}

/// 通用解析: 自定义厂商 balance_api 指向相同 JSON 形状时也能读
/// 依次找 available_balance / total_balance / totalBalance / balance (string 或 number)
fn parse_generic(v: &Value) -> Result<Balance, String> {
    let data = v.get("data").unwrap_or(v);
    for key in [
        "available_balance",
        "total_balance",
        "totalBalance",
        "balance",
    ] {
        if let Some(n) = as_f64(data.get(key).unwrap_or(&Value::Null)) {
            return Ok(Balance {
                currency: "CNY".to_string(),
                available: n,
                parts: Vec::new(),
                is_available: None,
            });
        }
    }
    Err("无法识别的余额响应 (无 available_balance/total_balance/balance 字段)".into())
}

/// 查询单把 key 的余额 (async)
pub async fn query_balance(client: &Client, recipe: &Recipe, key: &VaultKey) -> BalanceInfo {
    let url = match recipe.balance_url() {
        Some(u) => u,
        None => {
            return BalanceInfo {
                ok: false,
                display: String::new(),
                error: Some("该厂商没有余额查询 API".into()),
            }
        }
    };

    let mut request = client.get(&url).timeout(Duration::from_secs(10));
    if let Some((header_name, header_value)) = recipe.auth_header_value(&key.token) {
        request = request.header(&header_name, &header_value);
    }

    match request.send().await {
        Ok(resp) => {
            let status = resp.status();
            let body_text = resp.text().await.unwrap_or_default();
            // 非 2xx: 把厂商的错误码/信息显示出来, 不要丢一句"解析失败"
            if !status.is_success() {
                let detail =
                    extract_error_message(&body_text).unwrap_or_else(|| snippet(&body_text, 120));
                return BalanceInfo {
                    ok: false,
                    display: String::new(),
                    error: Some(format!("HTTP {} — {}", status.as_u16(), detail)),
                };
            }
            match serde_json::from_str::<Value>(&body_text) {
                Ok(body) => match parse_response(&key.provider, &body) {
                    Ok(b) => BalanceInfo {
                        ok: true,
                        display: b.summary(),
                        error: None,
                    },
                    Err(e) => BalanceInfo {
                        ok: false,
                        display: String::new(),
                        error: Some(format!("解析失败: {}", e)),
                    },
                },
                Err(_) => BalanceInfo {
                    ok: false,
                    display: String::new(),
                    error: Some(format!("HTTP {} (响应不是 JSON)", status.as_u16())),
                },
            }
        }
        Err(e) => BalanceInfo {
            ok: false,
            display: String::new(),
            error: Some(format!("请求失败: {}", e)),
        },
    }
}

/// 从错误响应体里提取人读信息: DeepSeek {"error":{"message":...}} /
/// SiliconFlow {"code":20092,"message":...} / {"message":...} / {"msg":...}
fn extract_error_message(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    let msg = v
        .pointer("/error/message")
        .and_then(|m| m.as_str())
        .or_else(|| v.get("message").and_then(|m| m.as_str()))
        .or_else(|| v.get("msg").and_then(|m| m.as_str()))?;
    let msg = msg.trim();
    if msg.is_empty() {
        None
    } else {
        Some(snippet(msg, 200))
    }
}

/// 截断 + 收拢空白, 避免把整个 HTML/JSON 错误页怼进 UI
fn snippet(s: &str, max: usize) -> String {
    let collapsed: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for ch in collapsed.chars().take(max) {
        out.push(ch);
    }
    if collapsed.chars().count() > max {
        out.push('…');
    }
    out
}

/// 同步查询单把 key 的余额 (GUI 后台线程 / CLI 用)
pub fn query_balance_blocking(client: &Client, recipe: &Recipe, key: &VaultKey) -> BalanceInfo {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(_) => {
            return BalanceInfo {
                ok: false,
                display: String::new(),
                error: Some("无法创建 tokio 运行时".into()),
            }
        }
    };
    rt.block_on(query_balance(client, recipe, key))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn parse_deepseek_official_sample() {
        // 官方文档示例: api-docs.deepseek.com 查询余额
        let body = json(
            r#"{"is_available": true, "balance_infos": [{"currency": "CNY", "total_balance": "110.00", "granted_balance": "10.00", "topped_up_balance": "100.00"}]}"#,
        );
        let b = parse_deepseek(&body).unwrap();
        assert_eq!(b.currency, "CNY");
        assert_eq!(b.available, 110.0);
        assert_eq!(
            b.parts,
            vec![("赠金".to_string(), 10.0), ("充值".to_string(), 100.0)]
        );
        assert_eq!(b.is_available, Some(true));
        assert_eq!(b.summary(), "¥110.00（赠金 ¥10.00 / 充值 ¥100.00）");
    }

    #[test]
    fn parse_deepseek_prefers_cny_over_usd() {
        let body = json(
            r#"{"balance_infos": [{"currency": "USD", "total_balance": "5.00"}, {"currency": "CNY", "total_balance": "20.00"}]}"#,
        );
        let b = parse_deepseek(&body).unwrap();
        assert_eq!(b.currency, "CNY");
        assert_eq!(b.available, 20.0);
    }

    #[test]
    fn parse_deepseek_unavailable_flag() {
        let body = json(
            r#"{"is_available": false, "balance_infos": [{"currency": "CNY", "total_balance": "0.00"}]}"#,
        );
        let b = parse_deepseek(&body).unwrap();
        assert_eq!(b.is_available, Some(false));
        assert!(b.summary().contains("⚠"));
    }

    #[test]
    fn parse_deepseek_empty_array_errors() {
        let body = json(r#"{"is_available": true, "balance_infos": []}"#);
        assert!(parse_deepseek(&body).is_err());
    }

    #[test]
    fn parse_siliconflow_official_sample() {
        // 官方文档示例: docs.siliconflow.com /user/info (数值为 string)
        let body = json(
            r#"{"code": 20000, "message": "OK", "status": true, "data": {"id": "userid", "balance": "0.88", "chargeBalance": "88.00", "totalBalance": "88.88"}}"#,
        );
        let b = parse_siliconflow(&body).unwrap();
        assert_eq!(b.available, 88.88);
        assert_eq!(
            b.parts,
            vec![("充值".to_string(), 88.0), ("赠送".to_string(), 0.88)]
        );
        assert_eq!(b.summary(), "¥88.88（充值 ¥88.00 / 赠送 ¥0.88）");
    }

    #[test]
    fn parse_siliconflow_missing_data_errors() {
        let body = json(r#"{"code": 40000, "message": "bad"}"#);
        assert!(parse_siliconflow(&body).is_err());
    }

    #[test]
    fn parse_moonshot_official_sample() {
        // 官方文档示例: platform.moonshot.cn 查询余额 (数值为 number)
        let body = json(
            r#"{"code": 0, "data": {"available_balance": 49.58894, "voucher_balance": 46.58893, "cash_balance": 3.00001}, "scode": "0x0", "status": true}"#,
        );
        let b = parse_moonshot(&body).unwrap();
        assert_eq!(b.available, 49.58894);
        assert_eq!(
            b.parts,
            vec![
                ("代金券".to_string(), 46.58893),
                ("现金".to_string(), 3.00001)
            ]
        );
        assert_eq!(b.summary(), "¥49.59（代金券 ¥46.59 / 现金 ¥3.00）");
    }

    #[test]
    fn parse_generic_common_shapes() {
        // number 形态 (Moonshot 风格)
        let body = json(r#"{"data": {"available_balance": 12.5}}"#);
        assert_eq!(parse_generic(&body).unwrap().available, 12.5);
        // string 形态 (SiliconFlow 风格)
        let body = json(r#"{"data": {"totalBalance": "9.90"}}"#);
        assert_eq!(parse_generic(&body).unwrap().available, 9.90);
        // 裸字段
        let body = json(r#"{"balance": 3}"#);
        assert_eq!(parse_generic(&body).unwrap().available, 3.0);
        // 无可用字段 → 报错
        assert!(parse_generic(&json(r#"{"data": {"foo": 1}}"#)).is_err());
    }

    #[test]
    fn dispatch_by_provider_id() {
        let ds = json(r#"{"balance_infos": [{"currency": "CNY", "total_balance": "1.00"}]}"#);
        let sf = json(r#"{"data": {"totalBalance": "2.00"}}"#);
        assert_eq!(parse_response("deepseek", &ds).unwrap().available, 1.0);
        assert_eq!(parse_response("siliconflow", &sf).unwrap().available, 2.0);
        // 已注册厂商走自己的严格解析: moonshot 收到 deepseek 形状 → 报错, 不瞎猜
        assert!(parse_response("moonshot", &ds).is_err());
        // 未注册厂商 (自定义) 走通用兜底
        assert_eq!(parse_response("自定义网关", &sf).unwrap().available, 2.0);
    }

    #[test]
    fn as_f64_accepts_string_and_number() {
        assert_eq!(as_f64(&json(r#""110.00""#)), Some(110.0));
        assert_eq!(as_f64(&json("110")), Some(110.0));
        assert_eq!(as_f64(&json("null")), None);
    }

    #[test]
    fn query_without_balance_api_returns_error() {
        // OpenAI 无 balance_api → 不发请求直接报错
        let pm = crate::provider::ProviderManager::new();
        let recipe = pm.get("openai").unwrap();
        assert!(recipe.balance_url().is_none());
        let client = Client::new();
        let key = VaultKey {
            provider: "openai".into(),
            alias: "main".into(),
            token: "x".into(),
            group: None,
            note: None,
            created_at: String::new(),
            sensitive: false,
            expires_at: None,
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let info = rt.block_on(query_balance(&client, recipe, &key));
        assert!(!info.ok);
        assert!(info.error.unwrap().contains("没有余额查询 API"));
    }

    #[test]
    fn builtin_balance_api_matrix() {
        // 有余额 API 的: deepseek / moonshot; 其余全部没有
        // (siliconflow 余额 API 2026-08-14 全球退役; GUI「额度」按钮显隐与 CLI
        //  balance 可用性都以此为据)
        let pm = crate::provider::ProviderManager::new();
        let expected: &[(&str, bool)] = &[
            ("openai", false),
            ("deepseek", true),
            ("anthropic", false),
            ("siliconflow", false),
            ("zhipu", false),
            ("moonshot", true),
            ("minimax", false),
            ("openrouter", false),
            ("nvidia", false),
        ];
        for (id, has) in expected {
            let recipe = pm.get(id).unwrap();
            assert_eq!(
                recipe.balance_url().is_some(),
                *has,
                "厂商 {} 的 balance_api 配置不符",
                id
            );
        }
    }

    #[test]
    fn extract_error_message_shapes() {
        // DeepSeek 认证失败形状
        let ds = r#"{"error":{"message":"Authentication Fails, Your api key: ****test is invalid","type":"authentication_error"}}"#;
        assert!(extract_error_message(ds)
            .unwrap()
            .contains("Authentication Fails"));
        // SiliconFlow 退役形状
        let sf = r#"{"code":20092,"message":"This endpoint is deprecated and is no longer available.","data":null}"#;
        assert!(extract_error_message(sf).unwrap().contains("deprecated"));
        // 顶层 message
        assert_eq!(
            extract_error_message(r#"{"message":"boom"}"#).unwrap(),
            "boom"
        );
        // 无信息 → None
        assert!(extract_error_message(r#"{"code":1}"#).is_none());
        assert!(extract_error_message("<html>502</html>").is_none());
    }

    #[test]
    fn snippet_collapses_and_truncates() {
        assert_eq!(snippet("a\n\nb   c", 100), "a b c");
        let long = "x".repeat(300);
        let s = snippet(&long, 10);
        assert!(s.starts_with("xxxxxxxxxx"));
        assert!(s.ends_with('…'));
    }
}
