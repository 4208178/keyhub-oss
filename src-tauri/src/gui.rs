// gui.rs — egui 原生窗口 GUI (v0.7.0: 额度 + 敏感 key 审批 + 到期日徽标/备份横幅/趋势/审计查询 + Agent 用量报表)

use crate::provider::{ProviderManager, Recipe};
use crate::vault::{Vault, VaultKey};
use eframe::egui;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::Mutex;

// ---- Fluent2/Carbon 主题 token (egui 无 design token, 集中定义) ----
// ---- Fluent 2 暗色 token (来源 Fluent 2 color tokens / design reference, 暗色) ----
const BG1: egui::Color32 = egui::Color32::from_rgb(0x29, 0x29, 0x29); // 内容/窗口 (Background1)
const BG2: egui::Color32 = egui::Color32::from_rgb(0x1f, 0x1f, 0x1f); // 面板/modal (Background2)
const BG3: egui::Color32 = egui::Color32::from_rgb(0x14, 0x14, 0x14); // 页面/输入 (Background3)
const FG1: egui::Color32 = egui::Color32::from_rgb(0xff, 0xff, 0xff); // 主文字 (Foreground1)
const FG2: egui::Color32 = egui::Color32::from_rgb(0xd6, 0xd6, 0xd6); // 副文字 (Foreground2)
const FG3: egui::Color32 = egui::Color32::from_rgb(0xad, 0xad, 0xad); // 占位/次要 (Foreground3)
const BORDER: egui::Color32 = egui::Color32::from_rgb(0x66, 0x66, 0x66); // 描边 (Stroke1)
const ACCENT: egui::Color32 = egui::Color32::from_rgb(0x11, 0x5e, 0xa3); // brandBackground (暗)
const WARNING: egui::Color32 = egui::Color32::from_rgb(0xff, 0xb9, 0x00); // shared warning
const DANGER: egui::Color32 = egui::Color32::from_rgb(0xc5, 0x0f, 0x1f); // shared danger
// 弹窗表面 (比窗口/面板更亮) + 描边, 浮层一眼可分; PANEL_BG/ALT 只用于弹窗填充
const PANEL_BG: egui::Color32 = egui::Color32::from_rgb(0x33, 0x33, 0x33);
const PANEL_BG_ALT: egui::Color32 = egui::Color32::from_rgb(0x3a, 0x3a, 0x3a);
const MODAL_BORDER: egui::Color32 = egui::Color32::from_rgb(0x8a, 0x8a, 0x8a);
const TEXT_MUTED: egui::Color32 = FG2;

/// 应用 Fluent 2 暗色视觉: 分层表面 + 文字层级 + 描边 + brand + 条纹 + widget 状态
fn apply_theme(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.window_fill = BG1;
    v.panel_fill = BG2;
    v.extreme_bg_color = BG3;
    v.override_text_color = Some(FG1); // 全局主文字 (weak/faint 自动衍生)
    v.hyperlink_color = ACCENT;
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = egui::Stroke::new(1.0, ACCENT);
    v.striped = true;
    let border = egui::Stroke::new(1.0, BORDER);
    v.widgets.noninteractive.bg_fill = BG2; v.widgets.noninteractive.bg_stroke = border;
    v.widgets.inactive.bg_fill = BG2; v.widgets.inactive.bg_stroke = border;
    v.widgets.hovered.bg_fill = BG1; v.widgets.hovered.bg_stroke = border;
    v.widgets.active.bg_fill = ACCENT; v.widgets.active.bg_stroke = border;
    ctx.set_style(egui::Style { visuals: v, ..Default::default() });
}

