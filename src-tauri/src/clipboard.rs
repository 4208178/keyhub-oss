// clipboard.rs — 剪贴板 30s 自动清除 (roadmap v0.4 第 4.3 项)
// 设计:
//   GUI 复制 token (或导出明文) 后布防 30s; egui 无计时器, 由 GUI 主循环
//   request_repaint_after(1s) 驱动, 到点后经 arboard 真正清空系统剪贴板。
//   - 清除前先比对剪贴板当前内容: 只有仍是我们写入的原文才清,
//     期间用户复制了新内容则不碰 (礼貌边界)。
//   - 开关由 settings.json 的 clipboard_autoclear 控制 (默认开启)。
//   - arboard 直接用 lock 里已有的版本 (egui-winit 传递依赖), 不新增下载。
//   - 倒计时判断全部提供 *_at(now) 注入时间轴的形式, 单测不真睡 30s。
//   - 依赖: egui 0.29 的 PlatformOutput::copied_text 空串会被忽略
//     (egui-winit: if !copied_text.is_empty()), 无法靠它清空剪贴板,
//     必须直接调 arboard::Clipboard::clear() (→ Windows EmptyClipboard)。

use std::time::{Duration, Instant};

/// 自动清除倒计时 (秒)
pub const AUTOCLEAR_SECS: u64 = 30;

/// 剪贴板布防状态机: 记“到点清”与“布防时写入的原文”
#[derive(Debug, Default)]
pub struct ClipboardGuard {
    deadline: Option<Instant>,
    /// 布防时写入剪贴板的内容 (到期只清与它一致的剪贴板)
    armed_text: String,
}

impl ClipboardGuard {
    pub fn new() -> Self {
        ClipboardGuard {
            deadline: None,
            armed_text: String::new(),
        }
    }

    /// 复制成功后调用; enabled=false (设置关闭) 时不布防
    pub fn arm(&mut self, text: &str, enabled: bool) {
        self.arm_at(text, enabled, Instant::now());
    }

    /// 同 arm, 时间点由调用方注入 (单测用)
    pub fn arm_at(&mut self, text: &str, enabled: bool, at: Instant) {
        self.deadline = None;
        self.armed_text.clear();
        if enabled {
            self.armed_text = text.to_string();
            self.deadline = Some(at + Duration::from_secs(AUTOCLEAR_SECS));
        }
    }

    /// 撤销布防 (已清除 / 被替换 / 锁定 vault 时)
    pub fn disarm(&mut self) {
        self.deadline = None;
        self.armed_text.clear();
    }

    pub fn is_pending(&self) -> bool {
        self.deadline.is_some()
    }

    /// 给定时刻是否已到清除时间
    pub fn is_due_at(&self, now: Instant) -> bool {
        match self.deadline {
            Some(d) => now >= d,
            None => false,
        }
    }

    /// 给定时刻的剩余秒数 (向上取整, 复制瞬间显示 30)
    pub fn remaining_secs_at(&self, now: Instant) -> Option<u64> {
        self.deadline
            .map(|d| d.saturating_duration_since(now).as_secs_f32().ceil() as u64)
    }

    pub fn remaining_secs(&self) -> Option<u64> {
        self.remaining_secs_at(Instant::now())
    }

    /// 布防时写入的内容 (到期比对用)
    pub fn armed_text(&self) -> &str {
        &self.armed_text
    }
}

/// 真正清空系统剪贴板 (arboard::Clipboard::clear → Windows EmptyClipboard)
pub fn clear_clipboard() -> bool {
    match arboard::Clipboard::new() {
        Ok(mut cb) => cb.clear().is_ok(),
        Err(_) => false,
    }
}

/// 读取系统剪贴板当前文本 (无法读取或为空返回 None)
pub fn clipboard_text() -> Option<String> {
    let mut cb = arboard::Clipboard::new().ok()?;
    match cb.get_text() {
        Ok(t) if t.is_empty() => None,
        Ok(t) => Some(t),
        Err(_) => None,
    }
}

/// 到期执行: 剪贴板仍是我们写入的原文才清, 否则保留 (礼貌边界)
/// 返回是否执行了清除
pub fn tick(guard: &mut ClipboardGuard) -> bool {
    tick_at(guard, Instant::now())
}

/// 同 tick, 时间点注入 (单测用)
pub fn tick_at(guard: &mut ClipboardGuard, now: Instant) -> bool {
    if !guard.is_due_at(now) {
        return false;
    }
    let armed = guard.armed_text().to_string();
    let still_ours = clipboard_text().as_deref() == Some(armed.as_str());
    if still_ours {
        clear_clipboard();
    }
    guard.disarm();
    still_ours
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arm_only_when_enabled() {
        let mut g = ClipboardGuard::new();
        g.arm("sk-secret", false);
        assert!(!g.is_pending(), "开关关闭时不布防");
        assert!(!g.is_due_at(Instant::now()));
        assert!(g.remaining_secs().is_none());

        g.arm("sk-secret", true);
        assert!(g.is_pending());
        assert!(!g.is_due_at(Instant::now()), "刚布防不应到期");
        assert_eq!(g.remaining_secs(), Some(AUTOCLEAR_SECS));
    }

    #[test]
    fn due_at_injected_time() {
        let mut g = ClipboardGuard::new();
        let t0 = Instant::now();
        g.arm_at("sk-x", true, t0);
        assert!(!g.is_due_at(t0 + Duration::from_secs(29)));
        assert!(g.is_due_at(t0 + Duration::from_secs(30)));
        assert_eq!(g.remaining_secs_at(t0 + Duration::from_secs(29)), Some(1));
        assert_eq!(g.remaining_secs_at(t0 + Duration::from_secs(30)), Some(0));
    }

    #[test]
    fn disarm_cancels() {
        let mut g = ClipboardGuard::new();
        g.arm("sk-x", true);
        g.disarm();
        assert!(!g.is_pending());
        assert!(!g.is_due_at(Instant::now()));
        assert_eq!(g.armed_text(), "");
    }

    #[test]
    fn rearm_resets_timer() {
        let mut g = ClipboardGuard::new();
        let t0 = Instant::now();
        g.arm_at("a", true, t0);
        g.arm_at("b", true, t0 + Duration::from_secs(20));
        assert!(
            !g.is_due_at(t0 + Duration::from_secs(30)),
            "重新布防应重置倒计时"
        );
        assert!(g.is_due_at(t0 + Duration::from_secs(50)));
        assert_eq!(g.armed_text(), "b");
    }

    #[test]
    fn tick_at_disarms_when_due() {
        // 到期后 tick: 剪贴板内容可能已被用户替换 (单测环境无剪贴板会话,
        // clipboard_text 返回 None ≠ 原文) → 一律撤防, 不影响真实清除语义
        let mut g = ClipboardGuard::new();
        let t0 = Instant::now();
        g.arm_at("sk-x", true, t0);
        let _cleared = tick_at(&mut g, t0 + Duration::from_secs(31));
        assert!(!g.is_pending(), "tick 后必须撤防, 不会重复清");
    }
}
