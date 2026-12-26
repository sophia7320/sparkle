# 架构

## 设计原则

- 使用 Rust 编写，内核为 `no_std`、`no_main`。
- 采用框内核（framekernel）架构：硬件与内存相关的 `unsafe` 操作集中在 `ostd` 内并封装为安全接口；`kernel` 及后续组件只使用安全 Rust，仅通过入口 `kernel_main` 与 `ostd` 启动代码衔接。
- 第三方依赖以源码形式 vendored 在 `vendor/`，构建离线进行；仓库提交 `vendor-hidden.tar` 并在构建前恢复到 `vendor/`，以适应评测 clone 过滤隐藏文件与目录。
- 面向 QEMU `virt` 平台，支持 riscv64 与 loongarch64 两个架构，两个架构均实现用户态与系统调用路径。
- 内核运行在单 hart、协作调度模型上：用户进程在系统调用边界切换，不依赖时钟中断抢先调度。

## 组件划分

| 组件 | 类型 | 职责 |
| --- | --- | --- |
| `ostd/` | `no_std` 库 | 操作系统标准库：包含 `alloc`、`config`、`dma`、`hal`、`mm`、`mmio`、`sync`、`task` 模块；提供启动入口、硬件平台抽象、串口字节输出、关机、时间计数、内存与地址空间、页表后端、trap 入口、用户态进入封装及全部 `unsafe` 封装 |
| `console/` | `no_std` 库（`sparkle-console`） | 基于 `ostd::hal::console_write` 的格式化控制台与 `print!`/`println!` 宏，供 kernel 与 tests 使用 |
| `virtio/` | `no_std` 库 | 硬件无关 virtio 协议、队列与块设备：暴露 `DmaBuffer`、`Transport` trait 与 `VirtioBlk<T: Transport>`，不依赖 `ostd` |
| `kernel/` | `no_std` 库与二进制（`sparkle-kernel`） | 内核主体：库名 `sparkle_kernel`，二进制 `sparkle-kernel` 定义入口 `kernel_main`；包含 `driver`、`fs`、`hal`、`logging`、`mm`、`panic`、`sync`、`syscall`、`task`、`trap` 模块，不依赖测试库 |
| `tests/` | `no_std` 库与二进制（`sparkle-tests`） | 集成测试库与测试内核二进制 `sparkle-test-kernel`：提供页分配器自测、块设备正确性测试与 EXT4 smoke 测试；`tests/user/` 提供 freestanding 用户态 `/init` 源码与 `hello.S` 冒烟程序 |
| `syscall-macros/` | 过程宏库（`sparkle-syscall-macros`） | 系统调用声明与分派代码生成：`#[syscall_api]` 与 `#[syscall(Name, Num)]` |

## 内核源码布局

- `kernel/src/lib.rs`：声明 `driver`、`fs`、`hal`、`logging`、`mm`、`panic`（私有）、`sync`（私有）、`syscall`（私有）、`task`、`trap`（私有）模块，导出库 `sparkle_kernel`；`trap` 在两个架构下均参与编译。
- `kernel/src/main.rs`：定义二进制 `sparkle-kernel` 的入口 `kernel_main`：依次调用 `logging::init()`、`mm::init()`；当 `hal::USER_MODE_SUPPORTED` 为真时调用 `fs::init()` 与 `task::run_init()`，最后调用 `hal::exit(0)`，返回类型为 `!`。当前 riscv64 与 loongarch64 的 `USER_MODE_SUPPORTED` 均为 `true`。
- `kernel/src/panic.rs`：定义 `#[panic_handler]`，通过 `log::error!` 打印 panic 信息后调用 `hal::exit(1)` 主动关机，避免评测等待超时。
- `kernel/src/trap.rs`：提供 `__sparkle_trap_rust`，处理用户页写故障（调用 `process::handle_page_fault` 解析 COW，失败则打印原因并 `exit(1)`）、系统调用分派（`advance_sepc(4)`、`prepare_syscall`、`sparkle_syscall_dispatch`、`finish_syscall`）以及未处理用户 trap 的打印与 `exit(1)`。
- `kernel/src/mm/`：注册 `ostd::alloc::KernelAllocator` 为 `#[global_allocator]`；`init()` 初始化 `ostd` 堆与物理页分配器（含内容页帧锁表）；提供 `copy_from_user`/`copy_to_user`，经当前进程地址空间的闭包式用户访问接口完成拷贝，越界或不可访问返回 `Errno::EFAULT`。
- `kernel/src/task/`：`process.rs` 定义 `TaskManager`、`Process`、`SharedSpace`、调度与用户态上下文切换、地址空间与进程相关系统调用；`elf.rs` 加载 ELF64 和用户栈；`init.rs` 启动 `/init`；`api.rs` 暴露任务相关 syscall。
- `kernel/src/fs/`：`ext4.rs` 将 `crate::driver::VirtioBlk` 适配为 `ext4_view::Ext4Read` 并挂载只读 `ext4-view` 文件系统；`vfs.rs` 定义 `Vfs` trait 与全局 VFS 挂载；`fs_impls/` 提供根文件系统、EXT4 overlay、内存文件系统、procfs 与 devfs；`mod.rs` 挂载磁盘、安装根文件系统并写入内嵌 `/init`。
- `kernel/src/driver/`：在 `ostd` 的 DMA/MMIO 原语之上实现 `virtio::Transport`（MMIO 与 PCI）与 `virtio::DmaBuffer` 适配器，并通过 `kernel::driver` 暴露 `VirtioBlk`、`probe_block`、`BlockError`、`SECTOR_SIZE`。
- `kernel/src/hal/`：内核侧硬件抽象 facade，转发 `ostd::hal` 的 `USER_MODE_SUPPORTED`、`CLONE_TLS_ARG`、`CLONE_CHILD_TID_ARG`、`exit`、`ram_range`。
- `kernel/src/sync/`、`kernel/src/syscall/`、`kernel/src/logging.rs`：同步原语、系统调用分发与基础设施、基于 `log` 的控制台日志。
- `kernel/src/fs/`、`mm/`、`task/`、`hal/`、`sync/`、`syscall/` 各自包含 `api.rs`，作为该子系统的系统调用 API 模块。
- `tests/src/`：`page.rs` 页分配器自测；`block.rs` 块设备读写、错误路径与越界测试；`ext4.rs` EXT4 超级块、根目录与文件读取 smoke 测试；`lib.rs` 的 `run_disk_tests` 根据磁盘超级块魔数自动选择 EXT4 smoke 或块设备正确性测试。
- `tests/src/main.rs`：定义测试内核二进制 `sparkle-test-kernel` 的入口 `kernel_main`：依次调用 `sparkle_kernel::logging::init()`、`sparkle_kernel::mm::init()`、`sparkle_tests::run_page_allocator()`、`sparkle_tests::run_disk_tests(sparkle_kernel::fs::mount)`，最后调用 `sparkle_kernel::hal::exit(0)`。
- `tests/user/`：`init.c` 与 `init_start.S` 构成内嵌用户态 `/init`，由 `kernel/build.rs` 在构建时针对目标架构编译并嵌入内核；`hello.S` 为 `user-smoke`/`user-smoke-la` 的用户态 write/getpid/exit 冒烟程序。

