# 形式化验证

## 工具

- Verus：`0.2026.12.20.7c69201`（安装在 `~/opt/verus`）。
- Verus 使用的 Rust 工具链：`1.100.1-x86_64-unknown-linux-gnu`。
- `vstd` 版本：`=0.0.0-2026-12-20-0236`，必须与 Verus 版本一致。

## 验证流程

- `verified/` 是独立的 Cargo 项目（不属于根 workspace），使用 `verus!` 宏编写，`#![no_std]`，依赖 `vstd`（`default-features = false`）。
- 验证入口：`make verify`，等价于在 `verified/` 中执行 `cargo verus verify`。
- `verified/` 不参与 `make all`，内核构建不依赖第三方 crate。

## 当前已验证内容

| 项 | 规格 |
| --- | --- |
| `PAGE_SIZE` | 常量 `4096` |
| `is_page_aligned(addr)` | 返回值等价于 `addr % PAGE_SIZE == 0` |
| `align_down(addr)` | 结果不大于 `addr`、差值小于 `PAGE_SIZE`、结果按页对齐 |
| `align_up(addr)` | 成功时结果不小于 `addr`、差值小于 `PAGE_SIZE`、按页对齐；溢出时返回 `None` |

## 约束

- 验证代码与可执行代码共用同一份实现，不维护独立的验证模型。
- 新增需要证明的内核算法或安全不变量时，放入 `verified/` 并给出 `requires` / `ensures` 规格。
- 将 `verified/` 代码链接进内核时，必须先把 `vstd` 等第三方源码随仓库提交并配置离线构建；禁止构建时在线下载与提交二进制文件。
- 修改 `verified/` 后必须运行 `make verify`。
