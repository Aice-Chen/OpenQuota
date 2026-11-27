# Cursor

---

## English

### Overview

OpenQuota tracks billing-cycle plan usage, model-routing pools, on-demand usage, and exported token spend for the locally signed-in Cursor account.

### Tracked Metrics

| Metric                             | Description                                               |
| ---------------------------------- | --------------------------------------------------------- |
| `Total Usage`                      | Overall plan utilization in the active billing cycle      |
| `Auto Usage`                       | Utilization attributed to Cursor's Auto model router      |
| `API Usage`                        | Direct API pool utilization reported by Cursor            |
| `Extra Usage`                      | On-demand spend beyond the base plan when enabled         |
| `Requests` / `Credits`             | Included request or credit counters for supported plans   |
| `Today / Yesterday / Last 30 Days` | Token volume and spend derived from Cursor's usage export |
| `Usage Trend`                      | 30-day exported usage trend                               |

### Authentication & Local Data

OpenQuota reads Cursor's local desktop state and OS credential storage (`Cursor` app or `agent login`). Usage history is sourced from Cursor's usage export endpoint and may briefly lag live quota meters.

### Troubleshooting

- **`Not logged in`**: Sign in via the Cursor desktop client or run `agent login`.
- **`Session expired`**: Re-authenticate in Cursor or `agent login`, then refresh.
- **Delayed history**: Wait for Cursor's usage export pipeline to settle and refresh again.

---

## 简体中文

### 概述

OpenQuota 支持监控本机已登录 Cursor 账号的账单周期总用量、Auto 路由池、API 池、按需额外用量以及基于导出记录的 Token 费用统计。

### 监控指标

| 指标                               | 说明                                        |
| ---------------------------------- | ------------------------------------------- |
| `Total Usage`（总用量）            | 当前计费周期的整体套餐配额进度              |
| `Auto Usage`（自动模式用量）       | Cursor Auto 模型路由模式的配额消耗          |
| `API Usage`（API 用量）            | Cursor 报告的 API 配额池消耗                |
| `Extra Usage`（额外用量）          | 开启按需计费后的超额支出进度                |
| `Requests` / `Credits`             | 适用套餐返回的包含请求数或剩余点数          |
| `Today / Yesterday / Last 30 Days` | 基于 Cursor 用量导出数据汇总的 Token 与支出 |
| `Usage Trend`（用量趋势）          | 近 30 天导出用量趋势图                      |

### 认证与本地数据

OpenQuota 直接读取 Cursor 桌面端本地状态与系统安全凭据（支持 Cursor 客户端登录或 `agent login`）。历史消耗来自 Cursor 用量导出接口，更新时效可能略晚于实时配额进度条。

### 故障排查

- **`尚未登录`**：打开 Cursor 客户端完成登录，或在终端执行 `agent login`。
- **`会话已过期`**：通过 Cursor 客户端或 `agent login` 重新登录。
- **历史统计延迟**：等待 Cursor 导出流水线同步完成后再次刷新。
