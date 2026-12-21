# KeyHub 本地代理使用指南

localhost 反向代理：**AI agent 用 API 但完全不持有明文 key**。

## 原理

```
agent 请求 → http://localhost:17892/<provider>/<原路径>
              ↓
        KeyHub 代理: 从 vault 取该厂商的 key，注入鉴权头
              ↓
        转发到真实 API (如 https://api.deepseek.com)
              ↓
        响应原路返回 agent
```

agent 的配置里只有 `http://localhost:17892` 这一个地址，没有任何密钥。

## 启动

```bash
keyhub.exe proxy           # 默认端口 17892
keyhub.exe proxy 9000      # 指定端口
```

需要 `KEYHUB_PASSWORD` 环境变量（启动时解锁 vault）。

## agent 侧配置示例

任何支持自定义 base_url 的客户端，把 base_url 改成：

```
http://localhost:17892/deepseek/v1
```

以 DeepSeek 为例（原本是 `https://api.deepseek.com/v1`）。请求时**不需要**带 API key。

## 多 key 选择

| 方式 | 行为 |
|------|------|
| 不指定 | 该厂商的第一把 key |
| 请求头 `X-KeyHub-Alias: 别名` | 用指定别名的那把 |

```bash
curl http://localhost:17892/openai/v1/models \
  -H "X-KeyHub-Alias: 备用key"
```

## 安全特性

- 只监听 `127.0.0.1`，不对局域网开放
- 每次转发都写审计日志（stderr）：
  ```
  [keyhub-proxy] AUDIT: POST /v1/chat/completions -> https://api.deepseek.com (key=deepseek.main)
  ```
- 客户端自带的 `Authorization` 头会被覆盖，防止绕过 vault
- `x-keyhub-*` 自定义头不会透传给上游

## 实测验证（2026-12-15）

```bash
$ curl -s http://localhost:17892/deepseek/v1/models
{"error":{"message":"Authentication Fails, Your api key: ****5555 is invalid ..."}}
```

DeepSeek 的错误信息里出现了注入 key 的后缀 `****5555` —— 证明鉴权头确实由代理注入并送达上游，而客户端请求本身没带任何密钥。

## 支持的内置厂商

openai / deepseek / anthropic / siliconflow / zhipu / moonshot / minimax / openrouter
（自定义厂商也可用，base_url 决定转发目标）