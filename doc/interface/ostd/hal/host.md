# `ostd::hal::host` 与 stub 后端

源码：`ostd/src/hal/host/mod.rs`、`ostd/src/hal/trap_stub.rs`、`ostd/src/hal/paging_stub.rs`。

非 `riscv64`/`loongarch64` 目标（主机 `cargo check`、rust-analyzer 分析）使用的回退平台：导出与裸机平台相同签名的常量/函数，但用户态与分页功能不可用。该模块从不用于受支持的裸机目标。

## 平台常量与函数

```rust
pub const USER_MODE_SUPPORTED: bool = false;
pub const CLONE_TLS_ARG: usize = 4;
pub const CLONE_CHILD_TID_ARG: usize = 3;
pub const ELF_MACHINE: u16 = 0;
pub const ARCH_NAME: &str = "host";
pub const USER_VA_LIMIT: usize = 1 << 39;
pub const USER_STACK_TOP: UserAddr = UserAddr::from_usize(0);
pub const USER_STACK_PAGES: usize = 0;
pub const USER_STACK_INITIAL_OFFSET: usize = 0;
```

行为：

- `console_write`/`console_write_bytes`：空操作。
- `exit(_code)`：调用 `halt()`。
- `halt()`：`spin_loop` 死循环。
- `fence()`：`compiler_fence(SeqCst)`。
- `virtio_mmio_slots()`：空切片。
- `ram_range()`/`kernel_identity_range()`/`mmio_identity_range()`：`(PhysAddr::from_usize(0), PhysAddr::from_usize(0))`。
- `pci_ecam()`/`pci_mmio_window()`：`None`。
- `current_time_us()`/`current_time_ms()`：返回 0。
- `busy_wait_ms(ms)`：循环 `ms` 次 `spin_loop`。
- `enable_timer_interrupt()`/`acknowledge_timer_interrupt()`/`set_next_timer_after_us(_)`/`flush_tlb()`：空操作。
- `enter_user_root(_, _, _)`：返回类型 `!`，调用 `halt()`。
- `switch_root(_)`：空操作。
- 信号帧常量由 `trap_stub` 重导出：`RT_SIGFRAME_SIZE = 0`、`RT_SIGFRAME_UC_OFFSET = 0`、`SIGRETURN_TRAMPOLINE_VA = UserAddr::from_usize(0)`、`SIGRETURN_TRAMPOLINE_BYTES = &[]`。
- `encode_rt_sigframe`/`decode_rt_sigframe`：返回 `None`。

## `trap_stub::TrapFrame`

```rust
#[derive(Clone, Copy, Default)]
pub struct TrapFrame;
```

- 为空结构体，提供与裸机 `TrapFrame` 相同的方法签名（见 `mod.md`）：
  - 谓词 `is_syscall`、`is_write_page_fault`、`is_timer_interrupt` 均返回 `false`。
  - `syscall_number`、`cause`、`sepc`、`stval` 返回 `0`；`syscall_args` 返回 `[0; 6]`；`sp`/`ra` 返回 `UserAddr::from_usize(0)`。
  - `syscall_arg`/`reg` 返回 `None`；`set_syscall_arg`/`set_reg` 返回 `false`。
  - 所有 `set_*`、`advance_sepc`、`rewind_sepc`、`set_tls`、`reset_user` 为空操作。
  - `fork_child` 返回 `*self`。

## `paging_stub::Arch`

源码：`ostd/src/hal/paging_stub.rs`；`host/mod.rs` 以 `pub(crate) use super::paging_stub as paging;` 作为平台页表后端。

```rust
pub(crate) struct Arch;

impl crate::mm::PagingArch for Arch {
    const SUPPORTED: bool = false;
    const LEVELS: usize = 1;

    fn is_table(_pte: u64) -> bool { false }
    fn is_valid(_pte: u64) -> bool { false }
    fn is_user(_pte: u64) -> bool { false }
    fn table_phys(_pte: u64) -> Option<PhysAddr> { None }
    fn encode_table(_phys: PhysAddr) -> u64 { 0 }
    fn encode_leaf(_phys: PhysAddr, _perm: UserPerm) -> u64 { 0 }
    fn replace_perm(pte: u64, _perm: UserPerm) -> u64 { pte }
    fn pte_perm(_pte: u64) -> UserPerm { UserPerm::empty() }
    fn clear_write(pte: u64) -> u64 { pte }
}
```

- stub 只实现 `PagingArch` 编码接口，不再提供 `RootPageNumber`/`PageTable` 类型；两者由 `ostd::mm` 的通用实现提供（`mm/address_space/table.rs`；`PageTable` 为 `AddressSpace` 别名）。
- `AddressSpace::new()` 因 `Arch::SUPPORTED == false` 直接返回 `None`；host 上所有地址空间操作不可用，无需特化其余方法。

## 约束

- 主机平台仅用于编译期检查与 IDE 分析；`USER_MODE_SUPPORTED == false`，依赖用户态/页表功能的内核路径不会在该平台运行。
- `Arch` 实现必须与裸机实现保持相同 `PagingArch` 接口契约；`RootPageNumber`/`PageTable`/`AddressSpace` 在所有平台为同一套通用类型。
