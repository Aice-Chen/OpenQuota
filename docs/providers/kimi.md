# Kimi

---

## English

### Overview

OpenQuota tracks the rolling 5-hour (`Session`) and 7-day (`Weekly`) quotas of a Kimi Code membership via `https://api.kimi.com/coding/v1`.

### Tracked Metrics

| Metric    | Description                                      |
| --------- | ------------------------------------------------ |
| `Session` | Utilization / remaining quota in the 5-hour pool |
| `Weekly`  | Utilization / remaining quota in the 7-day pool  |

### Configuration

Generate a Kimi Code API key in the [Kimi Code Console](https://www.kimi.com/code/console) and save it under **Customize** in OpenQuota (stored in Windows Credential Manager). OpenQuota also checks `KIMI_API_KEY` and `~/.config/openquota/kimi.json`; in-app keys take precedence. Kimi Open Platform keys are distinct and not interchangeable with Kimi Code keys.

---

## 简体中文

### 概述

OpenQuota 通过 `https://api.kimi.com/coding/v1` 接口监控 Kimi Code 会员的滚动 5 小时（`5h`）与 7 天（`Week`）配额。

### 监控指标

| 指标      | 说明                             |
| --------- | -------------------------------- |
| `Session` | 滚动 5 小时窗口内的已用/剩余配额 |
| `Weekly`  | 滚动 7 天窗口内的已用/剩余配额   |

### 配置说明

前往 [Kimi Code 控制台](https://www.kimi.com/code/console) 创建专属 API Key，并在 OpenQuota 的「自定义」界面中保存（加密存储于 Windows 凭据管理器）。客户端同时兼容 `KIMI_API_KEY` 环境变量与 `~/.config/openquota/kimi.json`，应用内保存的密钥优先级最高。请注意 Kimi 开放平台通用密钥与 Kimi Code 会员密钥互不通用。
