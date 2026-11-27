# Releasing OpenQuota / 版本发布指南

---

## English

### Overview

This repository targets **Windows (x64)** and distributes cryptographically signed NSIS auto-update installers through GitHub Releases using Tauri's Minisign updater verification.

### Required Repository Secrets

Configure the following GitHub Actions secrets prior to triggering a release build:

| Scope          | Secret Name                          | Required | Description                                                                 |
| -------------- | ------------------------------------ | -------- | --------------------------------------------------------------------------- |
| Actions secret | `TAURI_SIGNING_PRIVATE_KEY`          | Yes      | Minisign private key corresponding to `plugins.updater.pubkey`              |
| Actions secret | `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | Optional | Passphrase for encrypted Minisign private keys (leave empty if unencrypted) |

Installed clients verify update artifacts against `plugins.updater.pubkey` in `src-tauri/tauri.conf.json` before execution. Commercial EV Authenticode signing is not enabled; in-app updates remain protected by Minisign verification.

### Documentation & Pull Request Convention

All repository documentation, release notes, and GitHub Pull Requests must follow a **technical documentation writing style** in **bilingual format (English first, Simplified Chinese second)**.

### Release Procedure

1. **Synchronize version numbers** across `package.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, and `src-tauri/Cargo.lock`:

   ```sh
   corepack pnpm bump 0.8.0
   ```

2. **Run full local verification and push**:

   ```sh
   corepack pnpm verify
   git add -A && git commit -m "chore: release v0.8.0" && git push origin main
   ```

3. **Dispatch the Windows release workflow** (`.github/workflows/build-windows.yml`):

   ```sh
   gh workflow run build-windows.yml --repo Aice-Chen/OpenQuota -f create_release=v0.8.0
   ```

   - By default (`run_full_checks=false`), the release workflow runs `pnpm verify:versions` and `pnpm verify:contracts`, builds the signed NSIS installer (`OpenQuota_<version>_x64-setup.exe` + `.sig`) with `src-tauri/tauri.release.conf.json`, generates `latest.json` via `.github/scripts/create-updater-json.mjs`, and publishes the assets to GitHub Releases.
   - Set `-f run_full_checks=true` to additionally execute frontend/Rust test suites and the NSIS install/launch/uninstall smoke test inside Actions.

4. **Verify updater manifest**: Installed clients poll `https://github.com/Aice-Chen/OpenQuota/releases/latest/download/latest.json` (or a configured HTTPS mirror) and validate the `.sig` signature before applying updates.

---

## 简体中文

### 概述

本仓库面向 **Windows (x64)** 平台，通过 GitHub Releases 分发基于 Tauri Minisign 签名校验的 NSIS 自动更新安装包。

### 必需的仓库密钥（Repository Secrets）

在触发发布流水线前，请在 GitHub 仓库中配置以下 Actions 密钥：

| 作用域         | 密钥名称                             | 是否必填 | 说明                                             |
| -------------- | ------------------------------------ | -------- | ------------------------------------------------ |
| Actions secret | `TAURI_SIGNING_PRIVATE_KEY`          | 是       | 与 `plugins.updater.pubkey` 匹配的 Minisign 私钥 |
| Actions secret | `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | 可选     | Minisign 私钥密码（若私钥未设密码请留空）        |

已安装的客户端在执行更新前会使用 `src-tauri/tauri.conf.json` 内置的 `plugins.updater.pubkey` 严格校验更新包签名。安装包未启用商业 EV Authenticode 代码签名，应用内热更新安全性由 Minisign 签名保障。

### 文档与 Pull Request 规范

本仓库的所有文档、发行说明与 GitHub Pull Request 均须采用**技术文档写作风格**，并以**中英双语（英文在前、简体中文在后）**编写。

### 发布步骤

1. **同步更新版本号**（自动同步 `package.json`、`src-tauri/tauri.conf.json`、`src-tauri/Cargo.toml` 与 `src-tauri/Cargo.lock`）：

   ```sh
   corepack pnpm bump 0.8.0
   ```

2. **执行本地全量校验并推送**：

   ```sh
   corepack pnpm verify
   git add -A && git commit -m "chore: release v0.8.0" && git push origin main
   ```

3. **触发 Windows 发布工作流**（`.github/workflows/build-windows.yml`）：

   ```sh
   gh workflow run build-windows.yml --repo Aice-Chen/OpenQuota -f create_release=v0.8.0
   ```

   - 默认情况下（`run_full_checks=false`），发布流水线会校验版本号与前后端契约（`pnpm verify:versions`、`pnpm verify:contracts`），基于 `src-tauri/tauri.release.conf.json` 构建带 `.sig` 签名的 NSIS 安装程序，通过 `.github/scripts/create-updater-json.mjs` 生成 `latest.json`，并自动上传至 GitHub Releases。
   - 如需在云端额外执行完整前后端测试与 NSIS 安装/启动/卸载冒烟测试，可附加参数 `-f run_full_checks=true`。

4. **验证自动更新清单**：客户端将检查 `https://github.com/Aice-Chen/OpenQuota/releases/latest/download/latest.json`（或自定义 HTTPS 镜像源），并在校验 `.sig` 签名通过后完成升级。
