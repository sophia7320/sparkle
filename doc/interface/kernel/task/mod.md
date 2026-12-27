# `kernel::task`

源文件：`task/mod.rs`、`task/init.rs`、`task/elf.rs`、`task/process.rs`、`task/api.rs`。

## 模块结构

```rust
// task/mod.rs
pub mod api;
mod elf;
mod init;
pub(crate) mod process;

pub use init::run_init;
```

- `task::api`：任务、时间、调度、凭证、信号与间隔定时器系统调用（见 `task/api.md`）。
- `task::process`：`pub(crate)` 模块，定义 `TaskManager`、`Process`、`SigAction`、`SharedSpace`、调度/信号/定时器/等待/内存/执行函数；fd 槽表/对象类型 `FdTable`、`FileObject`、`FileDescription`、`CloseEvents` 位于 `fs::fd`（见 `task/process.md`、`../fs/fd.md`）；仅在 `sparkle_kernel` crate 内可见。
- `task::elf`：私有模块，ELF64 加载与初始用户栈构造；供 `task::process` 内部使用（见 `task/elf.md`）。
- `task::init`：`run_init` 的内核启动入口（见 `task/init.md`），通过 `pub use init::run_init` 对外导出。
- 零成本说明：`task` 不持有动态 trait 对象；任务表使用 `BTreeMap<usize, Box<Process>>`，就绪队列使用 `BinaryHeap<SchedEntry>`，所有进程状态在单把 `spin::Lazy<Mutex<Option<TaskManager>>>` 下串行化。
