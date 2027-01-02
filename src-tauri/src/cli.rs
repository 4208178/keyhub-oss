// cli.rs — CLI 模式
// 设计来源: apim-cli (cli/mod.rs)
// 子命令: list/add/rm/probe/copy/run/export

use std::io::{self, Write};

use crate::provider::{ProviderManager, Recipe};
use crate::vault::{Vault, VaultKey};

pub struct CliArgs {
    pub command: String,
    pub args: Vec<String>,
}

pub fn parse_args(args: &[String]) -> CliArgs {
    if args.is_empty() {
        return CliArgs {
            command: "help".into(),
            args: vec![],
        };
    }
    CliArgs {
        command: args[0].clone(),
        args: args[1..].to_vec(),
    }
}

pub fn run_cli(
    vault: &mut Vault,
    pm: &mut ProviderManager,
    args: &[String],
    master_pw: &str,
) -> Result<String, String> {
    let cli = parse_args(args);

    match cli.command.as_str() {
        "list" => cmd_list(vault),
        "add" => cmd_add(vault, &cli.args),
        "rm" => cmd_rm(vault, &cli.args),
        "sensitive" => cmd_sensitive(vault, &cli.args),
        "approvals" => cmd_approvals(),
        "approve" => cmd_approve(&cli.args),
        "reject" => cmd_reject(&cli.args),
        "agents" => cmd_agents(),
        "provider" => cmd_provider(vault, pm, &cli.args),
        "passwd" => cmd_passwd(vault, &cli.args, master_pw),
        "probe" => cmd_probe(vault, pm, &cli.args),
        "balance" => cmd_balance(vault, pm, &cli.args),
        "usage" => cmd_usage(),
        "agent-usage" => cmd_agent_usage(),
        "inject" => cmd_inject(vault, &cli.args),
        "audit" => cmd_audit(&cli.args),
        "backup" => cmd_backup(&cli.args),
        "restore" => cmd_restore(&cli.args, master_pw),
        "expire" => cmd_expire(vault, &cli.args),
        "trends" => Ok(cmd_trends()),
        "copy" => cmd_copy(vault, &cli.args),
        "export" => cmd_export(vault, &cli.args),
        "scan" => cmd_scan(vault),
        "scan-list" => Ok(cmd_scan_list()),
        "scan-dir" => Ok(cmd_scan_dir(&cli.args)),
        "help" | "-h" | "--help" => Ok(help_text()),
        _ => Err(format!(
            "未知命令: {}\n使用 keyhub help 查看帮助",
            cli.command
        )),
    }
}

fn help_text() -> String {
    r#"KeyHub CLI — API Key 管理器

命令:
  list                          列出所有密钥 (掩码显示)
  add <provider> <alias>       添加密钥 (交互式输入 token)
  rm <provider> <alias>        删除密钥
  sensitive <provider> <alias> <on|off>  标记/取消敏感 key (MCP 获取需审批, B1.3)
  approvals                    列出待审批的敏感 key 请求 (B1.3)
  approve <request_id>         批准审批请求 (B1.3)
  reject <request_id>          拒绝审批请求 (B1.3)
  agents                       查看 agent scope 白名单 (agents.json, 未配置则给模板, B1.1)
  provider list                列出全部厂商 (内置 + 自定义)
  provider add <id> <name> <base_url> [auth_kind]  添加自定义厂商 (B1.2 代理可用)
  provider edit <old_id> <name> <base_url> [auth_kind]  修改自定义厂商配置 (id 不变)
  provider rename <old_id> <new_id>                   重命名自定义厂商 (key 跟随迁移)
  provider rm <id> [--keep-keys]                      删除自定义厂商 (默认一并删除其 key)
  passwd <new_password>                               修改主密码 (用当前 KEYHUB_PASSWORD 校验旧密码)
  probe <provider>             探活指定厂商的所有 key
  balance <provider> [alias]   查询余额 (DeepSeek/Moonshot 等有余额 API 的厂商)
  usage                       查看代理今日用量 (每 key 请求数/字节, B2.4)
  agent-usage                 每 actor (agent) 用量报表: 调用/成败次数 + 取材 key + 最近活动 (B1.4)
  audit [--actor A] [--action X] [--key K] [--limit N]  查询审计日志 (B3.1)
  backup [目录]              加密 vault 备份 (vault.json+盐, 默认 backups/, 每次一文件夹) (B3.4)
  restore [目录]             从备份还原 (先安全备份当前→替换, 默认最新) (B3.5)
  expire <provider> <alias> <YYYY-MM-DD|->  设置/清除 key 到期日 (B3.2)
  trends                      探活成功率趋势 (今日) (B3.3)
  inject <provider> [alias] [--yes] [--force]  把 vault key 写入用户环境变量供 Codex/Claude/Hermes 用 (默认 dry-run; 已有值拒绝覆盖, --force 强写) (客户端注入)
  inject --list               查看注入账本; inject --revert <provider> [alias] [--yes] 删除注入的变量
  copy <provider> <alias>      复制密钥到剪贴板
  scan                         扫描本机散落的 key (.env/Claude/Codex/环境变量) 并导入
  export --format json         导出为 JSON
  export --format csv          导出为 CSV
  help                         显示本帮助

其他模式:
  keyhub gui                 打开 egui 原生窗口 GUI
  keyhub mcp                 启动 MCP server (stdio JSON-RPC, 供 AI agent 接入)
  keyhub proxy [port]        启动 localhost 代理 (默认 17892), agent 不见明文
"#
    .into()
}

