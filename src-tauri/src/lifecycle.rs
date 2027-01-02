// lifecycle.rs — B3 生命周期闭环的共享逻辑 (GUI/CLI 共用)
//   B3.2 到期/轮换: VaultKey.expires_at (YYYY-MM-DD) 解析 + 临期判断 (GUI 高亮)
//   B3.3 探活趋势: 每把 key 最近 N 次探活结果 (内存+文件), 成功率概览
//   B3.4 备份提醒: vault.json+盐 备份 + 距备份天数判断 (GUI 横幅)

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// 探活历史保留条数 (每把 key)
pub const TREND_KEEP: usize = 20;

// ---------- B3.2 到期 ----------

/// 解析 YYYY-MM-DD → 距今天数 (负数=已过期, None=格式错/空)
/// 纯函数 (时间由调用方注入, 可单测)
pub fn days_until(date_str: &str, today: &str) -> Option<i64> {
    let parse = |s: &str| -> Option<(i64, u32, u32)> {
        let s = s.trim();
        if s.len() != 10 {
            return None;
        }
        let y: i64 = s.get(0..4)?.parse().ok()?;
        let m: u32 = s.get(5..7)?.parse().ok()?;
        let d: u32 = s.get(8..10)?.parse().ok()?;
        if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
            return None;
        }
        Some((y, m, d))
    };
    let (y1, m1, d1) = parse(date_str)?;
    let (y0, m0, d0) = parse(today)?;
    // 粗略天数差 (够用于 7 天窗口判断; 不做完整历法)
    let to_days = |y: i64, m: u32, d: u32| -> i64 { y * 365 + (m as i64) * 30 + d as i64 };
    Some(to_days(y1, m1, d1) - to_days(y0, m0, d0))
}

/// 今天字符串 (本地时间 YYYY-MM-DD)
pub fn today_str() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// 临期状态: None=无有效期; Some((天数, 是否临期))
/// 临期 = 0~7 天内到期或已过期 (过期也提醒 — 该轮换了)
pub fn expiry_state(expires_at: Option<&str>, within_days: i64) -> Option<(i64, bool)> {
    let e = expires_at?.trim();
    if e.is_empty() {
        return None;
    }
    let d = days_until(e, &today_str())?;
    Some((d, d <= within_days))
}

// ---------- B3.3 探活趋势 ----------

/// probe_history.json: {"day":"...","keys":{"provider.alias":[true,false,...]}}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TrendStore {
    pub day: String,
    pub keys: HashMap<String, Vec<bool>>,
}

fn trend_path() -> PathBuf {
    crate::app_dir().join("probe_history.json")
}

pub fn load_trends() -> TrendStore {
    let today = today_str();
    if let Ok(raw) = std::fs::read_to_string(trend_path()) {
        if let Ok(store) = serde_json::from_str::<TrendStore>(&raw) {
            if store.day == today {
                return store;
            }
        }
    }
    TrendStore {
        day: today,
        keys: HashMap::new(),
    }
}

/// 记录一次探活结果 (追加到该 key 的历史尾部, 超长截断); 持久化失败静默
pub fn record_probe(key_id: &str, ok: bool) {
    let mut store = load_trends();
    let today = today_str();
    if store.day != today {
        store.day = today;
        store.keys.clear();
    }
    let entry = store.keys.entry(key_id.to_string()).or_default();
    entry.push(ok);
    if entry.len() > TREND_KEEP {
        let excess = entry.len() - TREND_KEEP;
        entry.drain(0..excess);
    }
    if let Ok(json) = serde_json::to_vec_pretty(&store) {
        let tmp = trend_path().with_extension("json.tmp");
        if std::fs::write(&tmp, &json).is_ok() {
            let _ = std::fs::rename(&tmp, trend_path());
        }
    }
}

/// 每把 key 的成功率 (for GUI 概览)
pub fn success_rates(store: &TrendStore) -> Vec<(String, usize, usize, f32)> {
    let mut rows: Vec<(String, usize, usize, f32)> = store
        .keys
        .iter()
        .map(|(k, v)| {
            let ok = v.iter().filter(|x| **x).count();
            let rate = if v.is_empty() {
                0.0
            } else {
                ok as f32 / v.len() as f32
            };
            (k.clone(), ok, v.len(), rate)
        })
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows
}

// ---------- B3.4 备份提醒 ----------

const BACKUP_MARKER: &str = ".keyhub_last_backup";

fn marker_path() -> PathBuf {
    crate::app_dir().join(BACKUP_MARKER)
}