/// 弹窗背板: 压暗 GUI + 阻断点击/拖拽, 让弹窗浮层清晰 (Middle 在内容上、Foreground 弹窗在其上)
fn modal_backdrop(ctx: &egui::Context) {
    let screen = ctx.screen_rect();
    egui::Area::new(egui::Id::new("modal_backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(egui::pos2(0.0, 0.0))
        .show(ctx, |ui| {
            ui.painter().rect(screen, 0.0, egui::Color32::from_black_alpha(150), egui::Stroke::NONE);
            // 全屏不可见区域吞掉输入, 阻断背后 GUI
            let _ = ui.allocate_rect(screen, egui::Sense::click());
        });
}

/// 主按钮 (Fluent 蓝底 + 白字)
fn primary_button(ui: &mut egui::Ui, text: &str) -> bool {
    ui.add(
        egui::Button::new(egui::RichText::new(text).color(egui::Color32::WHITE).size(15.0))
            .fill(ACCENT)
            .min_size(egui::vec2(110.0, 28.0)),
    )
    .clicked()
}

#[derive(Clone, PartialEq)]
pub enum Modal {
    None,
    AddKey,
    EditKey(String, String),
    AddProvider,
    EditProvider(String),
    ManageProviders,
    ChangePassword,
    BulkDelete(usize),
    Export,
    Restore,
    Scan,
    Audit,
    AgentUsage,
    About,
}

#[derive(Clone)]
struct ProbeResult {
    provider: String,
    alias: String,
    ok: bool,
    detail: String,
    duration_ms: u64,
}

/// 余额查询结果行 (底部栏展示, 每个 key 保留最新一条)
struct BalanceRow {
    provider: String,
    alias: String,
    ok: bool,
    display: String,
    error: Option<String>,
}

pub struct AppState {
    vault: Option<Vault>,
    pm: ProviderManager,
    show_unlock: bool,
    password: String,
    unlock_error: String,
    search: String,
    selected_provider: Option<String>,
    selected: HashSet<(String, String)>,
    modal: Modal,
    probe_results: Arc<Mutex<Vec<ProbeResult>>>,
    /// 探活是否进行中 (v0.4.5: Arc<AtomicBool> 让后台线程结束时能复位)
    probe_running: Arc<std::sync::atomic::AtomicBool>,
    /// 余额查询结果 (provider.alias → 最新一条)
    balance_rows: Arc<Mutex<Vec<BalanceRow>>>,
    /// 正在查询余额的 key (provider.alias), 用于底部栏 "⏳ 余额查询中"
    balance_pending: Arc<Mutex<std::collections::HashSet<String>>>,
    /// 剪贴板 30s 自动清除布防 (v0.4.3)
    clip_guard: crate::clipboard::ClipboardGuard,
    /// GUI 本地设置 (v0.4.3; settings.json, 非敏感开关)
    settings: crate::settings::Settings,
    /// B1.3: 待审批列表 (轮询 approvals.json, 解锁后生效)
    approval_list: Vec<crate::approval::ApprovalRequest>,
    /// B1.3: 上次轮询时间 (1s 间隔)
    approval_last_poll: std::time::Instant,
    scan_found: Vec<crate::scanner::FoundKey>,
    scan_selected: Vec<bool>,
    // 模态框草稿 (必须存在 self 上, 否则每帧重建导致输入丢失)
    add_key_draft: VaultKey,
    edit_draft: VaultKey,
    provider_draft: Recipe,
    export_json: bool,
    // 从备份还原弹窗状态 (v0.7.7)
    restore_selected: Option<std::path::PathBuf>,
    restore_confirm: bool,
    restore_msg: String,
    // Option<String> 字段的文本编辑中转 (TextEdit 需要 &mut String,
    // 直接 as_deref().unwrap_or_default() 会绑到每帧临时值导致输入丢失)
    add_group_text: String,
    edit_group_text: String,
    edit_note_text: String,
    add_expiry_text: String,
    edit_expiry_text: String,
    trend_cache: Vec<(String, usize, usize, f32)>,
    trend_loaded_at: std::time::Instant,
    audit_actor: String,
    audit_action: String,
    audit_key: String,
    /// B1.4: agent 用量报表缓存 (打开弹窗时一次性加载)
    agent_usage_cache: Vec<crate::audit::AgentUsage>,
    edit_error: String,
    scan_custom_path: String,
    scan_message: String,
    /// 添加自定义厂商弹窗的错误提示 (v0.7.1: 失败不再静默吞掉)
    provider_error: String,
    /// 修改密码弹窗字段
    pw_current: String,
    pw_new: String,
    pw_confirm: String,
    pw_error: String,
    /// 厂商管理: 待确认删除的厂商 id (有 key 时需二次确认)
    provider_delete_confirm: Option<String>,
    /// 编辑厂商时记录旧 id (可改 id)
    provider_edit_id: Option<String>,
    /// v0.7.5: 更新检查/升级状态（后台线程写入，UI 每帧读）
    update: std::sync::Arc<UpdateShared>,
    upgrade_msg: std::sync::Arc<std::sync::Mutex<String>>,
    upgrade_running: std::sync::Arc<std::sync::atomic::AtomicBool>,
    update_checked: bool,
}

/// v0.7.5: 跨线程共享的更新状态
struct UpdateShared {
    info: std::sync::Mutex<Option<crate::updater::ReleaseInfo>>,
    status: std::sync::Mutex<String>,
}

/// 后台检查更新（UI 线程不阻塞）
fn spawn_update_check(update: std::sync::Arc<UpdateShared>) {
    std::thread::spawn(move || {
        *update.status.lock().unwrap() = "检查更新中…".into();
        match crate::updater::fetch_release() {
            Some(rel) => {
                if crate::updater::is_newer(&rel.version, crate::updater::CURRENT_VERSION) {
                    *update.info.lock().unwrap() = Some(rel);
                    *update.status.lock().unwrap() = "发现新版本".into();
                } else {
                    *update.info.lock().unwrap() = None;
                    *update.status.lock().unwrap() = format!("已是最新 v{}", crate::updater::CURRENT_VERSION);
                }
            }
            None => *update.status.lock().unwrap() = "无法检查更新（网络/权限）".into(),
        }
    });
}

/// 点击升级：下载+校验+替换+重启（成功会 exit 进程，交给辅助重启）
fn start_upgrade(
    update: std::sync::Arc<UpdateShared>,
    msg: std::sync::Arc<std::sync::Mutex<String>>,
    running: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    let info = update.info.lock().ok().and_then(|g| g.clone());
    let dest = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf()));
    running.store(true, std::sync::atomic::Ordering::SeqCst);
    *msg.lock().unwrap() = "升级中…下载/校验/替换，完成后自动重启".into();
    std::thread::spawn(move || {
        let result = match (info, dest) {
            (Some(rel), Some(d)) => crate::updater::perform_upgrade(&rel, &d),
            _ => Err("没有可用的新版本或无法获取程序目录".to_string()),
        };
        if let Err(e) = result {
            if let Ok(mut g) = msg.lock() {
                *g = format!("升级失败: {e}");
            }
            running.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    });
}

impl AppState {
    pub fn new() -> Self {
        let pm = ProviderManager::new();
        AppState {
            vault: None,
            pm,
            show_unlock: true,
            password: String::new(),
            unlock_error: String::new(),
            search: String::new(),
            selected_provider: None,
            selected: HashSet::new(),
            modal: Modal::None,
            probe_results: Arc::new(Mutex::new(Vec::new())),
            probe_running: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            balance_rows: Arc::new(Mutex::new(Vec::new())),
            balance_pending: Arc::new(Mutex::new(std::collections::HashSet::new())),
            clip_guard: crate::clipboard::ClipboardGuard::new(),
            settings: crate::settings::load(),
            approval_list: Vec::new(),
            approval_last_poll: std::time::Instant::now(),
            scan_found: Vec::new(),
            scan_selected: Vec::new(),
            add_key_draft: VaultKey::empty(),
            edit_draft: VaultKey::empty(),
            provider_draft: Recipe::empty(),
            export_json: true,
            // 从备份还原弹窗状态 (v0.7.7)
            restore_selected: None,
            restore_confirm: false,
            restore_msg: String::new(),
            add_group_text: String::new(),
            edit_group_text: String::new(),
            edit_note_text: String::new(),
            add_expiry_text: String::new(),
            edit_expiry_text: String::new(),
            trend_cache: Vec::new(),
            trend_loaded_at: std::time::Instant::now(),
            audit_actor: String::new(),
            audit_action: String::new(),
            audit_key: String::new(),
            agent_usage_cache: Vec::new(),
            edit_error: String::new(),
            scan_custom_path: String::new(),
            scan_message: String::new(),
            provider_error: String::new(),
            pw_current: String::new(),
            pw_new: String::new(),
            pw_confirm: String::new(),
            pw_error: String::new(),
            provider_delete_confirm: None,
            provider_edit_id: None,
            update: std::sync::Arc::new(UpdateShared {
                info: std::sync::Mutex::new(None),
                status: std::sync::Mutex::new(String::new()),
            }),
            upgrade_msg: std::sync::Arc::new(std::sync::Mutex::new(String::new())),
            upgrade_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            update_checked: false,
        }
    }

    fn open_add_key(&mut self) {
        self.add_key_draft = VaultKey::empty();
        self.add_expiry_text.clear();
        self.add_group_text.clear();
        // 默认选当前筛选的厂商
        if let Some(sel) = &self.selected_provider {
            self.add_key_draft.provider = sel.clone();
        }
        self.modal = Modal::AddKey;
    }

    fn open_edit_key(&mut self, provider: &str, alias: &str) {
        self.edit_error.clear();
        if let Some(v) = &self.vault {
            if let Some(k) = v.find_key(&provider, &alias) {
                self.edit_draft = k.clone();
                self.edit_group_text = k.group.clone().unwrap_or_default();
                self.edit_note_text = k.note.clone().unwrap_or_default();
                self.edit_expiry_text = k.expires_at.clone().unwrap_or_default();
                self.modal = Modal::EditKey(provider.into(), alias.into());
            }
        }
    }

    fn try_unlock(&mut self) {
        if self.password.is_empty() {
            self.unlock_error = "密码不能为空".into();
            return;
        }
        match Vault::open(&self.password) {
            Ok(v) => {
                self.pm.sync_from_vault(&v);
                self.vault = Some(v);
                self.show_unlock = false;
                self.password.clear();
            }
            Err(_) => {
                self.unlock_error = "密码错误或文件损坏".into();
            }
        }
    }

    fn lock(&mut self) {
        if let Some(mut v) = self.vault.take() {
            v.lock();
        }
        self.show_unlock = true;
        self.password.clear();
        self.search.clear();
        self.selected_provider = None;
        *self.probe_results.lock().unwrap() = Vec::new();
        self.balance_rows.lock().unwrap().clear();
        self.balance_pending.lock().unwrap().clear();
        self.clip_guard.disarm();
        self.approval_list.clear();
    }

    fn run_probe(&mut self) {
        let keys = match &self.vault {
            Some(v) => v.list_keys(),
            None => return,
        };
        let selected = self.selected_provider.clone();
        let pm = self.pm.clone();
        let results = self.probe_results.clone();
        let running = self.probe_running.clone();

        self.probe_running
            .store(true, std::sync::atomic::Ordering::SeqCst);

        std::thread::spawn(move || {
            // 过滤 + 记录原始 key 顺序 (并发完成后按此重排, 验收: 结果顺序与 key 一致)
            let mut order: Vec<(String, String)> = Vec::new();
            let mut by_provider: std::collections::HashMap<String, Vec<VaultKey>> =
                std::collections::HashMap::new();
            let mut unknown: Vec<ProbeResult> = Vec::new();
            for key in keys {
                if let Some(sel) = &selected {
                    if key.provider != *sel {
                        continue;
                    }
                }
                order.push((key.provider.clone(), key.alias.clone()));
                match pm.get(&key.provider) {
                    Some(_) => by_provider
                        .entry(key.provider.clone())
                        .or_default()
                        .push(key),
                    None => unknown.push(ProbeResult {
                        provider: key.provider.clone(),
                        alias: key.alias.clone(),
                        ok: false,
                        detail: "未知厂商".into(),
                        duration_ms: 0,
                    }),
                }
            }

            // v0.4.5: 所有厂商分组的 probe_all future 并发执行 (join_all),
            // 总耗时 ≈ 最慢的一把而非串行相加
            let mut out: Vec<ProbeResult> = Vec::new();
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(_) => {
                    for (p, a) in &order {
                        out.push(ProbeResult {
                            provider: p.clone(),
                            alias: a.clone(),
                            ok: false,
                            detail: "运行时错误".into(),
                            duration_ms: 0,
                        });
                    }
                    *results.lock().unwrap() = out;
                    running.store(false, std::sync::atomic::Ordering::SeqCst);
                    return;
                }
            };
            let mut futs = Vec::new();
            for (provider, pkeys) in by_provider {
                if let Some(recipe) = pm.get(&provider) {
                    let recipe = recipe.clone();
                    // 返回 (keys, results): join_all 保序, zip 后逐条映射成 gui::ProbeResult
                    futs.push(async move {
                        let rs = crate::probe::probe_all(&recipe, &pkeys).await;
                        (pkeys, rs)
                    });
                }
            }
            let groups = rt.block_on(async { futures::future::join_all(futs).await });
            for (pkeys, group) in groups {
                for (k, r) in pkeys.into_iter().zip(group) {
                    out.push(ProbeResult {
                        provider: k.provider,
                        alias: k.alias,
                        ok: r.health == "live",
                        detail: r.error.unwrap_or_else(|| r.health.clone()),
                        duration_ms: r.latency_ms,
                    });
                }
            }
            out.extend(unknown);
            // 按原始 key 顺序重排 (并发完成顺序 ≠ key 顺序)
            out.sort_by_key(|r| {
                order
                    .iter()
                    .position(|(p, a)| p == &r.provider && a == &r.alias)
                    .unwrap_or(usize::MAX)
            });
            *results.lock().unwrap() = out.clone();
            // B3.3: 探活结果入趋势历史
            for r in &out {
                crate::lifecycle::record_probe(&format!("{}.{}", r.provider, r.alias), r.ok);
            }
            running.store(false, std::sync::atomic::Ordering::SeqCst);
        });
    }

    /// 后台线程查询单把 key 的余额 (结果写入底部栏, 同 key 只保留最新一条)
    /// 仅对有余额 API 的厂商调用 (调用方先用 recipe.balance_url() 判断, 无 API 不显示入口)
    fn run_balance(&mut self, provider: &str, alias: &str) {
        let (token, recipe) = match (&self.vault, self.pm.get(&provider)) {
            (Some(v), Some(r)) => match v.find_key(&provider, &alias) {
                Some(k) => (k.token.clone(), r.clone()),
                None => return,
            },
            _ => return,
        };
        // 线程需要 'static: 拷贝成 owned String
        let provider = provider.to_string();
        let alias = alias.to_string();
        let rows = self.balance_rows.clone();
        let pending = self.balance_pending.clone();
        pending
            .lock()
            .unwrap()
            .insert(format!("{}.{}", provider, alias));

        std::thread::spawn(move || {
            let key_id = format!("{}.{}", provider, alias);
            let info = match reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(10))
                .build()
            {
                Ok(client) => {
                    let key = VaultKey {
                        provider: provider.clone(),
                        alias: alias.clone(),
                        token,
                        group: None,
                        note: None,
                        created_at: String::new(),
                        sensitive: false,
                        expires_at: None,
                    };
                    crate::balance::query_balance_blocking(&client, &recipe, &key)
                }
                Err(e) => crate::balance::BalanceInfo {
                    ok: false,
                    display: String::new(),
                    error: Some(format!("HTTP 客户端错误: {}", e)),
                },
            };
            pending.lock().unwrap().remove(&key_id);
            let mut guard = rows.lock().unwrap();
            guard.retain(|r| !(r.provider == provider && r.alias == alias));
            guard.push(BalanceRow {
                provider,
                alias,
                ok: info.ok,
                display: info.display,
                error: info.error,
            });
        });
    }

    /// 批量查询当前可见 key 的余额 (工具栏「💰 额度」), 每把 key 一个线程并发
    fn run_balance_all(&mut self) {
        for key in self.visible_keys() {
            self.run_balance(&key.provider, &key.alias);
        }
    }

    /// 当前筛选下可见的 key (厂商筛选 + 搜索框, 与表格一致)
    fn visible_keys(&self) -> Vec<VaultKey> {
        let vault = match &self.vault {
            Some(v) => v,
            None => return Vec::new(),
        };
        let mut keys = vault.list_keys();
        if let Some(sel) = &self.selected_provider {
            keys.retain(|k| k.provider == *sel);
        }
        let s = self.search.to_lowercase();
        if !s.is_empty() {
            keys.retain(|k| {
                k.provider.to_lowercase().contains(&s) || k.alias.to_lowercase().contains(&s)
            });
        }
        keys
    }
}

impl eframe::App for AppState {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        apply_theme(ctx);

        // v0.7.5: 启动时一次性后台检查更新（UI 不阻塞）
        if !self.update_checked {
            self.update_checked = true;
            spawn_update_check(self.update.clone());
        }

        if self.show_unlock {
            self.render_unlock(ctx);
        } else {
            self.render_main(ctx);
        }