## 系统调用基础设施

- `syscall-macros/` 提供过程宏：`#[syscall_api]` 标注内联模块，`#[syscall(Name, Num)]` 标注模块内的处理函数。
- 宏为模块生成模块内 `enum Syscall { Name = Num, ... }` 与 `pub fn dispatch(num: u16, args: &SyscallArgs) -> Option<SyscallResult>`；分派通过编译期生成的 `match` 完成，不依赖链接段。
- 宏校验同一模块内的 syscall 名与编号唯一；无处理函数的模块生成空 `enum Syscall {}` 与始终返回 `None` 的 `dispatch`。
- `kernel/src/syscall/mod.rs` 定义 `SyscallArgs { args: [usize; 6] }`、Linux 负数风格 `Errno`（`as_isize()` 转换为负值）与类型别名 `SyscallResult = Result<isize, Errno>`；提供用户字符串/argv 读取辅助函数，按 `fs/mm/task/hal/sync/syscall` 顺序查询各子系统 `api::dispatch` 并重导出两个宏。
- C-ABI 入口 `sparkle_syscall_dispatch(num, a0..a5)` 将未知编号、超出 `u16` 的编号与各模块未处理的编号统一映射为 `ENOSYS`。
- 用户态系统调用入口通过各架构 trap 进入 `ostd` trap handler，保存 `TrapFrame` 后调用 `__sparkle_trap_rust`；`TrapFrame` 的寄存器布局与字段偏移由 `ostd::hal` 的架构模块定义，内核只实现 trap 策略。

### 当前 syscall 覆盖

| 子系统 | 已注册 syscall（名称与编号） |
| --- | --- |
| `fs`（31） | `GetCwd` 17、`Dup` 23、`Dup3` 24、`MkdirAt` 34、`UnlinkAt` 35、`RenameAt` 38、`RenameAt2` 276、`UtimensAt` 88、`FaccessAt` 48、`FaccessAt2` 439、`Ioctl` 29、`Statfs` 43、`Fstatfs` 44、`Umount2` 39、`Mount` 40、`Chdir` 49、`OpenAt` 56、`Close` 57、`Pipe2` 59、`SocketPair` 199、`GetDents64` 61、`Read` 63、`Write` 64、`Writev` 66、`Fstat` 80、`Fcntl` 25、`Lseek` 62、`NewFstatat` 79、`Readlinkat` 78、`Ppoll` 73、`Statx` 291 |
| `mm`（4） | `Brk` 214、`Munmap` 215、`Mmap` 222、`Mprotect` 226 |
| `task`（45） | `GetPid` 172、`GetTid` 178、`GetPpid` 173、`Exit` 93、`ExitGroup` 94、`SchedYield` 124、`Clone` 220、`Execve` 221、`Wait4` 260、`Times` 153、`Uname` 160、`GetTimeOfDay` 169、`GetUid` 174、`GetEuid` 175、`GetGid` 176、`GetEgid` 177、`SetUid` 146、`SetGid` 144、`SetReUid` 145、`SetReGid` 143、`SetResUid` 147、`SetResGid` 149、`SetTidAddress` 96、`SetRobustList` 99、`RtSigaction` 134、`RtSigprocmask` 135、`RtSigreturn` 139、`ClockGettime` 113、`ClockGetres` 114、`ClockNanosleep` 115、`Prlimit64` 261、`GetRandom` 278、`Kill` 129、`Tkill` 130、`Tgkill` 131、`Sysinfo` 179、`SchedSetParam` 118、`SchedSetScheduler` 119、`SchedGetScheduler` 120、`SchedGetParam` 121、`SchedSetAffinity` 122、`SchedGetAffinity` 123、`SchedGetPriorityMax` 125、`SchedGetPriorityMin` 126、`Nanosleep` 101 |
| `sync`（1） | `Futex` 98 |
| `syscall`（1） | `Syslog` 116 |

