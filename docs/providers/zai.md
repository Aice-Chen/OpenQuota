# Z.ai

---

## English

### Overview

OpenQuota tracks rolling session, weekly, and monthly web-search quotas for accounts subscribed to the Z.ai GLM Coding Plan.

### Tracked Metrics

| Metric         | Description                                      |
| -------------- | ------------------------------------------------ |
| `Session`      | Utilization / remaining quota in the 5-hour pool |
| `Weekly`       | Utilization / remaining quota in the 7-day pool  |
| `Web Searches` | Remaining monthly web-search allowance           |

### Configuration

Add a Z.ai API key in **Customize** (stored in Windows Credential Manager) or via `ZAI_API_KEY`, `GLM_API_KEY`, `~/.config/openquota/zai.json`, or `~/.config/zai/key.json`. The key must belong to an account with an active GLM Coding Plan.

---

## 简体中文

### 概述

OpenQuota 支持监控 Z.ai GLM Coding Plan 订阅账户的滚动 5 小时、7 天配额及月度联网搜索额度。

### 监控指标

| 指标                       | 说明                             |
| -------------------------- | -------------------------------- |
| `Session`（5h）            | 滚动 5 小时窗口内的已用/剩余配额 |
| `Weekly`（Week）           | 滚动 7 天窗口内的已用/剩余配额   |
| `Web Searches`（联网搜索） | 当月剩余联网搜索配额             |

### 配置说明

在 OpenQuota「自定义」中添加 Z.ai API Key（保存于 Windows 凭据管理器），或配置 `ZAI_API_KEY`、`GLM_API_KEY`、`~/.config/openquota/zai.json`、`~/.config/zai/key.json`。密钥所属账户须开通有效的 GLM Coding Plan。