        let modal = self.modal.clone();
        if modal != Modal::None {
            modal_backdrop(ctx); // 压暗 GUI + 阻断点击, 弹窗浮层清晰
        }
        match modal {
            Modal::None => {}
            Modal::AddKey => self.render_add_key(ctx),
            Modal::EditKey(p, a) => self.render_edit_key(ctx, &p, &a),
            Modal::AddProvider => self.render_add_provider(ctx),
            Modal::EditProvider(old_id) => self.render_edit_provider(ctx, &old_id),
            Modal::ManageProviders => self.render_manage_providers(ctx),
            Modal::ChangePassword => self.render_change_password(ctx),
            Modal::BulkDelete(n) => self.render_bulk_delete(ctx, n),
            Modal::Export => self.render_export(ctx),
            Modal::Restore => self.render_restore(ctx),
            Modal::Scan => self.render_scan(ctx),
            Modal::Audit => self.render_audit(ctx),
            Modal::AgentUsage => self.render_agent_usage(ctx),
            Modal::About => self.render_about(ctx),
        }

        // v0.4.3 剪贴板倒计时: egui 无计时器, 布防期间每秒请求重绘驱动 tick
        if self.clip_guard.is_pending() {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
            crate::clipboard::tick(&mut self.clip_guard);
        }

        // B1.3: 敏感 key 审批弹窗 — 解锁后每 1s 轮询 approvals.json,
        // 有 pending 请求即弹窗 (批准/拒绝写回文件 + 记审计)
        if !self.show_unlock {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
            if self.approval_last_poll.elapsed() >= std::time::Duration::from_secs(1) {
                self.approval_last_poll = std::time::Instant::now();
                self.approval_list = crate::approval::list_pending();
            }
            if !self.approval_list.is_empty() {
                self.render_approvals(ctx);
            }
        }
    }
}

impl AppState {
    fn render_unlock(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::new("unlock"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(
                ctx.screen_rect().center().x - 150.0,
                ctx.screen_rect().center().y - 100.0,
            ))
            .show(ctx, |ui| {
                ui.add_space(20.0);
                ui.heading("🔐 KeyHub v0.7.3");
                ui.label("API Key 管理器");
                ui.add_space(20.0);
                ui.add_sized(
                    [280.0, 28.0],
                    egui::TextEdit::singleline(&mut self.password)
                        .password(true)
                        .hint_text("输入 Master Password"),
                );
                ui.add_space(10.0);
                if ui.button("🔓 解锁").clicked() {
                    self.try_unlock();
                }
                if !self.unlock_error.is_empty() {
                    ui.colored_label(egui::Color32::RED, &self.unlock_error);
                }
            });
    }

