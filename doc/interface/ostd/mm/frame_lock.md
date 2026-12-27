# `ostd::mm::frame_lock`

源码：`ostd/src/mm/frame_lock.rs`。

按物理页框号（PFN）直接索引的全局内容页帧 `RwLock<()>` 表：为每个受管物理页提供独立读写锁，保护页内容访问，粒度为一页；替代全局单锁方案。

## 常量与静态表

```rust
const FRAME_LOCK_COUNT: usize = FRAME_POOL_BYTES / PAGE_SIZE; // Makefile 默认 256 MiB / 4 KiB = 65536；环境变量未设置时 128 MiB / 4 KiB = 32768

static FRAME_LOCKS: [RwLock<()>; FRAME_LOCK_COUNT]; // 常量初始化为未加锁
static FRAME_LOCK_BASE: AtomicUsize;  // 受管区间起始物理地址
static FRAME_LOCK_LIMIT: AtomicUsize; // 受管页数
```

- `FRAME_LOCK_COUNT` 由编译期 `SPARKLE_FRAME_POOL_MB` 决定；表为静态数组，无堆分配。
- 索引为 `(phys - base) / PAGE_SIZE`，直接映射到唯一表项，无哈希冲突。

## 内部接口（`pub(crate)`）

```rust
pub(crate) fn init(start: PhysAddr, end: PhysAddr);
pub(crate) fn lock_for(phys: PhysAddr) -> Option<&'static RwLock<()>>;
pub(crate) fn self_check() -> Result<(), &'static str>;
```

### `init`

- 计算 `count = (end - start) / PAGE_SIZE`，断言 `count <= FRAME_LOCK_COUNT`（消息 `"frame pool exceeds the configured frame-lock table"`）。
- 以 `Release` 顺序写入 `FRAME_LOCK_BASE = start`、`FRAME_LOCK_LIMIT = count`。
- 由 `mm::init` 在帧分配器初始化时调用一次。

### `lock_for`

- 以 `Acquire` 读取 `base`/`limit`；`phys < base` 或 `(phys - base) / PAGE_SIZE >= limit` 时返回 `None`（非受管物理页无内容锁，例如内核镜像、页表页以外的未管理区域）。
- 返回 `&'static RwLock<()>`；调用者通过 `lock.read()`/`lock.write()` 获取守卫，守卫持有期间直接访问该物理页内容或构造切片。
- 索引由 `(phys - base)` 直接除法与数组索引完成，O(1)、无分配。

### `self_check`

返回 `Result<(), &'static str>`，校验：
- 表已初始化且 `0 < limit <= FRAME_LOCK_COUNT`；
- 区间前一页与区间后一页（若可表示）无锁；
- 每个受管页都映射到对应数组项且相邻页映射到不同锁；
- 实际尝试 `try_write`/`try_read` 验证写排他、读写互斥与读共享。

## 不变量与并发规则

- 仅在 `mm::init` 成功后表有效；`lock_for` 对区间内页恒返回 `Some`，区间外恒返回 `None`。
- 所有对受管理用户内容页的读写必须经 `lock_for(phys)` 加读/写锁后执行；锁表不做死锁检测，同时获取多页锁时按 PFN 升序获取（`mm/address_space/table.rs` 的 `AddressSpace::with_user_write`/`with_user_read` 对 PFN 排序）。
- 锁为自旋锁，持有期间不得阻塞或重计算；页表页自身的修改使用页表描述符内的独立锁，不占内容页帧锁。
- `FRAME_LOCK_BASE`/`LIMIT` 的写入发生在启动期建线程之前，读侧使用 `Acquire`/`Release`；运行期不再修改。

## 信任边界与 `unsafe`

- 全局静态数组与裸物理地址到物理内存的直接映射是信任边界；Rust 类型系统不验证 `phys` 对应的页确实存在或已被分配。
- 调用者必须只对受管物理页经由 `lock_for` 取得锁；`lock_for` 返回 `None` 时不得访问内容页。

## 零成本

- 每个受管页预分配一个 `RwLock<()>`（单字原子状态）于静态数组；查表为一次减法/除法/数组索引，无哈希、无动态分配、无全局锁竞争。
