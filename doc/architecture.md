# 架构

## 设计原则

- 使用 Rust 编写，内核为 `no_std`、`no_main`。
- 采用框内核（framekernel）架构：硬件与内存相关的 `unsafe` 操作集中在 `ostd` 内并封装为安全接口；`kernel` 及后续组件只使用安全 Rust，仅通过链接入口 `kernel_main` 与 `ostd` 启动代码衔接。
- 第三方依赖以源码形式 vendored 在 `vendor/`，构建离线进行。
- 面向 QEMU `virt` 平台，支持 riscv64 与 loongarch64。

## 组件划分

| 组件 | 类型 | 职责 |
| --- | --- | --- |
| `ostd/` | `no_std` 库 | 操作系统标准库：包含 `alloc`、`dma`、`hal`、`mm`、`mmio`、`sync` 模块；提供启动入口、硬件平台抽象、串口字节输出、关机、内存管理与全部 `unsafe` 封装 |
| `console/` | `no_std` 库（`sparkle-console`） | 基于 `ostd::hal::console_write` 的格式化控制台与 `print!`/`println!` 宏，供 kernel 与 tests 使用 |
| `virtio/` | `no_std` 库 | 硬件无关 virtio 块设备与队列：暴露 `DmaBuffer`、`Transport` trait 与 `VirtioBlk<T: Transport>`，不依赖 `ostd` |
| `kernel/` | `no_std` 库与二进制（`sparkle-kernel`） | 内核主体：安全 Rust 实现，库名 `sparkle_kernel`；二进制 `sparkle-kernel` 定义入口 `kernel_main`，不依赖测试库 |
| `tests/` | `no_std` 库与二进制（`sparkle-tests`） | 集成测试库与测试内核二进制 `sparkle-test-kernel`：提供页分配器自测、块设备正确性测试与 EXT4 smoke 测试，链接 `sparkle_kernel` 与 `sparkle_tests` 作为独立测试入口 |
| `syscall-macros/` | 过程宏库（`sparkle-syscall-macros`） | 系统调用声明与分派代码生成：`#[syscall_api]` 与 `#[syscall(Name, Num)]` |

后续组件（内存管理、调度、进程、VFS、系统调用等）按 crate 拆分，保持边界清晰。

## 内核源码布局

- `kernel/src/lib.rs`：声明 `fs`、`hal`、`logging`、`mm`、`panic`、`sync`、`syscall`、`task`、`trap` 模块（`trap` 仅在 riscv64 编译），导出库 `sparkle_kernel`。
- `kernel/src/main.rs`：定义二进制 `sparkle-kernel` 的入口 `kernel_main`：依次调用 `sparkle_kernel::logging::init()`、`sparkle_kernel::mm::init()`；当 `hal::USER_MODE_SUPPORTED` 为真时调用 `fs::init()` 与 `task::run_init()`，最后调用 `sparkle_kernel::hal::exit(0)`，返回类型为 `!`。
- `tests/src/lib.rs`：提供 `run_page_allocator`、`run_block_correctness`、`run_ext4_smoke` 与 `run_disk_tests`；`run_disk_tests` 通过 `sparkle_kernel::driver::probe_block` 探测 virtio 块设备并检测 EXT4 超级块魔数，自动选择 EXT4 smoke 或块设备正确性测试。
- `tests/src/main.rs`：定义测试内核二进制 `sparkle-test-kernel` 的入口 `kernel_main`：依次调用 `sparkle_kernel::logging::init()`、`sparkle_kernel::mm::init()`、`sparkle_tests::run_page_allocator()` 与 `sparkle_tests::run_disk_tests(sparkle_kernel::fs::mount)`，最后调用 `sparkle_kernel::hal::exit(0)`。
- `kernel/src/panic.rs`：定义 `#[panic_handler]`，打印 panic 信息后调用 `hal::exit(1)` 主动关机，避免评测等待超时；`kernel/src/trap.rs` 提供 `__sparkle_trap_rust`，实现 syscall 分派与未处理用户 trap 策略；`TrapFrame` 布局与偏移由 `ostd::hal` 定义并导出。
- `kernel/src/fs/`：`ext4.rs` 将 `crate::driver::VirtioBlk` 适配为 `ext4_view::Ext4Read`，挂载只读 `ext4-view` 文件系统。
- `kernel/src/mm/`：将 `ostd::alloc::KernelAllocator` 注册为 `#[global_allocator]`，`init()` 先初始化 `ostd` 堆，再用 `hal::ram_range()` 返回的区间初始化物理页分配器。
- `kernel/src/hal/`、`sync/`、`task/`、`syscall/`：内核侧平台适配（导出 `ostd::hal::exit` 与 `ostd::hal::ram_range`）、同步原语、任务与系统调用模块。
- 用户 ELF 加载器使用 `ostd::hal` 提供的 `ELF_MACHINE`、`USER_STACK_TOP`、`USER_STACK_PAGES`、`USER_STACK_INITIAL_OFFSET`，不在 kernel 中硬编码架构常量。
- `kernel/src/fs/`、`mm/`、`task/`、`hal/`、`sync/`、`syscall/` 各自包含 `api.rs`，作为该子系统的系统调用 API 模块；`task::api` 当前注册 `GetPid = 172`，返回 0，其余 API 模块为空。

