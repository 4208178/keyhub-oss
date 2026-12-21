// audit.rs — 审计日志持久化 (v0.4.2, B 路地基)
// 所有敏感访问 (MCP get/run, 代理转发, 导出, 扫描导入) 写结构化 JSON Lines
// 红线: 绝不记录 token 明文 — 只记 provider.alias 身份
// 位置: app_dir()/logs/audit.log (gitignored)

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

lazy_static::lazy_static! {
    static ref AUDIT_LOCK: Mutex<()> = Mutex::new(());
}

/// 一条审计事件 (JSON Lines, 一行一个)
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AuditEvent {
    /// ISO-8601 本地时间 (北京时区由系统本地时间决定)
    pub ts: String,
    /// 谁干的: agent_id | cli | gui | proxy | mcp
    pub actor: String,
    /// get | run | proxy | export | import | probe
    pub action: String,
    /// provider.alias 身份; None = 不涉及具体 key (如 export 全体)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// ok | fail
    pub result: String,
    /// 补充信息 (错误原因等) — 严禁出现 token
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl AuditEvent {
    pub fn new(actor: &str, action: &str, key: Option<String>, result: &str) -> Self {
        AuditEvent {
            ts: now_iso(),
            actor: actor.to_string(),
            action: action.to_string(),
            key,
            result: result.to_string(),
            detail: None,
        }
    }

    pub fn with_detail(mut self, detail: &str) -> Self {
        self.detail = Some(detail.to_string());
        self
    }
}

/// 本地时间 ISO-8601 (无外部时区库, 用 chrono Local)
fn now_iso() -> String {
    chrono::Local::now()
        .format("%Y-%m-%dT%H:%M:%S%.3f%:z")
        .to_string()
}

/// 追加一条审计事件到 logs/audit.log (原子: 全局锁 + append + flush)
/// 任何 IO 失败都静默吞掉 — 审计不能阻塞主流程
pub fn log(event: AuditEvent) {
    let _guard = AUDIT_LOCK.lock().unwrap();
    let dir = crate::app_dir().join("logs");
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("audit.log");
    let line = match serde_json::to_string(&event) {
        Ok(l) => l,
        Err(_) => return,
    };
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{}", line);
        let _ = f.flush();
    }
}

/// 便捷函数: actor/action/key/result 一步落账
pub fn record(actor: &str, action: &str, key: Option<&str>, result: &str, detail: Option<&str>) {
    let mut e = AuditEvent::new(actor, action, key.map(|s| s.to_string()), result);
    if let Some(d) = detail {
        e = e.with_detail(d);
    }
    log(e);
}

/// 读取审计日志 (B3.1): 解析 logs/audit.log 的 JSON Lines,
/// 按 actor/action/key 子串过滤 (大小写不敏感), 最多返回 limit 条 (取最后 N 条)
pub fn query(
    actor: Option<&str>,
    action: Option<&str>,
    key: Option<&str>,
    limit: usize,
) -> Vec<AuditEvent> {
    let path = crate::app_dir().join("logs").join("audit.log");
    let raw = match fs::read_to_string(&path) {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    fn event_matches(
        e: &AuditEvent,
        actor: Option<&str>,
        action: Option<&str>,
        key: Option<&str>,
    ) -> bool {
        let hit = |field: &str, q: Option<&str>| {
            q.map(|q| field.to_lowercase().contains(&q.to_lowercase()))
                .unwrap_or(true)
        };
        hit(&e.actor, actor) && hit(&e.action, action) && hit(e.key.as_deref().unwrap_or(""), key)
    }

    let mut out: Vec<AuditEvent> = raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<AuditEvent>(l).ok())
        .filter(|e| event_matches(e, actor, action, key))
        .collect();
    // 取最后 limit 条 (最新在末尾)
    if out.len() > limit {
        out = out.split_off(out.len() - limit);
    }
    out
}

/// 人读格式化 (CLI/GUI 共用)
pub fn format_event(e: &AuditEvent) -> String {
    let key = e.key.as_deref().unwrap_or("-");
    let detail = e
        .detail
        .as_deref()
        .map(|d| format!(" ({})", d))
        .unwrap_or_default();
    format!(
        "{} {:<8} {:<20} {:<8} {}{}",
        e.ts, e.actor, e.action, key, e.result, detail
    )
}

// ============ B1.4: 每 agent 用量聚合 ============

use std::collections::BTreeMap;

/// 单个 actor 的用量汇总 (从审计事件聚合 — 红线: 只含身份和计数, 无 token)
#[derive(Debug, Clone)]
pub struct AgentUsage {
    /// actor id: MCP 场景 = agent 的 clientInfo.name (B1.1); 也可能是 cli/gui/proxy 等系统组件
    pub agent: String,
    /// 总事件数
    pub calls: usize,
    /// result=ok 的次数
    pub ok: usize,
    /// result=fail 的次数
    pub fail: usize,
    /// (key, 次数) 按次数降序 — 这只 actor 取过哪些 key
    pub keys: Vec<(String, usize)>,
    /// 最近一次活动时间 (审计 ts, ISO-8601 字典序即时间序)
    pub last_ts: String,
}

