<p align="center">
  <img src="assets/openquota-icon.png" alt="OpenQuota logo" width="88">
</p>

<h1 align="center">OpenQuota (Windows Enhanced Fork)</h1>

<p align="center">
  Local-first AI coding quota, extra-usage, and token-spend monitor for Windows — independently maintained fork of <a href="https://github.com/deviffyy/OpenQuota">deviffyy/OpenQuota</a> (MIT License).<br>
  面向 Windows 的本地优先 AI 编程订阅限额、额外用量与 Token 消耗监控客户端 —— 基于 <a href="https://github.com/deviffyy/OpenQuota">deviffyy/OpenQuota</a>（MIT 协议）独立演进维护。
</p>

<p align="center">
  <a href="https://github.com/Aice-Chen/OpenQuota/actions/workflows/ci.yml"><img src="https://github.com/Aice-Chen/OpenQuota/actions/workflows/ci.yml/badge.svg" alt="Windows CI status"></a>
  <a href="https://github.com/Aice-Chen/OpenQuota/actions/workflows/build-windows.yml"><img src="https://github.com/Aice-Chen/OpenQuota/actions/workflows/build-windows.yml/badge.svg" alt="Windows release build status"></a>
  <a href="https://github.com/Aice-Chen/OpenQuota/releases/latest"><img src="https://img.shields.io/github/v/release/Aice-Chen/OpenQuota" alt="Latest release"></a>
  <a href="https://github.com/Aice-Chen/OpenQuota/releases"><img src="https://img.shields.io/github/downloads/Aice-Chen/OpenQuota/total" alt="Total downloads"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT license"></a>
</p>

<p align="center">
  <img src="assets/openquota-demo.gif" alt="OpenQuota dashboard showing animated AI usage in light and dark themes" width="840">
</p>

---

## English

### Overview

OpenQuota aggregates subscription quotas, extra-usage balances, reset vouchers, rolling reset windows, local token history, and estimated spend across AI coding tools into a single Windows system-tray popup or floating desktop panel. All telemetry, analytics, and cloud backends are absent by design; credentials remain in local OS storage or isolated local environments.

### Download & Auto-Update (Windows x64)