    fn render_main(&mut self, ctx: &egui::Context) {
        // B3.4: 备份提醒横幅 (从未备份或超过 N 天)
        let days = crate::lifecycle::days_since_backup();
        let remind = crate::lifecycle::backup_needed(self.settings.backup_remind_days);
        if remind {
            egui::TopBottomPanel::top("backup_banner")
                .exact_height(28.0)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let ago = if days == u64::MAX {
                            "从未备份".to_string()
                        } else {
                            format!("{} 天前", days)
                        };
                        let vault_age = crate::lifecycle::vault_age_days()
                            .map(|d| format!("{} 天前", d))
                            .unwrap_or_else(|| "未知".to_string());
                        ui.colored_label(
                            egui::Color32::YELLOW,
                            format!(
                                "🛡 vault 上次备份: {} (vault 变更于 {}) — 建议立即加密备份",
                                ago, vault_age
                            ),
                        );
                        if ui.button("一键备份 → backups/").clicked() {
                            let dest = crate::app_dir().join("backups");
                            match crate::lifecycle::run_backup(&dest.to_string_lossy()) {
                                Ok((p, n)) => {
                                    self.scan_message =
                                        format!("已备份 {} 个文件 → {}", n, p.display());
                                }
                                Err(e) => self.scan_message = format!("备份失败: {}", e),
                            }
                        }
                    });
                });
        }

        // 顶部工具栏 (TopBottomPanel 才能锚定到窗口顶边)
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading(format!("KeyHub v{}", crate::updater::CURRENT_VERSION));
                ui.separator();
                // 高频主操作 (Fluent: 常操作第一眼可见)
                if primary_button(ui, "➕ 添加密钥") {
                    self.open_add_key();
                }
                if ui.button("📥 扫描导入").clicked() {
                    self.scan_found = crate::scanner::scan_all();
                    self.scan_selected = vec![true; self.scan_found.len()];
                    self.modal = Modal::Scan;
                }
                ui.separator();
                ui.menu_button("文件", |ui| {
                    if ui.button("🔑 修改密码…").clicked() {
                        self.pw_current.clear();
                        self.pw_new.clear();
                        self.pw_confirm.clear();
                        self.pw_error.clear();
                        self.modal = Modal::ChangePassword;
                    }
                    ui.separator();
                    if ui.button("📤 导出…").clicked() {
                        self.modal = Modal::Export;
                    }
                    if ui.button("🛡 备份 vault…").clicked() {
                        let dest = crate::app_dir().join("backups");
                        match crate::lifecycle::run_backup(&dest.to_string_lossy()) {
                            Ok((p, n)) => {
                                self.scan_message =
                                    format!("已备份 {} 个文件 → {}", n, p.display());
                            }
                            Err(e) => self.scan_message = format!("备份失败: {}", e),
                        }
                    }
                    if ui.button("🛡 从备份还原…").clicked() {
                        self.restore_selected = None;
                        self.restore_confirm = false;
                        self.restore_msg.clear();
                        self.modal = Modal::Restore;
                    }
                });
                ui.menu_button("工具", |ui| {
                    if ui.button("🔍 探活").clicked() {
                        self.run_probe();
                    }
                    if ui
                        .button("💰 额度查询")
                        .on_hover_text("查询当前可见 key 的余额 (DeepSeek/Siliconflow/Moonshot)")
                        .clicked()
                    {
                        self.run_balance_all();
                    }
                    ui.separator();
                    if ui.button("🤖 Agent 用量…").clicked() {
                        self.agent_usage_cache = crate::audit::aggregate_by_agent(
                            &crate::audit::query(None, None, None, 100_000),
                        );
                        self.modal = Modal::AgentUsage;
                    }
                    if ui.button("📜 审计日志…").clicked() {
                        self.modal = Modal::Audit;
                    }
                });
                ui.menu_button("帮助", |ui| {
                    if ui.button("📖 使用手册").clicked() {
                        let manual = crate::app_dir().join("KeyHub日常使用手册.md");
                        if manual.exists() {
                            let _ = std::process::Command::new("cmd")
                                .args(["/C", "start", "", &manual.to_string_lossy()])
                                .spawn();
                        } else {
                            self.scan_message = format!("未找到手册: {}", manual.display());
                        }
                    }
                    if ui.button("ℹ 关于 KeyHub").clicked() {
                        self.modal = Modal::About;
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // v0.7.5: 升级进度/消息
                    let msg = self.upgrade_msg.lock().map(|g| g.clone()).unwrap_or_else(|_| String::new());
                    if !msg.is_empty() {
                        ui.label(egui::RichText::new(&msg).color(egui::Color32::YELLOW));
                    }
                    // 有新版 → 升级按钮；总是 → 点星（打开 GitHub 仓库）
                    let newer = self.update.info.lock().ok().and_then(|g| g.clone());
                    let show_upgrade = newer
                        .as_ref()
                        .map(|r| crate::updater::is_newer(&r.version, crate::updater::CURRENT_VERSION))
                        .unwrap_or(false);
                    if show_upgrade {
                        if let Some(r) = &newer {
                            if ui.button(format!("⬆ 升级 v{}", r.version)).clicked() {
                                let (u, m, run) = (
                                    self.update.clone(),
                                    self.upgrade_msg.clone(),
                                    self.upgrade_running.clone(),
                                );
                                start_upgrade(u, m, run);
                            }
                        }
                    }
                    if ui.button("⭐ Star").clicked() {
                        let _ = std::process::Command::new("cmd")
                            .args(["/C", "start", "", "https://github.com/4208178/keyhub-oss"])
                            .spawn();
                    }
                    if ui.button("🔒 锁定").clicked() {
                        self.lock();
                    }
                    ui.label("搜索:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.search)
                            .hint_text("🔍 厂商或别名...")
                            .desired_width(200.0),
                    );
                });
            });
        });

        // 探活结果条 (底部)
        egui::TopBottomPanel::bottom("probe_panel").show(ctx, |ui| {
            let results = self.probe_results.lock().unwrap();
            if !results.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for r in results.iter() {
                        let color = if r.ok {
                            egui::Color32::GREEN
                        } else {
                            egui::Color32::RED
                        };
                        let status = if r.ok { "✓ 正常" } else { "✗ 失败" };
                        ui.label(
                            egui::RichText::new(format!(
                                "{} {} / {} — {} ({}ms)",
                                status, r.provider, r.alias, r.detail, r.duration_ms
                            ))
                            .color(color),
                        );
                    }
                });
            } else if self.probe_running.load(std::sync::atomic::Ordering::SeqCst) {
                ui.label("⏳ 探活中...");
            }
            // 余额查询结果 (v0.4.4; 每个 key 最新一条, 锁在查询期间持有, 均在 await/线程外)
            let balance_rows = self.balance_rows.lock().unwrap();
            if !balance_rows.is_empty() {
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    for r in balance_rows.iter() {
                        if r.ok {
                            ui.colored_label(
                                egui::Color32::GREEN,
                                format!("💰 {} / {} — {}", r.provider, r.alias, r.display),
                            );
                        } else {
                            ui.colored_label(
                                egui::Color32::RED,
                                format!(
                                    "💰 {} / {} — ✗ {}",
                                    r.provider,
                                    r.alias,
                                    r.error.as_deref().unwrap_or("查询失败")
                                ),
                            );
                        }
                    }
                });
            } else if !self.balance_pending.lock().unwrap().is_empty() {
                ui.label("⏳ 余额查询中...");
            }
            // 剪贴板倒计时 + 自动清除开关 (v0.4.3)
            if self.clip_guard.is_pending() {
                let secs = self.clip_guard.remaining_secs().unwrap_or(0);
                ui.colored_label(
                    egui::Color32::YELLOW,
                    format!("📋 剪贴板 {}s 后自动清除", secs),
                );
            }
            let mut autoclear = self.settings.clipboard_autoclear;
            if ui
                .checkbox(&mut autoclear, "复制后 30s 自动清除剪贴板")
                .changed()
            {
                self.settings.clipboard_autoclear = autoclear;
                crate::settings::save(&self.settings).ok();
                if !autoclear {
                    self.clip_guard.disarm();
                }
            }
            // B3.3: 探活趋势概览 (每把 key 今日成功率; 5s 节流读文件)
            let trend_now = std::time::Instant::now();
            if trend_now.duration_since(self.trend_loaded_at) >= std::time::Duration::from_secs(5) {
                self.trend_cache =
                    crate::lifecycle::success_rates(&crate::lifecycle::load_trends());
                self.trend_loaded_at = trend_now;
            }
            if !self.trend_cache.is_empty() {
                ui.separator();
                for (k, ok, total, rate) in &self.trend_cache {
                    let color = if *rate >= 0.99 {
                        egui::Color32::GREEN
                    } else if *rate >= 0.7 {
                        egui::Color32::YELLOW
                    } else {
                        egui::Color32::RED
                    };
                    ui.colored_label(
                        color,
                        format!("📈 {} — {}/{} ({:.0}%)", k, ok, total, rate * 100.0),
                    );
                }
            }
        });

        // 左侧厂商面板
        egui::SidePanel::left("providers")
            .resizable(true)
            .show(ctx, |ui| {
                ui.heading("厂商");
                ui.add_space(5.0);
                if ui.button("➕ 自定义厂商").clicked() {
                    self.provider_draft = Recipe::empty();
                    self.provider_edit_id = None;
                    self.provider_error.clear();
                    self.modal = Modal::AddProvider;
                }
                if ui.button("⚙ 厂商管理…").clicked() {
                    self.provider_delete_confirm = None;
                    self.modal = Modal::ManageProviders;
                }
                ui.add_space(5.0);
                if ui.button("全部").clicked() {
                    self.selected_provider = None;
                }
                ui.add_space(5.0);
                let recipes = self.pm.list();
                for recipe in recipes {
                    let active = self.selected_provider.as_deref() == Some(&recipe.id);
                    let color = if active {
                        egui::Color32::from_rgb(80, 140, 255)
                    } else {
                        egui::Color32::WHITE
                    };
                    let btn = egui::Button::new(&recipe.name)
                        .fill(PANEL_BG_ALT).stroke(egui::Stroke::new(1.0, MODAL_BORDER))
                        .stroke(egui::Stroke::new(if active { 2.0 } else { 0.0 }, color));
                    let resp = ui.add(btn);
                    if resp.clicked() {
                        self.selected_provider = Some(recipe.id.clone());
                    }
                    ui.add_space(2.0);
                }
            });

        // 中间密钥表格
        egui::CentralPanel::default().show(ctx, |ui| {
            self.render_keys(ui);
        });
    }

    fn render_keys(&mut self, ui: &mut egui::Ui) {
        // 每帧剪掉已失效的选中 (删除/改厂商ID/改别名后自动清理, 避免孤儿选中)
        if let Some(v) = &self.vault {
            let live: HashSet<(String, String)> = v
                .list_keys()
                .iter()
                .map(|k| (k.provider.clone(), k.alias.clone()))
                .collect();
            self.selected.retain(|id| live.contains(id));
        }
        let vault = match &self.vault {
            Some(v) => v,
            None => return,
        };
        let mut keys = vault.list_keys();
        if let Some(sel) = &self.selected_provider {
            keys.retain(|k| k.provider == *sel);
        }
        let s = self.search.to_lowercase();
        if !s.is_empty() {
            keys.retain(|k| {
                k.provider.to_lowercase().contains(&s) || k.alias.to_lowercase().contains(&s)
            });
        }
        // 批量操作栏 (有选中时显示, Carbon 批量处理)
        let selected_count = self.selected.len();
        if selected_count > 0 {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(format!("已选 {} 条", selected_count)).strong());
                if ui.button("📋 复制已选 token").clicked() {
                    let tokens: Vec<String> = self
                        .vault
                        .as_ref()
                        .map(|v| {
                            v.list_keys()
                                .iter()
                                .filter(|k| self.selected.contains(&(k.provider.clone(), k.alias.clone())))
                                .map(|k| k.token.clone())
                                .collect()
                        })
                        .unwrap_or_default();
                    if !tokens.is_empty() {
                        let joined = tokens.join("\n");
                        ui.output_mut(|o| o.copied_text = joined.clone());
                        self.clip_guard.arm(&joined, self.settings.clipboard_autoclear);
                        self.scan_message = format!("已复制 {} 条 token", tokens.len());
                    }
                }
                if ui.button("🗑️ 删除已选").clicked() {
                    self.modal = Modal::BulkDelete(selected_count);
                }
                if ui.button("清空选择").clicked() {
                    self.selected.clear();
                }
            });
            ui.add_space(4.0);
        }

        // 空态: 无数据 vs 无匹配 (Carbon 空状态条)
        if keys.is_empty() {
            let has_any = self.vault.as_ref().map(|v| !v.list_keys().is_empty()).unwrap_or(false);
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(28.0);
                    if has_any {
                        ui.heading("🔍 无匹配");
                        ui.colored_label(TEXT_MUTED, "没有匹配的密钥，换个搜索词或清空筛选");
                        if ui.button("清除搜索/筛选").clicked() {
                            self.search.clear();
                            self.selected_provider = None;
                        }
                    } else {
                        ui.heading("📭 暂无密钥");
                        ui.label("还没有密钥，添加第一个开始");
                        if primary_button(ui, "➕ 添加密钥") {
                            self.open_add_key();
                        }
                    }
                    ui.add_space(28.0);
                });
            });
            return;
        }

        // 8 列: [选择][厂商][别名][分组][Token][到期][备注][操作]
        let visible_ids: Vec<(String, String)> = keys.iter().map(|k| (k.provider.clone(), k.alias.clone())).collect();
        let all_visible_selected = !visible_ids.is_empty() && visible_ids.iter().all(|id| self.selected.contains(id));
        egui::Grid::new(egui::Id::new("key_grid"))
            .num_columns(8)
            .spacing([6.0, 4.0])
            .striped(true)
            .show(ui, |ui| {
                // 表头: 全选 + 7 列
                let mut sel_all = all_visible_selected;
                if ui.checkbox(&mut sel_all, "全选").changed() {
                    if sel_all {
                        for id in &visible_ids { self.selected.insert(id.clone()); }
                    } else {
                        self.selected.clear();
                    }
                }
                ui.label("厂商");
                ui.label("别名");
                ui.label("分组");
                ui.label("Token");
                ui.label("到期");
                ui.label("备注");
                ui.label("操作");
                ui.end_row(); // 表头行必须显式结束, 否则第一条数据并进表头行导致整行右移
                for key in keys.iter() {
                    let masked = Vault::masked_token(&key);
                    // 显示厂商名而非内部 ID (自定义厂商的名称也生效)
                    let provider_display = self
                        .pm
                        .get(&key.provider)
                        .map(|r| r.name.clone())
                        .unwrap_or_else(|| key.provider.clone());
                    // B1.3: 敏感 key 显示 🔒 标记
                    let alias_display = if key.sensitive {
                        format!("{} 🔒", key.alias)
                    } else {
                        key.alias.clone()
                    };
                    let id = (key.provider.clone(), key.alias.clone());
                    let mut on = self.selected.contains(&id);
                    if ui.checkbox(&mut on, "").changed() {
                        if on { self.selected.insert(id.clone()); } else { self.selected.remove(&id); }
                    }
                    ui.label(&provider_display);
                    ui.label(&alias_display);
                    ui.label(key.group.as_deref().unwrap_or("—"));
                    ui.label(&masked);
                    // B3.2: 到期独立列 (7 天内黄 / 过期红 / 格式错提示)
                    match key.expires_at.as_deref().filter(|s| !s.trim().is_empty()) {
                        Some(d) => {
                        match crate::lifecycle::expiry_state(Some(d), 7) {
                            Some((days, _)) => {
                                let txt = if days < 0 {
                                    format!("⚠ 已过期 {} 天", -days)
                                } else if days == 0 {
                                    "⚠ 今天到期".to_string()
                                } else {
                                    format!("⏰ {} 天后到期", days)
                                };
                                let color = if days < 0 { DANGER } else { WARNING };
                                ui.colored_label(color, txt);
                            }
                            None => {
                                ui.colored_label(DANGER, "⚠ 格式错误");
                            }
                        }
                    }
                    None => {
                        ui.label("—");
                    }
                    }
                    ui.label(key.note.as_deref().unwrap_or(""));
                    ui.horizontal(|ui| {
                        // 有余额 API 的厂商才显示「额度」按钮 (OpenAI 等订阅制无此入口)
                        if self
                            .pm
                            .get(&key.provider)
                            .and_then(|r| r.balance_url())
                            .is_some()
                        {
                            if ui.button("💰").on_hover_text("查询余额/额度").clicked() {
                                self.run_balance(&key.provider, &key.alias);
                            }
                        }
                        if ui.button("📋").on_hover_text("复制完整 token").clicked() {
                            // 先取 owned token 再动 self.clip_guard (避免借用冲突)
                            let token = self
                                .vault
                                .as_ref()
                                .and_then(|v| v.find_key(&key.provider, &key.alias))
                                .map(|k| k.token.clone());
                            if let Some(t) = token {
                                ui.output_mut(|o| o.copied_text = t.clone());
                                self.clip_guard.arm(&t, self.settings.clipboard_autoclear);
                            }
                        }
                        if ui.button("✏️").on_hover_text("编辑").clicked() {
                            self.open_edit_key(&key.provider, &key.alias);
                        }
                        if ui.button("🗑️").on_hover_text("删除").clicked() {
                            if let Some(v) = self.vault.as_mut() {
                                let _ = v.delete_key(&key.provider, &key.alias);
                                v.save().ok();
                            }
                            self.selected.remove(&id);
                        }
                    });
                    ui.end_row();
                }
            });
    }

    /// 批量删除确认: 弹出 n 条(含敏感提示), 确认后逐条 delete_key + 保存 + 清选中
    fn render_bulk_delete(&mut self, ctx: &egui::Context, n: usize) {
        // 预览是否含敏感 key
        let mut has_sensitive = false;
        if let Some(v) = &self.vault {
            has_sensitive = v
                .list_keys()
                .iter()
                .filter(|k| self.selected.contains(&(k.provider.clone(), k.alias.clone())))
                .any(|k| k.sensitive);
        }
        egui::Area::new(egui::Id::new("bulk_delete_modal"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(
                ctx.screen_rect().center().x - 220.0,
                ctx.screen_rect().center().y - 110.0,
            ))
            .show(ctx, |ui| {
                egui::Frame::default()
                    .rounding(egui::Rounding::same(10.0))
                    .fill(PANEL_BG_ALT).stroke(egui::Stroke::new(1.0, MODAL_BORDER))
                    .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(70, 76, 100)))
                    .show(ui, |ui| {
                        ui.set_width(440.0);
                        ui.heading("🗑️ 批量删除密钥");
                        ui.label(format!("将删除选中的 {} 条密钥（含对应 token），此操作不可撤销。", n));
                        if has_sensitive {
                            ui.colored_label(DANGER, "⚠ 选中含敏感 key（需人工审批才可取明文，删除不受此限）");
                        }
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if primary_button(ui, "确认删除") {
                                let ids: Vec<(String, String)> = self.selected.iter().cloned().collect();
                                if let Some(v) = self.vault.as_mut() {
                                    for (p, a) in &ids {
                                        let _ = v.delete_key(p, a);
                                    }
                                    v.save().ok();
                                }
                                self.selected.clear();
                                self.modal = Modal::None;
                                self.scan_message = format!("已删除 {} 条密钥", ids.len());
                            }
                            if ui.button("取消").clicked() {
                                self.modal = Modal::None;
                            }
                        });
                    });
            });
    }

    /// B1.3: 审批弹窗 — 列出 pending 请求 (密钥/agent/时间), 批准或拒绝
    /// 决定写回 approvals.json (MCP 侧同 request_id 再取即生效), 全程记审计
    fn render_approvals(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::new("approvals_modal"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(
                ctx.screen_rect().center().x - 240.0,
                ctx.screen_rect().center().y - 120.0,
            ))
            .show(ctx, |ui| {
                egui::Frame::default()
                    .rounding(egui::Rounding::same(8.0))
                    .fill(egui::Color32::from_rgb(48, 40, 58))
                    .show(ui, |ui| {
                        ui.set_width(480.0);
                        ui.heading("🔐 密钥审批");
                        ui.label("agent 请求访问敏感 key — 批准后才返回明文, 拒绝则失效");
                        ui.add_space(8.0);
                        // 先收集点击 (避免迭代 self.approval_list 时再借 self)
                        let mut decisions: Vec<(String, bool)> = Vec::new();
                        egui::Grid::new(egui::Id::new("approval_grid"))
                            .num_columns(4)
                            .striped(true)
                            .show(ui, |ui| {
                                ui.label("密钥");
                                ui.label("请求方 (agent)");
                                ui.label("请求时间");
                                ui.label("操作");
                                ui.end_row();
                                for r in self.approval_list.iter() {
                                    ui.label(format!("{}.{}", r.provider, r.alias));
                                    ui.colored_label(egui::Color32::LIGHT_BLUE, &r.agent_id);
                                    ui.label(&r.requested_at);
                                    ui.horizontal(|ui| {
                                        if ui.button("✅ 批准").clicked() {
                                            decisions.push((r.request_id.clone(), true));
                                        }
                                        if ui.button("❌ 拒绝").clicked() {
                                            decisions.push((r.request_id.clone(), false));
                                        }
                                    });
                                    ui.end_row();
                                }
                            });
                        ui.add_space(6.0);
                        if ui.button("❌ 全部拒绝").clicked() {
                            for r in self.approval_list.iter() {
                                decisions.push((r.request_id.clone(), false));
                            }
                        }
                        // 统一落库 + 记审计 (actor=gui, 与 agent 侧审计区分)
                        for (id, approve) in decisions {
                            let key_id = self
                                .approval_list
                                .iter()
                                .find(|r| r.request_id == id)
                                .map(|r| format!("{}.{}", r.provider, r.alias));
                            let action = if approve { "approve" } else { "reject" };
                            let res = if approve {
                                crate::approval::approve(&id)
                            } else {
                                crate::approval::reject(&id)
                            };
                            match res {
                                Ok(_) => crate::audit::record(
                                    "gui",
                                    action,
                                    key_id.as_deref(),
                                    "ok",
                                    Some(&id),
                                ),
                                Err(e) => crate::audit::record(
                                    "gui",
                                    action,
                                    key_id.as_deref(),
                                    "fail",
                                    Some(&e),
                                ),
                            }
                        }
                        // 立即刷新 (不等下一个 1s 轮询)
                        self.approval_list = crate::approval::list_pending();
                    });
            });
    }

    fn render_add_key(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::new("add_key_modal"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(
                ctx.screen_rect().center().x - 200.0,
                ctx.screen_rect().center().y - 150.0,
            ))
            .show(ctx, |ui| {
                egui::Frame::default()
                    .rounding(egui::Rounding::same(8.0))
                    .fill(PANEL_BG).stroke(egui::Stroke::new(1.0, MODAL_BORDER))
                    .show(ui, |ui| {
                        ui.heading("➕ 添加密钥");
                        ui.add_space(10.0);
                        let recipes = self.pm.list();
                        let names: Vec<String> = recipes.iter().map(|r| r.name.clone()).collect();
                        let ids: Vec<String> = recipes.iter().map(|r| r.id.clone()).collect();
                        // combo 索引与草稿 provider 同步
                        let mut sel = ids
                            .iter()
                            .position(|i| *i == self.add_key_draft.provider)
                            .unwrap_or(0);
                        ui.horizontal(|ui| {
                            ui.label("厂商:");
                            egui::ComboBox::from_id_salt("provider_combo")
                                .selected_text(&names[sel])
                                .show_index(ui, &mut sel, names.len(), |i: usize| {
                                    names[i].as_str()
                                });
                        });
                        if sel < ids.len() {
                            self.add_key_draft.provider = ids[sel].clone();
                        }
                        ui.add_space(5.0);
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.add_key_draft.alias)
                                .hint_text("别名 (如: 主key)"),
                        );
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.add_key_draft.token)
                                .password(true)
                                .hint_text("API Key"),
                        );
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.add_group_text)
                                .hint_text("分组 (可选)"),
                        );
                        // B1.3: 敏感 key 勾选 — MCP 获取/使用需人工审批
                        ui.horizontal(|ui| {
                            ui.label("📅 到期日:");
                            ui.add(egui::TextEdit::singleline(&mut self.add_expiry_text).hint_text("YYYY-MM-DD, 留空=不限"));
                            ui.label("(7 天内高亮)");
                        });
                        ui.horizontal(|ui| {
                            ui.label("🔒 敏感 key:");
                            ui.checkbox(
                                &mut self.add_key_draft.sensitive,
                                "MCP 获取需人工审批",
                            )
                            .on_hover_text("标记后, agent 通过 MCP 取这把 key 会先弹审批窗, 批准才返回明文");
                        });
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if ui.button("💾 保存").clicked() {
                                self.add_key_draft.created_at = now_ts();
                                self.add_key_draft.group = Some(self.add_group_text.clone());
                let exp_a = self.add_expiry_text.trim().to_string();
                self.add_key_draft.expires_at = if exp_a.is_empty() { None } else { Some(exp_a) };
                                let key = self.add_key_draft.clone();
                                if let Some(v) = self.vault.as_mut() {
                                    if v.add_key(key).is_ok() {
                                        v.save().ok();
                                    }
                                }
                                self.modal = Modal::None;
                            }
                            if ui.button("取消").clicked() {
                                self.modal = Modal::None;
                            }
                        });
                    });
            });
    }

    fn render_edit_key(&mut self, ctx: &egui::Context, provider: &str, alias: &str) {
        egui::Area::new(egui::Id::new("edit_key_modal"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(
                ctx.screen_rect().center().x - 200.0,
                ctx.screen_rect().center().y - 150.0,
            ))
            .show(ctx, |ui| {
                egui::Frame::default()
                    .rounding(egui::Rounding::same(8.0))
                    .fill(PANEL_BG).stroke(egui::Stroke::new(1.0, MODAL_BORDER))
                    .show(ui, |ui| {
                        ui.heading("✏️ 编辑密钥");
                        ui.add_space(10.0);
                        // 厂商 (可改 = 换归属)
                        ui.horizontal(|ui| {
                            ui.label("厂商:");
                            let names: Vec<String> =
                                self.pm.list().iter().map(|r| r.name.clone()).collect();
                            let ids: Vec<String> =
                                self.pm.list().iter().map(|r| r.id.clone()).collect();
                            let mut sel = ids
                                .iter()
                                .position(|i| *i == self.edit_draft.provider)
                                .unwrap_or(0);
                            egui::ComboBox::from_id_salt("edit_provider_combo")
                                .selected_text(&names[sel])
                                .show_index(ui, &mut sel, names.len(), |i: usize| {
                                    names[i].as_str()
                                });
                            if sel < ids.len() {
                                self.edit_draft.provider = ids[sel].clone();
                            }
                        });
                        ui.add_space(5.0);
                        // 别名 (可改; 重名保存时报错)
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.edit_draft.alias)
                                .hint_text("别名 (同一厂商下不能重复)"),
                        );
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.edit_draft.token)
                                .password(true)
                                .hint_text("API Key"),
                        );
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.edit_group_text).hint_text("分组"),
                        );
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.edit_note_text).hint_text("备注"),
                        );
                        // B1.3: 敏感 key 勾选 (编辑时可改)
                        ui.horizontal(|ui| {
                            ui.label("📅 到期日:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.edit_expiry_text)
                                    .hint_text("YYYY-MM-DD, 留空=不限"),
                            );
                            ui.label("(7 天内高亮)");
                        });
                        ui.horizontal(|ui| {
                            ui.label("🔒 敏感 key:");
                            ui.checkbox(&mut self.edit_draft.sensitive, "MCP 获取需人工审批");
                        });
                        if !self.edit_error.is_empty() {
                            ui.colored_label(egui::Color32::RED, &self.edit_error);
                        }
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if ui.button("💾 保存").clicked() {
                                self.edit_draft.group = Some(self.edit_group_text.clone());
                                self.edit_draft.note = Some(self.edit_note_text.clone());
                                let exp = self.edit_expiry_text.trim().to_string();
                                self.edit_draft.expires_at =
                                    if exp.is_empty() { None } else { Some(exp) };
                                let new_provider = self.edit_draft.provider.clone();
                                let new_alias = self.edit_draft.alias.clone();
                                let edited = self.edit_draft.clone();
                                let mut ok = false;
                                if let Some(v) = self.vault.as_mut() {
                                    match v.rename_or_update_key(
                                        provider,
                                        alias,
                                        &new_provider,
                                        &new_alias,
                                        edited,
                                    ) {
                                        Ok(()) => {
                                            v.save().ok();
                                            ok = true;
                                        }
                                        Err(e) => self.edit_error = e,
                                    }
                                }
                                if ok {
                                    self.edit_error.clear();
                                    self.modal = Modal::None;
                                }
                            }
                            if ui.button("取消").clicked() {
                                self.edit_error.clear();
                                self.modal = Modal::None;
                            }
                        });
                    });
            });
    }

    fn render_add_provider(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::new("add_provider_modal"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(
                ctx.screen_rect().center().x - 200.0,
                ctx.screen_rect().center().y - 180.0,
            ))
            .show(ctx, |ui| {
                egui::Frame::default()
                    .rounding(egui::Rounding::same(8.0))
                    .fill(PANEL_BG).stroke(egui::Stroke::new(1.0, MODAL_BORDER))
                    .show(ui, |ui| {
                        ui.heading("➕ 添加自定义厂商");
                        ui.add_space(10.0);
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.provider_draft.id)
                                .hint_text("ID (可用中文, 如: 我的网关)"),
                        );
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.provider_draft.name)
                                .hint_text("名称 (如: 我的网关)"),
                        );
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.provider_draft.base_url)
                                .hint_text("Base URL (如: http://localhost:3000)"),
                        );
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.provider_draft.health_url)
                                .hint_text("探活 URL (如: {base_url}/v1/models)"),
                        );
                        let auth_names = ["bearer", "x-api-key", "api-key"];
                        let mut auth_idx = auth_names
                            .iter()
                            .position(|a| **a == self.provider_draft.auth_kind)
                            .unwrap_or(0);
                        ui.horizontal(|ui| {
                            ui.label("鉴权方式:");
                            egui::ComboBox::from_id_salt("auth_combo")
                                .selected_text(auth_names[auth_idx])
                                .show_index(ui, &mut auth_idx, auth_names.len(), |i: usize| {
                                    auth_names[i]
                                });
                            self.provider_draft.auth_kind = auth_names[auth_idx].to_string();
                        });
                        if !self.provider_error.is_empty() {
                            ui.colored_label(egui::Color32::RED, &self.provider_error);
                        }
                        ui.add_space(5.0);
                        ui.horizontal(|ui| {
                            if ui.button("💾 保存").clicked() {
                                self.provider_error.clear();
                                let p = self.provider_draft.clone();
                                // 前端校验 (空字段直接拒, 不再静默)
                                if p.id.trim().is_empty() {
                                    self.provider_error = "ID 不能为空".into();
                                } else if p.base_url.trim().is_empty() {
                                    self.provider_error = "Base URL 不能为空".into();
                                } else if let Err(e) = self.pm.add_user(p.clone()) {
                                    self.provider_error = e;
                                } else if let Some(v) = self.vault.as_mut() {
                                    // vault 落库失败要回滚 pm, 保持一致
                                    if let Err(e) = v.add_provider(p.to_config()) {
                                        self.pm.remove_user(&p.id);
                                        self.provider_error = e;
                                    } else if let Err(e) = v.save() {
                                        self.provider_error = format!("保存 vault 失败: {}", e);
                                    }
                                } else {
                                    self.provider_error = "vault 未解锁".into();
                                }
                                // 全部成功才关弹窗 + 清空草稿
                                if self.provider_error.is_empty() {
                                    self.provider_draft = crate::provider::Recipe::empty();
                                    self.modal = Modal::None;
                                }
                            }
                            if ui.button("取消").clicked() {
                                self.modal = Modal::None;
                            }
                        });
                    });
            });
    }

    /// 编辑自定义厂商: id 可改 (改了 vault 里该厂商下所有 key 的 provider 自动重映射)
    fn render_edit_provider(&mut self, ctx: &egui::Context, old_id: &str) {
        // 打开时预填 (只读一次)
        if self.provider_edit_id.as_deref() != Some(old_id) {
            if let Some(v) = self.vault.as_ref() {
                if let Some(p) = v.list_providers().into_iter().find(|p| p.id == old_id) {
                    self.provider_draft = crate::provider::Recipe::from_config(&p);
                }
            }
            self.provider_edit_id = Some(old_id.into());
            self.provider_error.clear();
        }
        egui::Area::new(egui::Id::new("edit_provider_modal"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(
                ctx.screen_rect().center().x - 200.0,
                ctx.screen_rect().center().y - 180.0,
            ))
            .show(ctx, |ui| {
                egui::Frame::default()
                    .rounding(egui::Rounding::same(8.0))
                    .fill(PANEL_BG).stroke(egui::Stroke::new(1.0, MODAL_BORDER))
                    .show(ui, |ui| {
                        ui.heading("✏️ 编辑厂商");
                        ui.label(format!("旧 ID: {}", old_id));
                        ui.add_space(6.0);
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.provider_draft.id)
                                .hint_text("ID (可用中文, 如: 我的网关)"),
                        );
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.provider_draft.name)
                                .hint_text("名称 (如: 我的网关)"),
                        );
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.provider_draft.base_url)
                                .hint_text("Base URL (如: http://localhost:3000)"),
                        );
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.provider_draft.health_url)
                                .hint_text("探活 URL (如: {base_url}/v1/models)"),
                        );
                        let auth_names = ["bearer", "x-api-key", "api-key"];
                        let mut auth_idx = auth_names
                            .iter()
                            .position(|a| **a == self.provider_draft.auth_kind)
                            .unwrap_or(0);
                        ui.horizontal(|ui| {
                            ui.label("鉴权方式:");
                            egui::ComboBox::from_id_salt("edit_auth_combo")
                                .selected_text(auth_names[auth_idx])
                                .show_index(ui, &mut auth_idx, auth_names.len(), |i: usize| auth_names[i]);
                            self.provider_draft.auth_kind = auth_names[auth_idx].to_string();
                        });
                        if !self.provider_error.is_empty() {
                            ui.colored_label(egui::Color32::RED, &self.provider_error);
                        }
                        ui.add_space(5.0);
                        ui.horizontal(|ui| {
                            if ui.button("💾 保存").clicked() {
                                self.provider_error.clear();
                                let p = self.provider_draft.clone();
                                if p.id.trim().is_empty() {
                                    self.provider_error = "ID 不能为空".into();
                                } else if p.base_url.trim().is_empty() {
                                    self.provider_error = "Base URL 不能为空".into();
                                } else if let Some(v) = self.vault.as_mut() {
                                    // vault 先更新 (id 变会重映射 key), 再同步 pm; 失败回滚
                                    let old_config = v
                                        .list_providers()
                                        .into_iter()
                                        .find(|x| x.id == old_id);
                                    match v.update_provider(old_id, p.to_config()) {
                                        Ok(()) => {
                                            if let Err(e) = self.pm.update_user(old_id, p.clone()) {
                                                // pm 失败回滚 vault
                                                if let Some(c) = old_config {
                                                    let _ = v.update_provider(old_id, c);
                                                }
                                                self.provider_error = e;
                                            } else if let Err(e) = v.save() {
                                                self.provider_error = format!("保存 vault 失败: {}", e);
                                            }
                                        }
                                        Err(e) => self.provider_error = e,
                                    }
                                } else {
                                    self.provider_error = "vault 未解锁".into();
                                }
                                if self.provider_error.is_empty() {
                                    self.provider_draft = crate::provider::Recipe::empty();
                                    self.provider_edit_id = None;
                                    self.modal = Modal::None;
                                }
                            }
                            if ui.button("取消").clicked() {
                                self.provider_edit_id = None;
                                self.modal = Modal::None;
                            }
                        });
                    });
            });
    }

    /// 厂商管理: 列出全部厂商 (内置只读, 自定义可编辑/删除)
    fn render_manage_providers(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::new("manage_providers_modal"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(
                ctx.screen_rect().center().x - 280.0,
                ctx.screen_rect().center().y - 220.0,
            ))
            .show(ctx, |ui| {
                egui::Frame::default()
                    .rounding(egui::Rounding::same(8.0))
                    .fill(PANEL_BG).stroke(egui::Stroke::new(1.0, MODAL_BORDER))
                    .show(ui, |ui| {
                        ui.heading("⚙ 厂商管理");
                        ui.label("自定义厂商可编辑/删除; 内置厂商以代码为准, 只读。");
                        ui.add_space(6.0);
                        let vendors: Vec<(String, String, bool, usize)> = match &self.vault {
                            Some(v) => v
                                .list_providers()
                                .into_iter()
                                .map(|p| {
                                    let keys = self
                                        .vault
                                        .as_ref()
                                        .map(|v| v.list_keys().iter().filter(|k| k.provider == p.id).count())
                                        .unwrap_or(0);
                                    (p.id.clone(), p.name.clone(), false, keys)
                                })
                                .collect(),
                            None => Vec::new(),
                        };
                        let mut action: Option<(String, &'static str)> = None;
                        for (id, name, is_builtin, key_count) in &vendors {
                            ui.horizontal(|ui| {
                                ui.label(format!("{} ({})", name, id));
                                ui.label(if *is_builtin { "内置" } else { "自定义" });
                                ui.label(if *key_count > 0 {
                                    format!("{} key", key_count)
                                } else {
                                    "无 key".to_string()
                                });
                                if !*is_builtin {
                                    if ui.button("✏️ 编辑").clicked() {
                                        action = Some((id.clone(), "edit"));
                                    }
                                    let del_btn = ui.button("🗑 删除");
                                    if del_btn.clicked() {
                                        if *key_count > 0 && self.provider_delete_confirm.as_deref() != Some(id.as_str()) {
                                            // 有 key: 先要求确认一并删除
                                            self.provider_delete_confirm = Some(id.clone());
                                        } else {
                                            action = Some((id.clone(), "delete"));
                                        }
                                    }
                                }
                            });
                            if *key_count > 0 && !*is_builtin
                                && self.provider_delete_confirm.as_deref() == Some(id.as_str())
                            {
                                ui.horizontal(|ui| {
                                    ui.label("该厂商有 key，删除将同时删除这些 key。确认?");
                                    if ui.button("✅ 确认删除").clicked() {
                                        action = Some((id.clone(), "delete"));
                                    }
                                    if ui.button("取消").clicked() {
                                        self.provider_delete_confirm = None;
                                    }
                                });
                            }
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui.button("关闭").clicked() {
                                self.provider_delete_confirm = None;
                                self.modal = Modal::None;
                            }
                        });
                        // 执行动作
                        if let Some((id, act)) = action {
                            self.provider_delete_confirm = None;
                            if act == "edit" {
                                self.provider_edit_id = None; // 强制重新预填
                                self.modal = Modal::EditProvider(id);
                            } else {
                                if let Some(v) = self.vault.as_mut() {
                                    match v.remove_provider(&id, true) {
                                        Ok(n) => {
                                            self.pm.remove_user(&id);
                                            let _ = v.save();
                                            self.scan_message =
                                                format!("已删除厂商 {} (并删 {} 条 key)", id, n);
                                        }
                                        Err(e) => self.provider_error = e,
                                    }
                                }
                                self.modal = Modal::ManageProviders;
                            }
                        }
                    });
            });
    }

    /// 修改主密码: 验证旧密码 → 新密码 + 确认 → 重加密整份 vault
    fn render_change_password(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::new("change_password_modal"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(
                ctx.screen_rect().center().x - 220.0,
                ctx.screen_rect().center().y - 180.0,
            ))
            .show(ctx, |ui| {
                egui::Frame::default()
                    .rounding(egui::Rounding::same(8.0))
                    .fill(PANEL_BG).stroke(egui::Stroke::new(1.0, MODAL_BORDER))
                    .show(ui, |ui| {
                        ui.heading("🔑 修改登录密码");
                        ui.label("改密码会用新密码重加密整个 vault，已存密钥不受影响。");
                        ui.add_space(6.0);
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.pw_current)
                                .password(true)
                                .hint_text("当前密码"),
                        );
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.pw_new)
                                .password(true)
                                .hint_text("新密码"),
                        );
                        ui.add_sized(
                            [300.0, 24.0],
                            egui::TextEdit::singleline(&mut self.pw_confirm)
                                .password(true)
                                .hint_text("确认新密码"),
                        );
                        if !self.pw_error.is_empty() {
                            ui.colored_label(egui::Color32::RED, &self.pw_error);
                        }
                        ui.add_space(5.0);
                        ui.horizontal(|ui| {
                            if ui.button("💾 修改").clicked() {
                                self.pw_error.clear();
                                if self.pw_new.is_empty() {
                                    self.pw_error = "新密码不能为空".into();
                                } else if self.pw_new != self.pw_confirm {
                                    self.pw_error = "两次新密码不一致".into();
                                } else if self.pw_new == self.pw_current {
                                    self.pw_error = "新密码不能和旧密码一样".into();
                                } else {
                                    let res = match self.vault.as_mut() {
                                        Some(v) => v.change_password(&self.pw_current, &self.pw_new),
                                        None => Err("vault 未解锁".into()),
                                    };
                                    match res {
                                        // change_password 已写盘并重置 crypto
                                        Ok(()) => {
                                            self.pw_current.clear();
                                            self.pw_new.clear();
                                            self.pw_confirm.clear();
                                            self.modal = Modal::None;
                                        }
                                        Err(e) => self.pw_error = e,
                                    }
                                }
                            }
                            if ui.button("取消").clicked() {
                                self.modal = Modal::None;
                            }
                        });
                    });
            });
    }

    fn render_export(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::new("export_modal"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(
                ctx.screen_rect().center().x - 150.0,
                ctx.screen_rect().center().y - 100.0,
            ))
            .show(ctx, |ui| {
                egui::Frame::default()
                    .rounding(egui::Rounding::same(8.0))
                    .fill(PANEL_BG).stroke(egui::Stroke::new(1.0, MODAL_BORDER))
                    .show(ui, |ui| {
                        ui.heading("📤 导出密钥");
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            ui.label("格式:");
                            ui.selectable_value(&mut self.export_json, true, "JSON");
                            ui.selectable_value(&mut self.export_json, false, "CSV");
                        });
                        ui.add_space(10.0);
                        if let Some(v) = &self.vault {
                            ui.label(&format!("将导出 {} 条密钥 (明文)", v.list_keys().len()));
                        }
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if ui.button("📤 导出").clicked() {
                                if let Some(v) = &self.vault {
                                    let json =
                                        serde_json::to_string_pretty(&v.data).unwrap_or_default();
                                    let output = if self.export_json {
                                        json
                                    } else {
                                        v.list_keys()
                                            .iter()
                                            .map(|k| {
                                                format!(
                                                    "{},{},{},\"{}\"",
                                                    k.provider,
                                                    k.alias,
                                                    k.group.as_deref().unwrap_or(""),
                                                    k.token
                                                )
                                            })
                                            .collect::<Vec<_>>()
                                            .join("\n")
                                    };
                                    ui.output_mut(|o| o.copied_text = output.clone());
                                    self.clip_guard
                                        .arm(&output, self.settings.clipboard_autoclear);
                                    self.modal = Modal::None;
                                }
                            }
                            if ui.button("取消").clicked() {
                                self.modal = Modal::None;
                            }
                        });
                    });
            });
    }

    /// v0.7.7: 从备份还原弹窗 (列 backups/, 选一个 → 安全备份当前 → 替换 vault → 重新解锁)
    fn render_restore(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::new("restore_modal"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(
                ctx.screen_rect().center().x - 240.0,
                ctx.screen_rect().center().y - 200.0,
            ))
            .show(ctx, |ui| {
                egui::Frame::default()
                    .rounding(egui::Rounding::same(8.0))
                    .fill(PANEL_BG)
                    .stroke(egui::Stroke::new(1.0, MODAL_BORDER))
                    .show(ui, |ui| {
                        ui.set_width(480.0);
                        ui.heading("🛡 从备份还原");
                        ui.label("从 backups/ 选一个备份覆盖当前 vault。还原前会先自动备份当前（可回退）。");
                        ui.add_space(8.0);
                        let backups = crate::lifecycle::list_backup_sources();
                        if backups.is_empty() {
                            ui.label("未找到任何备份（backups/ 为空）。");
                        } else {
                            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                                for (label, path) in &backups {
                                    let selected = self.restore_selected.as_ref() == Some(path);
                                    let txt = format!("{}   ({})", label, path.display());
                                    if ui.selectable_label(selected, txt).clicked() {
                                        self.restore_selected = Some(path.clone());
                                        self.restore_confirm = false;
                                        self.restore_msg.clear();
                                    }
                                }
                            });
                        }
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.button("取消").clicked() {
                                self.modal = Modal::None;
                            }
                            let can = self.restore_selected.is_some();
                            let btn = ui.add_enabled(can, egui::Button::new("⚠️ 还原选中"));
                            if btn.clicked() {
                                if self.restore_confirm {
                                    if let Some(src) = self.restore_selected.clone() {
                                        match crate::lifecycle::restore_backup(&src) {
                                            Ok(_) => {
                                                // 换新 vault 文件: 收起内存 vault, 要求重新解锁
                                                self.vault = None;
                                                self.show_unlock = true;
                                                self.password.clear();
                                                self.modal = Modal::None;
                                                self.scan_message = "已从备份还原，请输入主密码解锁".into();
                                            }
                                            Err(e) => self.restore_msg = format!("还原失败: {}", e),
                                        }
                                    }
                                } else {
                                    self.restore_confirm = true;
                                }
                            }
                            if self.restore_confirm {
                                ui.label("⚠️ 再次确认: 将覆盖当前 vault");
                            }
                        });
                        if !self.restore_msg.is_empty() {
                            ui.add_space(6.0);
                            ui.colored_label(egui::Color32::LIGHT_GREEN, &self.restore_msg);
                        }
                    });
            });
    }

    fn render_scan(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::new("scan_modal")).order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(ctx.screen_rect().center().x - 250.0, ctx.screen_rect().center().y - 200.0))
            .show(ctx, |ui| {
                egui::Frame::default().rounding(egui::Rounding::same(8.0)).fill(egui::Color32::from_rgb(35,38,55)).show(ui, |ui| {
                    ui.set_width(500.0);
                    ui.heading("📥 扫描导入"); ui.add_space(10.0);
                    if self.scan_found.is_empty() {
                        ui.label("自动扫描范围 (~/.openclaw, 环境变量, ~/.env, Claude/Codex 配置) 未发现散落的 API key");
                    ui.label("可以在下面手动指定文件夹扫描");
                    } else {
                        ui.label(&format!("发现 {} 个候选 (勾选要导入的):", self.scan_found.len()));
                        ui.add_space(5.0);
                        egui::ScrollArea::vertical()
                            .max_height(300.0)
                            .show(ui, |ui| {
                                egui::Grid::new(egui::Id::new("scan_grid"))
                                    .num_columns(4)
                                    .striped(true)
                                    .show(ui, |ui| {
                                        ui.label("✓"); ui.label("厂商"); ui.label("来源"); ui.label("置信度");
                                        ui.end_row(); // 同上: 表头行必须结束
                                        let mut i = 0;
                                        while i < self.scan_found.len() {
                                            let f = &self.scan_found[i];
                                            if i < self.scan_selected.len() {
                                                ui.checkbox(&mut self.scan_selected[i], "");
                                            } else {
                                                ui.label("");
                                            }
                                            ui.label(&f.provider);
                                            ui.label(&f.source);
                                            ui.colored_label(
                                                if f.confidence == "high" { egui::Color32::GREEN } else { egui::Color32::YELLOW },
                                                f.confidence
                                            );
                                            ui.end_row();
                                            i += 1;
                                        }
                                    });
                            });
                    }
                    ui.add_space(10.0);
                    ui.add_space(5.0);
                    ui.horizontal(|ui| {
                        ui.label("📁 扫描指定文件夹:");
                        ui.add_sized([280.0, 24.0],
                            egui::TextEdit::singleline(&mut self.scan_custom_path).hint_text("粘贴目录路径, 如 D:\\code\\myproject"));
                    });
                    ui.horizontal(|ui| {
                        if ui.button("🔍 扫描此目录").clicked() {
                            // 剥掉首尾空白和引号 (资源管理器「复制为路径」会带引号)
                            let p = self.scan_custom_path.trim()
                                .trim_matches('"').trim_matches('\'')
                                .trim().to_string();
                            if p.is_empty() {
                                self.scan_message = "请先输入目录路径".into();
                            } else {
                                match crate::scanner::scan_dir(&p) {
                                    Ok(f) => {
                                        let n = f.len();
                                        self.scan_found = f;
                                        self.scan_selected = vec![true; n];
                                        self.scan_message = if n == 0 { "此目录未发现 API key (.env/JSON 已扫)".into() } else { format!("发现 {} 个候选", n) };
                                    }
                                    Err(e) => self.scan_message = e,
                                }
                            }
                        }
                        if !self.scan_message.is_empty() {
                            ui.colored_label(egui::Color32::YELLOW, &self.scan_message);
                        }
                    });
                    ui.add_space(5.0);
                    ui.horizontal(|ui| {
                        if ui.button("💾 导入选中").clicked() {
                            let selected: Vec<crate::scanner::FoundKey> = self.scan_found.iter()
                                .enumerate()
                                .filter(|(i, _)| self.scan_selected.get(*i).copied().unwrap_or(false))
                                .map(|(_, f)| crate::scanner::FoundKey {
                                    provider: f.provider.clone(),
                                    alias: f.alias.clone(),
                                    token: f.token.clone(),
                                    source: f.source.clone(),
                                    confidence: f.confidence,
                                })
                                .collect();
                            let existing: Vec<crate::vault::VaultKey> = self.vault.as_ref().map(|v| v.list_keys()).unwrap_or_default();
                            let new_keys: Vec<crate::vault::VaultKey> = crate::scanner::to_vault_keys(&selected, &existing);
                            if let Some(v) = self.vault.as_mut() {
                                for k in new_keys { let _ = v.add_key(k); }
                                v.save().ok();
                            }
                            self.modal = Modal::None;
                        }
                        if ui.button("取消").clicked() { self.modal = Modal::None; }
                    });
                });
            });
    }
}

