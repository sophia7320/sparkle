# 形式化验证

## 工具

- Verus：`0.2026.12.20.7c69201`（安装在 `~/opt/verus`）。
- Verus 使用的 Rust 工具链：`1.100.1-x86_64-unknown-linux-gnu`。
- `vstd` 版本：`=0.0.0-2026-12-20-0236`，必须与 Verus 版本一致。

## 验证流程

- `verified/`（包 `sparkle-verified`）是根 workspace 成员，使用 `verus!` 宏编写，`#![no_std]`，依赖 `vstd`（`default-features = false`）。
- `verified/` 不参与 `make all`。
- `vstd` 与其他第三方依赖的源码随仓库置于 `vendor/`；构建与验证通过 `source.crates-io` 替换为 `source.vendored-sources` 离线进行。
- `make verify`（等价于 `make verify-fast`）：`cargo verus focus -p sparkle-verified -p ostd -p virtio --target riscv64gc-unknown-none-elf`，仅验证这三个工作区包，跳过重新验证 `vendor/vstd`。
- `make verify-full`：`cargo verus verify -p sparkle-verified -p ostd -p virtio --target riscv64gc-unknown-none-elf`，验证范围相同，同时验证 `vendor/vstd`。

## 当前已验证内容

| 项 | 规格 |
| --- | --- |
| `PAGE_SIZE` | 常量 `4096` |
| `is_page_aligned(addr)` | 返回值等价于 `addr % PAGE_SIZE == 0` |
| `align_down(addr)` | 结果不大于 `addr`、差值小于 `PAGE_SIZE`、结果按页对齐 |
| `align_up(addr)` | 成功时结果不小于 `addr`、差值小于 `PAGE_SIZE`、按页对齐；溢出时返回 `None` |

除 `verified/` 的页对齐原语外，还验证以下内容：

- `ostd`：DMA 缓冲区分配布局 `alloc_layout`，返回对齐后的偏移与结束偏移，结果按 `align` 对齐、不超过 64 KiB 池，并给出 bump 分配不重叠引理。
- `virtio`：队列布局 `layout_bounds` 与环形索引偏移 `ring_slot`、`desc_offset`、`avail_ring_offset`、`used_entry_offset`；请求缓冲区布局与请求参数校验 `validate_request`；块设备状态机 `BlkState`、`Outcome`、`UsedOutcome` 的 `begin`、`finish`、`classify_used`、`is_idle`。

## 约束

- 验证代码与可执行代码共用同一份实现，不维护独立的验证模型。
- 新增需要证明的内核算法或安全不变量时，放入对应 crate（基础原语放 `verified/`，驱动或子系统放其自身 crate）并给出 `requires` / `ensures` 规格。
- 第三方源码以源码形式随仓库提交于 `vendor/`，禁止构建时在线下载与提交二进制文件。
- 修改验证代码后必须运行 `make verify`；修改 `vstd` 或需要完整验证时运行 `make verify-full`。