| Platform      | Artifact                                        | Channel                                                                         |
| ------------- | ----------------------------------------------- | ------------------------------------------------------------------------------- |
| Windows (x64) | `OpenQuota_<version>_x64-setup.exe` (NSIS user) | [Latest GitHub Release](https://github.com/Aice-Chen/OpenQuota/releases/latest) |

- **Cryptographic update verification**: In-app updates are verified against the embedded Minisign public key (`plugins.updater.pubkey` in `src-tauri/tauri.conf.json`) before installation.
- **SmartScreen notice**: Because the NSIS installer is not signed with a commercial EV Authenticode certificate, Windows SmartScreen may prompt on initial installation. Download installers exclusively from this repository's official Releases page.

### Supported Providers

| Provider                                         | Capabilities                                                                                                | Credential Source                     |
| ------------------------------------------------ | ----------------------------------------------------------------------------------------------------------- | ------------------------------------- |
| **[Claude Code](docs/providers/claude.md)**      | Multi-account capsules, host-isolated Cage VM profiles, 5h/weekly quotas, Extra Usage, Rate Limit Resets    | Claude CLI / Isolated Cage config     |
| **[Codex](docs/providers/codex.md)**             | Multi-account capsules, pinned primary auth, 5h/weekly/Spark quotas, Extra Usage credits, Rate Limit Resets | Codex CLI (`auth.json`)               |
| **[Antigravity](docs/providers/antigravity.md)** | Multi-account capsules, pinned primary auth, Gemini & Claude pools, dynamic buckets, Google One AI Credits  | Windows Credential Manager / Local LS |
| **[Cursor](docs/providers/cursor.md)**           | Total, Auto, API, and Extra Usage quotas, request/credit counters, and exported token spend                 | Cursor desktop / `agent` CLI          |
| **[Copilot](docs/providers/copilot.md)**         | Premium requests, Extra Usage, chat/completion quotas, and organization billing                             | Editor integration / `gh` CLI         |
| **[Devin](docs/providers/devin.md)**             | Daily and weekly quotas, reset timestamps, and Extra Balance                                                | Devin desktop / `devin` CLI           |
| **[Grok](docs/providers/grok.md)**               | Weekly allowance, pay-as-you-go status, and local token spend                                               | `grok` CLI                            |
| **[OpenCode](docs/providers/opencode.md)**       | OpenCode Go 5h/weekly/monthly spend caps and local session usage                                            | OpenCode local data directory         |
| **[OpenRouter](docs/providers/openrouter.md)**   | Credit totals, remaining balance, daily/weekly/monthly spend, and per-key limits                            | Windows Credential Manager / Env      |
| **[Z.ai](docs/providers/zai.md)**                | GLM Coding Plan 5h, weekly, and monthly web-search quotas                                                   | Windows Credential Manager / Env      |
| **[Kimi](docs/providers/kimi.md)**               | Kimi Code rolling 5h and 7-day quotas                                                                       | Windows Credential Manager / Env      |
| **[MiniMax](docs/providers/minimax.md)**         | MiniMax Token Plan rolling 5h and 7-day quotas                                                              | Windows Credential Manager / Env      |

### Key Capabilities

- **Unified multi-account capsules**: Manage multiple accounts for Antigravity, Codex, and Claude inside a single provider card with segmented capsules, independent account vs. card renaming, primary-credential auto-pinning, and priority display policies (`First Account` or `Most Urgent`).
- **Host-isolated Claude Cage integration**: Reads Cage `claude-accounts.json` and `token-usage.json` strictly from local disk without initiating outbound host connections to `claude.ai` or `anthropic.com`, and strips host-browser quick links on Cage-backed runtimes.
- **Native bilingual UI (`en` / `zh-CN`)**: Full English and Simplified Chinese localization across dashboard, settings, system tray tooltips, context menus, error diagnostics, and pace notifications.
- **Adaptive panel geometry**: Configurable panel widths (`320 / 360 / 400 / 460 px`), tray-anchored popup mode, and floating window mode.
- **Automated model pricing sync**: Daily background synchronization of model token pricing with offline bundled fallback.

### Build & Verification

Prerequisites:

- Node.js 22+ and `pnpm` 11.11.0 (`corepack enable`)
- Rust stable toolchain (`x86_64-pc-windows-msvc`), WebView2 Runtime, and Visual Studio C++ Build Tools

Development and verification commands:

```sh
corepack pnpm install --frozen-lockfile
corepack pnpm tauri dev
corepack pnpm verify
corepack pnpm build:installer
```

See [docs/releasing.md](docs/releasing.md) for version bumping and signed GitHub Actions release procedures.

---

## 简体中文

### 概述

OpenQuota 将多个 AI 编程工具的订阅配额、额外额度（Extra Usage / `credits`）、限额重置券（Rate Limit Resets）、重置窗口倒计时、本地 Token 历史及费用估算聚合至单一的 Windows 系统托盘弹窗或桌面悬浮面板中。客户端采用纯本地架构设计，无账号体系、无云端中转、无遥测上报；所有凭据均保存在本地系统安全存储或隔离环境中。

### 下载与自动更新（Windows x64）

| 平台          | 安装产物                                           | 获取渠道                                                                           |
| ------------- | -------------------------------------------------- | ---------------------------------------------------------------------------------- |
| Windows (x64) | `OpenQuota_<version>_x64-setup.exe`（NSIS 单用户） | [GitHub Releases 最新版本](https://github.com/Aice-Chen/OpenQuota/releases/latest) |

- **签名更新校验**：应用内自动更新在安装前会强制使用内置 Minisign 公钥（`src-tauri/tauri.conf.json` 中的 `plugins.updater.pubkey`）校验更新包签名。
- **SmartScreen 提示说明**：由于安装包未使用商业 EV 代码签名证书签名，Windows SmartScreen 在首次运行时可能弹出确认提示；请仅从本仓库官方 Releases 页面下载安装程序。

### 支持的服务提供方

| 服务提供方                                       | 核心能力                                                                                      | 凭据来源                          |
| ------------------------------------------------ | --------------------------------------------------------------------------------------------- | --------------------------------- |
| **[Claude Code](docs/providers/claude.md)**      | 多账号胶囊切换、宿主机严格隔离的 Cage 环境读取、5h/周限额、单行额外额度、限额重置券           | Claude CLI / Cage 本地隔离目录    |
| **[Codex](docs/providers/codex.md)**             | 多账号胶囊切换、首账号凭据防覆盖锁定、5h/周/Spark 限额、`credits` 额外额度、限额重置券        | Codex CLI（`auth.json`）          |
| **[Antigravity](docs/providers/antigravity.md)** | 多账号胶囊切换、首账号凭据防覆盖锁定、Gemini 与 Claude 配额池、动态配额桶、`credits` 额外额度 | Windows 凭据管理器 / 本地语言服务 |
| **[Cursor](docs/providers/cursor.md)**           | 总用量、Auto、API 与额外用量配额，请求数/点数统计与导出账单估算                               | Cursor 桌面端 / `agent` CLI       |
| **[Copilot](docs/providers/copilot.md)**         | 高级请求、额外用量、对话/补全配额与组织级账单                                                 | 编辑器扩展凭据 / `gh` CLI         |
| **[Devin](docs/providers/devin.md)**             | 日限额、周限额、重置时间与额外余额                                                            | Devin 桌面端 / `devin` CLI        |
| **[Grok](docs/providers/grok.md)**               | 周配额、按量付费状态与本地日志消费估算                                                        | `grok` CLI                        |
| **[OpenCode](docs/providers/opencode.md)**       | OpenCode Go 5h/周/月消费上限与本地会话历史                                                    | OpenCode 本地数据目录             |
| **[OpenRouter](docs/providers/openrouter.md)**   | 总购入额度、剩余余额、日/周/月支出与单密钥限额                                                | Windows 凭据管理器 / 环境变量     |
| **[Z.ai](docs/providers/zai.md)**                | GLM Coding Plan 5h、周限额与月度联网搜索配额                                                  | Windows 凭据管理器 / 环境变量     |
| **[Kimi](docs/providers/kimi.md)**               | Kimi Code 滚动 5 小时与 7 天配额                                                              | Windows 凭据管理器 / 环境变量     |
| **[MiniMax](docs/providers/minimax.md)**         | MiniMax Token Plan 滚动 5 小时与 7 天配额                                                     | Windows 凭据管理器 / 环境变量     |

### 核心特性

- **单卡片多账号胶囊架构**：Antigravity、Codex 与 Claude 支持在同一 Agent 卡片内通过等宽分段胶囊管理多个账号，账号命名与卡片标题完全解耦，内置首账号凭据自动备份隔离，并支持「默认首账号」与「最紧缺优先」两种展示策略。
- **Claude Cage 宿主机零连接隔离**：针对通过 Cage 虚拟机运行的 Claude 账号，仅解析本地 `claude-accounts.json` 与 `token-usage.json`，宿主机绝不向 `claude.ai` 或 `anthropic.com` 发起任何网络连接，同时自动移除宿主机浏览器快捷外链，杜绝宿主机指纹与 IP 泄露。
- **原生中英双语界面（`en` / `zh-CN`）**：主面板、设置页、系统托盘悬停提示、右键菜单、错误诊断与额度预警通知全链路支持中英文实时切换。
- **自适应面板宽度与窗口模式**：支持 `320 / 360 / 400 / 460 px` 多档面板宽度动态缩放，可在任务栏托盘弹窗与桌面悬浮窗之间自由切换。
- **模型定价自动热同步**：每日后台同步最新模型 Token 定价目录，离线环境自动回退内置基准价格库。

### 本地构建与验证

环境依赖：

- Node.js 22+ 与 `pnpm` 11.11.0（`corepack enable`）
- Rust 稳定版工具链（`x86_64-pc-windows-msvc`）、WebView2 运行时与 Visual Studio C++ 生成工具

开发与全量校验命令：

```sh
corepack pnpm install --frozen-lockfile
corepack pnpm tauri dev
corepack pnpm verify
corepack pnpm build:installer
```

版本发布与 GitHub Actions 签名构建流程请参阅 [docs/releasing.md](docs/releasing.md)。

---

## Acknowledgements / 致谢

Forked from [deviffyy/OpenQuota](https://github.com/deviffyy/OpenQuota) (MIT License), originally inspired by [OpenUsage](https://github.com/robinebers/openusage).

基于 [deviffyy/OpenQuota](https://github.com/deviffyy/OpenQuota)（MIT 协议）分支演进，设计灵感源自 [OpenUsage](https://github.com/robinebers/openusage)。

## License / 许可证

[MIT](LICENSE)
