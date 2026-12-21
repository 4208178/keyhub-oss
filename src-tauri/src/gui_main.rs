// gui_main.rs — Windows 子系统入口 (无控制台窗口)
// 与 main.rs 共用全部逻辑, 仅链接子系统不同:
//   keyhub.exe      → console 子系统 (CLI/MCP/代理 需要终端输出)
//   keyhub-gui.exe → windows 子系统 (纯 GUI, 双击无黑窗)
#![windows_subsystem = "windows"]

include!("main.rs");