fn now_ts() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_default()
}

/// 加载中文字体 (微软雅黑), 否则 egui 默认字体渲染中文全是方块
fn setup_chinese_font(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    // Windows 系统字体候选 (按优先级)
    let candidates = [
        "C:\\Windows\\Fonts\\msyh.ttc",    // 微软雅黑 (简体中文)
        "C:\\Windows\\Fonts\\simsun.ttc",  // 宋体
        "C:\\Windows\\Fonts\\segoeui.ttf", // Segoe UI
    ];

    for (i, path) in candidates.iter().enumerate() {
        if let Ok(data) = std::fs::read(path) {
            let name = format!("sysfont-{}", i);
            fonts
                .font_data
                .insert(name.clone(), egui::FontData::from_owned(data));
            // 挂到最前面, 优先于默认 Latin 字体; 拉丁字形缺失时回退默认
            if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                family.insert(0, name.clone());
            }
            if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                family.push(name);
            }
            break;
        }
    }

    ctx.set_fonts(fonts);
}

pub fn run_gui() -> Result<(), String> {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900.0, 600.0])
            .with_min_inner_size([600.0, 400.0])
            .with_title("KeyHub v0.7.3"),
        ..Default::default()
    };
    eframe::run_native(
        "KeyHub v0.7.0",
        opts,
        Box::new(|cc| {
            setup_chinese_font(&cc.egui_ctx);
            Ok(Box::<AppState>::new(AppState::new()))
        }),
    )
    .map_err(|e| format!("GUI failed: {}", e))
}