fn cmd_list(vault: &Vault) -> Result<String, String> {
    let keys = vault.list_keys();
    if keys.is_empty() {
        return Ok("还没有任何密钥. 使用 keyhub add 添加.".into());
    }

    let mut out = String::from("\n");
    out.push_str(&format!(
        "{:<16} {:<20} {:<10} {:>8} {:>8}\n",
        "Provider", "Alias", "Group", "Masked", "Note"
    ));
    out.push_str(&"-".repeat(70));
    out.push('\n');

    for k in keys {
        let masked = Vault::masked_token(&k);
        let group = k.group.as_deref().unwrap_or("—");
        let note = k.note.as_deref().unwrap_or("");
        out.push_str(&format!(
            "{:<16} {:<20} {:<10} {:>8} {}\n",
            k.provider, k.alias, group, masked, note
        ));
    }
    out.push('\n');
    Ok(out)
}

fn cmd_add(vault: &mut Vault, args: &[String]) -> Result<String, String> {
    if args.len() < 2 {
        return Err("用法: keyhub add <provider> <alias> [--token <值>|位置参数]".into());
    }
    let provider = &args[0];
    let alias = &args[1];

    // token 来源: --token <值> / --token=<值> / 位置参数; 都没有则交互式输入
    // (旧 bug: "--token xxx" 会被当成位置参数, 把字面量 "--token" 存成 token)
    let mut token_arg: Option<String> = None;
    let mut i = 2;
    while i < args.len() {
        let a = &args[i];
        if a == "--token" {
            match args.get(i + 1) {
                Some(v) => {
                    token_arg = Some(v.clone());
                    i += 2;
                }
                None => return Err("--token 需要一个值".into()),
            }
        } else if let Some(v) = a.strip_prefix("--token=") {
            token_arg = Some(v.to_string());
            i += 1;
        } else if token_arg.is_none() {
            token_arg = Some(a.clone());
            i += 1;
        } else {
            return Err(format!("未知参数: {} (支持 --token <值>)", a));
        }
    }
    let token = match token_arg {
        Some(t) => t,
        None => {
            print!("输入 API Key (输入后回车, 不会显示): ");
            io::stdout().flush().ok();
            rpassword::read_password()
                .map_err(|e| format!("读取密码失败: {}", e))?
                .trim()
                .to_string()
        }
    };

    if token.is_empty() {
        return Err("token 不能为空".into());
    }

    let key = VaultKey {
        provider: provider.clone(),
        alias: alias.clone(),
        token,
        group: None,
        note: None,
        created_at: chrono_like_now(),
        sensitive: false,
        expires_at: None,
    };

    vault.add_key(key)?;
    vault.save()?;
    Ok(format!("已添加: {}.{}", provider, alias))
}

fn cmd_rm(vault: &mut Vault, args: &[String]) -> Result<String, String> {
    if args.len() < 2 {
        return Err("用法: keyhub rm <provider> <alias>".into());
    }
    let provider = &args[0];
    let alias = &args[1];

    vault.delete_key(provider, alias)?;
    vault.save()?;
    Ok(format!("已删除: {}.{}", provider, alias))
}

/// B1.3: 标记/取消敏感 key (GUI 勾选等价, 供无头场景用)
fn cmd_sensitive(vault: &mut Vault, args: &[String]) -> Result<String, String> {
    if args.len() < 3 {
        return Err("用法: keyhub sensitive <provider> <alias> <on|off>".into());
    }
    let on = match args[2].to_lowercase().as_str() {
        "on" | "true" | "1" => true,
        "off" | "false" | "0" => false,
        _ => return Err("第三参数应为 on 或 off".into()),
    };
    vault.set_sensitive(&args[0], &args[1], on)?;
    vault.save()?;
    Ok(format!(
        "{}.{} 敏感标记: {}",
        args[0],
        args[1],
        if on {
            "开 (MCP 获取需审批)"
        } else {
            "关"
        }
    ))
}

/// B1.3: 列出待审批请求 (GUI 审批弹窗的无头等价入口)
fn cmd_approvals() -> Result<String, String> {
    let pending = crate::approval::list_pending();
    if pending.is_empty() {
        return Ok("没有待审批请求".into());
    }
    let mut out = String::from("待审批请求 (approve/reject <request_id> 处理):\n");
    for r in pending {
        out.push_str(&format!(
            "  {}  {}.{}  agent={}  {}\n",
            r.request_id, r.provider, r.alias, r.agent_id, r.requested_at
        ));
    }
    Ok(out)
}

/// B1.3: 批准 (actor=cli, 与 gui 审批区分)
fn cmd_approve(args: &[String]) -> Result<String, String> {
    let id = args
        .first()
        .ok_or("用法: keyhub approve <request_id>".to_string())?;
    match crate::approval::approve(id) {
        Ok(r) => {
            crate::audit::record(
                "cli",
                "approve",
                Some(&format!("{}.{}", r.provider, r.alias)),
                "ok",
                Some(&r.request_id),
            );
            Ok(format!(
                "已批准: {}.{} (request_id={})",
                r.provider, r.alias, r.request_id
            ))
        }
        Err(e) => Err(e),
    }
}

