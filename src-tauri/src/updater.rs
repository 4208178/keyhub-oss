//! updater.rs — 检查/下载/应用 GitHub Releases 最新版本（v0.7.5）
//!
//! 思路参考 Filee 的 UpdateService（GitHub Releases + 校验 + 替换 + 重启）：
//!   检查 → 拉 releases/latest（tag + assets）→ 比对版本 → 升级则下载 keyhub.exe/keyhub-gui.exe + SHA256SUMS
//!   → SHA256 校验 → 起 powershell 辅助（等旧进程退出 → 替换 portable exe → 重启 keyhub-gui）→ 退出当前进程。
//!
//! 依赖全部已在 Cargo.toml（reqwest json/rustls + tokio + sha2），无新增依赖。
//! 安全：只替换校验通过（SHA256 匹配 SHA256SUMS）的二进制；校验失败中止（不动旧版）。

use std::collections::HashMap;
use std::path::Path;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "4208178/keyhub-oss";
const API_URL: &str = "https://api.github.com/repos/4208178/keyhub-oss/releases/latest";
const UA: &str = "KeyHub-updater/0.7.6";

#[derive(Clone, Debug, Default)]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: String, // 无 v 前缀
    pub assets: HashMap<String, String>, // name -> browser_download_url
}

/// 解析 X.Y.Z（可带 v 前缀）；多于/不足三段返回 None。
pub fn parse_version(v: &str) -> Option<(u32, u32, u32)> {
    let v = v.trim().trim_start_matches('v');
    let mut it = v.split('.');
    let a = it.next()?.parse().ok()?;
    let b = it.next()?.parse().ok()?;
    let c = it.next()?.parse().ok()?;
    if it.next().is_some() {
        return None;
    }
    Some((a, b, c))
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

pub fn current_version() -> &'static str {
    CURRENT_VERSION
}

fn build_client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(UA)
        .timeout(std::time::Duration::from_secs(25))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

async fn fetch_release_async(client: &reqwest::Client) -> Option<ReleaseInfo> {
    let resp = client.get(API_URL).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json: serde_json::Value = resp.json().await.ok()?;
    let tag = json.get("tag_name")?.as_str()?.to_string();
    let mut assets = HashMap::new();
    if let Some(arr) = json.get("assets").and_then(|a| a.as_array()) {
        for a in arr {
            let name = a.get("name")?.as_str()?;
            let url = a.get("browser_download_url")?.as_str()?;
            assets.insert(name.to_string(), url.to_string());
        }
    }
    Some(ReleaseInfo {
        version: tag.trim_start_matches('v').to_string(),
        tag,
        assets,
    })
}

/// 在当前线程建 tokio runtime 后 block_on（与 probe/balance 一致）。
pub fn fetch_release() -> Option<ReleaseInfo> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    let client = build_client();
    rt.block_on(fetch_release_async(&client))
}

fn download_to(url: &str, dest: &Path) -> Option<u64> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    let client = build_client();
    rt.block_on(async move {
        let bytes = client.get(url).send().await.ok()?.bytes().await.ok()?;
        std::fs::write(dest, &bytes).ok()?;
        Some(bytes.len() as u64)
    })
}

fn sha256_file(path: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let data = std::fs::read(path).ok()?;
    let mut h = Sha256::new();
    h.update(&data);
    Some(format!("{:x}", h.finalize()))
}

/// 解析 SHA256SUMS（"<hash>  <name>" 或 "<hash> *<name>"）。
fn parse_sha256sums(text: &str) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut it = line.split_whitespace();
        let (Some(hash), Some(name)) = (it.next(), it.next()) else { continue; };
        m.insert(name.trim_start_matches('*').to_string(), hash.to_ascii_lowercase());
    }
    m
}

/// 生成替换+重启脚本（写成 .ps1 再执行，避免 -Command 引号/空格解析问题）。
fn build_ps1(tmp: &Path, dest: &Path) -> String {
    format!(
        "$tmp = '{}'; $dest = '{}';\n\
         for ($i=0; $i -lt 40; $i++) {{\n\
           if (-not (Get-Process -Name keyhub-gui,keyhub -ErrorAction SilentlyContinue)) {{ break }}\n\
           Start-Sleep -Milliseconds 500\n\
         }}\n\
         Copy-Item -LiteralPath \"$tmp\\keyhub.exe\" -Destination \"$dest\\keyhub.exe\" -Force -ErrorAction Stop\n\
         Copy-Item -LiteralPath \"$tmp\\keyhub-gui.exe\" -Destination \"$dest\\keyhub-gui.exe\" -Force -ErrorAction Stop\n\
         Start-Process -FilePath \"$dest\\keyhub-gui.exe\"",
        tmp.display(),
        dest.display()
    )
}

/// 执行升级：下载 exe + SHA256SUMS → 校验 → 起 ps1 辅助（替换+重启）→ 退出当前进程。
/// 成功会结束当前进程（交给辅助替换/重启）；任何失败返回 Err 且不退出（保留旧版可用）。
pub fn perform_upgrade(info: &ReleaseInfo, dest_dir: &Path) -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("keyhub-upgrade-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| format!("建临时目录失败: {e}"))?;

    let sums_url = info
        .assets
        .get("SHA256SUMS")
        .cloned()
        .or_else(|| info.assets.get("sha256sums").cloned())
        .ok_or("release 缺 SHA256SUMS，无法校验，请改用手动下载")?;

    let sums_path = tmp.join("SHA256SUMS");
    download_to(&sums_url, &sums_path).ok_or("下载 SHA256SUMS 失败")?;
    let sums_text = std::fs::read_to_string(&sums_path).map_err(|e| e.to_string())?;
    let sums = parse_sha256sums(&sums_text);

    for name in ["keyhub.exe", "keyhub-gui.exe"] {
        let url = info.assets.get(name).ok_or(format!("release 缺 {name}"))?;
        let dest = tmp.join(name);
        download_to(url, &dest).ok_or_else(|| format!("下载 {name} 失败"))?;
        let actual = sha256_file(&dest).ok_or("读取下载文件失败")?;
        let expected = sums
            .get(name)
            .ok_or(format!("SHA256SUMS 缺少 {name}"))?;
        if !expected.eq_ignore_ascii_case(&actual) {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(format!("{name} SHA256 校验失败（与 SHA256SUMS 不符），已中止，未改动旧版"));
        }
    }

    let ps1 = tmp.join("upgrade.ps1");
    std::fs::write(&ps1, build_ps1(&tmp, dest_dir)).map_err(|e| e.to_string())?;

    let _child = std::process::Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&ps1)
        .spawn()
        .map_err(|e| format!("启动升级辅助失败: {e}"))?;

    // 给辅助时间启动，随后退出当前进程（释放 exe 供替换/重启）
    std::thread::sleep(std::time::Duration::from_millis(1200));
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_parse_and_compare() {
        assert_eq!(parse_version("0.7.5"), Some((0, 7, 5)));
        assert_eq!(parse_version("v0.7.5"), Some((0, 7, 5)));
        assert_eq!(parse_version("0.7"), None);
        assert_eq!(parse_version("0.7.5.1"), None);
        assert!(is_newer("0.7.5", "0.7.4"));
        assert!(!is_newer("0.7.4", "0.7.5"));
        assert!(!is_newer("0.7.4", "0.7.4"));
        assert!(!is_newer("v0.7.5", "0.7.5"));
        assert!(is_newer("0.8.0", "0.7.9"));
        assert!(is_newer("1.0.0", "0.9.9"));
    }
}