部分系统调用为兼容性最小实现：凭证类（uid/gid）返回 0，信号类（`RtSig*`）无信号投递，调度参数类多为无操作或固定返回值（`SchedGetAffinity` 返回 CPU0 掩码、`SchedGetPriorityMax/Min` 返回 99/1），`Mount`/`Umount2` 只验证目标目录存在，`Readlinkat` 返回 `EINVAL`，`Ioctl` 仅处理 RTC 读取，`Statfs`/`Fstatfs` 返回固定参数；具体以各 `api.rs` 实现为准。

## 硬件抽象层

### 公共接口

`ostd/src/hal/mod.rs` 集中管理平台差异并按目标架构导出统一接口：

- 常量：`PAGE_SIZE`（4096）、`FRAME_POOL_MB`（由 `SPARKLE_FRAME_POOL_MB` 配置，默认 128）、`FRAME_POOL_BYTES`、`ARCH_NAME`、`ELF_MACHINE`、`USER_MODE_SUPPORTED`、`CLONE_TLS_ARG`、`CLONE_CHILD_TID_ARG`、`USER_VA_LIMIT`、`USER_STACK_TOP`、`USER_STACK_PAGES`（64）、`USER_STACK_INITIAL_OFFSET`（16）。
- 函数：`console_write`/`console_write_bytes`、`exit`、`halt`、`fence`、`flush_tlb`、`busy_wait_ms`、`current_time_us`/`current_time_ms`、`ram_range()`、`kernel_identity_range()`、`mmio_identity_range()`、`virtio_mmio_slots()`、`pci_ecam()`、`pci_mmio_window()`；及内部使用的 `paging` 后端、`TrapFrame`、`enter_user_root`、`switch_root`。
- 用户态进入封装位于 `ostd::task`：`enter_user` 与 `enter_user_root_phys` 转发到 HAL 的 `enter_user_root`。
- `ostd::sync` 提供自旋 `RwLock<T>`、`Mutex<T>` 与 `SingleHart<T>`；`SingleHart` 用于标记只在单 hart 执行流中持有、通过外部锁串行化的非 `Send` 值（如 `ext4_view::Ext4`）。

### riscv64

- 启动入口 `_start` 位于 `ostd/src/hal/riscv64/mod.rs` 的 `global_asm!`：设置栈为 `__stack_top`、清零 `.bss`、调用 `kernel_main`，异常返回时进入 `wfi` 循环。
- 平台：QEMU `virt`，加载地址 `0x80200000`，OpenSBI（`-bios default`）以 S-mode 启动；串口 16550 MMIO `0x10000000`；关机通过 SBI SRST（`ecall`，EID `0x53525354`，`a6 = 0`）；待机为 `wfi`；时间由 `rdtime`/`timebase` 10 MHz 加 1 s 偏移换算微秒/毫秒；`fence` 使用 `fence` 指令。
- 内存：`ram_range()` 为 `0x84000000 .. 0x84000000 + FRAME_POOL_BYTES`；`kernel_identity_range()` 为 `0x80000000 .. 0x90000000`（2 MiB 大页 identity map）；`mmio_identity_range()` 为 `0x10000000 .. 0x10010000`（4 KiB 页）；每份用户根页表在 `PageTable::new()` 中建立这些内核/MMIO identity 映射。
- 地址空间：Sv39 三级页表、4 KiB 页、`USER_VA_LIMIT = 1 << 39`；`TrapFrame` 保存 32 个通用寄存器及 `sepc/sstatus/scause/stval`；trap 入口在 32 KiB trap 栈上保存现场；`switch_root` 写 `satp` 并 `sfence.vma`，`enter_user_root` 安装 `stvec`、`sscratch`、`satp` 后 `sret`；`flush_tlb` 执行 `sfence.vma`。
- 设备：`virtio_mmio_slots()` 暴露 8 个槽位（`0x10001000` 起，每槽 `0x1000`）；`pci_ecam()` 与 `pci_mmio_window()` 返回 `None`。`ELF_MACHINE = 243`，`ARCH_NAME = "riscv64"`，`CLONE_TLS_ARG = 3`，`CLONE_CHILD_TID_ARG = 4`。

### loongarch64

- 启动入口 `_start` 位于 `ostd/src/hal/loongarch64/mod.rs` 的 `global_asm!`：设置栈为 `__stack_top`、清零 `.bss`，配置 DMW0 直接映射低 PLV0 物理 identity 区域、`STLBPS.PS = 12`、四级 9-bit 页表 `PWCL/PWCH`、TLB refill 入口 CSR `0x88`、trap 入口 CSR `0xc`、trap 栈 CSR `0x30`、`ECFG/PRMD/EUEN/CRMD` 后调用 `kernel_main`，异常返回时进入 `idle 0` 循环。
- 平台：QEMU `virt`，加载地址 `0x200000`，QEMU 直接加载 ELF；串口 16550 MMIO `0x1fe001e0`；关机通过 ACPI GED sleep-control 寄存器 `0x100e001c` 写入 `(5 << 2) | 0x20`（S5）；待机为 `spin_loop`；时间由 `rdtime.d` 与 `cpucfg` 报告的计时频率换算；`fence` 使用 `dbar 0`。
- 内存：`ram_range()` 为 `0x04000000 .. 0x04000000 + FRAME_POOL_BYTES`；`kernel_identity_range()` 为 `0x00200000 .. max(0x06000000, 0x04000000 + FRAME_POOL_BYTES)`（DMW0 直接映射覆盖）；`mmio_identity_range()` 为 `0x10000000 .. 0x80000000`；用户页表不复制内核 identity 映射。
- 地址空间：LoongArch 四级页表、4 KiB 页、`USER_VA_LIMIT = 1 << 47`；TLB refill 汇编 `__sparkle_user_tlb_refill` 使用 `lddir`/`ldpte`/`tlbfill`；trap 入口 `__sparkle_user_trap_entry` 在 32 KiB trap 栈上保存现场；`switch_root` 写 PGDH/PGDL 寄存器并 `invtlb`/`dbar`；`enter_user_root` 写 PGDH/PGDL、清寄存器后 `ertn`；`flush_tlb` 使用 `dbar 0`、`invtlb 0x0`、`dbar 0`；`TrapFrame` 保存 32 个寄存器和 `era/prmd/estat/badv`，写页故障检测页无效存储（PIS）与页修改异常（PME）。
- 设备：`virtio_mmio_slots()` 返回空；`pci_ecam()` 为 `0x20000000`（长度 `0x08000000`），`pci_mmio_window()` 为 `0x40000000`（长度 `0x40000000`）；`ELF_MACHINE = 258`，`ARCH_NAME = "loongarch64"`，`CLONE_TLS_ARG = 4`，`CLONE_CHILD_TID_ARG = 3`。