impl AppState {
    /// B3.1: 审计查询弹窗 (actor/action/key 过滤, 最近 300 条)
    fn render_audit(&mut self, ctx: &egui::Context) {
        let center = ctx.screen_rect().center();
        egui::Area::new(egui::Id::new("audit_modal"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(center.x - 320.0, center.y - 240.0))
            .show(ctx, |ui| {
                egui::Frame::default()
                    .rounding(egui::Rounding::same(8.0))
                    .fill(PANEL_BG).stroke(egui::Stroke::new(1.0, MODAL_BORDER))
                    .show(ui, |ui| {
                        ui.set_width(640.0);
                        ui.set_height(480.0);
                        ui.heading("📜 审计日志");
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label("Actor:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.audit_actor)
                                    .hint_text("mcp/proxy/cli")
                                    .desired_width(80.0),
                            );
                            ui.label("Action:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.audit_action)
                                    .hint_text("get/run/proxy")
                                    .desired_width(80.0),
                            );
                            ui.label("Key:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.audit_key)
                                    .hint_text("provider.alias")
                                    .desired_width(120.0),
                            );
                        });
                        ui.add_space(6.0);
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            let events = crate::audit::query(
                                Some(self.audit_actor.as_str()).filter(|s| !s.is_empty()),
                                Some(self.audit_action.as_str()).filter(|s| !s.is_empty()),
                                Some(self.audit_key.as_str()).filter(|s| !s.is_empty()),
                                300,
                            );
                            if events.is_empty() {
                                ui.label("没有匹配的记录。");
                            }
                            for e in events.iter().rev() {
                                let color = if e.result == "ok" {
                                    egui::Color32::GREEN
                                } else {
                                    egui::Color32::RED
                                };
                                ui.horizontal(|ui| {
                                    ui.colored_label(color, &e.result);
                                    ui.label(&e.ts);
                                    ui.label(format!("{} / {}", e.actor, e.action));
                                    if let Some(k) = &e.key {
                                        ui.label(k);
                                    }
                                    if let Some(d) = &e.detail {
                                        ui.label(d);
                                    }
                                });
                            }
                        });
                        ui.add_space(6.0);
                        if ui.button("关闭").clicked() {
                            self.modal = Modal::None;
                        }
                    });
            });
    }
}

