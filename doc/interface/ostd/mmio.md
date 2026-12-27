# `ostd::mmio`

源码：`ostd/src/mmio.rs`。

`MmioRegion` 表示一段已 identity-mapped 的 MMIO 物理区域，提供带边界与对齐检查的 volatile 读写。

## `MmioRegion`

```rust
pub struct MmioRegion {
    phys: PhysAddr, // 区域物理基址；私有
    len: usize,     // 区域字节数；私有
}
```

### 构造与查询

```rust
/// 构造 MMIO 区域；`phys` 必须 8 字节对齐。
pub fn new(phys: PhysAddr, len: usize) -> Self;
pub fn base(&self) -> PhysAddr;
```

- `new` 在 `phys.as_usize() % 8 != 0` 时 panic（`"MMIO base must be 8-byte aligned"`）。
- 构造不验证 `phys..phys + len` 是否属于 HAL 的 `mmio_identity_range()`，也不登记独占所有权；调用者须保证区间有效且不与其它区域别名。

### 访问方法

```rust
pub fn read8(&self, offset: usize) -> u8;
pub fn read16(&self, offset: usize) -> u16;
pub fn read32(&self, offset: usize) -> u32;
pub fn read64(&self, offset: usize) -> u64;

pub fn write8(&self, offset: usize, value: u8);
pub fn write16(&self, offset: usize, value: u16);
pub fn write32(&self, offset: usize, value: u32);
pub fn write64(&self, offset: usize, value: u64);
```

- 均通过裸指针执行 `read_volatile`/`write_volatile`。
- 边界检查：`offset <= len && len - offset >= size`，否则 panic（`"MMIO access out of bounds"`）。
- 对齐检查：16/32/64 位访问要求 `offset % size == 0`，否则 panic（`"MMIO access must be aligned"`）；8 位无对齐要求。
- `write*` 只要求 `&self`（MMIO 寄存器副作用由设备决定，不由 Rust 借用别名约束）。

## 不变量

- `phys` 8 字节对齐；`len` 覆盖所有合法偏移。
- 内部访问不会越出 `[phys, phys + len)`。
- 无整数溢出：`len - offset >= size` 在 `offset <= len` 前提下计算。

## 信任边界与 `unsafe`

- `unsafe` 用于由物理地址转换的裸指针 volatile 访问；前提是区域已由启动期页表 identity map（见 `hal/riscv64`、`hal/loongarch64` 的 `mmio_identity_range`，以及 `AddressSpace::new` 经 `Arch::map_kernel` 的映射，细节见 `hal/paging.md`）且映射有效。
- 设备寄存器语义、读写副作用与并发访问顺序属于信任边界；需要顺序时调用者显式使用 HAL `fence` 或驱动协议规定的屏障。

## 零成本

- 访问为单条 volatile 读写指令加编译期可内联的边界/对齐检查；无锁、无堆分配、无拷贝。