### 其他目标

`ostd/src/hal/host/mod.rs`、`paging_stub.rs` 与 `trap_stub.rs` 为非裸机目标（如主机 `cargo check`）提供回退：`USER_MODE_SUPPORTED = false`、`ram_range()` 返回 `(0, 0)`、页表操作返回失败或 `None`，不用于实际运行。

链接脚本位于 `ostd/src/hal/linker/{riscv64,loongarch64}.ld`，保留 `.text.entry` 入口段，节布局 `.text`、`.rodata`、`.data`、`.bss`、64 KiB `.stack`，并定义 `__stack_top`、`__bss_start`、`__bss_end`。

## 启动流程

1. 各架构 `_start` 设置内核栈、清零 `.bss` 并完成架构特定 CSR/页表模式初始化后调用 `kernel_main`；若 `kernel_main` 意外返回则进入对应架构的 `halt` 循环兜底。
2. 普通内核 `kernel_main`：初始化日志 → 初始化内核堆与物理页分配器（含内容页帧锁表）→ 在 `USER_MODE_SUPPORTED` 为真时初始化文件系统并运行用户 init → `hal::exit(0)`。
3. `fs::init()` 通过 `driver::probe_block()` 探测 virtio-blk（先 MMIO 后 PCI），以只读方式挂载 EXT4；成功后安装由 EXT4 overlay + procfs + devfs 组成的根文件系统，并在 `/init` 不存在时写入构建期嵌入的 `/init`。无块设备或挂载失败时记录告警/错误并返回，后续加载 `/init` 失败会以 `exit(1)` 结束。
4. `task::run_init()` 从 VFS 读取 `/init`，通过 ELF 加载器建立地址空间、映射用户栈并装入 `argc/argv/envp/auxv`，创建 PID 1 任务并经 `enter_user_root_phys` 进入用户态。用户态 `/init` 扫描根目录及子目录中发现的 `*_testcode.sh` 测试组，按组输出 `#### OS COMP TEST GROUP START <label> ####` / `END` 标记并执行测例；全部任务结束后调度器调用 `hal::exit(0)`。
5. 测试内核 `sparkle-test-kernel` 使用同一 `_start` 启动路径；其 `kernel_main` 在日志与内存初始化后运行页分配器自测，再通过 `run_disk_tests` 按磁盘内容运行 EXT4 smoke 或块设备正确性测试，最后 `hal::exit(0)`。块设备测试不参与普通内核启动。

## 目标平台与设备

| 架构 | Rust target | QEMU 机器 | 加载地址 | 引导方式 |
| --- | --- | --- | --- | --- |
| riscv64 | `riscv64gc-unknown-none-elf` | `virt` | `0x80200000` | OpenSBI（`-bios default`），S-mode，Sv39 |
| loongarch64 | `loongarch64-unknown-none` | `virt` | `0x200000` | QEMU 直接加载 ELF，四级页表 |

| 功能 | riscv64 | loongarch64 |
| --- | --- | --- |
| 串口（16550） | MMIO `0x10000000` | MMIO `0x1fe001e0` |
| 关机 | SBI SRST（`ecall`，EID `0x53525354`） | ACPI GED S5（`0x100e001c` 写 `0x34`） |
| 待机 | `wfi` | `spin_loop` |
| 时间源 | `rdtime`（10 MHz timebase + 1 s 偏移） | `rdtime.d` + `cpucfg` 计时频率 |
| virtio-blk 传输 | virtio-mmio（8 槽位） | PCI（ECAM `0x20000000`，BAR4 MMIO 窗口 `0x40000000`） |
| 时钟频率/计时 | `TIMEBASE_HZ = 10_000_000` | 依据 `cpucfg` 计算，缺省 100 MHz |

## 内存与地址空间

### 配置与分配器

内存相关大小可通过构建期环境变量配置，Makefile 将其导出为 `SPARKLE_*` 变量；`ostd/build.rs` 声明 `rerun-if-env-changed` 并将默认值注入编译环境，源码中未设置时使用相同默认值：

| 变量（Makefile / 源码） | Makefile 变量 | 默认值 | 作用 |
| --- | --- | --- | --- |
| `SPARKLE_FRAME_POOL_MB` | `FRAME_POOL_MB` | 128 | 物理页池大小（MiB），决定 `ram_range()` 大小与内容页帧锁表容量 |
| `SPARKLE_HEAP_MB` | `HEAP_MB` | 32 | 内核静态堆大小（MiB） |
| `SPARKLE_FRAME_CACHE_PAGES` | `FRAME_CACHE_PAGES` | 256 | 单页 `FrameTracker` 回收缓存容量（页） |
| `SPARKLE_DMA_POOL_KB` | `DMA_POOL_KB` | 64 | 静态 DMA 池大小（KiB） |

