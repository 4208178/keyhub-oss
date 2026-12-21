# KeyHub MCP Server 接入指南

KeyHub 自带 MCP server (`keyhub mcp`)，让你的 AI agent（Claude Code / Hermes / Codex）按需获取 API key，**明文 token 不经过 agent 的配置文件**，只在调用时通过 stdio 传递。

## 启动前提

MCP server 从环境变量 `KEYHUB_PASSWORD` 读主密码（懒解锁：第一次调用工具时才读）。

## Claude Code 接入

在 `~/.claude/settings.json` 或项目的 `.mcp.json` 加：

```json
{
  "mcpServers": {
    "keyhub": {
      "command": "D:\\hermes-work\\projects\\keyhub\\portable\\keyhub.exe",
      "args": ["mcp"],
      "env": {
        "KEYHUB_PASSWORD": "你的主密码"
      }
    }
  }
}
```

或者在 Claude Code 里直接：
```bash
claude mcp add keyhub --env KEYHUB_PASSWORD=你的主密码 -- "D:\hermes-work\projects\keyhub\portable\keyhub.exe" mcp
```

## Hermes 接入

Hermes 的 MCP 配置（tool 配置）：
```yaml
mcp_servers:
  keyhub:
    command: "D:\\hermes-work\\projects\\keyhub\\portable\\keyhub.exe"
    args: ["mcp"]
    env:
      KEYHUB_PASSWORD: "你的主密码"
```

## 提供的 6 个工具

| 工具 | 作用 | 明文返回? |
|------|------|----------|
| `keyhub_list` | 列出所有 key（脱掩码，敏感 key 带 🔒 标记） | 否 |
| `keyhub_get` | 取单个 key 的明文（敏感 key 需审批，见下） | **是**（有审计日志） |
| `keyhub_health` | 探活所有 key | 否 |
| `keyhub_run` | 注入 key 到 env 跑命令，明文不进 agent 上下文 | 命令输出 |
| `keyhub_providers` | 列出支持的厂商 | 否 |
| `keyhub_mint_temp_key` | 签发 `kht_` 临时令牌（默认 15 分钟过期），持令牌走 localhost 代理等价于真 key | 仅令牌本身（不含真 key） |

## 安全设计

- `keyhub_run` 是最安全的用法：agent 说"用 openai 的 test-key 跑 `curl ...`"，
  key 由 keyhub 注入到子进程环境变量，**agent 从头到尾看不到明文**
- `keyhub_get` 会把明文返回给 agent，每次调用都写审计日志（`logs/audit.log`，
  actor = agent id）：`{"actor":"claude-code","action":"get","key":"openai.test-key","result":"ok"}`
- 建议：优先让 agent 用 `keyhub_run`，只在对密钥做逻辑判断时用 `keyhub_get`

## agent 身份与 scope（B1.1）

MCP `initialize` 时客户端声明的 `clientInfo.name` 就是 agent 身份（未声明则记为
`unknown`）。在 keyhub 配置目录写 `agents.json` 定义每个 agent 能访问的
(provider, alias) 白名单（alias 支持 `*`）：

```json
{
  "agents": {
    "claude-code": { "allow": [["deepseek", "main"], ["openai", "*"]] }
  }
}
```

**fail-closed： agents.json 未配置、或 agent 不在名单、或 (provider, alias) 不在名单，
`keyhub_get` / `keyhub_run` / `keyhub_mint_temp_key` 一律拒绝并记审计。**
用 `keyhub agents` 查看当前白名单（未配置时直接给出可复制的模板）。

## 敏感 key 审批流（B1.3）

在 GUI 添加/编辑 key 时勾选"🔒 敏感 key"（或 CLI：`keyhub sensitive <provider> <alias> on`）。
agent 通过 MCP 取这把 key 时：

1. 首次调用返回 `{"status":"pending","request_id":"apr_xxxx"}`，GUI 弹出审批窗
   （列出密钥、请求方 agent、时间，可批准/拒绝；也可用 CLI `keyhub approvals` +
   `keyhub approve/reject <request_id>`）
2. 批准后，agent 带同一 `request_id` 再取即返回明文
3. 拒绝后该 `request_id` 失效；每次 requested/approved/rejected/released 都写审计

## 临时令牌走代理（B1.2）

`keyhub_mint_temp_key` 签发 `kht_` 前缀的 HMAC 签名 TTL 令牌（默认 15 分钟）后，
agent 把 `base_url` 指向本地代理并带上令牌即可，**全程不见真 key**：

```bash
curl -H "Authorization: Bearer ***" \
  http://localhost:17892/openai/v1/chat/completions
```

代理验签通过才注入真 key；令牌到期 → 401，伪造 → 401，provider 不匹配 → 403。

## 手动测试

```bash
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
  | KEYHUB_PASSWORD=*** keyhub.exe mcp
```