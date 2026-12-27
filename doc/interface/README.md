# 接口文档

本目录按 crate 与源码目录组织，声明 `sparkle` 各 crate（含内核 crate）的稳定接口与内部契约：结构体字段、trait、公开方法/函数、错误类型、锁与内存序规则、`unsafe`/信任边界及零成本说明。行为与设计背景见 [../architecture/README.md](../architecture/README.md)。

## 约定

- 签名使用实际源码中的 Rust 语法；省略函数体。所有签名以当前源码为准，源码变更时同步更新对应条目。
- 除特别标明为 `pub(crate)` 或“内部”的项外，列出的项均为 crate 公开接口。
- 所有 crate 均为 `no_std`；`unsafe` 仅允许出现在 `ostd/`。`ostd` 对外暴露安全接口，内部以 `// SAFETY:` 注释标记 `unsafe` 前提。
- 每个文件在“源码”一节列出对应源文件；接口条目描述当前事实与约束，不记录实现历史。
- “不变量”指必须由类型、构造或调用者保证的性质；“信任边界”指硬件、MMIO、DMA、设备或汇编 ABI 等无法由 Rust 类型系统证明的前提。
- 锁规则：`ostd::sync` 为忙等自旋锁，持有期间不得执行阻塞操作、可能缺页的用户拷贝或重 CPU 计算；页表页锁与内容页帧锁粒度不同，见 `ostd/mm/address_space.md`；页表编码契约见 `ostd/hal/paging.md`。
- 零成本说明标注机制在热路径上的运行时开销；注解式 syscall 分派与静态 `cfg` 平台选择不做运行时查找或额外堆分配。
- `doc/interface/kernel/**` 描述内核 crate，由内核接口文档单独维护，入口见 [kernel/README.md](kernel/README.md)。

## 索引

### `ostd/`

- [lib.md](ostd/lib.md)：crate 根、模块导出与依赖。
- [alloc.md](ostd/alloc.md)：静态堆、`KernelAllocator` 与 `init`。
- [config.md](ostd/config.md)：编译期环境变量解析辅助（crate 内部契约）。
- [dma.md](ostd/dma.md)：静态 DMA 池与 `DmaBuffer`。
- [mmio.md](ostd/mmio.md)：`MmioRegion` volatile 访问。
- [sync.md](ostd/sync.md)：`RwLock`、`Mutex`、守卫与 `SingleHart`。
- [task.md](ostd/task.md)：用户态进入封装。
- [mm/mod.md](ostd/mm/mod.md)：地址类型、`UserPerm`、帧分配器与 `frame_lock_self_check`。
- [mm/frame.md](ostd/mm/frame.md)：`FrameTracker` 与单页帧缓存。
- [mm/frame_lock.md](ostd/mm/frame_lock.md)：按物理页号索引的全局内容页锁表。
- [mm/address_space.md](ostd/mm/address_space.md)：`AddressSpace`（`PageTable` 别名）、`RootPageNumber`、`PagingArch` trait 与通用页表/COW/用户内存访问。
- [hal/mod.md](ostd/hal/mod.md)：HAL 平台选择、公共常量/函数、信号帧数据结构与 `TrapFrame` 方法。
- [hal/riscv64.md](ostd/hal/riscv64.md)：riscv64 平台实现、trap 入口、信号帧编解码与定时器。
- [hal/loongarch64.md](ostd/hal/loongarch64.md)：loongarch64 平台实现、trap 入口、信号帧编解码与定时器。
- [hal/host.md](ostd/hal/host.md)：主机回退、trap stub 与 paging stub。
- [hal/paging.md](ostd/hal/paging.md)：页表后端 `Arch`（实现 `PagingArch`）、PTE 编码与内核 identity 映射契约。

### `virtio/`

- [lib.md](virtio/lib.md)：crate 根与导出。
- [transport.md](virtio/transport.md)：`DmaBuffer`、`Transport` trait 与队列内存布局约定。
- [queue.md](virtio/queue.md)：分体队列内部实现、块队列状态机与毒化规则。
- [blk.md](virtio/blk.md)：`VirtioBlk`、请求布局与 `BlockError`。
- [net.md](virtio/net.md)：`VirtioNet`、`PacketIo`、特性协商与 `NetError`。

### 其他 crate

- [console/lib.md](console/lib.md)：`sparkle-console` 格式化输出与宏。
- [syscall-macros/lib.md](syscall-macros/lib.md)：`#[syscall_api]` / `#[syscall]` 过程宏。
- [tests/lib.md](tests/lib.md)：`sparkle-tests` 测试库、测试内核入口与回归测试。
- [tests/user.md](tests/user.md)：内嵌用户态 `/init` 与 `hello.S` 夹具。

### `kernel/`

- [kernel/README.md](kernel/README.md)：内核 crate 接口索引、系统调用映射表、分派顺序、锁规则与当前限制。
- [kernel/lib.md](kernel/lib.md)、[logging.md](kernel/logging.md)、[panic.md](kernel/panic.md)：crate 根、日志与 panic 处理。
- [kernel/trap.md](kernel/trap.md)、[hal.md](kernel/hal.md)、[mm.md](kernel/mm.md)、[sync.md](kernel/sync.md)、[syscall.md](kernel/syscall.md)：trap 策略、HAL facade、内存与用户拷贝、同步与 Futex、系统调用 ABI 与过程宏分派。
- [kernel/driver/virtio.md](kernel/driver/virtio.md)：virtio 传输与块/网络设备探测。
- [kernel/fs/mod.md](kernel/fs/mod.md)、[fs/vfs.md](kernel/fs/vfs.md)、[fs/ext4.md](kernel/fs/ext4.md)、[fs/fs_impls.md](kernel/fs/fs_impls.md)、[fs/fd.md](kernel/fs/fd.md)、[fs/api.md](kernel/fs/api.md)：文件系统初始化、VFS trait、EXT4 适配、具体文件系统实现、FdSeam 与文件系统调用。
- [kernel/net/mod.md](kernel/net/mod.md)、[net/api.md](kernel/net/api.md)：loopback 网络状态与唤醒、socket 系统调用与 `fs::fd` 辅助契约（`net::api` 不再拦截 fd 操作）。
- [kernel/task/mod.md](kernel/task/mod.md)、[task/init.md](kernel/task/init.md)、[task/elf.md](kernel/task/elf.md)、[task/process.md](kernel/task/process.md)、[task/api.md](kernel/task/api.md)：任务初始化、ELF 加载、`TaskManager`/`Process`/`SharedSpace`/`MmState`、调度与阻塞等待、任务系统调用。