/// B1.3: 拒绝 (actor=cli)
fn cmd_reject(args: &[String]) -> Result<String, String> {
    let id = args
        .first()
        .ok_or("用法: keyhub reject <request_id>".to_string())?;
    match crate::approval::reject(id) {
        Ok(r) => {
            crate::audit::record(
                "cli",
                "reject",
                Some(&format!("{}.{}", r.provider, r.alias)),
                "ok",
                Some(&r.request_id),
            );
            Ok(format!(
                "已拒绝: {}.{} (request_id={})",
                r.provider, r.alias, r.request_id
            ))
        }
        Err(e) => Err(e),
    }
}

/// B1.1: 查看 agent scope 配置 (agents.json); 未配置时给可直接复制的模板
fn cmd_agents() -> Result<String, String> {
    let path = crate::app_dir().join("agents.json");
    let cfg = crate::agents::load();
    if cfg.agents.is_empty() {
        return Ok(format!(
            "agents.json 未配置 (fail-closed: 任何 agent 的 get/run/mint 都会被拒绝)\n请在 {} 写入:\n{}",
            path.display(),
            crate::agents::template()
        ));
    }
    let mut out = format!("agent scope 白名单 ({}):\n", path.display());
    let mut ids: Vec<&String> = cfg.agents.keys().collect();
    ids.sort();
    for id in ids {
        let allow: Vec<String> = cfg.agents[id]
            .allow
            .iter()
            .map(|p| format!("{}.{}", p[0], p[1]))
            .collect();
        out.push_str(&format!("  {} → {}\n", id, allow.join(", ")));
    }
    out.push('\n');
    out.push_str(&crate::agents::template());
    Ok(out)
}

/// 自定义厂商无头管理: provider list / provider add <id> <name> <base_url> [auth]
fn cmd_provider(
    vault: &mut Vault,
    pm: &mut ProviderManager,
    args: &[String],
) -> Result<String, String> {
    match args.first().map(|s| s.as_str()) {
        Some("list") => {
            let mut out = String::new();
            for r in pm.list() {
                let builtin = crate::provider::BUILTIN_IDS.contains(&r.id.as_str());
                out.push_str(&format!(
                    "{} {} — {} (auth: {}){}\n",
                    if builtin { "内置" } else { "自定义" },
                    r.id,
                    r.name,
                    r.auth_kind,
                    if builtin {
                        String::new()
                    } else {
                        format!(" {}", r.base_url)
                    }
                ));
            }
            Ok(out)
        }
        Some("edit") => {
            // provider edit <old_id> <name> <base_url> [auth_kind]  (改配置, id 不变)
            if args.len() < 4 {
                return Err("用法: keyhub provider edit <old_id> <name> <base_url> [auth_kind]"
                    .into());
            }
            let old_id = args[1].clone();
            let recipe = Recipe {
                id: old_id.clone(),
                name: args[2].clone(),
                base_url: args[3].clone(),
                homepage: None,
                auth_kind: args.get(4).cloned().unwrap_or_else(|| "bearer".into()),
                health_method: "GET".into(),
                health_url: "{base_url}/v1/models".into(),
                balance_api: None,
            };
            vault
                .update_provider(&old_id, recipe.to_config())
                .map_err(|e| format!("vault 更新厂商失败: {}", e))?;
            pm.update_user(&old_id, recipe)
                .map_err(|e| format!("内存更新厂商失败: {}", e))?;
            vault.save()?;
            Ok(format!("已更新厂商: {} ({})", old_id, args[2]))
        }
        Some("rename") => {
            // provider rename <old_id> <new_id>  (改 id, 自动重映射该厂商下所有 key)
            if args.len() < 3 {
                return Err("用法: keyhub provider rename <old_id> <new_id>".into());
            }
            let old_id = args[1].clone();
            let new_id = args[2].clone();
            let cur = vault
                .list_providers()
                .into_iter()
                .find(|p| p.id == old_id)
                .ok_or_else(|| format!("厂商不存在: {}", old_id))?;
            let mut renamed = cur.clone();
            renamed.id = new_id.clone();
            vault
                .update_provider(&old_id, renamed)
                .map_err(|e| format!("vault 重命名失败: {}", e))?;
            let mut recipe = pm
                .get(&old_id)
                .cloned()
                .ok_or_else(|| format!("内存厂商不存在: {}", old_id))?;
            recipe.id = new_id.clone();
            pm.update_user(&old_id, recipe)
                .map_err(|e| format!("内存重命名失败: {}", e))?;
            vault.save()?;
            Ok(format!("已重命名厂商: {} → {} (key 已跟随迁移)", old_id, new_id))
        }
        Some("rm") => {
            // provider rm <id> [--keep-keys]  (删除自定义厂商; 默认一并删除其 key)
            if args.is_empty() {
                return Err("用法: keyhub provider rm <id> [--keep-keys]".into());
            }
            let id = args[1].clone();
            let keep_keys = args.iter().skip(2).any(|a| a == "--keep-keys");
            let n = vault
                .remove_provider(&id, !keep_keys)
                .map_err(|e| format!("vault 删除厂商失败: {}", e))?;
            pm.remove_user(&id);
            vault.save()?;
            Ok(format!("已删除厂商: {} (并删 {} 条 key)", id, n))
        }
        Some("add") => {
            if args.len() < 4 {
                return Err("用法: keyhub provider add <id> <name> <base_url> [auth_kind]".into());
            }
            let recipe = Recipe {
                id: args[1].clone(),
                name: args[2].clone(),
                base_url: args[3].clone(),
                homepage: None,
                auth_kind: args.get(4).cloned().unwrap_or_else(|| "bearer".into()),
                health_method: "GET".into(),
                health_url: "{base_url}/".into(),
                balance_api: None,
            };
            pm.add_user(recipe.clone())?;
            vault.add_provider(recipe.to_config())?;
            vault.save()?;
            Ok(format!("已添加自定义厂商: {} ({})", recipe.id, recipe.name))
        }
        _ => Err(
            "用法: keyhub provider list | keyhub provider add <id> <name> <base_url> [auth_kind]"
                .into(),
        ),
    }
}

