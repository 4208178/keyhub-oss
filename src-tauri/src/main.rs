// main.rs — KeyHub CLI + Web GUI (v0.1)
// CLI: keyhub <command> [args]
// GUI: keyhub gui  →  http://localhost:17891

mod agents;
mod approval;
mod audit;
mod balance;
mod cli;
mod clipboard;
mod gui;
mod injector;
mod lifecycle;
mod mcp;
mod probe;
mod provider;
mod proxy;
mod scanner;
mod settings;
mod temptoken;
mod vault;
mod updater;

use std::path::PathBuf;

fn app_dir() -> PathBuf {
    // 优先用环境变量指定的配置目录（便携模式）
    if let Ok(dir) = std::env::var("KEYHUB_CONFIG_DIR") {
        return PathBuf::from(dir);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.to_path_buf();
        }
    }
    std::env::temp_dir().join("keyhub")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // GUI mode (egui native window)
    if args.first().map(|s| s.as_str()) == Some("gui") {
        gui::run_gui().expect("GUI failed");
        return;
    }

    // MCP server mode (stdio JSON-RPC)
    if args.first().map(|s| s.as_str()) == Some("mcp") {
        mcp::run_mcp().expect("MCP server failed");
        return;
    }

    // Proxy mode (localhost reverse proxy with key injection)
    if args.first().map(|s| s.as_str()) == Some("proxy") {
        let port = args
            .get(1)
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(17892);
        proxy::run_proxy(port).expect("proxy server failed");
        return;
    }

    // CLI mode
    if !args.is_empty() {
        // scan-list / scan-dir 不需要 vault，直接跑
        if args[0] == "scan-list" {
            println!("{}", cli::cmd_scan_list());
            std::process::exit(0);
        }
        if args[0] == "scan-dir" {
            println!("{}", cli::cmd_scan_dir(&args[1..]));
            std::process::exit(0);
        }

        let mut pm = provider::ProviderManager::new();
        let master = std::env::var("KEYHUB_PASSWORD")
            .ok()
            .or_else(|| {
                std::fs::read_to_string(app_dir().join(".keyhub_password"))
                    .ok()
                    .map(|s| s.trim().to_string())
            })
            .unwrap_or_else(|| {
                eprintln!("Master Password:");
                rpassword::read_password()
                    .unwrap_or_default()
                    .trim()
                    .to_string()
            });

        let mut vault = match vault::Vault::open(&master) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("vault error: {}", e);
                std::process::exit(1);
            }
        };
        // 从 vault 同步自定义厂商到内存 (编辑/删除依赖此)
        pm.sync_from_vault(&vault);

        match cli::run_cli(&mut vault, &mut pm, &args, &master) {
            Ok(output) => {
                println!("{}", output);
                vault.lock();
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("error: {}", e);
                std::process::exit(1);
            }
        }
    } else {
        eprintln!("KeyHub - API Key Manager");
        eprintln!("  CLI:  keyhub help");
        eprintln!("  GUI:  keyhub gui");
        eprintln!("  MCP:  keyhub mcp");
        eprintln!("Set password: set KEYHUB_PASSWORD=yourpassword");
        std::process::exit(0);
    }
}
