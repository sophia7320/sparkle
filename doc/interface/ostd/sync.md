# `ostd::sync`

源码：`ostd/src/sync.rs`。

忙等自旋读写锁、互斥锁及单 hart 所有权标记。全部锁不睡眠、不支持优先级继承、无中毒（poisoning）语义。

## `RwLock<T: ?Sized>`

```rust
pub struct RwLock<T: ?Sized> {
    state: AtomicUsize,    // 高位 WRITER 位 + 低位读者计数；私有
    data: UnsafeCell<T>,   // 受保护值；私有
}
```

- `WRITER = 1 << (usize::BITS - 1)`，`READER_MASK = WRITER - 1`。
- `unsafe impl<T: ?Sized + Send> Send for RwLock<T>`；`unsafe impl<T: ?Sized + Send + Sync> Sync for RwLock<T>`。
- 读者上限为 `READER_MASK`（不溢出到写者位）。

### 方法

```rust
impl<T> RwLock<T> {
    pub const fn new(data: T) -> Self;
    pub fn into_inner(self) -> T;
}

impl<T: ?Sized> RwLock<T> {
    pub fn read(&self) -> RwLockReadGuard<'_, T>;
    pub fn write(&self) -> RwLockWriteGuard<'_, T>;
    pub fn try_read(&self) -> Option<RwLockReadGuard<'_, T>>;
    pub fn try_write(&self) -> Option<RwLockWriteGuard<'_, T>>;
}
```

- `read`：在无写者且读者未满时以 `compare_exchange_weak` 递增计数（Acquire/Relaxed），否则 `spin_loop` 重试。
- `write`：仅当状态为 0 时 CAS 为 `WRITER`（Acquire/Relaxed），否则自旋。
- `try_read`/`try_write`：不等待，失败返回 `None`。
- 释放：读守卫 `fetch_sub(1, Release)`；写守卫 `store(0, Release)`。

### 守卫

```rust
pub struct RwLockReadGuard<'a, T: ?Sized> { /* lock: &'a RwLock<T>, PhantomData<&'a T> */ }
// 实现 Deref<Target = T> 与 Drop

pub struct RwLockWriteGuard<'a, T: ?Sized> { /* lock: &'a RwLock<T> */ }
// 实现 Deref<Target = T>、DerefMut 与 Drop
```

- 守卫字段私有；`Deref`/`DerefMut` 在 `unsafe` 中基于锁协议访问 `UnsafeCell`。

## `Mutex<T: ?Sized>`

```rust
pub struct Mutex<T: ?Sized> {
    locked: AtomicBool,   // 互斥标志；私有
    data: UnsafeCell<T>,  // 受保护值；私有
}
```

- `unsafe impl<T: ?Sized + Send> Send for Mutex<T>`；`unsafe impl<T: ?Sized + Send> Sync for Mutex<T>`。

### 方法

```rust
impl<T> Mutex<T> {
    pub const fn new(data: T) -> Self;
    pub fn into_inner(self) -> T;
}

impl<T: ?Sized> Mutex<T> {
    pub fn lock(&self) -> MutexGuard<'_, T>;
    pub fn try_lock(&self) -> Option<MutexGuard<'_, T>>;
}
```

- `lock` 以 `compare_exchange_weak(false, true, Acquire, Relaxed)` 自旋获取；`try_lock` 不等待。
- 释放：守卫 `Drop` 中 `store(false, Release)`。

### 守卫

```rust
pub struct MutexGuard<'a, T: ?Sized> { /* lock: &'a Mutex<T> */ }
// 实现 Deref<Target = T>、DerefMut 与 Drop
```

## `SingleHart<T>`

```rust
/// 声明值由单 hart 内核执行流独占访问的包装器。
pub struct SingleHart<T>(T);
unsafe impl<T> Send for SingleHart<T>;
```

```rust
impl<T> SingleHart<T> {
    pub const fn new(value: T) -> Self;
    pub fn get(&self) -> &T;
    pub fn get_mut(&mut self) -> &mut T;
    pub fn into_inner(self) -> T;
}
```

- 用于持有内部表示非 `Send` 的值（例如基于 reader 的文件系统缓存）；`unsafe impl Send` 不要求 `T: Send`。
- 约束：包装值在存在其它引用期间不得被并发访问或迁移到另一 hart；所有访问由持有该值的锁串行化。当前内核在单 hart 上协作运行并通过 `Mutex` 串行化文件系统状态。

## 锁规则

- 所有锁为忙等自旋锁；持有期间不得执行阻塞 I/O、可能触发缺页的用户内存拷贝或重 CPU 计算。
- 不可重入：同一执行流重复获取同一 `Mutex` 或 `RwLock` 写锁会死锁；`RwLock` 读锁可被同一执行流再次获取（当前实现无递归计数，依赖读者计数上限与调用者不升级为写锁）。
- 锁顺序由调用者保证；内容页帧锁按物理页号直接索引，获取多个内容页锁时按 PFN 升序获取（见 `mm/address_space.md`）。
- 无守卫的自旋释放前不触发任何回调；`Drop` 顺序决定锁释放顺序。

## 信任边界与 `unsafe`

- `unsafe impl Send/Sync` 与守卫 `Deref`/`DerefMut` 中的 `UnsafeCell` 访问依赖原子操作的内存序与锁协议；原子指令由目标架构提供。
- 注释中的 `SAFETY` 前提：`UnsafeCell` 仅通过守卫暴露；单 hart 不变量由持有锁与调度模型共同保证。

## 零成本

- 锁状态为单字原子变量，`RwLock` 单字同时编码写者位与读者计数；无堆分配、无等待队列；守卫仅在 `Drop` 执行一次原子释放。