fn cmd_passwd(vault: &mut Vault, args: &[String], old_pw: &str) -> Result<String, String> {
    // keyhub passwd <new_password>  (用当前进程的旧密码验证 + 写盘重加密)
    if args.is_empty() {
        return Err("用法: keyhub passwd <new_password>".into());
    }
    let new_pw = args[0].clone();
    vault
        .change_password(old_pw, &new_pw)
        .map_err(|e| format!("修改密码失败: {}", e))?;
    // change_password 已写盘并更新内存 crypto, 无需再 save
    Ok("密码已修改".into())
}

fn cmd_probe(vault: &Vault, pm: &ProviderManager, args: &[String]) -> Result<String, String> {
    if args.is_empty() {
        return Err("用法: keyhub probe <provider>".into());
    }
    let provider = &args[0];

    let recipe = pm
        .get(provider)
        .ok_or_else(|| format!("厂商不存在: {}", provider))?;

    let keys: Vec<VaultKey> = vault
        .list_keys()
        .into_iter()
        .filter(|k| k.provider == *provider)
        .collect();

    if keys.is_empty() {
        return Ok(format!("厂商 {} 没有密钥", provider));
    }

    let rt = tokio::runtime::Runtime::new().map_err(|e| format!("创建 runtime 失败: {}", e))?;

    let results = rt.block_on(crate::probe::probe_all(recipe, &keys));

    let mut out = String::new();
    for r in results {
        crate::lifecycle::record_probe(&r.key_id, r.health == "live");
        let status = match r.health.as_str() {
            "live" => format!("✅ {}ms", r.latency_ms),
            "down" => format!("❌ {}", r.error.as_deref().unwrap_or("unknown")),
            _ => "⚪ unknown".into(),
        };
        out.push_str(&format!("  {} → {}\n", r.key_id, status));
    }
    Ok(out)
}

/// B3.1: 查询审计日志 (logs/audit.log JSON Lines), 按 actor/action/key 子串过滤
fn cmd_audit(args: &[String]) -> Result<String, String> {
    // 解析: --actor/--action/--key <子串> --limit <N> (默认 100)
    let flag = |name: &str| -> Option<String> {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1).cloned())
    };
    let actor = flag("--actor");
    let action = flag("--action");
    let key = flag("--key");
    let limit: usize = flag("--limit").and_then(|s| s.parse().ok()).unwrap_or(100);

    let events = crate::audit::query(actor.as_deref(), action.as_deref(), key.as_deref(), limit);
    if events.is_empty() {
        return Ok("没有匹配的审计记录。".into());
    }
    let mut out = format!("审计记录 ({} 条, 最新在最后):\n", events.len());
    out.push_str(&format!(
        "{:<26} {:<8} {:<20} {:<8} {}\n",
        "时间", "Actor", "Action", "Key", "Result"
    ));
    out.push_str(&"-".repeat(80));
    out.push('\n');
    for e in &events {
        out.push_str(&crate::audit::format_event(e));
        out.push('\n');
    }
    Ok(out)
}

/// B3.4: 加密 vault 备份到指定目录 (vault.json + .keyhub_salt 一起拷)
fn cmd_backup(args: &[String]) -> Result<String, String> {
    let dest = args.first().cloned().unwrap_or_else(|| {
        crate::app_dir()
            .join("backups")
            .to_string_lossy()
            .to_string()
    });
    let (path, n) = crate::lifecycle::run_backup(&dest)?;
    Ok(format!("已备份 {} 个文件 → {}", n, path.display()))
}

/// 从备份还原: 安全备份当前 → 替换 vault.json+.keyhub_salt → 验证解锁
fn cmd_restore(args: &[String], master_pw: &str) -> Result<String, String> {
    let src: Option<std::path::PathBuf> = if let Some(d) = args.first() {
        Some(std::path::PathBuf::from(d))
    } else {
        crate::lifecycle::list_backup_sources().into_iter().next().map(|(_, p)| p)
    };
    let src = match src {
        Some(s) => s,
        None => return Err("未找到备份（用法: keyhub restore <备份目录>；backups/ 也为空）".into()),
    };
    let out = crate::lifecycle::restore_backup(&src)?;
    match Vault::open(master_pw) {
        Ok(_) => Ok(format!("已从备份还原: {} (验证: 当前主密码可解锁)", out.display())),
        Err(_) => Ok(format!(
            "已还原文件 → {}，但当前主密码无法解锁 (备份可能用其他主密码)；安全备份在 backups/pre_restore_*",
            out.display()
        )),
    }
}