- 内核堆：`ostd::alloc` 在 `.bss` 中定义 4096 对齐的静态堆 `HeapStorage`，封装 `buddy_system_allocator::LockedHeap<32>`，默认 32 MiB；`KernelAllocator` 实现 `GlobalAlloc`；`init()` 幂等。
- 物理页分配器：`ostd::mm` 封装 `buddy_system_allocator::LockedFrameAllocator<33>`（启用 `alloc` feature），`PAGE_SIZE = 4096`；`init(start, end)` 校验页对齐、忽略空区间或重复初始化，并按区间初始化内容页帧锁表；`alloc_pages(count)` 分配连续页，`free_pages(addr, count)` 归还。
- `FrameTracker`：物理页 RAII 所有权句柄，非 `Copy`/`Clone`，分配时请求页数向上取整到 2 的幂，`alloc_zeroed` 将页面清零，记录对齐后的页数，`Drop` 时精确归还，`leak`/`into_raw` 转移所有权。单页分配优先从 `FRAME_CACHE`（`Mutex<FrameCache>`）取，单页释放优先放回缓存（容量 `SPARKLE_FRAME_CACHE_PAGES`，满则归还 buddy）；多页分配与释放直接走 buddy。
- DMA 池：`ostd::dma` 使用 `.bss` 静态池（默认 64 KiB），按对齐 bump 分配，不回收；提供带边界与对齐断言的 volatile 读写及切片拷贝方法。
- 内核镜像布局：`ostd/src/hal/linker/<arch>.ld` 定义 `.text`、`.rodata`、`.data`、`.bss`、`.stack`（64 KiB）；启动 C 代码在进入 `kernel_main` 前清空 `.bss`。

### 页表与元数据

- 地址空间策略位于 `ostd::mm::address_space`：`AddressSpace` 持有 `PageTable`，提供 `new`、`map_user_page`、`set_user_page_perm`、`unmap_user_page`、`resolve_cow`、`fork`、`activate`、`root_phys_addr`、`with_user_read`、`with_user_write`、`read_user`、`write_user`。`PageTable` 与 `RootPageNumber` 由 `ostd::hal::paging` 提供，riscv64 与 loongarch64 各自实现，主机目标使用 `paging_stub`；地址空间本身不包含目标架构细分。
- 页表描述符：`PageTable` 持有根页号 `root: RootPageNumber` 与页表页集合 `tables: Vec<TablePage>`；根页表的物理页号与页表页描述分开保存。每个 `TablePage` 包含页表页自身的 `FrameTracker`、可选的 `meta: Option<Vec<PteMeta>>`（每项对应一个 PTE）和一把 `RwLock<()>`。
- 叶页表页的元数据按需分配：`PteMeta` 只在首次写入/更新某页表页的表项时分配（`ensure_meta` 尝试预留 512 项并全部初始化），非叶页表页不分配元数据数组。`PteMeta` 保存 `frame: Option<Arc<FrameTracker>>`、`writable`、`cow`、`dirty`；页表页本身通过 PTE 低层遍历，映射属性、帧所有权与 COW 状态存放在 `PteMeta` 中。
- 地址空间不引入 VMA 树；映射、权限、COW 与 dirty 状态由叶 PTE 及其元数据直接表达。
- `map_user_page` 在目标页不存在时分配零页并写入 PTE 与元数据，已存在用户页时更新/扩展权限；所有映射、权限更新、解除映射、COW 解析、fork 以及地址空间切换都在硬件页表更新后刷新 TLB：riscv64 使用 `sfence.vma`，loongarch64 使用 `invtlb 0x0`（配 `dbar 0`）；`switch_root` 与 `enter_user_root` 同样刷新 TLB。
- 内核 image/MMIO 访问：riscv64 在每份用户根页表中建立 `kernel_identity_range` 与 `mmio_identity_range` identity 映射（2 MiB/4 KiB 页），因此 trap 进入内核时无需切换根页表；loongarch64 内核通过启动期配置的 DMW0 直接映射访问低 PLV0 物理 identity 区域，用户地址空间只通过 PGDL/PGDH 的四级页表映射用户空间。
- 当前返回用户页表的翻译结果均为带页表页锁/内容页帧锁保护的路径或按页切片，不再暴露可越界的裸用户切片接口。

### 锁协议与用户内存访问

- 页表页锁：每个 `TablePage` 拥有独立 `RwLock<()>`。读取表项、解析页表路径在目标页表页读锁下完成；修改 PTE、读/写 `PteMeta` 在目标页表页写锁下完成。`read_entry`/`write_entry`/`write_entry_meta`/`update_entry_perm`/`mark_cow` 是页表页锁的访问边界；叶页表解析在读取帧 `Arc` 后释放页表页锁，不把页表页锁跨到用户闭包中。
- 内容页帧锁表：`ostd::mm::frame_lock` 维护全局静态 `FRAME_LOCKS: [RwLock<()>; FRAME_POOL_BYTES / PAGE_SIZE]`，表项数量在编译期由 `SPARKLE_FRAME_POOL_MB` 决定；`ostd::mm::init` 调用 `frame_lock::init(start, end)` 记录当前物理页池基址与页数，并断言区间页数不超过锁表容量。`lock_for(phys)` 以 `(phys - pool_base) / PAGE_SIZE` 直接索引，运行时无分配、无查表；池外地址返回 `None`。
- 内容页帧锁只保护页框内容；页表页内容、PTE 与 `PteMeta` 仍由页表页锁保护。用户内容页帧的生命周期由 `PteMeta` 中的 `Arc<FrameTracker>` 维持，COW 共享页被多个页表项共同引用；锁表本身不负责帧的分配、回收或引用计数。
- `with_user_read(addr, len, |&[&[u8]]| ...)` 与 `with_user_write(addr, len, |&mut [&mut [u8]]| ...)` 的用户内存访问顺序：
  1. 校验地址范围不越过 `USER_VA_LIMIT`；按页拆分，每页在叶页表读锁下解析并 `clone` 该页关联的 `FrameTracker`（`Arc`），随后释放页表锁。写访问在解析前对每页调用 `resolve_cow`，若遇到 COW 页先完成复制并安装私有可写页。
  2. 收集各页 PFN，写访问要求同一缓冲区中各页 PFN 互不重复（否则返回 `None`，避免创建指向同一物理页的多个 `&mut` 切片别名）；读访问对 PFN 排序去重；写访问还校验去重后数量与页数相等。
  3. 按 PFN 升序依次获取内容页帧锁的读 guard（读接口）或写 guard（写接口），保持到闭包结束；`FrameTracker` 的 `Arc` 防止页框在闭包期间被释放。
  4. 按页构造 `&[u8]` / `&mut [u8]` 切片并交给闭包；切片跨页不保证物理连续，类型转换在 `ostd` 之外按切片处理，不能跨切片直接 cast。闭包内禁止阻塞 I/O、重 CPU 计算或再次进入用户态拷贝；锁为自旋锁。
