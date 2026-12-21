// settings.rs — GUI 本地设置 (v0.4.3, roadmap 第 4.3 项的"可关闭"开关)
// 明文 settings.json 放 app_dir() (与 vault.json 同目录, 便携模式随 KEYHUB_CONFIG_DIR 走)。
// 只放非敏感开关; 不加密, 坏了删掉文件即恢复默认。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[serde(default)] // 老 settings.json (只有 clipboard_autoclear) 缺字段走默认
pub struct Settings {
    /// 复制 token / 导出明文后, 30s 自动清除剪贴板 (默认开)
    pub clipboard_autoclear: bool,
    /// B2.2 代理故障转移: 同一请求最多尝试几把 key (默认 3)
    pub proxy_retry_max: u32,
    /// B2.1 代理选 key 策略: round_robin (默认) | lru
    pub proxy_lb_strategy: String,
    /// B2.3 代理流式透传 (stream:true 按 chunk 转发, 默认开; 关则一律缓冲返回)
    pub proxy_stream: bool,
    /// B3.4: 距上次加密备份超过多少天 → GUI 横幅提醒 (默认 7)
    pub backup_remind_days: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            clipboard_autoclear: true,
            proxy_retry_max: 3,
            proxy_lb_strategy: "round_robin".into(),
            proxy_stream: true,
            backup_remind_days: 7,
        }
    }
}

pub fn settings_path() -> PathBuf {
    crate::app_dir().join("settings.json")
}

/// 读取设置; 文件缺失/损坏/字段缺省都回退默认 (绝不让设置问题挡住启动)
pub fn load() -> Settings {
    let path = settings_path();
    match std::fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => Settings::default(),
    }
}

/// 保存设置; 写盘失败返回 Err (调用方提示, 不 panic)
pub fn save(s: &Settings) -> Result<(), String> {
    let path = settings_path();
    let json = serde_json::to_string_pretty(s).map_err(|e| format!("序列化设置失败: {}", e))?;
    std::fs::write(&path, json).map_err(|e| format!("写入 settings.json 失败: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_enabled() {
        let d = Settings::default();
        assert!(d.clipboard_autoclear, "默认应开启自动清除 (安全默认)");
        let json = serde_json::to_string(&d).unwrap();
        assert!(json.contains("clipboard_autoclear"));
    }

    #[test]
    fn roundtrip_via_config_dir() {
        // 不改全局 KEYHUB_CONFIG_DIR (会与其他模块的 app_dir() 测试竞争);
        // cargo test 的默认 app_dir() = exe 目录 (target/release/), 测试内读写后清理
        let path = settings_path();
        let _ = std::fs::remove_file(&path); // 清掉历史残留, 保证起点干净

        let off = Settings {
            clipboard_autoclear: false,
            ..Settings::default()
        };
        save(&off).unwrap();
        assert_eq!(load().clipboard_autoclear, false);

        let on = Settings {
            clipboard_autoclear: true,
            ..Settings::default()
        };
        save(&on).unwrap();
        assert!(load().clipboard_autoclear);

        // 文件损坏 → 回退默认 (开着), 不返回错误
        std::fs::write(&path, "{ broken json").unwrap();
        assert!(load().clipboard_autoclear, "损坏文件应回退默认");

        // 空对象 → serde 解析失败走 unwrap_or_default → 默认
        std::fs::write(&path, "{}").unwrap();
        assert!(load().clipboard_autoclear, "空对象应回退默认");

        // 老 settings.json (无 B2 字段) → serde(default) 兜底 → 代理默认值
        std::fs::write(&path, r#"{"clipboard_autoclear":false}"#).unwrap();
        let legacy = load();
        assert!(!legacy.clipboard_autoclear);
        assert_eq!(legacy.proxy_retry_max, 3, "故障转移默认 3 次");
        assert_eq!(legacy.proxy_lb_strategy, "round_robin", "默认轮转");
        assert!(legacy.proxy_stream, "默认开流式透传");

        let _ = std::fs::remove_file(&path);
    }
}
