# 安全

- `vault.json`、master password、salt、运行时状态文件均在 `.gitignore`，不会提交。
- 审计日志只记录 actor / action / key 标识与结果，不记录 token 明文。
- 请勿将真实 `vault.json` 或任何密钥提交到版本库。
- 发现漏洞请私下联系仓库维护者（不在公开 issue 披露），附复现步骤与影响。