impl AppState {
    /// B1.4: 每 actor (agent) 用量报表弹窗 — 数据开窗时一次性载入 agent_usage_cache
    fn render_agent_usage(&mut self, ctx: &egui::Context) {
        let center = ctx.screen_rect().center();
        egui::Area::new(egui::Id::new("agent_usage_modal"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(center.x - 340.0, center.y - 240.0))
            .show(ctx, |ui| {
                egui::Frame::default()
                    .rounding(egui::Rounding::same(8.0))
                    .fill(PANEL_BG).stroke(egui::Stroke::new(1.0, MODAL_BORDER))
                    .show(ui, |ui| {
                        ui.set_width(680.0);
                        ui.set_height(480.0);
                        ui.heading("🤖 Agent 用量报表 (每 actor)");
                        ui.label("actor = MCP 调用方 agent 名 (B1.1 身份) 或系统组件; 数据来自审计日志");
                        ui.add_space(6.0);
                        if self.agent_usage_cache.is_empty() {
                            ui.label("暂无记录。agent 通过 MCP 取 key (keyhub_get/run) 或代理转发都会按 actor 留账。");
                        }
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            for r in &self.agent_usage_cache {
                                let rate = if r.calls > 0 {
                                    r.ok as f32 / r.calls as f32
                                } else {
                                    0.0
                                };
                                let color = if r.fail == 0 {
                                    egui::Color32::GREEN
                                } else if rate >= 0.7 {
                                    egui::Color32::YELLOW
                                } else {
                                    egui::Color32::RED
                                };
                                ui.horizontal(|ui| {
                                    ui.colored_label(color, &r.agent);
                                    ui.label(format!("调用 {}", r.calls));
                                    ui.label(format!("成功 {}", r.ok));
                                    if r.fail > 0 {
                                        ui.colored_label(
                                            egui::Color32::RED,
                                            format!("失败 {}", r.fail),
                                        );
                                    }
                                    ui.label(format!("最近活动: {}", r.last_ts));
                                });
                                if !r.keys.is_empty() {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label("取材:");
                                        for (k, n) in &r.keys {
                                            ui.label(format!("{} ({})", k, n));
                                        }
                                    });
                                }
                                ui.separator();
                            }
                        });
                        ui.add_space(6.0);
                        if ui.button("关闭").clicked() {
                            self.modal = Modal::None;
                        }
                    });
            });
    }
}