/// B3.2: 设置/清除 key 到期日: expire <provider> <alias> <YYYY-MM-DD|-> (清空)
fn cmd_expire(vault: &mut Vault, args: &[String]) -> Result<String, String> {
    if args.len() < 3 {
        return Err("用法: keyhub expire <provider> <alias> <YYYY-MM-DD|->".into());
    }
    let provider = &args[0];
    let alias = &args[1];
    let date = args[2].as_str();
    let value = if date == "-" || date.is_empty() {
        None
    } else {
        // 校验日期格式 (能算出距今天数 = 合法)
        crate::lifecycle::days_until(date, &crate::lifecycle::today_str())
            .ok_or_else(|| format!("日期格式错误 (应为 YYYY-MM-DD): {}", date))?;
        Some(date.to_string())
    };
    vault.set_expires_at(provider, alias, value.clone())?;
    vault.save()?;
    match &value {
        Some(d) => Ok(format!("{}.{} 到期日已设为 {}", provider, alias, d)),
        None => Ok(format!("{}.{} 到期日已清除", provider, alias)),
    }
}

/// B3.3: 探活趋势 (每把 key 最近 N 次成功率)
fn cmd_trends() -> String {
    let store = crate::lifecycle::load_trends();
    let rows = crate::lifecycle::success_rates(&store);
    if rows.is_empty() {
        return "今日暂无探活记录。".into();
    }
    let mut out = format!("探活趋势 ({}):\n", store.day);
    out.push_str(&format!(
        "{:<28} {:>6} {:>8} {:>8}\n",
        "Key", "成功", "总数", "成功率"
    ));
    out.push_str(&"-".repeat(56));
    out.push('\n');
    for (k, ok, total, rate) in rows {
        out.push_str(&format!(
            "{:<28} {:>6} {:>8} {:>7.0}%\n",
            k,
            ok,
            total,
            rate * 100.0
        ));
    }
    out
}

fn cmd_usage() -> Result<String, String> {
    let store = crate::proxy::load_usage();
    if store.keys.is_empty() {
        return Ok(format!(
            "今日 ({}) 暂无代理调用记录。启动 keyhub proxy 后, agent 的每次请求都会按 key 计量。",
            store.day
        ));
    }
    let mut rows: Vec<(&String, &crate::proxy::KeyUsage)> = store.keys.iter().collect();
    rows.sort_by(|a, b| b.1.requests.cmp(&a.1.requests));
    let mut out = format!("代理今日用量 ({}):\n", store.day);
    out.push_str(&format!("{:<28} {:>8} {:>12}\n", "Key", "请求数", "字节"));
    out.push_str(&"-".repeat(52));
    out.push('\n');
    for (k, u) in rows {
        out.push_str(&format!("{:<28} {:>8} {:>12}\n", k, u.requests, u.bytes));
    }
    Ok(out)
}

/// 查询余额: balance <provider> [alias]
/// 只有配置了余额 API 的厂商可用 (DeepSeek/SiliconFlow/Moonshot);
/// 无余额 API 的厂商 (OpenAI/Anthropic/NIM 等) 直接报错, 不发请求
fn cmd_balance(vault: &Vault, pm: &ProviderManager, args: &[String]) -> Result<String, String> {
    if args.is_empty() {
        return Err("用法: keyhub balance <provider> [alias]".into());
    }
    let provider = &args[0];

    let recipe = pm
        .get(provider)
        .ok_or_else(|| format!("厂商不存在: {}", provider))?;

    if recipe.balance_url().is_none() {
        return Err(format!(
            "厂商 {} ({}) 没有余额查询 API (OpenAI 等订阅制厂商请到控制台查看用量)",
            recipe.name, provider
        ));
    }

    let mut keys: Vec<VaultKey> = vault
        .list_keys()
        .into_iter()
        .filter(|k| k.provider == *provider)
        .collect();
    if let Some(alias) = args.get(1) {
        keys.retain(|k| &k.alias == alias);
        if keys.is_empty() {
            return Err(format!("密钥不存在: {}.{}", provider, alias));
        }
    }
    if keys.is_empty() {
        return Ok(format!("厂商 {} 没有密钥", provider));
    }

    let rt = tokio::runtime::Runtime::new().map_err(|e| format!("创建 runtime 失败: {}", e))?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| format!("创建 HTTP client 失败: {}", e))?;

    let mut out = String::new();
    for key in &keys {
        let info = rt.block_on(crate::balance::query_balance(&client, recipe, key));
        let line = if info.ok {
            format!("  {}.{} → ✅ {}\n", key.provider, key.alias, info.display)
        } else {
            format!(
                "  {}.{} → ❌ {}\n",
                key.provider,
                key.alias,
                info.error.unwrap_or_else(|| "查询失败".into())
            )
        };
        out.push_str(&line);
    }
    Ok(out)
}