- `read_user`/`write_user` 是上述闭包接口在单段字节 buffer 上的便利封装；内核 `copy_from_user`/`copy_to_user` 和 `getdents64` 等路径均通过当前进程的 `AddressSpace` 使用闭包接口访问用户内存，不向调用者返回裸物理地址，例如 `getdents64` 通过 `with_user_write` 写入目录项。`PageTable::with_user_*` 的返回值为 `Option<R>`，越界、未映射、缺少读/写权限、未分配元数据或页表查询失败时返回 `None`。

### COW、fork 与虚存系统调用

- `AddressSpace::fork()` 为子进程创建独立页表：遍历父页表的用户映射，通过 `PteMeta` 取得底层 `FrameTracker` 的共享引用。对可写/已标记 COW 的页，父子双方都安装只读映射并将 `cow = true`（riscv64 清除 PTE `W`，loongarch64 清除 PTE `D`），从而共享页面；原本只读的页直接共享帧、不进入 COW。fork 结束后刷新 TLB。
- COW 解析：`resolve_cow(va)` 检查目标用户页的 `PteMeta`，仅当 `cow` 为真时分配新的零页，将旧页内容拷贝到新页，安装带原权限加 `WRITE` 的私有 PTE、`cow = false`、`writable = true`、`dirty = true` 并刷新 TLB；非 COW 页若可写直接返回成功。用户写故障由 `__sparkle_trap_rust` 调用 `process::handle_page_fault` → 当前进程地址空间 `resolve_cow`；用户写访问闭包也会在取页前自动解析 COW。
- `brk`：维护进程 `brk_start`/`brk`；`brk(0)` 查询当前 `brk`；增大 `brk` 时为从旧 `brk` 上取整到页到新 `brk` 上取整的每页映射匿名读写页，失败保持原 `brk`；缩小 `brk` 只更新 `brk` 标记，不解除已映射页；低于 `brk_start` 的请求被钳制回当前 `brk`。
- `mmap`：要求 `len > 0`、地址页对齐（地址为 0 时由内核分配）、`offset` 页对齐；`addr == 0` 从 `mmap_next`（初始 `0x40000000`）页对齐分配并把 `mmap_next` 推进到新末尾；`addr != 0` 使用给定地址且保持 `mmap_next` 单调不减（`max`）。`prot` 按位映射为 `UserPerm` 的 READ/WRITE/EXEC；`fd >= 0` 且为打开的文件时先读入该文件当前内容，并把 `offset` 之后的数据拷入新页；无论 `fd` 是否为负，新页初始以可写权限映射，写入文件数据后再按 `prot` 设置最终权限（无 `fd` 时为全零页）。
- `MAP_FIXED`（`0x10`）：在映射前先对目标范围内的每一页调用 `unmap_user_page`，因此目标地址原有的旧映射被解除、随后安装的是新分配的全零页（或读取的文件数据），不会复用旧内容；普通非 `MAP_FIXED` 映射不会主动解除已有映射，若遇到已存在用户页则由 `map_user_page` 扩展权限。当前 `mmap` 不支持共享映射回写、按需缺页或匿名之外的扩展标志。
- `munmap`：要求页对齐且 `len > 0`，按页解除映射并释放对应帧；`mprotect`：要求页对齐，按页更新已有映射权限并刷新 TLB；两者均按页操作，不维护独立 VMA。
- 所有页表修改都会立即刷新对应架构 TLB；`switch_root`/`enter_user_root` 在切换地址空间时也会刷新，保证切换后使用新根页表。

## 进程、调度与用户态

### 任务管理器与调度

- `kernel/src/task/process.rs` 中的 `TaskManager` 是全局任务表：`procs: BTreeMap<usize, Box<Process>>`、`queue: BinaryHeap<SchedEntry>`、`current`、`next_pid`、`next_seq`；通过 `spin::Lazy<Mutex<Option<TaskManager>>>` 惰性初始化，`start_init()` 加载 `/init` 后建立 PID 1。
- `Process` 记录 `pid`、`tgid`、`ppid`、状态、退出码、`space: Option<SharedSpace>`、保存的 `TrapFrame`、`cwd`、`comm`、文件描述符表（上限 1024）、`brk_start`/`brk`、`mmap_next`、等待子进程信息、管道等待信息、定时等待/ futex 截止时间、`clear_child_tid`、`priority`、`resched`/`jump_to_user` 等。
- `SharedSpace(Arc<Mutex<AddressSpace>>)` 支持进程间共享同一地址空间（线程）；`fork` 生成独立地址空间；`Process` 状态包括 `Runnable`、`WaitingChild`、`WaitingPipe`、`Sleeping`、`WaitingFutex`、`Zombie`。
- 协作调度：进程只在系统调用返回、`sched_yield`、阻塞等待、退出或 `clone` 标记重调度时切换；`finish_syscall` 保存/恢复 `TrapFrame` 并切换到当前可运行任务。运行队列 `SchedEntry` 按 `priority` 降序、再按入队序号 FIFO（同序号按 pid）出队；没有可运行任务但存在睡眠/futex 超时任务时，内核通过 `busy_wait_ms` 等待到最近截止时间后唤醒，不会进入硬件定时器中断调度。无 SMP/hart 间调度。

