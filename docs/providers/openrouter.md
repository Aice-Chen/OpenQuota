# OpenRouter

---

## English

### Overview

OpenQuota monitors lifetime credit consumption, remaining account balance, periodic spend, and per-key limits using an OpenRouter API key.

### Tracked Metrics

| Metric       | Description                                        |
| ------------ | -------------------------------------------------- |
| `Credits`    | Lifetime spend relative to total purchased credits |
| `Balance`    | Remaining OpenRouter credit balance                |
| `Today`      | Spend recorded for the current UTC/local day       |
| `This Week`  | Spend recorded for the current week                |
| `This Month` | Spend recorded for the current month               |
| `Key Limit`  | Spend cap configured on the active API key, if set |

### Configuration

Save an OpenRouter API key via **Customize** in OpenQuota (persisted in Windows Credential Manager), or supply `OPENROUTER_API_KEY`, `OPENROUTER_KEY`, or `~/.config/openrouter/key.json`.

---

## 简体中文

### 概述

OpenQuota 通过 OpenRouter API Key 监控账户累计购入点数消耗、剩余余额、分周期支出以及当前密钥的消费上限。

### 监控指标

| 指标                    | 说明                                    |
| ----------------------- | --------------------------------------- |
| `Credits`（点数）       | 累计消耗占历史总充值额度的比例          |
| `Balance`（余额）       | 当前剩余可用美元余额                    |
| `Today`（今日）         | 当日累计支出                            |
| `This Week`（本周）     | 本周累计支出                            |
| `This Month`（本月）    | 本月累计支出                            |
| `Key Limit`（密钥限额） | 当前 API Key 配置的独立消费限额（若有） |

### 配置说明

在 OpenQuota「自定义」界面中保存 OpenRouter API Key（安全存储于 Windows 凭据管理器），也可通过环境变量 `OPENROUTER_API_KEY`、`OPENROUTER_KEY` 或 `~/.config/openrouter/key.json` 提供。
