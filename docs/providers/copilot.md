# GitHub Copilot

---

## English

### Overview

OpenQuota tracks included allowances, overage spend, chat/completion quotas, and organization-level billing metrics for GitHub Copilot accounts.

### Tracked Metrics

| Metric        | Description                                                            |
| ------------- | ---------------------------------------------------------------------- |
| `Credits`     | Included premium-request or AI-credit utilization                      |
| `Extra Usage` | Additional usage accrued beyond the included plan allowance            |
| `Org Credits` | Organization-wide credit utilization (requires org billing visibility) |
| `Org Spend`   | Organization-wide additional spend (requires org billing visibility)   |
| `Chat`        | Chat quota reported for applicable plans                               |
| `Completions` | Code completion quota reported for applicable plans                    |

### Authentication

OpenQuota inspects local credentials persisted by supported Copilot editor integrations first, then falls back to GitHub CLI (`gh auth login`) tokens. Organization metrics reflect organization-wide totals rather than individual seat usage.

### Troubleshooting

- **`Sign in to GitHub Copilot`**: Authenticate in a supported editor or run `gh auth login`.
- **`Your GitHub token is invalid or expired`**: Re-authenticate with GitHub and refresh.
- **Missing organization metrics**: Verify the signed-in GitHub token has billing read access for the target organization.

---

## 简体中文

### 概述

OpenQuota 支持监控 GitHub Copilot 账号的套餐内高级请求额度、超额用量、对话/代码补全配额以及组织级账单指标。

### 监控指标

| 指标                      | 说明                                         |
| ------------------------- | -------------------------------------------- |
| `Credits`（点数）         | 套餐包含的高级请求或 AI 点数使用进度         |
| `Extra Usage`（额外用量） | 超出套餐配额后的额外用量统计                 |
| `Org Credits`（组织点数） | 组织级整体点数消耗（需具备组织账单读取权限） |
| `Org Spend`（组织支出）   | 组织级额外账单支出（需具备组织账单读取权限） |
| `Chat`（对话）            | 适用套餐返回的对话配额                       |
| `Completions`（代码补全） | 适用套餐返回的代码补全配额                   |

### 认证方式

OpenQuota 优先读取本地编辑器 Copilot 扩展保存的登录凭据，其次回退检查 GitHub CLI（`gh auth login`）认证状态。组织级指标展示的是整个组织的汇总用量，而非单个席位。

### 故障排查

- **`请在编辑器中登录 GitHub Copilot`**：在受支持的编辑器内登录 Copilot，或运行 `gh auth login`。
- **`GitHub 令牌无效或已过期`**：重新完成 GitHub 认证后刷新。
- **未显示组织指标**：请确认当前登录账号具备目标组织的账单查看权限。
