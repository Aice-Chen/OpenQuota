<!--
Writing Convention / 写作规范:
All Pull Requests and documentation must adopt a concise technical documentation style in bilingual format, with English first and Simplified Chinese second.
所有 Pull Request 与项目文档均须采用严谨的技术文档写作风格，使用中英双语编写，且英文在前、简体中文在后。
-->

## English

### Summary

-

### Technical Changes

-

### Verification

- [ ] `corepack pnpm verify:versions && corepack pnpm verify:contracts`
- [ ] `corepack pnpm lint && corepack pnpm check && corepack pnpm test`
- [ ] `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings`
- [ ] `cargo test --manifest-path src-tauri/Cargo.toml --all-targets`

---

## 简体中文

### 变更概述

-

### 技术实现细节

-

### 验证结果

- [ ] `corepack pnpm verify:versions && corepack pnpm verify:contracts`
- [ ] `corepack pnpm lint && corepack pnpm check && corepack pnpm test`
- [ ] `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings`
- [ ] `cargo test --manifest-path src-tauri/Cargo.toml --all-targets`
