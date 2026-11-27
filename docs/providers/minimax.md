# MiniMax

---

## English

### Overview

OpenQuota tracks the rolling 5-hour (`Session`) and 7-day (`Weekly`) quotas of a MiniMax Token Plan via `https://www.minimax.io/v1/token_plan/remains`.

### Tracked Metrics

| Metric    | Description                                      |
| --------- | ------------------------------------------------ |
| `Session` | Utilization / remaining quota in the 5-hour pool |
| `Weekly`  | Utilization / remaining quota in the 7-day pool  |

### Configuration

Obtain your Token Plan key from the [MiniMax Global Console](https://platform.minimax.io/console/plan) and save it in **Customize** (stored in Windows Credential Manager). OpenQuota also checks `MINIMAX_API_KEY` and `~/.config/openquota/minimax.json`. Keys issued by the mainland China platform belong to a separate account system and are not compatible with the global endpoint.

---

## 简体中文

### 概述

OpenQuota 通过国际站接口 `https://www.minimax.io/v1/token_plan/remains` 监控 MiniMax Token Plan 的滚动 5 小时（`5h`）与 7 天（`Week`）配额。

### 监控指标

| 指标      | 说明                             |
| --------- | -------------------------------- |
| `Session` | 滚动 5 小时窗口内的已用/剩余配额 |
| `Weekly`  | 滚动 7 天窗口内的已用/剩余配额   |

### 配置说明

前往 [MiniMax 国际站控制台](https://platform.minimax.io/console/plan) 获取 Token Plan 订阅密钥，并在 OpenQuota「自定义」中保存（存储于 Windows 凭据管理器），同时兼容 `MINIMAX_API_KEY` 与 `~/.config/openquota/minimax.json`。中国大陆站与国际站账号体系相互独立，请使用国际站密钥。
