# Grok

---

## English

### Overview

OpenQuota tracks weekly allowance, pay-as-you-go status, and local CLI token spend for Grok CLI accounts.

### Tracked Metrics

| Metric                             | Description                                          |
| ---------------------------------- | ---------------------------------------------------- |
| `Weekly`                           | Remaining / consumed weekly allowance                |
| `Extra Usage`                      | Pay-as-you-go overage availability status            |
| `Today / Yesterday / Last 30 Days` | Token volume and estimated USD spend from local logs |
| `Usage Trend`                      | 30-day local usage trend                             |

### Authentication & Local Data

Run `grok login` to authenticate. OpenQuota reads credentials and local usage logs from the Grok CLI home directory (honoring `GROK_HOME` when set).

### Troubleshooting

- **`Not logged in`**: Run `grok login` and refresh OpenQuota.
- **`Login invalid or expired`**: Re-authenticate via `grok login`.

---

## 简体中文

### 概述

OpenQuota 支持监控 Grok CLI 账号的周配额、按量付费状态以及本地日志记录的 Token 消耗与估算支出。

### 监控指标

| 指标                               | 说明                                    |
| ---------------------------------- | --------------------------------------- |
| `Weekly`（周限额）                 | 每周配额窗口的已用/剩余比例             |
| `Extra Usage`（额外用量）          | 按量付费（Pay-as-you-go）可用状态       |
| `Today / Yesterday / Last 30 Days` | 基于本地日志估算的 Token 用量与美元花费 |
| `Usage Trend`（用量趋势）          | 近 30 天本地用量趋势图                  |

### 认证与本地数据

在终端执行 `grok login` 完成认证。OpenQuota 会读取 Grok CLI 目录（支持 `GROK_HOME` 环境变量）中的认证信息与本地用量日志。

### 故障排查

- **`尚未登录`**：运行 `grok login` 后刷新面板。
- **`登录信息无效或已过期`**：使用 Grok CLI 重新登录。