## 系统调用基础设施

- `syscall-macros/` 提供过程宏：`#[syscall_api]` 标注内联模块，`#[syscall(Name, Num)]` 标注模块内的处理函数。
- 宏为模块生成模块内 `enum Syscall { Name = Num, ... }` 与 `pub fn dispatch(num: u16, args: &SyscallArgs) -> Option<SyscallResult>`；分派通过编译期生成的 `match` 完成，不依赖链接段。
- 宏校验同一模块内的 syscall 名与编号唯一；无处理函数的模块生成空 `enum Syscall {}` 与始终返回 `None` 的 `dispatch`。
- `kernel/src/syscall/mod.rs` 定义 `SyscallArgs`、`SyscallResult`、`ENOSYS`，提供按 `fs/mm/task/hal/sync/syscall` 顺序查询各子系统 `api::dispatch` 的中央 `dispatch`，并重导出两个宏。
- riscv64 用户态系统调用入口通过 `ecall` 进入 `ostd` trap handler，再调用 `kernel/src/syscall/mod.rs` 的 `sparkle_syscall_dispatch`；当前已实现 `write`、`exit`、`getpid`。loongarch64 用户态系统调用入口尚未实现。

## 硬件抽象层

`ostd/src/hal/` 集中所有硬件平台代码：

- `mod.rs`：按目标架构导出统一接口与 `PAGE_SIZE`。
- `riscv64/`、`loongarch64/`：各架构硬件实现，包含启动入口 `_start`、UART 串口输出、关机、内存屏障（`fence`）、平台内存映射（`virtio_mmio_slots`、`pci_ecam`、`pci_mmio_window`）、物理内存区间 `ram_range()`、identity map 区间 `kernel_identity_range()` / `mmio_identity_range()`；riscv64 另外提供 Sv39 PTE 编码与页表原语、`TrapFrame` 布局、trap 入口汇编以及 `enter_user_root`/`switch_root` 原语。
- `host/`：非裸机目标的主机回退实现，`ram_range()` 返回空区间 `(0, 0)`。
- `linker/<arch>.ld`：各架构链接脚本。
- `kernel/src/driver/virtio/`：在 `ostd` 底层原语之上实现 `virtio::Transport`（MMIO 与 PCI 传输）与 `virtio::DmaBuffer` 适配器，并通过 `kernel::driver` 暴露 `VirtioBlk`、`probe_block`、`BlockError`、`SECTOR_SIZE`；`virtio` crate 不依赖 `ostd`，`ostd` 也不依赖 `virtio`。