### clone、execve 与 ELF 加载

- `clone` 按 Linux clone 标志处理：`CLONE_VM`（共享地址空间）、`CLONE_THREAD`（共享 tgid）、`CLONE_SETTLS`（写入 trap frame TLS 寄存器）、`CLONE_PARENT_SETTID`/`CLONE_CHILD_SETTID`/`CLONE_CHILD_CLEARTID`（用户 tid 写入与退出清零）、`new_sp` 设置子任务栈；ABI 参数位置由 HAL 的 `CLONE_TLS_ARG`/`CLONE_CHILD_TID_ARG` 决定，两架构不同。未带 `CLONE_VM` 时子进程通过 `AddressSpace::fork()` 获得 COW 地址空间。内部标志 `CLONE_REPLACE` 用于让 `execve` 复用 clone 路径。
- `execve`：读取并规范化路径，支持最多 4 层 `#!` shebang（解析解释器与可选参数，重写 argv），从 VFS 读取 ELF 并加载新地址空间，重置用户寄存器/trap 上下文，替换当前 `space` 后 `jump_to_user` 直接进入新程序入口；失败返回对应错误而不破坏旧地址空间（在新空间加载成功后才替换）。
- ELF 加载器 `task/elf.rs`：校验 ELF64 小端、`ELF_MACHINE`、`ET_EXEC`/`ET_DYN`；映射 `PT_LOAD` 段（按页先以可写映射写入文件数据，再设置最终 `PF_R/W/X` 权限），处理 `PT_PHDR`/`PT_INTERP`；对 `ET_DYN` 使用固定装载基址（主程序 `0x0010_0000`，解释器 `0x2000_0000`），只有一个 `PT_INTERP` 解释器时将其 ELF 一并加载并把入口设为解释器入口，在 auxv 中提供 `AT_PHDR/AT_PHENT/AT_PHNUM/AT_PAGESZ/AT_BASE/AT_ENTRY/AT_EXECFN` 等；用户栈固定为 `USER_STACK_TOP = 0x7fff_f000` 起 64 页（256 KiB），初始栈帧包含 `argc/argv/envp/auxv` 与 `AT_RANDOM` 数据。`read_user_cstring` 路径/字符串上限 256 字节，argv 最多 32 项。
- `start_init` 通过 VFS 读取 `/init` 并加载为用户态 PID 1；`init.c` 发现测试组后通过 `clone` + `execve`（或直接 `execve` busybox sh 脚本）+ `wait4` 串行运行测例。

### 等待、退出、信号、定时与 futex

- `wait4`：支持指定 pid、`-1` 等待任意子进程与 `WNOHANG`（`options & 1`），有僵尸子进程时回收并把 4 字节状态（`exit_code << 8`）写回用户地址；无子进程返回 `ECHILD`，无就绪子进程且未设 `WNOHANG` 时进入 `WaitingChild`，子进程退出时唤醒并写状态。
- `exit`/`exit_group`：将当前任务置为 `Zombie`、记录 `exit_code & 0xff`、关闭管道写端并唤醒读端、处理 `clear_child_tid`（写 0 并 `futex_wake`）；若父进程正等待则唤醒父进程并回收子进程；否则保留僵尸项等待父进程 `wait4`。
- `kill`/`tkill`/`tgkill`：校验信号 0..64，`sig == 0` 仅做存在性探测；非 0 信号将目标任务置为 `Zombie` 并记录 `128 + (sig & 0x7f)`，关闭管道写端唤醒读者；不支持信号处理函数或真实信号排队。
- 定时：`nanosleep`/`clock_nanosleep` 将当前进程置为 `Sleeping` 并记录唤醒时间，调度器在无其他可运行任务时忙等至最近截止时间；`clock_gettime`/`gettimeofday`/`times`/`sysinfo` 基于 HAL 单调时钟返回时间/固定内存信息。
- `futex`：支持 `FUTEX_WAIT`（读取用户 u32 比较期望值，不等返回 `EAGAIN`，超时返回 `ETIMEDOUT`）、`FUTEX_WAKE`、`FUTEX_WAIT_BITSET`、`FUTEX_WAKE_BITSET`、`FUTEX_REQUEUE`/`FUTEX_CMP_REQUEUE` 的最小实现；等待任务进入 `WaitingFutex`，唤醒或超时后重新入队。未实现优先级继承、bitset 掩码精确匹配等完整语义。

### 管道、socketpair 与 init 测试驱动

