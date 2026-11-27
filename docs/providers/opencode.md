# OpenCode

---

## English

### Overview

OpenQuota combines cloud-enforced OpenCode Go spend windows with local session usage recorded in OpenCode's local database.

### Tracked Metrics

| Metric                             | Description                                          |
| ---------------------------------- | ---------------------------------------------------- |
| `Session` / `Weekly` / `Monthly`   | OpenCode Go rolling spend windows across all devices |
| `Today / Yesterday / Last 30 Days` | Local hosted token usage and spend from OpenCode DB  |
| `Usage Trend`                      | 30-day local usage trend                             |

### Authentication & Local Data

Sign in to OpenCode Go or run a local OpenCode session. OpenQuota reads authentication files and SQLite databases from the OpenCode data directory (`OPENCODE_DATA_DIR` and `XDG_DATA_HOME` are respected).

---

## 简体中文

### 概述

OpenQuota 同时整合 OpenCode Go 的跨设备云端限额窗口与本地 OpenCode 数据库记录的会话消耗历史。

### 监控指标

| 指标                               | 说明                                       |
| ---------------------------------- | ------------------------------------------ |
| `Session` / `Weekly` / `Monthly`   | OpenCode Go 的滚动会话、周度与月度消费限额 |
| `Today / Yesterday / Last 30 Days` | 从本地 OpenCode 数据库汇总的 Token 与费用  |
| `Usage Trend`（用量趋势）          | 近 30 天本地用量趋势图                     |

### 认证与本地数据

登录 OpenCode Go 或在本地运行一次 OpenCode 会话即可自动识别；支持读取 `OPENCODE_DATA_DIR` 与 `XDG_DATA_HOME` 指定的自定义数据目录。