fn cmd_copy(vault: &Vault, args: &[String]) -> Result<String, String> {
    if args.len() < 2 {
        return Err("用法: keyhub copy <provider> <alias>".into());
    }
    let provider = &args[0];
    let alias = &args[1];

    let key = vault
        .find_key(provider, alias)
        .ok_or_else(|| format!("密钥不存在: {}.{}", provider, alias))?;

    #[cfg(windows)]
    {
        use std::os::raw::c_void;
        type Hwnd = *mut c_void;
        type Handle = *mut c_void;
        type Bool = i32;

        const CF_UNICODETEXT: u32 = 13;
        const GMEM_MOVEABLE: u32 = 0x0002;

        #[link(name = "kernel32")]
        extern "system" {
            fn GlobalAlloc(d: u32, s: usize) -> Handle;
            fn GlobalLock(h: Handle) -> *mut c_void;
            fn GlobalUnlock(h: Handle) -> Bool;
            fn Sleep(ms: u32);
        }
        #[link(name = "user32")]
        extern "system" {
            fn OpenClipboard(h: Hwnd) -> Bool;
            fn CloseClipboard() -> Bool;
            fn EmptyClipboard() -> Bool;
            fn SetClipboardData(f: u32, m: Handle) -> Handle;
        }

        fn write_clipboard(text: &str) -> bool {
            unsafe {
                for _ in 0..10 {
                    if OpenClipboard(std::ptr::null_mut()) != 0 {
                        break;
                    }
                    Sleep(30);
                }
                if EmptyClipboard() == 0 {
                    return false;
                }
                let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
                let mem = GlobalAlloc(GMEM_MOVEABLE, utf16.len() * 2);
                if mem.is_null() {
                    return false;
                }
                let ptr = GlobalLock(mem) as *mut u16;
                std::ptr::copy_nonoverlapping(utf16.as_ptr(), ptr, utf16.len());
                GlobalUnlock(mem);
                if SetClipboardData(CF_UNICODETEXT, mem).is_null() {
                    return false;
                }
                CloseClipboard();
                true
            }
        }

        if write_clipboard(&key.token) {
            Ok(format!("已复制: {}.{}", provider, alias))
        } else {
            Err("写入剪贴板失败".into())
        }
    }

    #[cfg(not(windows))]
    {
        let _ = vault;
        Err("仅支持 Windows".into())
    }
}

/// 指定目录递归扫描 (不需要 vault、不入库)
pub fn cmd_scan_dir(args: &[String]) -> String {
    if args.is_empty() {
        return "用法: keyhub scan-dir <目录路径>\n例如: keyhub scan-dir \"C:/Users/xxx/.config\"".into();
    }
    let path = &args[0];
    println!("正在扫描目录: {} (递归 3 层, 识别 .env* 和 *.json)...\n", path);
    match crate::scanner::scan_dir(path) {
        Ok(found) => {
            if found.is_empty() {
                return "未发现任何 API key.".into();
            }
            println!("发现 {} 个候选:\n", found.len());
            println!(
                "{:<14} {:<24} {:<10} {}",
                "Provider", "Alias", "置信度", "来源"
            );
            println!("{}", "-".repeat(80));
            for f in &found {
                let preview = if f.token.len() > 8 {
                    format!("{}***{}", &f.token[..4], &f.token[f.token.len()-4..])
                } else {
                    "***".into()
                };
                println!(
                    "{:<14} {:<24} {:<10} {}  ({})",
                    f.provider, f.alias, f.confidence, f.source, preview
                );
            }
            format!("\n共 {} 个候选项（上面已显示掩码预览，未入库）", found.len())
        }
        Err(e) => format!("扫描失败: {}", e),
    }
}

/// 仅扫描并打印结果，不需要 vault、不入库
pub fn cmd_scan_list() -> String {
    println!("正在扫描本机散落的 API key (.env / Claude / Codex / 环境变量)...\n");
    let found = crate::scanner::scan_all();
    if found.is_empty() {
        return "未发现任何 API key.".into();
    }
    println!("发现 {} 个候选:\n", found.len());
    println!(
        "{:<14} {:<24} {:<10} {}",
        "Provider", "Alias", "置信度", "来源"
    );
    println!("{}", "-".repeat(80));
    for f in &found {
        let preview = if f.token.len() > 8 {
            format!("{}***{}", &f.token[..4], &f.token[f.token.len()-4..])
        } else {
            "***".into()
        };
        println!(
            "{:<14} {:<24} {:<10} {}  ({})",
            f.provider, f.alias, f.confidence, f.source, preview
        );
    }
    format!("\n共 {} 个候选项（上面已显示掩码预览，未入库）", found.len())
}