- 管道与 socketpair 共享 `MemVfs` 中的有界队列：每个 pipe 容量 16 KiB；读空管道且有写端时阻塞等待，写满且有读端时阻塞等待，读到无写端 EOF 或写端无读端时分别返回 0/`EPIPE`。`pipe2` 返回读写两端；`socketpair` 支持 `AF_UNIX`（domain 1）、`SOCK_STREAM`（type 低字节 1）、protocol 0，由两条反向 pipe 组成双向队列。
- 内嵌 `/init` 在 `/` 及子目录中查找 `*_testcode.sh` 作为测试组；对存在 busybox 可执行文件的组通过 `/bin/busybox sh <script>` 运行脚本，否则直接读取 `run-all.sh` 的 `tests="..."` 列表或扫描组目录中的 ELF 文件，为每个测例打印 `Testing <name> :` 后 `clone` + `execve` 并等待。组起止标记与官方测试脚本格式一致，用于 `official-test` 校验。

## 文件系统与 VFS

- `kernel/src/fs/vfs.rs` 定义 `Vfs` trait（`exists`、`is_dir`、`metadata`、`read_file`、`create_file`、`mkdir`、`unlink`、`rename`、`remove_dir`、`write_at`、`read_at`、`list_dir` 及 pipe 操作）和全局 `Mutex<Option<Box<dyn Vfs>>>` 挂载点；`normalize` 统一路径规范化。
- `kernel/src/fs/mod.rs::init()` 探测 virtio-blk、挂载只读 `ext4-view`，调用 `install_from_ext4` 安装 `RootFs`；`RootFs` 将 `/proc` 路由到 `ProcFs`、`/dev` 路由到 `DevFs`，其余路径交给 `Ext4Overlay`，目录列表在根目录追加 `proc`、`dev`；若 `/init` 不存在则把 `kernel/build.rs` 嵌入的 freestanding `/init` 写入根文件系统。
- `Ext4Overlay` 以 `ext4_view::Ext4`（只读基础层，使用 `ostd::sync::SingleHart` 包装）叠加可写内存树 `MemVfs` 与 whiteout 集合：新文件/目录修改留在内存，首次覆盖基础文件时从 EXT4 读入并物化；支持 `/bin`、`/lib`、`/lib64` 到 `/glibc` 或 `/musl` 套件目录的别名映射以及 `/bin/*` 到套件 busybox 的回退，以适配官方 release 镜像布局。写入不会回写块设备，重启即丢失。
- `MemVfs` 使用 `BTreeMap<String, VNode>` 保存目录/文件内容、inode 与权限，支持创建、按偏移写入扩展（不截断文件）、重命名（含子树）、删除与管道队列；未实现块粒度磁盘同步与真实 inode 分配策略。
- `ProcFs` 提供 `/proc/mounts`、`/proc/meminfo`、`/proc/uptime` 及 `/proc/<pid>/{stat,status,cmdline}`（`/proc/self` 指向当前 pid），并列出进程目录；`DevFs` 提供 `/dev/null`、`/dev/zero`、`/dev/tty`、`/dev/console`、`/dev/rtc`、`/dev/rtc0`、`/dev/misc/rtc` 及 `/dev`、`/dev/misc` 目录，其中 null/tty/console 写入丢弃、读返回 0，zero 读填充 0，RTC 通过 `ioctl(RTC_RD_TIME)` 读取 HAL 当前时间换算的 `rtc_time` 结构。
- `mount`/`umount2` 只验证挂载点目录存在并返回成功，不建立真实挂载表；`statfs`/`fstatfs` 返回固定的 ext4 魔数 `0xef53` 与块大小等字段；`ioctl` 除 RTC 读取外返回 `ENOTTY`。
- 块设备接口：`virtio::VirtioBlk<T: Transport>` 通过 `Transport`（MMIO 或 PCI）与 `DmaBuffer` 执行扇区读写并校验请求长度、对齐、容量与溢出；`kernel::driver::probe_block()` 先探测 riscv64 virtio-mmio 槽位，再探测 PCI ECAM 上的 virtio-blk 设备；块层不提供写入回写文件系统语义。

## 当前状态与已知限制

已实现：双架构（riscv64/loongarch64）启动、串口输出、主动关机、时间计数、页表与 trap、用户态进入与 `/init` 运行；可配置内核堆/物理页池/帧缓存/DMA 池；页表页锁、内容页帧锁表、帧缓存与 COW `fork`；`brk`/`mmap`/`munmap`/`mprotect` 及 `MAP_FIXED`/TLB 刷新；`TaskManager` 协作调度、`fork`/`clone` 线程共享地址空间、`execve`（含 shebang 与 ELF 解释器）、`wait4`、定时阻塞、futex、有界管道与 socketpair；EXT4 只读挂载 + 内存 overlay、procfs、devfs、内嵌 `/init` 测试驱动；virtio-blk MMIO/PCI 驱动；页分配器、块设备与 EXT4 smoke 自测；82 个已注册 syscall。

已知限制：

- 单 hart 协作调度，无时钟中断抢先调度与 SMP；空闲等待通过忙等实现，官方 QEMU 命令默认 `-smp 1`。
- 信号、凭证与权限检查仅为兼容占位：所有进程视为 uid/gid 0，无真实信号投递/处理；调度策略、优先级、亲和性设置不改变运行队列行为。
- 文件系统写入只保存在内存 overlay，不回写块设备；`mount`/`umount2` 不维护挂载表；`statfs` 返回固定值；无 `fsync`/持久化语义。
- `mmap` 仅提供急切的匿名页与只读文件内容拷贝映射，不支持 `MAP_SHARED` 写回、按需缺页或交换；`brk` 缩小时不解除页面；未实现 VMA 与 `mremap` 等扩展。
- 块设备仅有 virtio-blk 只读路径，未实现 virtio-net 或网络协议栈；`/dev` 为固定设备表与最小设备语义，无真实字符设备驱动。
- ELF 加载采用固定装载基址（主程序 `0x100000`、解释器 `0x20000000`）与单个解释器，路径上限 256 字节、argv 上限 32 项；无形式化验证；host 目标仅为桩实现。