各架构的 `ram_range()` 提供保守的可用物理内存区间：riscv64 为 `0x81000000..0x82000000`，loongarch64 为 `0x01000000..0x02000000`。

内存屏障由 `hal` 提供。

## 启动流程

内核入口符号为 `_start`，由 `ostd/src/hal/` 中各架构模块的 `global_asm!` 定义：

1. 设置栈指针为链接脚本定义的 `__stack_top`（64 KiB 栈）。
2. 清零 `.bss`（`__bss_start` 至 `__bss_end`）。
3. 调用 `kernel_main`。
4. 若 `kernel_main` 异常返回，则进入 `halt` 循环（riscv64 为 `wfi` 循环，loongarch64 为 `idle 0` 循环）；这是防御性兜底。

普通内核的 `kernel_main` 返回类型为 `!`，正常流程不会返回：它依次调用 `logging::init()`、`mm::init()`，在 riscv64 下调用 `fs::init()` 与 `task::run_init()`，最后调用 `hal::exit(0)` 主动关机。测试内核二进制 `sparkle-test-kernel` 使用同一 `_start` 启动路径，其 `kernel_main` 在相同初始化后运行测试。

## 目标平台

| 架构 | Rust target | 加载地址 | 引导方式 |
| --- | --- | --- | --- |
| riscv64 | `riscv64gc-unknown-none-elf` | `0x80200000` | OpenSBI（`-bios default`），S-mode |
| loongarch64 | `loongarch64-unknown-none` | `0x200000` | QEMU 直接加载 ELF |

### 平台设备

| 功能 | riscv64 | loongarch64 |
| --- | --- | --- |
| 串口（16550） | MMIO `0x10000000` | MMIO `0x1fe001e0` |
| 关机 | SBI SRST（`ecall`，EID `0x53525354`，shutdown） | ACPI GED S5（`0x100e001c` 写 `0x34`） |
| 待机 | `wfi` | `spin_loop` |

## 内存与地址空间

- 地址空间策略统一位于 `ostd::mm::address_space`：`AddressSpace` 持有 `PageTable` 并提供用户页权限、`with_user_write`、`activate` 与 `root_phys_addr`；riscv64 的 Sv39 PTE 编码、页表遍历/映射/翻译与 `RootPageNumber`/`PageTable` 描述符位于 `ostd::hal::riscv64::paging`；非 riscv64 目标由 `ostd::hal` 内的 `paging_stub` 提供同一接口，地址空间与 `ostd::task` 本身不包含目标架构细分。
- 用户态进入封装位于 `ostd::task`：提供 `enter_user` 与 `enter_user_root_phys`，底层调用 `ostd::hal` 的 trap 入口原语；`TrapFrame` 布局与偏移、trap 入口汇编及 `enter_user_root`/`switch_root` 原语保留在 `ostd::hal`，内核只提供 `__sparkle_trap_rust` 策略与 syscall 分派。
- 用户内存由 `AddressSpace` 翻译为按页拆分的字节切片：可写范围通过安全的 `with_user_write(addr, len, |&mut [&mut [u8]]| ...)` 翻译后运行闭包；校验用户位、读写权限、范围溢出与页边界，使用可失败分配，不向调用者暴露物理地址。切片跨页不保证物理连续，具体类型转换在 `ostd` 之外按切片分别处理，不能跨切片直接 cast。内核 `getdents` 使用 `with_user_write` 写入用户缓冲区，其余用户内存访问通过当前进程的 `AddressSpace::read_user`/`write_user` 完成，不保存全局地址空间裸指针。
- `ostd::sync::RwLock` 提供自旋读写锁，用于物理页与页表并发访问保护。
- 内核镜像布局由 `ostd/src/hal/linker/<arch>.ld` 定义：`.text`（入口段保留）、`.rodata`、`.data`、`.bss`、`.stack`（64 KiB）。
- 堆分配器：`ostd::alloc` 封装 `buddy_system_allocator` 的 `LockedHeap<32>`，静态 2 MiB 堆位于 `.bss`，通过 `KernelAllocator` 实现 `GlobalAlloc`；内核 `mm` 注册并初始化该分配器。
- 物理页分配器：`ostd::mm` 封装 `buddy_system_allocator` 的 `LockedFrameAllocator<33>`（启用 `alloc` feature），`PAGE_SIZE = 4096`；`init(start, end)` 以页帧为单位加入区间，`alloc_pages(count)` 分配连续页，`free_pages(addr, count)` 归还页。`init` 忽略空区间或重复初始化。
- 文件系统：只读挂载 `ext4-view` 1.0.0，经 `kernel/src/fs/ext4.rs` 适配 `crate::driver::VirtioBlk` 块设备。
- 用户态：`kernel/src/task/init.rs` 挂载 EXT4 并启动 `/init`；`kernel/src/task/elf.rs` 加载静态 ELF64、映射 `PT_LOAD` 段与用户栈；用户态 init 扫描磁盘测试组并通过 `clone`/`execve`/`wait4` 串行执行测试。loongarch64 用户态尚未实现。