impl AppState {
    /// 关于弹窗 (帮助菜单 > 关于 KeyHub)
    fn render_about(&mut self, ctx: &egui::Context) {
        let center = ctx.screen_rect().center();
        egui::Area::new(egui::Id::new("about_modal"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(center.x - 240.0, center.y - 180.0))
            .show(ctx, |ui| {
                egui::Frame::default()
                    .rounding(egui::Rounding::same(8.0))
                    .fill(PANEL_BG).stroke(egui::Stroke::new(1.0, MODAL_BORDER))
                    .show(ui, |ui| {
                        ui.set_width(480.0);
                        ui.set_height(480.0);
                        ui.heading(format!("🔐 KeyHub v{}", crate::updater::CURRENT_VERSION));
                        ui.label("API Key 管理器 — 本地加密 vault + agent 密钥中枢");
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label("作者: 4208178（GitHub）");
                            if ui.button("⭐ Star 仓库").clicked() {
                                let _ = std::process::Command::new("cmd")
                                    .args(["/C", "start", "", "https://github.com/4208178/keyhub-oss"])
                                    .spawn();
                            }
                        });
                        ui.add_space(6.0);
                        ui.label("你的 key 只以密文存于 vault.json; 程序与 agent 使用时才取出。");
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label("• 全程审计 (actor/action/key, 不记值)");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label("• 敏感 key 取用需人工审批");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label("• 复制到剪贴板的 key 30 秒自动清除");
                        });
                        ui.add_space(8.0);
                        // v0.7.5: 更新状态 + 检查/升级
                        let status = self.update.status.lock().map(|g| g.clone()).unwrap_or_else(|_| String::new());
                        let status_disp = if status.is_empty() { "检查中…".to_string() } else { status };
                        ui.label(format!("ℹ 更新: {}", status_disp));
                        let newer = self.update.info.lock().ok().and_then(|g| g.clone());
                        let show_upgrade = newer
                            .as_ref()
                            .map(|r| crate::updater::is_newer(&r.version, crate::updater::CURRENT_VERSION))
                            .unwrap_or(false);
                        ui.horizontal(|ui| {
                            if ui.button("🔄 检查更新").clicked() {
                                spawn_update_check(self.update.clone());
                            }
                            if show_upgrade {
                                if let Some(r) = &newer {
                                    if ui.button(format!("⬆ 升级 v{}", r.version)).clicked() {
                                        let (u, m, run) = (
                                            self.update.clone(),
                                            self.upgrade_msg.clone(),
                                            self.upgrade_running.clone(),
                                        );
                                        start_upgrade(u, m, run);
                                    }
                                }
                            }
                        });
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if ui.button("📖 使用手册").clicked() {
                                let manual = crate::app_dir().join("KeyHub日常使用手册.md");
                                if manual.exists() {
                                    let _ = std::process::Command::new("cmd")
                                        .args(["/C", "start", "", &manual.to_string_lossy()])
                                        .spawn();
                                } else {
                                    self.scan_message = format!("未找到手册: {}", manual.display());
                                }
                            }
                            if ui.button("关闭").clicked() {
                                self.modal = Modal::None;
                            }
                        });
                    });
            });
    }
}
