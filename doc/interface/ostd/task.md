# `ostd::task`

源码：`ostd/src/task/mod.rs`。

架构无关的用户态进入封装；底层 trap 入口汇编与寄存器切换由 `ostd::hal` 提供。

## 函数

```rust
/// 切换到 `space` 地址空间，以 `entry` 为用户入口、`stack_top` 为用户栈顶进入 U-mode。
pub fn enter_user(space: &AddressSpace, entry: UserAddr, stack_top: UserAddr) -> !;

/// 使用已准备好的根页表物理地址进入 U-mode。
pub fn enter_user_root_phys(
    root_phys_addr: PhysAddr,
    entry: UserAddr,
    stack_top: UserAddr,
) -> !;
```

## 语义与约束

- `enter_user` 读取 `space.root_phys_addr()` 后调用 `enter_user_root_phys`。
- 进入后不返回；用户态运行至下一次 trap 或退出。
- 调用前必须满足：`entry` 与 `stack_top` 位于 `[0, USER_VA_LIMIT)` 且已映射并可执行/可写；`root_phys_addr` 是活跃页表根（`AddressSpace::new`/`fork` 产物；`PageTable` 为 `AddressSpace` 别名）；`trap` 处理策略已由内核注册（`__sparkle_trap_rust` 符号存在）。
- 目标不支持用户态时（host 回退，`USER_MODE_SUPPORTED == false`）进入 `halt()`。

## 信任边界与 `unsafe`

- 内部调用 HAL 的 `enter_user_root`，以后者为 `unsafe` 封装边界（写 `satp`/`PGDL`/`PGDH`、切换 trap 栈、`sret`/`ertn`）。
- 地址空间有效性、用户地址映射与 trap 入口布局属于调用者与硬件页表遍历的信任边界。
