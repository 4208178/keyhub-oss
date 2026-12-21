# KeyHub 路线图 — B 路：Agent 密钥中枢

> 定位：AI agent 用 API key，但**永远不持有明文**。集中控制、全程审计、可轮换。
> 复盘日期：2026-12-17。当前版本 v0.7.0 (客户端注入完成, ROADMAP 功能项全部完成)。

## 差异化壁垒（守住的）

MCP 取 key + 代理注入 + 审计——通用密码管理器（Bitwarden/1Password/KeePass）三者都没有。
主战场：大模型生态纵深（厂商 recipe、额度、多 key 轮换）+ agent 集成。
明确**不做**：Web UI、云同步、浏览器自动填充、移动端、通用密码管理（表单填充等）。

## 阶段总览

```
v0.4 成熟收尾 ──→ B1 MCP 深化 ──→ B2 代理增强 ──→ B3 生命周期与审计
 (基础可靠)      (agent 侧控制)   (流量侧控制)     (运营闭环)
```

依赖关系：审计持久化（v0.4）是 B1/B2/B3 所有统计功能的地基，必须最先做。

---

## v0.4 成熟收尾（约 2-3 天）

| # | 项 | 验收标准 |
|---|----|---------|
| 4.1 | 内置服务 recipe：GitHub / npm / HuggingFace / Cloudflare / Telegram / Gemini / Groq | 加 key 即可用；GitHub 探活打 `/rate_limit` 返回真实限额 |
| 4.2 | 审计日志持久化 | MCP get/run、代理转发、导出、扫描导入都写 `logs/audit.log`，结构化行含 ts/actor/action/key/result |
| 4.3 | 剪贴板 30s 自动清除 | GUI 复制 token 后倒计时，30s 自动清（可关闭） |
| 4.4 | 额度查询 ✅ (2026-12-16) | DeepSeek `/user/balance` + Moonshot `/users/me/balance` GUI 显示剩余额度；SiliconFlow 余额 API 已于 2026-08-14 全球退役（410 无替代），不显示入口；OpenAI 等订阅制同样无入口 |
| 4.5 | GUI 探活并发化 | 10 把 key 同时探，总耗时 ≈ 最慢的一把 |
| 4.6 | 工程债 | 删 web.rs 死代码；修 CLI `--token` 解析；警告清零 |

## B1 MCP 深化 — agent 侧控制（约 1 周）

| # | 项 | 设计 | 验收标准 |
|---|----|------|---------|
| B1.1 | Agent 身份 + scope 授权 ✅ (2026-12-16) | 配置文件声明 agent id + 允许的 (provider, alias) 白名单；keyhub_get/run 调用时校验 | 未授权 key 返回 error；越权访问记审计 |
| B1.2 | 临时 key（TTL 令牌）✅ (2026-12-16) | 代理签发 `kht_` 前缀短期令牌，agent 持令牌走代理，TTL 过期即废 | 令牌到期后代理返回 401；可配置 TTL |
| B1.3 | 审批流 ✅ (2026-12-16) | 敏感 key（GUI 标记）被 get 时返回 pending + GUI 弹窗，批准后才返回明文 | 未批准拿不到明文；全程留痕 |
| B1.4 ✅ (2026-12-17) | 每 agent 用量统计 | 审计日志按 actor 聚合（调用/成败/取材 key/最近活动） | CLI `agent-usage` + GUI 🤖 报表弹窗 |

## B2 代理增强 — 流量侧控制（约 1 周）

| # | 项 | 设计 | 验收标准 |
|---|----|------|---------|
| B2.1 | 多 key 负载均衡 | 同 provider 多 key 时 round-robin（可切 LRU）分散请求 | 连续 10 次请求均匀分布到 2+ 把 key |
| B2.2 | 故障转移 | 上游 429/401/5xx 自动换下一把 key 重试（次数可配） | 第一把失效时业务无感 |
| B2.3 | 流式响应透传 | SSE chunked 转发（chat completions stream:true） | 流式输出逐字到达，无缓冲卡顿 |
| B2.4 | 用量计量 | 按 key 统计请求数/字节/（可解析时）token 数 | GUI 展示每把 key 今日用量 |

## B3 生命周期与审计闭环（约 3-5 天）

| # | 项 | 设计 | 验收标准 |
|---|----|------|---------|
| B3.1 | 审计查询界面 | 日志按 actor/action/key/时间过滤展示 | GUI 可翻页查最近 1000 条 |
| B3.2 | 到期/轮换提醒 | key 标注 expires_at，GUI 临期高亮（7 天内变黄） | 到期日可见且醒目 |
| B3.3 | 探活历史趋势 | 保留最近 N 次结果，GUI 显示成功率 | 趋势图或数字概览 |
| B3.4 | 备份提醒 | vault.json 变更后 N 天未导出加密备份 → GUI 横幅提醒 | 可配置天数，一键导出 |

## 客户端注入（穿插项，v0.4 后任意时点）

把 vault 里的 key 一键写入 Codex / Claude Code / Hermes 的 env 配置 ✅ (2026-12-17, v0.7.0): `keyhub inject <provider> [alias]` 写 Windows 用户环境变量 (setx); 默认 dry-run, 已有值拒绝覆盖 (--force), `--revert` 删除; 账本 injections.json (只记身份, gitignored); 全程审计不留值; e2e 十项全过。

---

## 当前待办池（按优先级）

1. ~~v0.4 剩余: 4.6 工程债~~ ✅ (12ee97e, 2026-12-17)
2. B1.3 审批流 ✅ → B1.1 scope ✅ → B1.2 临时 key ✅（均 2026-12-16 完成, 卡 t_cc0e2783）
3. B1.4 每 agent 用量统计 ✅（2026-12-17, v0.6.0）
4. B2.2 故障转移 ✅ + B2.1 负载均衡 ✅ → B2.3 流式 ✅（均 2026-12-17, 46d9b57）
5. B3 全项 ✅（2026-12-17, eb96a2f）→ 客户端注入 ✅（2026-12-17, v0.7.0）
6. 使用说明书 ✅（2026-12-17, v0.7.0, skill: software-usage-guides 两份制 — 日常精简 + 详细设置拆分; GUI ❓ 帮助按钮）
7. **剩余唯一项：GUI 模态框视觉验证**（添加/编辑/扫描/导出/审计/Agent 用量弹窗逐个过目 — 功能均已实现，需人眼确认交互）

## 复盘节奏

每完成一个阶段：更新 STATUS.md + 本文档勾选 + git commit（keyhub vX.Y.Z: ...）。
每月一次：对照本文档检查是否偏离主战场（agent 集成）或滑向通用密码管理器。