# `ostd::hal::paging`

源码：`ostd/src/hal/riscv64/paging.rs`、`ostd/src/hal/loongarch64/paging.rs`、`ostd/src/hal/paging_stub.rs`。

HAL 的页表后端：各平台提供 `pub(crate) struct Arch`，实现 `crate::mm::PagingArch`（`ostd::mm` 的 crate 内部重导出；trait 定义与 `AddressSpace` 的通用遍历/COW/用户访问逻辑见 `ostd/mm/address_space.md`）。本模块不再包含 `PageTable`/`RootPageNumber` 类型；这些类型由 `ostd::mm` 统一重导出（定义于 `mm/address_space/table.rs`）。

模块路径：

- `hal/mod.rs`：`pub(crate) use platform::paging;`（平台选择）。
- `hal/riscv64/mod.rs`、`hal/loongarch64/mod.rs`：`pub(crate) mod paging;`，导出 `pub(crate) struct Arch` 与 `riscv64` 的 `pub(crate) const SATP_MODE_SV39 = 8`。
- `hal/host/mod.rs`：`pub(crate) use super::paging_stub as paging;`。
- `mm/address_space/table.rs`：`use crate::hal::paging::Arch as ActivePaging;`，所有页表操作经 `PagingArch` 关联函数静态分派。

## `PagingArch` 实现契约

`PagingArch` 的完整 trait 签名见 `ostd/mm/address_space.md`。实现方（`Arch`）必须满足以下语义：

| 方法 | 契约 |
| --- | --- |
| `SUPPORTED` | 目标是否实现用户页表；`false` 时 `AddressSpace::new()` 返回 `None`（host stub）。 |
| `LEVELS` | 根到叶的页表层级数（riscv64 3 级 Sv39；loongarch64 4 级；stub 1）。 |
| `is_table(pte)` | PTE 是否引用下级页表页；`index` 遍历在中间层要求 `is_table` 成立。 |
| `is_valid(pte)` | PTE 是否为有效叶项；`leaf_location`/`find_leaf`/`frame_for_va`/`resolve_cow` 以此判定存在性。 |
| `is_user(pte)` | PTE 是否为用户可访问叶项；所有用户页操作仅接受 `is_user` 叶项（内核 identity 映射不带用户标志）。 |
| `table_phys(pte)` | 解码子页表页物理地址；物理地址为 0 时返回 `None`。 |
| `encode_table(phys)` | 编码子页表页引用，结果须满足 `is_table` 且 `table_phys` 可还原 `phys`。 |
| `encode_leaf(phys, perm)` | 编码用户叶项；必须设置有效位与用户标志，权限位由 `perm` 决定。 |
| `replace_perm(pte, perm)` | 保留物理地址与状态位，仅替换读/写/执行权限位。 |
| `pte_perm(pte)` | 解码叶项权限为 `UserPerm`（`replace_perm` 的逆）。 |
| `clear_write(pte)` | 清除硬件写位（riscv64 `PTE_W`；loongarch64 `PTE_D`）；用于 COW 共享与 `update_entry_perm` 保持 COW 不可写。 |
| `map_kernel(space)` | 在 `AddressSpace::new()` 中建立内核 identity 映射；默认实现返回 `true`。仅 riscv64 覆盖。 |

## riscv64 `Arch`（Sv39）

```rust
pub(crate) const SATP_MODE_SV39: usize = 8;
pub(crate) struct Arch;

impl PagingArch for Arch {
    const SUPPORTED: bool = true;
    const LEVELS: usize = 3;
    // ...
}
```

- 页表项位：`PTE_V=1<<0`、`PTE_R=1<<1`、`PTE_W=1<<2`、`PTE_X=1<<3`、`PTE_U=1<<4`、`PTE_A=1<<6`、`PTE_D=1<<7`；`PTE_FLAGS = V|R|W|X|A|D`（私有常量）。
- `is_table(pte)`：`pte & PTE_V != 0 && pte & (PTE_R | PTE_W | PTE_X) == 0`。
- `is_valid(pte)`：`pte & PTE_V != 0`；`is_user(pte)`：`pte & PTE_U != 0`。
- `table_phys(pte)`：`pa = ((pte >> 10) & 0x0000_0fff_ffff_ffff) << 12`，`pa == 0` 返回 `None`。
- `encode_table(phys)`：`((phys >> 12) << 10) | PTE_V`。
- `encode_leaf(phys, perm)`：`((phys >> 12) << 10) | user_flags(perm)`；`user_flags` 恒置 `V|U|A|D`，`READ→R`，`WRITE→R|W`，`EXEC→X`。
- `replace_perm(pte, perm)`：`(pte & !(PTE_R | PTE_W | PTE_X)) | user_flags(perm)`。
- `pte_perm(pte)`：按 `PTE_R`/`PTE_W`/`PTE_X` 解码 `READ`/`WRITE`/`EXEC`。
- `clear_write(pte)`：`pte & !PTE_W`。
- `map_kernel(space)`：
  - 遍历 `kernel_identity_range()`，以 2 MiB 叶项（`((addr >> 12) << 10) | PTE_FLAGS`，不含 `PTE_U`）映射：经 `ensure_child(0, vpn2)` 取得一级页表页（`vpn2 = (addr >> 30) & 0x1ff`），若目标项已有 `PTE_V` 则返回 `false`，写入 `space.write_entry(table1, vpn1, pte)`（`vpn1 = (addr >> 21) & 0x1ff`）；步长 2 MiB。
  - 遍历 `mmio_identity_range()`，以 4 KiB 叶项映射到三级页表（`vpn2/vpn1/vpn0`）；目标项已有 `PTE_V` 返回 `false`；步长 `PAGE_SIZE`。
  - 任一子页表分配失败或已有映射返回 `false`（`AddressSpace::new()` 返回 `None`）。
