# KeyHub

**面向 AI Agent 时代的本地 API Key 管理器** — 加密存储、探活、CLI + 桌面 GUI，并让 AI Agent「用得到 key，但拿不到明文」。

> 状态：开发中（v0.7.x）。许可证待定（见下方 License）。

## 解决什么问题

手上一堆 LLM / SaaS API Key（OpenAI、DeepSeek、智谱、硅基流动、Moonshot、NVIDIA NIM……），散落各处在 `.env`、配置文件、剪贴板里：

- 明文躺在磁盘上，泄露风险高
- Agent（Codex / Claude Code / 自建 MCP 客户端）要直接持有明文 key 才能干活
- 哪把 key 还能用、余额多少、谁在用，全无审计

KeyHub 把 key 收进一个**本地加密 vault**，程序与 Agent 用的时候才解密取出，全程留审计。

## 核心特性

| 能力 | 说明 |
|---|---|
| 🔐 加密存储 | AES-256-GCM + master password，`vault.json` 只存密文，明文永不落盘 |
| 🏷 厂商管理 | 18 家内置 recipe（含 DeepSeek / 智谱 / 硅基流动 / Moonshot / NVIDIA / 讯飞星火等）+ 自定义厂商 |
| 💓 并发探活 | 多 key 并发 HTTP 探活，快速定位失效 key |
| 💰 余额查询 | 对有余额 API 的厂商（DeepSeek / Moonshot 等）查额度 |
| 🖥 CLI + GUI | 命令行 + 原生 egui 桌面界面（Windows / macOS / Linux） |
| 🤖 MCP Server | stdio JSON-RPC，Agent 按需取 key，**明文不进模型上下文** |
| 🔀 本地代理 | localhost 反向代理注入 key 转发，Agent 不持有明文 |
| ✅ 敏感 key 审批 | 敏感 key 被取用需人工批准（approve / reject） |
| 📜 审计日志 | actor / action / key / 结果全程留痕（不记 token 值） |
| 🧩 Agent scope | Agent 身份白名单 + 临时令牌（HMAC 签名、短时效） |
| 📥 扫描导入 | 扫描本机散落的 key（`.env` / 各工具配置）一键导入 |
| ⏱ 剪贴板自清 | 复制到剪贴板的 key 30 秒自动清除 |

## 为什么和别的不一样

- **Agent 原生**：MCP + 本地代理 + 审批 + scope + 审计，是冲着「让 AI Agent 安全用 key」设计的，不只是个密码本。
- **中文厂商友好**：内置 DeepSeek / 智谱 / 硅基流动 / Moonshot / 讯飞 / NVIDIA NIM 等国内常用服务。
- **本地优先**：数据不出本机，无云、无账号、无订阅，便携单文件 vault。

## 构建

需要 Rust（稳定版）与对应平台的链接器。

```bash
cd src-tauri
cargo build --release
```

产物：
- `keyhub` — CLI / MCP / 代理（console）
- `keyhub-gui` — 桌面 GUI（无控制台窗口）

> Windows 若用 GNU toolchain，请确认链接器可用；本项目在 x86_64-pc-windows-gnu 下验证。

## 使用

```bash
export KEYHUB_PASSWORD=***        # master password（不设则交互式输入）

keyhub list                              # 列出所有密钥（掩码）
keyhub add deepseek main sk-xxx          # 添加
keyhub probe deepseek                    # 探活
keyhub balance deepseek                  # 查余额
keyhub export --format json              # 导出
keyhub gui                               # 打开桌面 GUI
keyhub mcp                               # 启动 MCP server（stdio）
keyhub proxy 17892                       # 启动本地代理（注入 key 转发）
```

完整命令与 MCP / 代理接入见 `docs/`。

## 架构

```
src-tauri/src/
├── main.rs        入口：CLI / GUI / MCP / proxy 分支
├── vault.rs       加密存储（AES-256-GCM + PBKDF2）
├── provider.rs    厂商管理（内置 recipe + 自定义）
├── probe.rs       并发探活
├── balance.rs     余额/额度查询
├── mcp.rs         MCP server
├── proxy.rs       本地反向代理（key 注入）
├── approval.rs    敏感 key 审批流
├── temptoken.rs   临时令牌（HMAC）
├── agents.rs      Agent scope 白名单
├── audit.rs       审计日志
├── clipboard.rs   剪贴板自动清除
├── scanner.rs     本机 key 扫描导入
├── injector.rs    环境变量注入
├── lifecycle.rs   备份/到期提醒
├── cli.rs / gui.rs / gui_main.rs   命令行与 GUI
```

## 致谢（功能参考）

设计与实现参考了以下开源项目（均保留各自许可，未随本仓库分发）：

- [apim-cli](https://github.com/) — CLI + 厂商 recipe + 探活
- [ApiVault-3](https://github.com/) — 加密 vault + 桌面 GUI
- [keypaste](https://github.com/) — MCP bridge（Agent 按需取 key）
- [OpenKeylet](https://github.com/) — 本地 MCP 凭据中继
- [shush](https://github.com/) — env 注入 + 本地代理

## License

**自研/专有（Proprietary，保留所有权利）**。本项目为自研软件，版权归著作权人所有；未经书面许可，不得复制、修改、分发、改编或用于商业用途。

本仓库代码自研；文中参考的第三方项目（apim-cli / ApiVault-3 / keypaste / OpenKeylet / shush 等）均为其各自著作者的独立作品，未随本仓库分发，其许可与各自仓库为准。

## 安全说明

- `vault.json`、master password、salt、运行时状态文件均在 `.gitignore` 中，**不会提交**。
- 审计日志只记录 actor / action / key 标识与结果，**不记录 token 明文**。
- 请勿将真实 `vault.json` 或任何密钥提交到版本库。