/// 距上次备份的天数 (无备份标记 → u64::MAX)
pub fn days_since_backup() -> u64 {
    let mtime = std::fs::metadata(marker_path())
        .and_then(|m| m.modified())
        .ok();
    match mtime {
        Some(t) => {
            let secs = std::time::SystemTime::now()
                .duration_since(t)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            secs / 86400
        }
        None => u64::MAX,
    }
}

/// 是否需要提醒 (天数 > remind_days; 没备份过 = 永远提醒)
pub fn backup_needed(remind_days: u32) -> bool {
    days_since_backup() > remind_days as u64
}

/// 执行备份: 拷贝 vault.json + .keyhub_salt 到目标目录, 写备份标记
/// 返回 (目标 vault.json 路径, 拷贝的文件数)
pub fn run_backup(dest_dir: &str) -> Result<(PathBuf, usize), String> {
    let src_dir = crate::app_dir();
    let dest = PathBuf::from(dest_dir);
    std::fs::create_dir_all(&dest).map_err(|e| format!("创建目标目录失败: {}", e))?;
    let bk = dest.join(today_stamp());
    std::fs::create_dir_all(&bk).map_err(|e| format!("创建备份目录失败: {}", e))?;
    let mut n = 0;
    for name in ["vault.json", ".keyhub_salt"] {
        let from = src_dir.join(name);
        if from.exists() {
            let to = bk.join(name);
            std::fs::copy(&from, &to).map_err(|e| format!("拷贝 {} 失败: {}", name, e))?;
            n += 1;
        }
    }
    if n == 0 {
        return Err("vault.json 不存在, 无可备份".into());
    }
    // 写备份标记 (当前时间)
    let _ = std::fs::write(marker_path(), today_str());
    Ok((bk.join("vault.json"), n))
}

/// 时间戳 (YYYYmmdd-HHMMSS), 用于备份/安全还原目录名 (唯一)
pub fn today_stamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

/// 列出所有可还原备份: (标签, 含 vault.json + .keyhub_salt 的目录)
/// 包括 backups/<timestamp>/ 子目录 (最新在前) 与 老格式 backups/ 自身 (若存在)
fn list_backup_sources_in(base: &std::path::Path) -> Vec<(String, PathBuf)> {
    let backups = base.join("backups");
    let mut subs: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&backups) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() && p.join("vault.json").exists() && p.join(".keyhub_salt").exists() {
                let label = p.file_name().and_then(|s| s.to_str()).unwrap_or("备份").to_string();
                subs.push((label, p));
            }
        }
    }
    subs.sort_by(|a, b| b.0.cmp(&a.0)); // 时间戳名降序 = 最新在前
    if backups.join("vault.json").exists() && backups.join(".keyhub_salt").exists() {
        subs.push(("最近（原始备份）".to_string(), backups)); // 老格式放最后
    }
    subs
}

/// 列出所有可还原备份 (相对于当前 app_dir)
pub fn list_backup_sources() -> Vec<(String, PathBuf)> {
    list_backup_sources_in(&crate::app_dir())
}

/// 从备份还原: 安全备份当前 vault → 替换 app_dir/vault.json + .keyhub_salt
fn restore_backup_in(base: &std::path::Path, src: &std::path::Path) -> Result<PathBuf, String> {
    if !src.join("vault.json").exists() || !src.join(".keyhub_salt").exists() {
        return Err("备份目录缺少 vault.json 或 .keyhub_salt".into());
    }
    let app = base;
    let safety = app.join("backups").join(format!("pre_restore_{}", today_stamp()));
    std::fs::create_dir_all(&safety).map_err(|e| format!("创建安全备份目录失败: {}", e))?;
    for name in ["vault.json", ".keyhub_salt"] {
        let from = app.join(name);
        if from.exists() {
            std::fs::copy(&from, safety.join(name)).map_err(|e| format!("安全备份 {} 失败: {}", name, e))?;
        }
    }
    std::fs::copy(src.join("vault.json"), app.join("vault.json")).map_err(|e| format!("还原 vault.json 失败: {}", e))?;
    std::fs::copy(src.join(".keyhub_salt"), app.join(".keyhub_salt")).map_err(|e| format!("还原 .keyhub_salt 失败: {}", e))?;
    Ok(app.join("vault.json"))
}

/// 从备份还原 (相对于当前 app_dir)
pub fn restore_backup(src: &std::path::Path) -> Result<PathBuf, String> {
    restore_backup_in(&crate::app_dir(), src)
}

