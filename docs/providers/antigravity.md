# Antigravity

---

## English

### Overview

OpenQuota tracks shared Gemini and Claude/GPT quota pools, dynamic server-defined buckets, Google One AI Credits (`Extra Usage`), and local conversation token usage across single or multiple Antigravity accounts.

### Tracked Metrics

| Metric                             | Source Kind | Description                                                                     |
| ---------------------------------- | ----------- | ------------------------------------------------------------------------------- |
| `Gemini · 5h`                      | `quota`     | Shared Gemini pool utilization in the rolling 5-hour window                     |
| `Gemini · Week`                    | `quota`     | Shared Gemini pool utilization in the rolling 7-day window                      |
| `Claude · 5h`                      | `quota`     | Shared third-party (Claude & GPT) pool utilization in the rolling 5-hour window |
| `Claude · Week`                    | `quota`     | Shared third-party (Claude & GPT) pool utilization in the rolling 7-day window  |
| Dynamic buckets                    | `quota`     | Additional model or media pools (e.g., Veo) surfaced automatically              |
| `Extra Usage`                      | `value`     | Available Google One AI Credits (`credits` inline, `~$USD` equivalent on hover) |
| `Today / Yesterday / Last 30 Days` | `usage`     | Token usage and estimated USD spend derived from local Antigravity state        |
| `Usage Trend`                      | `trend`     | 30-day daily local usage trend                                                  |

> Note: Antigravity does not expose rate-limit reset vouchers (`Rate Limit Resets`); overage usage is governed solely by Google One AI Credits (`availableCredits` and `overageInfo`).

### Authentication & Multi-Account Isolation

- **Automatic discovery**: Reuses credentials stored by Antigravity / `agy` in Windows Credential Manager and queries a local `language_server` process when running in single-account mode.
- **Multi-account capsules & credential pinning**: Add additional Antigravity accounts in **Settings -> Accounts** (by capturing the current sign-in or pasting a Google refresh token `1//...` / credential JSON). OpenQuota automatically backs up and pins Account #1's refresh token under a dedicated credential slot so switching accounts inside the Antigravity IDE updates the active-account indicator dot without overwriting Account #1's quota snapshot.

### Troubleshooting

- **`Start Antigravity or run agy and try again`**: Sign in via Antigravity IDE or `agy`, then trigger a refresh.
- **`Antigravity sign-in expired`**: Re-authenticate the affected account in Antigravity or replace its saved refresh token in **Settings -> Accounts**.
- **`Extra Usage` hidden**: Displayed automatically in `On Demand` when the account's tier reports `GOOGLE_ONE_AI` credits or enabled overage billing.

---

## 简体中文

### 概述

OpenQuota 支持监控单账号或多账号 Antigravity 的 Gemini 与 Claude/GPT 共享配额池、服务端下发的动态模型配额桶、Google One AI 点数（`额外用量`）以及本地对话 Token 消耗统计。

### 监控指标

| 指标                               | 数据源类型 | 说明                                                                              |
| ---------------------------------- | ---------- | --------------------------------------------------------------------------------- |
| `Gemini · 5h`                      | `quota`    | Gemini 共享配额池在滚动 5 小时窗口内的已用/剩余比例                               |
| `Gemini · Week`                    | `quota`    | Gemini 共享配额池在滚动 7 天窗口内的已用/剩余比例                                 |
| `Claude · 5h`                      | `quota`    | 第三方模型（Claude & GPT）配额池在滚动 5 小时窗口内的比例                         |
| `Claude · Week`                    | `quota`    | 第三方模型（Claude & GPT）配额池在滚动 7 天窗口内的比例                           |
| 动态配额桶                         | `quota`    | 自动识别并展示服务端新增的独立模型池（如 Veo 等）                                 |
| `Extra Usage`（额外额度）          | `value`    | 账户可用 Google One AI `credits` 余额（行内展示 `credits`，悬停显示美元折算估值） |
| `Today / Yesterday / Last 30 Days` | `usage`    | 基于本地对话数据库估算的今日、昨日与近 30 天 Token 及费用                         |
| `Usage Trend`（用量趋势）          | `trend`    | 近 30 天每日用量趋势图                                                            |

> 说明：Antigravity 官方协议无“限额重置卡券”机制，超额使用统一通过 Google One AI 点数（`availableCredits` 与 `overageInfo`）结算与展示。

### 认证方式与多账号防覆盖隔离

- **自动发现**：自动读取 Antigravity 或 `agy` 保存在系统安全存储中的登录凭据；单账号场景下也可直接读取运行中的本地 `language_server`。
- **多账号胶囊与首账号凭据锁定**：可在「设置 -> 账号管理」中捕获当前登录或粘贴 Google 刷新令牌（`1//...` / 凭据 JSON）添加多个账号。OpenQuota 会自动为首账号建立独立备份凭据槽并锁定身份指纹；在 Antigravity 客户端内切换账号时，当前生效原点会自动跟随新账号，同时首账号通过独立备份令牌在后台刷新真实额度，互不覆盖。

### 故障排查

- **`请先启动 Antigravity 或运行 agy 后重试`**：在 Antigravity IDE 或 `agy` CLI 中完成登录后点击刷新。
- **`Antigravity 登录已过期`**：重新登录对应账号，或在「设置 -> 账号管理」中更新该账号的刷新令牌。
- **未显示「额外用量」**：当账号订阅层级返回 `GOOGLE_ONE_AI` 点数或开启超额计费（`overageInfo.enabled`）时，该行会自动在按需展开区展示。
