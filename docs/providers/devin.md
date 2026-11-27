# Devin

---

## English

### Overview

OpenQuota tracks daily and weekly quota windows, reset timestamps, and additional balance for the locally authenticated Devin account.

### Tracked Metrics

| Metric          | Description                                            |
| --------------- | ------------------------------------------------------ |
| `Daily`         | Remaining / consumed quota in the daily window         |
| `Weekly`        | Remaining / consumed quota in the weekly window        |
| `Extra Balance` | Additional usage balance reported by the Devin account |

### Authentication

Sign in via the Devin desktop application or run `devin auth login`. OpenQuota automatically resolves platform-specific CLI and desktop credential paths.

### Troubleshooting

- **`Devin is not logged in`**: Run `devin auth login` or sign in through the Devin desktop app.
- **`Devin login expired`**: Re-authenticate and refresh OpenQuota.

---

## 简体中文

### 概述

OpenQuota 支持监控本机已登录 Devin 账号的日限额、周限额、重置时间与额外可用余额。

### 监控指标

| 指标                        | 说明                         |
| --------------------------- | ---------------------------- |
| `Daily`（日限额）           | 每日窗口内的已用/剩余配额    |
| `Weekly`（周限额）          | 每周窗口内的已用/剩余配额    |
| `Extra Balance`（额外余额） | Devin 账户返回的额外可用余额 |

### 认证方式

通过 Devin 桌面客户端登录或运行 `devin auth login`，OpenQuota 会自动定位对应平台的本地认证状态。

### 故障排查

- **`Devin 尚未登录`**：运行 `devin auth login` 或在 Devin 客户端内登录。
- **`Devin 登录已过期`**：重新完成认证后刷新 OpenQuota。
