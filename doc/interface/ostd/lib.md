# `ostd` crate 根

源码：`ostd/src/lib.rs`、`ostd/Cargo.toml`、`ostd/build.rs`。

`ostd` 是 `no_std` 库，是仓库中唯一允许 `unsafe` 的层；向上提供堆分配、DMA、MMIO、同步、物理页/地址空间、HAL 与用户态进入的安全接口。

## 模块导出

```rust
#![no_std]

extern crate alloc as alloc_crate; // 私有别名，供内部使用 alloc 类型

mod config; // 私有
pub mod alloc;
pub mod dma;
pub mod hal;
pub mod mm;
pub mod mmio;
pub mod sync;
pub mod task;
```

## 依赖

- `ax-memory-addr`：`PAGE_SIZE_4K`、`MemoryAddr`、`PhysAddr`、`VirtAddr` 与 `def_usize_addr!` 宏。
- `bitflags`：`UserPerm` 与驱动/状态位标志。
- `buddy_system_allocator`：`LockedHeap` 与 `LockedFrameAllocator`。
- `spin`：`Lazy` 静态延迟初始化。

依赖均以源码 vendored，构建离线。`ostd/build.rs` 为下列编译期环境变量注入默认值并在变化时重跑构建：

| 变量 | 默认值 | 使用位置 |
| --- | --- | --- |
| `SPARKLE_FRAME_POOL_MB` | `128`（Makefile 默认导出 `256`） | `hal::FRAME_POOL_MB`、`mm::frame_lock` 表容量 |
| `SPARKLE_HEAP_MB` | `48` | `alloc::HEAP_SIZE` |
| `SPARKLE_FRAME_CACHE_PAGES` | `256` | `mm::frame` 单页缓存容量 |
| `SPARKLE_DMA_POOL_KB` | `64` | `dma` 静态池大小 |

## 架构约束

- 平台相关代码与 `unsafe` 禁止出现在 `ostd` 之外；`kernel` 仅通过 `ostd` 安全接口访问硬件与底层资源。
- 硬件/MMIO/DMA/汇编 ABI 属于信任边界，在对应接口文档中逐项标注。
- 零成本：平台实现通过 `cfg(target_arch)` 在编译期选择并直接静态导出；页帧锁按物理页号直接索引；syscall 分派由过程宏生成 `match`，无运行时表查找。
