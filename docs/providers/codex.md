# Codex

---

## English

### Overview

OpenQuota tracks ChatGPT/Codex subscription rate-limit windows, Spark quotas, Extra Usage credit balances, Rate Limit Reset vouchers, and local session token spend across single or multiple Codex CLI accounts.

### Tracked Metrics

| Metric                             | Source Kind | Description                                                              |
| ---------------------------------- | ----------- | ------------------------------------------------------------------------ |
| `Codex · 5h`                       | `quota`     | Rolling 5-hour session window utilization / remaining capacity           |
| `Codex · Week`                     | `quota`     | Rolling 7-day window utilization / remaining capacity                    |
| Dynamic / Spark pools              | `quota`     | Model-scoped rate limits (e.g., Spark 5h / Spark Week) when applicable   |
| `Extra Usage`                      | `value`     | Remaining credit balance (`credits` inline, `~$USD` equivalent on hover) |
| `Rate Limit Resets`                | `value`     | Available rate-limit reset vouchers and individual expiration timestamps |
| `Today / Yesterday / Last 30 Days` | `usage`     | Token usage, model breakdown, and estimated USD spend from local logs    |
| `Usage Trend`                      | `trend`     | 30-day daily local usage trend                                           |

### Authentication & Multi-Account Isolation

- **CLI credential reuse**: Reads `auth.json` from the active Codex directory (`~/.codex` or `CODEX_HOME`). ChatGPT OAuth sign-in is required for live subscription limits; API-key-only sessions provide local token history only.
- **Multi-account capsules & primary backup**: Additional Codex accounts can be added in **Settings -> Accounts** via live capture or pasted `auth.json` / OAuth refresh tokens. Account #1 automatically maintains an isolated `auth_primary.json` backup so switching logins in the terminal never overwrites Account #1's quota state.

### Troubleshooting

- **`Not logged in`**: Run `codex` and sign in with a ChatGPT account, then refresh OpenQuota.
- **`Subscription usage unavailable`**: Replace an API-key-only `auth.json` with a ChatGPT OAuth login.
- **`Session expired or revoked`**: Re-authenticate via `codex` or update the saved account in **Settings -> Accounts**.

---

## 简体中文

### 概述

OpenQuota 支持监控单账号或多账号 Codex CLI 的订阅速率限制窗口、Spark 专项限额、额外用量点数（Extra Usage）、限额重置券（Rate Limit Resets）以及本地会话日志的 Token 与费用估算。

### 监控指标

| 指标                               | 数据源类型 | 说明                                                            |
| ---------------------------------- | ---------- | --------------------------------------------------------------- |
| `Codex · 5h`                       | `quota`    | 滚动 5 小时会话窗口的已用/剩余配额比例                          |
| `Codex · Week`                     | `quota`    | 滚动 7 天周期窗口的已用/剩余配额比例                            |
| 动态 / Spark 配额池                | `quota`    | 账号包含专项模型限额（如 Spark 5h / Spark Week）时自动展示      |
| `Extra Usage`（额外额度）          | `value`    | 剩余 `credits` 余额（行内展示 `credits`，悬停显示美元折算估值） |
| `Rate Limit Resets`（限额重置券）  | `value`    | 可用限额重置卡券数量及每张卡券的到期时间                        |
| `Today / Yesterday / Last 30 Days` | `usage`    | 基于本地 `sessions` 与 `archived_sessions` 日志计算的消耗       |
| `Usage Trend`（用量趋势）          | `trend`    | 近 30 天每日用量趋势图                                          |

### 认证方式与多账号防覆盖隔离

- **CLI 凭据复用**：自动读取默认 `~/.codex` 或 `CODEX_HOME` 下的 `auth.json`。实时订阅限额需使用 ChatGPT 账号登录；仅配置 API Key 的会话仅支持统计本地日志消耗。
- **多账号胶囊与首账号备份隔离**：支持在「设置 -> 账号管理」中捕获当前登录或粘贴 `auth.json` / 刷新令牌添加多账号。首账号会自动维护独立的 `auth_primary.json` 备份与身份绑定，在终端切换 Codex 登录时不会覆盖首账号的配额数据。

### 故障排查

- **`尚未登录`**：在终端运行 `codex` 并选择 ChatGPT 账号登录后刷新面板。
- **`无法获取订阅用量`**：请使用 ChatGPT OAuth 登录替代纯 API Key 登录。
- **`会话已过期或被撤销`**：运行 `codex` 重新认证，或在「设置 -> 账号管理」中更新对应账号凭据。
