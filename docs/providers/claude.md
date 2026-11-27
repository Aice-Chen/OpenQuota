# Claude Code

---

## English

### Overview

OpenQuota tracks Claude subscription rate-limit windows, Extra Usage allowances/spend, Rate Limit Resets, and local token usage across both native Claude Code CLI installations and host-isolated **Cage** virtual machine profiles.

### Tracked Metrics

| Metric                             | Source Kind    | Description                                                                            |
| ---------------------------------- | -------------- | -------------------------------------------------------------------------------------- |
| `Claude · 5h`                      | `quota`        | Utilization / remaining capacity in the rolling 5-hour session window                  |
| `Claude · Week`                    | `quota`        | Utilization / remaining capacity in the rolling 7-day window                           |
| Dynamic model pools                | `quota`        | Scoped limits (e.g., Sonnet / Opus) dynamically surfaced when present                  |
| `Extra Usage`                      | `quotaOrValue` | Single-line monthly spend vs. cap (`$used / $limit`) or uncapped spend (`$used spent`) |
| `Rate Limit Resets`                | `value`        | Available reset vouchers and expiration timestamps when reported                       |
| `Today / Yesterday / Last 30 Days` | `usage`        | Token volume and estimated USD cost computed locally from session logs                 |
| `Usage Trend`                      | `trend`        | 30-day daily usage trend chart                                                         |

### Authentication, Multi-Account & Host-Isolated Cage Mode

OpenQuota supports two strictly separated execution modes for Claude accounts:

1. **Claude Cage (Strict Host Isolation)**:
   - Automatically discovers official Cage profile paths (`CLAUDE_CAGE_CONFIG` and `~/.claude-cage`), expands all accounts inside each profile's `claude-accounts.json` (including hot-syncing newly added Cage accounts at runtime), and supports importing custom Cage environment folders via **Customize -> Claude -> Accounts -> Choose Cage Folder…**.
   - Tracks the live active Cage environment via `control.json` controller PID liveness, delegating live quota refreshes via `cage.exe agent` only to running environments while passively reading persisted `claude-accounts.json` / `token-usage.json` for stopped environments.
   - **Zero host network egress**: OpenQuota never extracts OAuth tokens from Cage and never initiates HTTP/TLS connections from the Windows host to `claude.ai` or `anthropic.com` for Cage-backed accounts.
   - **Browser link suppression**: Quick links to `claude.ai` and `status.anthropic.com` are automatically stripped on Cage-backed runtimes so clicking UI controls cannot leak host browser fingerprints or IP addresses.
2. **Native Claude Code CLI**:
   - Reuses credentials managed by `claude` (`.credentials.json` / `CLAUDE_CONFIG_DIR`) and rotates expired OAuth tokens in place when `user:profile` scope is available.
   - Additional CLI accounts can be added in **Settings -> Accounts** and switched via segmented capsules on the Claude card.

### Troubleshooting

- **`Cage sign-in required` / `Quota not yet synced`**: Unlock Cage and verify the account is signed in inside the Cage VM so `claude-accounts.json` updates on disk.
- **`Not logged in` (CLI mode)**: Run `claude` in a terminal to complete OAuth sign-in, then refresh OpenQuota.
- **Missing `Extra Usage` or `Rate Limit Resets` in Cage mode**: Standard Cage `get_usage` currently writes `five_hour` and `seven_day` windows to `claude-accounts.json`; OpenQuota automatically hides absent optional `On Demand` rows and renders `extra_usage` / `rate_limit_resets` as soon as they are present in the local JSON schema.

---

## 简体中文

### 概述

OpenQuota 支持监控 Claude 的订阅速率限制窗口、额外用量（Extra Usage）、限额重置券（Rate Limit Resets）以及本地 Token 消耗历史，同时兼容原生 Claude Code CLI 与宿主机严格隔离的 **Cage** 虚拟机环境。

### 监控指标

| 指标                               | 数据源类型     | 说明                                                                                |
| ---------------------------------- | -------------- | ----------------------------------------------------------------------------------- |
| `Claude · 5h`                      | `quota`        | 滚动 5 小时会话窗口的已用/剩余配额百分比                                            |
| `Claude · Week`                    | `quota`        | 滚动 7 天周期窗口的已用/剩余配额百分比                                              |
| 动态模型配额池                     | `quota`        | 当账号返回特定模型独立限额（如 Sonnet / Opus）时自动展示                            |
| `Extra Usage`（额外额度）          | `quotaOrValue` | 单行展示当月已消费与月度上限（`$已用 / $上限`，悬停查看剩余限额）或无上限已消费金额 |
| `Rate Limit Resets`（限额重置券）  | `value`        | 数据源返回可用重置卡券时展示剩余张数与过期时间                                      |
| `Today / Yesterday / Last 30 Days` | `usage`        | 基于本地日志计算的今日、昨日与近 30 天 Token 用量及估算费用                         |
| `Usage Trend`（用量趋势）          | `trend`        | 近 30 天每日用量趋势柱状图                                                          |

### 认证方式、多账号与 Cage 宿主机隔离机制

OpenQuota 对 Claude 账号提供两种严格区分的接入模式：

1. **Claude Cage 模式（宿主机零连接严格隔离）**：
   - 自动发现官方标准 Cage 配置目录（`CLAUDE_CAGE_CONFIG` 与 `~/.claude-cage`），自动展开单环境 `claude-accounts.json` 内的全部多账号（并在运行期动态热同步新增账号）；其他自定义位置的独立 Cage 子环境可通过「自定义 -> Claude -> 多账号 -> 选择 Cage 环境目录…」显式导入。
   - 基于 `control.json` 控制器进程存活状态精准识别当前正在运行的子环境：仅对运行中的环境通过本地 `cage.exe agent` 触发沙箱内自刷新，对已关停环境纯静态只读本地已落盘的 `claude-accounts.json` 与 `token-usage.json`。
   - **宿主机零出站连接**：对于 Cage 账号，OpenQuota 绝不提取虚拟机内的 OAuth 凭据，也绝不在 Windows 宿主机向 `claude.ai` 或 `anthropic.com` 发起任何 HTTP/TLS 请求。
   - **宿主机外链屏蔽**：Cage 运行时会自动移除 `claude.ai` 与 `status.anthropic.com` 快捷外链，防止误触在宿主机浏览器中打开网页而泄露宿主机 IP 或浏览器指纹。
2. **原生 Claude Code CLI 模式**：
   - 复用本机 `claude` CLI 维护的凭据（`.credentials.json` / `CLAUDE_CONFIG_DIR`），并在具备 `user:profile` 权限时自动续期令牌。
   - 支持在「设置 -> 账号管理」中添加多个 CLI 账号，并通过主面板卡片顶部的等宽胶囊快速切换。

### 故障排查

- **`需在 Cage 中登录` / `订阅额度尚未同步`**：请启动并解锁 Cage 环境，确认虚拟机内已完成 Claude 登录并生成最新的 `claude-accounts.json`。
- **`尚未登录`（CLI 模式）**：在终端执行 `claude` 完成认证后刷新面板。
- **Cage 模式下未显示「额外用量」或「限额重置券」**：未改造的原版 Cage `get_usage` 默认仅向 `claude-accounts.json` 写入 `five_hour` 与 `seven_day`；当可选指标缺失时 OpenQuota 会自动隐藏对应按需行，一旦本地 JSON 包含 `extra_usage` 或 `rate_limit_resets` 字段即会自动渲染展示。