/// 按 actor 聚合审计事件。结果按 calls 降序 (最活跃的在前), calls 相同按名字稳定排序。
/// 纯函数 — 不碰文件, 输入由调用方从 query() 取。
pub fn aggregate_by_agent(events: &[AuditEvent]) -> Vec<AgentUsage> {
    #[derive(Default)]
    struct Acc {
        calls: usize,
        ok: usize,
        fail: usize,
        keys: BTreeMap<String, usize>,
        last_ts: String,
    }
    let mut accs: BTreeMap<String, Acc> = BTreeMap::new();
    for e in events {
        let a = accs.entry(e.actor.clone()).or_default();
        a.calls += 1;
        if e.result == "ok" {
            a.ok += 1;
        } else {
            a.fail += 1;
        }
        if let Some(k) = &e.key {
            *a.keys.entry(k.clone()).or_default() += 1;
        }
        // ts 为空时 (老数据) 也会被替换 — 空串 < 任何 ts, 不会覆盖真时间
        if a.last_ts.is_empty() || e.ts >= a.last_ts {
            a.last_ts = e.ts.clone();
        }
    }
    let mut out: Vec<AgentUsage> = accs
        .into_iter()
        .map(|(agent, a)| {
            let mut keys: Vec<(String, usize)> = a.keys.into_iter().collect();
            // 按取材次数降序, 同次数按 key 名 — 展示"最常用的 key"
            keys.sort_by(|x, y| y.1.cmp(&x.1).then_with(|| x.0.cmp(&y.0)));
            AgentUsage {
                agent,
                calls: a.calls,
                ok: a.ok,
                fail: a.fail,
                keys,
                last_ts: a.last_ts,
            }
        })
        .collect();
    out.sort_by(|x, y| y.calls.cmp(&x.calls).then_with(|| x.agent.cmp(&y.agent)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_json_shape() {
        let e = AuditEvent::new("mcp", "get", Some("deepseek.main".into()), "ok");
        let json = serde_json::to_string(&e).unwrap();
        assert!(json.contains("\"actor\":\"mcp\""));
        assert!(json.contains("\"action\":\"get\""));
        assert!(json.contains("\"key\":\"deepseek.main\""));
        assert!(json.contains("\"result\":\"ok\""));
        assert!(json.contains("\"ts\":"));
    }

    #[test]
    fn detail_optional() {
        let e = AuditEvent::new("cli", "export", None, "ok");
        let json = serde_json::to_string(&e).unwrap();
        assert!(!json.contains("\"detail\""), "None 字段应被跳过: {}", json);
        assert!(!json.contains("\"key\""), "None 字段应被跳过: {}", json);
    }

    #[test]
    fn never_leaks_token() {
        // 构造一个带 token 的 detail, 确认序列化原样输出 —
        // 防泄漏靠调用方约定 (绝不把 token 传进 detail); 这里至少验证
        // 事件结构本身没有 token 字段
        let e = AuditEvent::new("proxy", "proxy", Some("openai.main".into()), "fail")
            .with_detail("HTTP 401");
        let json = serde_json::to_string(&e).unwrap();
        assert!(!json.to_lowercase().contains("sk-"));
        assert!(!json.contains("Authorization"));
    }

    // ============ B1.4 聚合测试 ============

    fn ev(actor: &str, action: &str, key: Option<&str>, result: &str, ts: &str) -> AuditEvent {
        AuditEvent {
            ts: ts.to_string(),
            actor: actor.to_string(),
            action: action.to_string(),
            key: key.map(|s| s.to_string()),
            result: result.to_string(),
            detail: None,
        }
    }

    #[test]
    fn aggregate_by_agent_counts_and_order() {
        let events = vec![
            ev(
                "codex-agent",
                "get",
                Some("deepseek.main"),
                "ok",
                "2026-12-17T01:00:00+08:00",
            ),
            ev(
                "codex-agent",
                "run",
                Some("siliconflow.k1"),
                "ok",
                "2026-12-17T02:00:00+08:00",
            ),
            ev(
                "codex-agent",
                "get",
                Some("deepseek.main"),
                "fail",
                "2026-12-17T03:00:00+08:00",
            ),
            ev(
                "claude-agent",
                "get",
                Some("openai.main"),
                "ok",
                "2026-12-17T04:00:00+08:00",
            ),
        ];
        let out = aggregate_by_agent(&events);
        assert_eq!(out.len(), 2, "两个 actor");
        // 按 calls 降序: codex-agent (3) > claude-agent (1)
        assert_eq!(out[0].agent, "codex-agent");
        assert_eq!(out[0].calls, 3);
        assert_eq!((out[0].ok, out[0].fail), (2, 1));
        // 取材 key 按次数降序: deepseek.main ×2 第一
        assert_eq!(out[0].keys[0], ("deepseek.main".to_string(), 2));
        assert_eq!(out[0].keys.len(), 2);
        assert_eq!(out[0].last_ts, "2026-12-17T03:00:00+08:00");
        assert_eq!(out[1].agent, "claude-agent");
        assert_eq!((out[1].ok, out[1].fail), (1, 0));
    }

    #[test]
    fn aggregate_empty_and_no_key_events() {
        assert!(aggregate_by_agent(&[]).is_empty());
        // 无 key 的事件 (如 export) 也计入 calls, 只是 keys 为空
        let events = vec![ev("cli", "export", None, "ok", "2026-12-17T01:00:00+08:00")];
        let out = aggregate_by_agent(&events);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].calls, 1);
        assert!(out[0].keys.is_empty());
    }

    #[test]
    fn aggregate_last_ts_takes_max_regardless_of_order() {
        let events = vec![
            ev("a", "get", None, "ok", "2026-12-17T09:00:00+08:00"),
            ev("a", "get", None, "ok", "2026-12-17T05:00:00+08:00"), // 乱序旧记录
            ev("a", "get", None, "ok", "2026-12-17T07:00:00+08:00"),
        ];
        let out = aggregate_by_agent(&events);
        assert_eq!(out[0].last_ts, "2026-12-17T09:00:00+08:00");
        assert_eq!(out[0].calls, 3);
    }
}
