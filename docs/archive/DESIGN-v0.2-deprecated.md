# KeyVault — 综合 API Key 管理桌面工具设计

> ⚠️ **已过期/被取代（Deprecated / Superseded）** — 本文档描述早期的「KeyVault」设计（Tauri v2 + Python CLI + Web 前端），该方案**未实现**；当前 KeyHub 实际为 **Rust/egui 桌面应用 + CLI + MCP/代理/生命周期**（见 README / STATUS）。仅作历史参考，请勿按本文实现。

## 来源项目功能提取

| 来源项目 | 提取的核心能力 | 实现方式 |
|---------|--------------|---------|
| **apim-cli** (Rust) | 多厂商 API key CRUD、健康检查、额度查询、TUI+CLI 双模式、recipe 配置系统 | Tauri 后端 + Python CLI |
| **ApiVault-3** (Tauri) | Tauri v2 桌面、AES-256-GCM 加密、便携 vault.json、恢复短语、剪贴板自动清除 | 直接复用架构 |
| **shush** (PowerShell) | Windows Credential Manager 存储、子进程 env 注入、代理模式 | 集成为可选后端 |
| **OpenKeylet** (Tauri) | MCP server 26 工具、零明文设计、自动脱敏、双仓库同步 | MCP 集成 |
| **keypaste** (C#) | KeePass KDBX 兼容、项目级 .env 替代、agent 审批系统 | 数据格式兼容 |
| **concealer** (Python) | SOPS/age 加密、多维度作用域(tenant/project/env/repo)、审计日志 | CLI + MCP 参考 |

## 架构设计

```
keyvault/
├── src-tauri/          # Rust 后端 (Tauri v2)
│   ├── src/
│   │   ├── main.rs          # 入口
│   │   ├── vault.rs         # vault.json 加密存储 (AES-256-GCM + PBKDF2)
│   │   ├── providers.rs     # 厂商/provider 管理 (从 apim-cli recipe 系统)
│   │   ├── health.rs        # 健康检查 + 额度查询 (从 apim-cli)
│   │   ├── mcp.rs           # MCP server (从 OpenKeylet/concealer)
│   │   ├── env_inject.rs    # 项目 .env 注入 (从 keypaste/shush)
│   │   └── audit.rs         # 审计日志 (从 concealer)
│   └── Cargo.toml
├── src/                # 前端 (HTML/CSS/JS, 从 ApiVault-3)
│   ├── index.html
│   ├── app.js
│   ├── crypto.js         # Web Crypto API 加密原语
│   └── style.css
├── cli/                # Python CLI (从 concealer/apim-cli)
│   ├── keyvault.py       # 主入口
│   ├── commands/         # 子命令
│   └── requirements.txt
├── vault.json          # 加密的 vault 数据 (便携, U盘可带)
└── README.md
```

## 功能清单

### 核心 (必须有)
- [x] AES-256-GCM 加密 vault，PBKDF2 密钥派生
- [x] 恢复短语 (BIP39, 从 ApiVault-3)
- [x] 多厂商 API key 管理 (provider → alias → token)
- [x] 健康检查 (从 apim-cli recipe 系统)
- [x] 额度/余额查询 (从 apim-cli)
- [x] 剪贴板自动清除 30s (从 ApiVault-3)
- [x] 值显示 30s 自动重新遮蔽 (从 ApiVault-3)

### 桌面 GUI (Tauri)
- [x] 主界面: 厂商列表 + key 表格
- [x] 添加/编辑/删除 key
- [x] 搜索过滤
- [x] 复制到剪贴板 (带自动清除)
- [x] 恢复短语生成与验证
- [x] 设置: 修改主密码、导出/导入

### CLI (Python)
- [x] `keyvault ls [provider]` — 列出 key
- [x] `keyvault add <provider> <alias>` — 添加 key (stdin)
- [x] `keyvault rm <provider> <alias>` — 删除 key
- [x] `keyvault health [provider]` — 健康检查
- [x] `keyvault quota [provider]` — 额度查询
- [x] `keyvault run -- <cmd>` — 注入 env 运行命令 (从 shush)
- [x] `keyvault export` — 导出明文 (需确认)
- [x] `keyvault import` — 导入 vault

### MCP Server (AI Agent 集成)
- [x] `keyvault_list` — 列出可用 key (不含明文)
- [x] `keyvault_get` — 获取单个 key (需审批)
- [x] `keyvault_run` — 运行命令并注入 key (明文不进上下文)
- [x] `keyvault_add` — 添加新 key
- [x] `keyvault_health` — 健康检查

### 高级 (可选)
- [ ] Windows Credential Manager 后端 (从 shush)
- [ ] 项目级 .env 替代 (从 keypaste)
- [ ] 双仓库同步 (从 OpenKeylet)
- [ ] 审计日志 (从 concealer)
- [ ] TUI 模式 (从 apim-cli)

## 数据模型

```json
{
  "version": 2,
  "salt": "base64...",
  "iterations": 100000,
  "verify_hash": "base64...",
  "recovery_salt": "base64...",
  "recovery_hash": "base64...",
  "providers": {
    "openai": {
      "name": "OpenAI",
      "base_url": "https://api.openai.com/v1",
      "health_path": "/models",
      "quota_script": null,
      "keys": [
        {
          "alias": "main",
          "group": "production",
          "encrypted": {
            "iv": "base64...",
            "data": "base64..."
          },
          "created_at": "2026-12-14T...",
          "last_used": null
        }
      ]
    }
  }
}
```

## 技术选型理由

| 决策 | 选择 | 理由 |
|------|------|------|
| 桌面框架 | Tauri v2 | 2.7MB 便携(从 ApiVault-3 验证), 无 Electron 膨胀 |
| 加密 | Web Crypto API | PBKDF2 + AES-256-GCM, 浏览器原生, 无外部依赖 |
| CLI | Python | 易扩展, concealer 同款, 用户已有 Python 环境 |
| MCP | stdio JSON-RPC | OpenKeylet/concealer 同款, AI agent 标准接口 |
| 数据格式 | vault.json | 便携, U盘可带, 明文不进 repo |