### 内存管理规则（CortenMM 方向）

- 页表单层抽象：地址空间以页表作为唯一映射结构，不引入 VMA 树；映射属性、所有权、COW、dirty 等状态存放在 per-PTE metadata 中。
- 页表页描述符：每个页表页对应一个描述符，保存页表页的 `FrameTracker`、per-PTE metadata 数组及一把 `RwLock`。
- 锁协议（页表页）：遍历页表时对路径上的页表页持读锁；修改目标 PTE 时在目标页表页写锁下完成。锁按页表层级顺序获取，持锁期间禁止分配内存、阻塞或进入用户态拷贝。
- 内容页帧锁：`ostd::mm::frame_lock` 维护按物理页框号直接索引的全局 `RwLock` 表，表项数量由物理页池大小决定，在 `ostd::mm::init` 中按 `ram_range()` 初始化；索引计算公式为 `(phys - pool_base) / PAGE_SIZE`，运行时无分配、无查表。
- 用户内存访问锁顺序：先在页表页读锁下解析 PTE 并 `clone` `FrameTracker`，释放页表页锁；再按 PFN 排序去重获取内容页帧读/写 guard，最后在闭包中运行；写访问期间不允许同一缓冲区出现重复 PFN，以避免两个可变切片别名同一物理页。
- 内容页帧锁只保护页框内容；页表页内容、PTE 与 `PteMeta` 仍由页表页锁保护。帧生命周期由 `FrameTracker` 的 `Arc` 维持，锁表不负责分配或回收。
- `FrameTracker`：物理页 RAII 所有权句柄，非 `Copy`/`Clone`，记录向 buddy 向上取整后的页数，`Drop` 时精确归还；所有权转移使用 `leak`/`into_raw`。用户页的生命周期由对应 PTE metadata 持有。
- 用户内存访问：不向调用者暴露物理地址；翻译结果必须是带页锁的 guard，或在 guard 内完成拷贝。类型转换属于 `ostd` 之外。返回多个切片时按页分段，不允许跨切片直接 cast。
- 当前实现已具备 `FrameTracker` 与页锁基础；`AddressSpace` 迁移到页表页描述符、per-PTE metadata 以及移除临时映射记录仍待完成，`PageTable::translated_byte_buffer*` 的裸切片接口仅作为 HAL 内部的 `unsafe` 低层接口保留。

## 当前状态

- 已完成：双架构最小内核启动、串口输出、主动关机、堆分配器、物理页分配器、系统调用声明与分派框架、virtio 块设备驱动、只读 EXT4 挂载、页分配器自测、块设备正确性与 EXT4 smoke 测试、riscv64 用户态 init 与 basic 测试集执行。
- 当前阶段目标与子里程碑见 `ROADMAP.md`。