fn cmd_scan(vault: &mut Vault) -> Result<String, String> {
    println!("正在扫描本机散落的 API key (.env / Claude / Codex / 环境变量)...\n");
    let found = crate::scanner::scan_all();
    if found.is_empty() {
        return Ok("未发现任何 API key.".into());
    }
    println!("发现 {} 个候选:\n", found.len());
    println!(
        "{:<14} {:<24} {:<10} {}",
        "Provider", "Alias", "置信度", "来源"
    );
    println!("{}", "-".repeat(80));
    for f in &found {
        println!(
            "{:<14} {:<24} {:<10} {}",
            f.provider, f.alias, f.confidence, f.source
        );
    }

    // 检查哪些是新的
    let new_keys = crate::scanner::to_vault_keys(&found, &vault.list_keys());
    if new_keys.is_empty() {
        println!("\n所有找到的 key 都已在 vault 中.");
        return Ok(String::new());
    }

    println!(
        "\n可以导入 {} 个新 key (已有 vault 中的自动跳过).",
        new_keys.len()
    );
    print!("确认导入? [y/N] ");
    io::stdout().flush().ok();
    let mut input = String::new();
    io::stdin().read_line(&mut input).ok();
    if !input.trim().eq_ignore_ascii_case("y") {
        return Ok("已取消.".into());
    }

    let mut imported = 0;
    for k in new_keys {
        match vault.add_key(k.clone()) {
            Ok(()) => {
                imported += 1;
                crate::audit::record(
                    "cli",
                    "import",
                    Some(&format!("{}.{}", k.provider, k.alias)),
                    "ok",
                    None,
                );
            }
            Err(e) => eprintln!("跳过 {}: {}", k.alias, e),
        }
    }
    vault.save()?;
    Ok(format!("已导入 {} 个 key.", imported))
}

fn cmd_export(vault: &Vault, args: &[String]) -> Result<String, String> {
    let default_fmt = "json".to_string();
    let format = args
        .iter()
        .position(|a| a == "--format")
        .and_then(|i| args.get(i + 1))
        .unwrap_or(&default_fmt);

    let keys = vault.list_keys();
    let key_count = keys.len();

    let result = match format.as_str() {
        "json" => {
            let output =
                serde_json::to_string_pretty(&keys).map_err(|e| format!("序列化失败: {}", e))?;
            Ok(output)
        }
        "csv" => {
            let mut out = String::from("provider,alias,group,note,token\n");
            for k in keys {
                let group = k.group.as_deref().unwrap_or("");
                let note = k.note.as_deref().unwrap_or("");
                out.push_str(&format!(
                    "{},{},{},{},{}\n",
                    k.provider, k.alias, group, note, k.token
                ));
            }
            Ok(out)
        }
        _ => Err(format!("不支持的格式: {}", format)),
    };
    match &result {
        Ok(_) => crate::audit::record(
            "cli",
            "export",
            None,
            "ok",
            Some(&format!("{} 把 key, 格式 {}", key_count, format)),
        ),
        Err(e) => crate::audit::record("cli", "export", None, "fail", Some(e)),
    }
    result
}

pub fn chrono_like_now() -> String {
    // 简化版时间戳
    use std::time::{SystemTime, UNIX_EPOCH};
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}", dur.as_secs())
}

/// B1.4: 每 actor (agent) 用量报表 — 聚合审计日志
/// actor = MCP 调用方的 clientInfo.name (B1.1 agent 身份), 也可能是 cli/gui/proxy 等组件
pub fn cmd_agent_usage() -> Result<String, String> {
    let events = crate::audit::query(None, None, None, 100_000);
    let rows = crate::audit::aggregate_by_agent(&events);
    if rows.is_empty() {
        return Ok(
            "审计日志为空, 暂无用量可分。通过 MCP 取 key (keyhub_get/run) 或代理转发都会留账。"
                .to_string(),
        );
    }
    let mut out = String::from("每 actor 用量报表 (按调用次数降序):\n");
    out.push_str(&format!(
        "{:<24} {:>6} {:>6} {:>6}  {:<28} {}\n",
        "Actor", "调用", "成功", "失败", "取材最多的 key (次数)", "最近活动"
    ));
    out.push_str(&"-".repeat(96));
    out.push('\n');
    for r in &rows {
        let top = r
            .keys
            .first()
            .map(|(k, n)| format!("{} ({})", k, n))
            .unwrap_or_else(|| "-".into());
        out.push_str(&format!(
            "{:<24} {:>6} {:>6} {:>6}  {:<28} {}\n",
            r.agent, r.calls, r.ok, r.fail, top, r.last_ts
        ));
    }
    out.push_str(&"-".repeat(96));
    out.push('\n');
    out.push_str(&format!(
        "共 {} 个 actor; 另有每把 key 的今日代理用量 (请求/字节) 见 `keyhub usage`。\n",
        rows.len()
    ));
    Ok(out)
}