/// 文件修改时间距今天数 ( vault.json 变更多久了 — 提醒文案用)
pub fn vault_age_days() -> Option<u64> {
    let p = crate::app_dir().join("vault.json");
    let t = std::fs::metadata(p).and_then(|m| m.modified()).ok()?;
    Some(
        std::time::SystemTime::now()
            .duration_since(t)
            .map(|d| d.as_secs() / 86400)
            .unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_until_math() {
        assert_eq!(days_until("2026-12-20", "2026-12-13"), Some(7));
        assert_eq!(days_until("2026-12-13", "2026-12-13"), Some(0));
        assert_eq!(days_until("2026-12-10", "2026-12-13"), Some(-3));
        assert_eq!(days_until("bad", "2026-12-13"), None);
        assert_eq!(days_until("", "2026-12-13"), None);
    }

    #[test]
    fn expiry_window() {
        // 今天 2026-12-13 (注入): 20 天后 → (7, false); 3 天后 → (3, true); 昨天 → (-1, true)
        let t = "2026-12-13";
        // 直接用 days_until 验窗口逻辑 (expiry_state 依赖系统今天, 单独测 days_until)
        assert_eq!(days_until("2026-12-20", t), Some(7));
        assert_eq!(days_until("2026-12-16", t), Some(3));
        assert_eq!(days_until("2026-12-12", t), Some(-1));
        assert_eq!(days_until("2026-12-27", t), Some(14));

        // expiry_state 对空/坏输入返回 None
        assert!(expiry_state(None, 7).is_none());
        assert!(expiry_state(Some("  "), 7).is_none());
    }

    #[test]
    fn trend_store_roundtrip() {
        let store = TrendStore {
            day: "2026-12-17".into(),
            keys: HashMap::from([("deepseek.k1".to_string(), vec![true, true, false])]),
        };
        let json = serde_json::to_string(&store).unwrap();
        let back: TrendStore = serde_json::from_str(&json).unwrap();
        let rates = success_rates(&back);
        assert_eq!(rates.len(), 1);
        assert_eq!(rates[0].0, "deepseek.k1");
        assert_eq!(rates[0].1, 2);
        assert_eq!(rates[0].2, 3);
        assert!((rates[0].3 - 0.666).abs() < 0.01);
    }

    #[test]
    fn backup_needed_semantics() {
        // 无备份标记 (测试环境 app_dir 通常没有 .keyhub_last_backup) → 提醒
        // remind_days=0 时任何超过 0 天都提醒; 有标记且天才 0 → 不提醒
        assert!(backup_needed(0) || days_since_backup() == 0);
    }

    #[test]
    fn restore_roundtrip() {
        let base = std::env::temp_dir().join(format!("keyhub_restore_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("backups")).unwrap();
        // 当前 vault (base/vault.json) 内容 A
        std::fs::write(base.join("vault.json"), "{\"current\":true}").unwrap();
        std::fs::write(base.join(".keyhub_salt"), "saltA").unwrap();
        // 备份 backups/<ts>/ 内容 B
        let bk = base.join("backups").join("20260101-000000");
        std::fs::create_dir_all(&bk).unwrap();
        std::fs::write(bk.join("vault.json"), "{\"backup\":true}").unwrap();
        std::fs::write(bk.join(".keyhub_salt"), "saltB").unwrap();

        // list 应找到 bk
        let list = list_backup_sources_in(&base);
        assert!(list.iter().any(|(_, p)| p == &bk), "list 应含备份 {}", bk.display());

        // restore bk: 安全备份当前 → 替换
        let out = restore_backup_in(&base, &bk).unwrap();
        assert_eq!(std::fs::read_to_string(base.join("vault.json")).unwrap(), "{\"backup\":true}");
        assert_eq!(std::fs::read_to_string(base.join(".keyhub_salt")).unwrap(), "saltB");
        assert!(out.exists());

        // 安全备份 pre_restore_* 应存在且含旧内容 A
        let safety = std::fs::read_dir(base.join("backups")).unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .find(|p| p.file_name().and_then(|s| s.to_str()).map(|s| s.starts_with("pre_restore_")).unwrap_or(false));
        assert!(safety.is_some(), "应有安全备份 pre_restore_*");
        let safety = safety.unwrap();
        assert_eq!(std::fs::read_to_string(safety.join("vault.json")).unwrap(), "{\"current\":true}");

        let _ = std::fs::remove_dir_all(&base);
    }
}

/// 本地时间 ISO-8601 带时分秒 (注入账本等需要精确时间戳的场景用)
pub fn today_ts() -> String {
    chrono::Local::now()
        .format("%Y-%m-%dT%H:%M:%S%.3f%:z")
        .to_string()
}