- 约束：内核 identity 叶项无 `PTE_U`、无 `PteMeta::frame`，只由 `map_kernel` 写入；`AddressSpace::fork` 因 `is_user == false` 跳过它们。

## loongarch64 `Arch`

```rust
pub(crate) struct Arch;

impl PagingArch for Arch {
    const SUPPORTED: bool = true;
    const LEVELS: usize = 4;
    // 其余方法如契约；map_kernel 使用默认实现
}
```

- 页表项位：`PTE_V=1<<0`、`PTE_D=1<<1`、`PTE_PLVL=1<<2`、`PTE_PLVH=1<<3`、`PTE_MATL=1<<4`、`PTE_NR=1<<61`、`PTE_NX=1<<62`、`PTE_PHYS_MASK=0x0000_ffff_ffff_f000`（私有常量）。
- `is_table(pte)`：`pte != 0 && pte & !PTE_PHYS_MASK == 0`（非零且仅含物理地址位）。
- `is_valid(pte)`：`pte & PTE_V != 0`；`is_user(pte)`：`pte & (PTE_PLVL | PTE_PLVH) == (PTE_PLVL | PTE_PLVH)`（两级权限位均置位）。
- `table_phys(pte)`：`pa = pte & PTE_PHYS_MASK`，`pa == 0` 返回 `None`。
- `encode_table(phys)`：`phys & PTE_PHYS_MASK`；`encode_leaf(phys, perm)`：`(phys & PTE_PHYS_MASK) | user_flags(perm)`。
- `user_flags(perm)`：恒置 `V|PLVL|PLVH|MATL`；无读且无写时置 `PTE_NR`（不可读）；无执行时置 `PTE_NX`；有写时置 `PTE_D`。
- `replace_perm(pte, perm)`：`(pte & PTE_PHYS_MASK) | user_flags(perm)`。
- `pte_perm(pte)`：`PTE_NR` 为 0 时含 `READ`，`PTE_D` 置位时含 `WRITE`，`PTE_NX` 为 0 时含 `EXEC`。
- `clear_write(pte)`：`pte & !PTE_D`。
- `map_kernel`：使用 trait 默认实现（返回 `true`）；内核低地址直映由启动期 `DMW0 = 0x11` 完成（见 `loongarch64.md`）。

## host `paging_stub::Arch`

```rust
pub(crate) struct Arch;

impl PagingArch for Arch {
    const SUPPORTED: bool = false;
    const LEVELS: usize = 1;
    fn is_table(_: u64) -> bool { false }
    fn is_valid(_: u64) -> bool { false }
    fn is_user(_: u64) -> bool { false }
    fn table_phys(_: u64) -> Option<PhysAddr> { None }
    fn encode_table(_: PhysAddr) -> u64 { 0 }
    fn encode_leaf(_: PhysAddr, _: UserPerm) -> u64 { 0 }
    fn replace_perm(pte: u64, _: UserPerm) -> u64 { pte }
    fn pte_perm(_: u64) -> UserPerm { UserPerm::empty() }
    fn clear_write(pte: u64) -> u64 { pte }
}
```

- `SUPPORTED = false` 使 `AddressSpace::new()` 在 host 目标直接返回 `None`，所有地址空间功能不可用。
- stub 不再定义 `RootPageNumber`/`PageTable`；这两个类型由 `ostd::mm` 的通用实现提供（`mm/address_space/table.rs`）。

## 不变量与信任边界

- `Arch` 的编码/解码函数必须互逆：`table_phys(encode_table(pa)) == Some(pa)`（非零 `pa`）、`pte_perm(encode_leaf(pa, perm)) == perm`（对非空可表示权限）、`encode_leaf(pa, perm)` 满足 `is_valid` 与 `is_user`。
- `clear_write` 必须仅清除写位、保留其它权限位，使 `resolve_cow` 能够通过 `pte_perm(pte) | UserPerm::WRITE` 恢复原逻辑权限。
- 信任边界：硬件页表遍历与 TLB 重填、PTE 位布局与特权规范、启动期 identity 映射范围；`Arch` 实现只做纯位运算（`map_kernel` 通过 `AddressSpace` 的 `pub(crate)` 页表读写接口操作页表页，页表页访问本身的 `unsafe` 与不变量由 `AddressSpace` 保证）。
- 零成本：全部为关联函数/常量，编译期静态分派，无虚表、无运行时架构分支。