/// v0.7.0 客户端注入: vault key → Windows 用户环境变量 (setx)
/// 语法:
///   inject <provider> [alias] [--yes] [--force]  注入 (默认 dry-run; --yes 才写; --force 覆盖已有值)
///   inject --list                                查看注入账本
///   inject --revert <provider> [alias] [--yes]   删除注入的变量 (默认 dry-run)
/// 红线: 输出/审计/账本都不含 token 明文
fn cmd_inject(vault: &Vault, args: &[String]) -> Result<String, String> {
    let flags: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let positional: Vec<&str> = flags
        .iter()
        .copied()
        .filter(|a| !a.starts_with('-'))
        .collect();
    let has = |f: &str| flags.iter().any(|a| *a == f);

    // --list: 注入账本
    if has("--list") {
        return Ok(crate::injector::describe_journal(
            &crate::injector::InjectJournal::load(),
        ));
    }

    // --revert <provider> [alias]
    if has("--revert") {
        let provider = positional
            .first()
            .ok_or("用法: inject --revert <provider> [alias] [--yes]")?;
        let alias = positional.get(1).copied();
        let mut journal = crate::injector::InjectJournal::load();
        // 取自有副本 (后面要改 journal, 不能持 &Record 借用)
        let targets: Vec<crate::injector::InjectRecord> = journal
            .find_by_provider(provider)
            .into_iter()
            .filter(|r| alias.map(|a| r.alias == a).unwrap_or(true))
            .cloned()
            .collect();
        if targets.is_empty() {
            return Err(format!(
                "账本中没有 provider={} 的注入记录 ({} 把 alias)",
                provider,
                alias.unwrap_or("任意")
            ));
        }
        // dry-run 计划 (逐条)
        if !has("--yes") {
            let mut out = String::new();
            for r in &targets {
                let current = crate::injector::read_user_env(&r.var_name);
                let plan = crate::injector::RevertPlan {
                    var_name: r.var_name.clone(),
                    source: format!("vault: {}.{}", r.provider, r.alias),
                    current: current.as_deref().map(crate::injector::mask_value),
                };
                out.push_str(&plan.describe());
                out.push('\n');
            }
            out.push_str("确认删除? 加 --yes 执行");
            return Ok(out);
        }
        // 执行删除 (reg delete 精确删我们注入的变量)
        let mut out = String::new();
        for r in &targets {
            let status = std::process::Command::new("reg")
                .args(["delete", "HKCU\\Environment", "/v", &r.var_name, "/f"])
                .output();
            match status {
                Ok(o) if o.status.success() => {
                    journal.remove_var(&r.var_name);
                    crate::audit::record(
                        "cli",
                        "inject-revert",
                        Some(&format!("{}.{}", r.provider, r.alias)),
                        "ok",
                        Some(&r.var_name),
                    );
                    out.push_str(&format!("✅ 已删除 {}\n", r.var_name));
                }
                Ok(o) => {
                    let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                    out.push_str(&format!("❌ 删除 {} 失败: {}\n", r.var_name, err));
                }
                Err(e) => return Err(format!("执行 reg 失败: {}", e)),
            }
        }
        journal.save()?;
        out.push_str("提示: 已开的程序/终端要重启才反映删除; 新开的自动生效。");
        return Ok(out);
    }

    // 注入: inject <provider> [alias]
    let provider = positional
        .first()
        .ok_or("用法: inject <provider> [alias] [--yes] [--force]")?;
    let keys: Vec<crate::vault::VaultKey> = vault
        .list_keys()
        .into_iter()
        .filter(|k| k.provider == *provider)
        .collect();
    if keys.is_empty() {
        return Err(format!("vault 中没有 provider={} 的 key", provider));
    }
    let key = if let Some(a) = positional.get(1) {
        keys.iter()
            .find(|k| &&k.alias == a)
            .ok_or_else(|| format!("vault 中没有 {}.{}", provider, a))?
    } else if keys.len() == 1 {
        &keys[0]
    } else {
        let names: Vec<String> = keys
            .iter()
            .map(|k| format!("{}.{}", k.provider, k.alias))
            .collect();
        return Err(format!(
            "provider={} 有 {} 把 key, 请指定 alias:\n  {}",
            provider,
            keys.len(),
            names.join("\n  ")
        ));
    };

    let var_name = crate::injector::suggest_env_name(provider);
    let current = crate::injector::read_user_env(&var_name);
    let plan = crate::injector::InjectPlan::build(provider, &key.alias, current.as_deref());

    // 覆盖保护: 已有值且未 --force → 拒绝 (防误杀手填值)
    if plan.existing.is_some() && !has("--force") {
        return Err(format!(
            "{}\n\n⚠ 该变量已有值 — 拒绝覆盖 (防止误删你手动设的 key)。\n确认要用 vault 的值覆盖, 加 --force (旧值不会备份, 请自行确认真不需要)。",
            plan.describe()
        ));
    }

    if !has("--yes") {
        return Ok(format!(
            "{}\n\n确认写入? 加 --yes 执行{}",
            plan.describe(),
            if plan.existing.is_some() {
                " (将覆盖现有值)"
            } else {
                ""
            }
        ));
    }

    // 执行注入
    if key.token.len() > 1024 {
        return Err("token 超过 setx 1024 字符上限, 无法注入".into());
    }
    let status = std::process::Command::new("setx")
        .arg(&var_name)
        .arg(&key.token)
        .output()
        .map_err(|e| format!("执行 setx 失败: {}", e))?;
    if !status.status.success() {
        let err = String::from_utf8_lossy(&status.stderr).trim().to_string();
        return Err(format!("setx 写入失败: {}", err));
    }

    // 账本 + 审计 (都不含值)
    let mut journal = crate::injector::InjectJournal::load();
    journal.record(provider, &key.alias, &var_name);
    journal.save()?;
    crate::audit::record(
        "cli",
        "inject",
        Some(&format!("{}.{}", provider, key.alias)),
        "ok",
        Some(&var_name),
    );

    Ok(format!(
        "✅ 已写入用户环境变量 {} (来源 {})\n新开的终端/程序即可读取; 已开着的要重启才生效。\n撤销: keyhub inject --revert {} --yes",
        var_name, plan.source, provider
    ))
}
