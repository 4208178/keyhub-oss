// approval.rs — 敏感 key 审批流 (B1.3)
// 流程: MCP keyhub_get/mint_temp_key 命中 sensitive key → 创建 ApprovalRequest (Pending)
//       → GUI 弹窗 (或 CLI approve/reject) 决定 → 同 request_id 再取释放明文
// 存储: app_dir()/approvals.json (与 vault.json 同目录, GUI/MCP/CLI 多进程共享)
// 红线: 只存 provider.alias 身份, 绝不存 token 明文

use std::fs;
use std::sync::Mutex;

use rand::RngCore;
use serde::{Deserialize, Serialize};

const APPROVALS_FILE: &str = "approvals.json";
/// 最多保留多少条历史 (超出丢弃最旧, 防止无限增长)
const MAX_KEEP: usize = 200;

lazy_static::lazy_static! {
    static ref APPROVAL_LOCK: Mutex<()> = Mutex::new(());
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Rejected,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ApprovalRequest {
    pub request_id: String,
    pub provider: String,
    pub alias: String,
    /// 发起申请的 agent id (MCP initialize 时声明)
    pub agent_id: String,
    pub requested_at: String,
    pub status: ApprovalStatus,
    /// 决定时间 (Pending 时为 null)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<String>,
}

/// 文件存储结构: {"requests": [...]}
#[derive(Debug, Serialize, Deserialize, Default)]
struct ApprovalStore {
    requests: Vec<ApprovalRequest>,
}

fn approvals_path() -> std::path::PathBuf {
    crate::app_dir().join(APPROVALS_FILE)
}

fn now_iso() -> String {
    chrono::Local::now()
        .format("%Y-%m-%dT%H:%M:%S%.3f%:z")
        .to_string()
}

fn load_store() -> ApprovalStore {
    let path = approvals_path();
    match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => ApprovalStore::default(),
    }
}

/// 原子写: 临时文件 + rename (多进程共享, 防止写一半)
fn save_store(store: &ApprovalStore) -> Result<(), String> {
    let path = approvals_path();
    let json = serde_json::to_vec_pretty(store).map_err(|e| format!("序列化失败: {}", e))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &json).map_err(|e| format!("写入临时文件失败: {}", e))?;
    fs::rename(&tmp, &path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("替换 approvals.json 失败: {}", e)
    })?;
    Ok(())
}

fn rand_id() -> String {
    let mut b = [0u8; 6];
    rand::thread_rng().fill_bytes(&mut b);
    format!("apr_{}", hex::encode(b))
}

/// 创建一条 Pending 审批请求, 返回 request_id
pub fn create(provider: &str, alias: &str, agent_id: &str) -> String {
    let _guard = APPROVAL_LOCK.lock().unwrap();
    let mut store = load_store();
    let request_id = rand_id();
    store.requests.push(ApprovalRequest {
        request_id: request_id.clone(),
        provider: provider.to_string(),
        alias: alias.to_string(),
        agent_id: agent_id.to_string(),
        requested_at: now_iso(),
        status: ApprovalStatus::Pending,
        decided_at: None,
    });
    // 容量上限: 保留最近 MAX_KEEP 条
    if store.requests.len() > MAX_KEEP {
        let excess = store.requests.len() - MAX_KEEP;
        store.requests.drain(0..excess);
    }
    if let Err(e) = save_store(&store) {
        eprintln!("[keyhub-approval] 保存失败: {}", e);
    }
    request_id
}

/// 查询单条请求 (不存在返回 None)
pub fn get(request_id: &str) -> Option<ApprovalRequest> {
    let _guard = APPROVAL_LOCK.lock().unwrap();
    load_store()
        .requests
        .into_iter()
        .find(|r| r.request_id == request_id)
}

/// 列出所有 Pending 请求 (GUI 弹窗轮询用)
pub fn list_pending() -> Vec<ApprovalRequest> {
    let _guard = APPROVAL_LOCK.lock().unwrap();
    load_store()
        .requests
        .into_iter()
        .filter(|r| r.status == ApprovalStatus::Pending)
        .collect()
}

fn decide(request_id: &str, status: ApprovalStatus) -> Result<(), String> {
    let _guard = APPROVAL_LOCK.lock().unwrap();
    let mut store = load_store();
    let req = store
        .requests
        .iter_mut()
        .find(|r| r.request_id == request_id)
        .ok_or_else(|| format!("审批请求不存在: {}", request_id))?;
    if req.status != ApprovalStatus::Pending {
        return Err(format!("审批已处理过: {} ({:?})", request_id, req.status));
    }
    req.status = status;
    req.decided_at = Some(now_iso());
    save_store(&store)
}

/// 批准; 返回被批准的请求 (审计落账用)
/// 注意: 不能再套 APPROVAL_LOCK — decide 内部已持锁 (std Mutex 不可重入, 会死锁)
pub fn approve(request_id: &str) -> Result<ApprovalRequest, String> {
    decide(request_id, ApprovalStatus::Approved)?;
    get(request_id).ok_or_else(|| "approve 后读取失败".to_string())
}

/// 拒绝; 返回被拒绝的请求
pub fn reject(request_id: &str) -> Result<ApprovalRequest, String> {
    decide(request_id, ApprovalStatus::Rejected)?;
    get(request_id).ok_or_else(|| "reject 后读取失败".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// approvals.json 是进程级共享文件, 测试必须串行 (静态锁)
    static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn clean() {
        let _ = fs::remove_file(approvals_path());
    }

    #[test]
    fn create_then_approve() {
        let _g = TEST_LOCK.lock().unwrap();
        clean();
        let id = create("deepseek", "secret", "test-agent");
        assert!(id.starts_with("apr_"));
        let r = get(&id).unwrap();
        assert_eq!(r.status, ApprovalStatus::Pending);
        assert_eq!(r.provider, "deepseek");
        assert_eq!(r.agent_id, "test-agent");
        assert!(r.decided_at.is_none());
        assert_eq!(list_pending().len(), 1);
        let approved = approve(&id).unwrap();
        assert_eq!(approved.status, ApprovalStatus::Approved);
        assert!(approved.decided_at.is_some());
        // 批准后不再 pending
        assert!(list_pending().is_empty());
        // 重复决定报错
        assert!(approve(&id).is_err());
        clean();
    }

    #[test]
    fn create_then_reject() {
        let _g = TEST_LOCK.lock().unwrap();
        clean();
        let id = create("openai", "main", "a");
        let rejected = reject(&id).unwrap();
        assert_eq!(rejected.status, ApprovalStatus::Rejected);
        assert!(get(&id).unwrap().decided_at.is_some());
        assert!(reject(&id).is_err());
        clean();
    }

    #[test]
    fn unknown_id() {
        let _g = TEST_LOCK.lock().unwrap();
        clean();
        assert!(get("apr_notexist").is_none());
        assert!(approve("apr_notexist").is_err());
        assert!(reject("apr_notexist").is_err());
        clean();
    }

    #[test]
    fn file_shape_has_no_token() {
        let _g = TEST_LOCK.lock().unwrap();
        clean();
        let id = create("deepseek", "secret", "a");
        let raw = fs::read_to_string(approvals_path()).unwrap();
        assert!(raw.contains("\"status\": \"pending\""));
        assert!(raw.contains(&id));
        clean();
    }
}
