# 架构

交互式模块与流程可视化见 [architecture.html](architecture.html)。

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
| `virtio/` | `no_std` 库 | 硬件无关 virtio 协议、队列、块设备与网络设备基础：暴露 `DmaBuffer`、`Transport` trait、`VirtioBlk<T: Transport>` 与 `VirtioNet<T: Transport>`（完成特性协商与收发队列配置，尚未实现包收发），不依赖 `ostd` |
| `kernel/` | `no_std` 库与二进制（`sparkle-kernel`） | 内核主体：库名 `sparkle_kernel`，二进制 `sparkle-kernel` 定义入口 `kernel_main`；包含 `driver`、`fs`、`hal`、`logging`、`mm`、`net`、`panic`、`sync`、`syscall`、`task`、`trap` 模块，不依赖测试库 |
| `tests/` | `no_std` 库与二进制（`sparkle-tests`） | 集成测试库与测试内核二进制 `sparkle-test-kernel`：提供页分配器自测、frame-lock/COW 回归测试、块设备正确性测试与 EXT4 smoke 测试；`tests/user/` 提供 freestanding 用户态 `/init` 源码与 `hello.S` 冒烟程序 |
| `syscall-macros/` | 过程宏库（`sparkle-syscall-macros`） | 系统调用声明与分派代码生成：`#[syscall_api]` 与 `#[syscall(Name, Num)]` |

## 内核源码布局

- `kernel/src/lib.rs`：声明 `driver`、`fs`、`hal`、`logging`、`mm`、`net`、`panic`（私有）、`sync`（私有）、`syscall`（私有）、`task`、`trap`（私有）模块，导出库 `sparkle_kernel`；`trap` 在两个架构下均参与编译。
- `kernel/src/main.rs`：定义二进制 `sparkle-kernel` 的入口 `kernel_main`：依次调用 `logging::init()`、`mm::init()`；当 `hal::USER_MODE_SUPPORTED` 为真时调用 `fs::init()` 与 `task::run_init()`，最后调用 `hal::exit(0)`，返回类型为 `!`。当前 riscv64 与 loongarch64 的 `USER_MODE_SUPPORTED` 均为 `true`。
- `kernel/src/panic.rs`：定义 `#[panic_handler]`，通过 `log::error!` 打印 panic 信息后调用 `hal::exit(1)` 主动关机，避免评测等待超时。
- `kernel/src/trap.rs`：提供 `__sparkle_trap_rust`，处理用户页写故障（调用 `process::handle_page_fault` 解析 COW 与匿名延迟映射页，失败则打印原因并 `exit(1)`）、非写用户页故障（调用 `handle_lazy_page_fault` 按需映射页面）、系统调用分派（`advance_sepc(4)`、`prepare_syscall`、`sparkle_syscall_dispatch`、`finish_syscall`）以及未处理用户 trap 的打印与 `exit(1)`。
- `kernel/src/mm/`：注册 `ostd::alloc::KernelAllocator` 为 `#[global_allocator]`；`init()` 初始化 `ostd` 堆与物理页分配器（含内容页帧锁表）；提供 `copy_from_user`/`copy_to_user`，经当前进程地址空间的闭包式用户访问接口完成拷贝，越界或不可访问返回 `Errno::EFAULT`。
- `kernel/src/task/`：`process.rs` 定义 `TaskManager`、`Process`、`SharedSpace`（共享 `AddressSpace` 与 `MmState`）、调度与用户态上下文切换、地址空间与进程相关系统调用；`elf.rs` 加载 ELF64 和用户栈；`init.rs` 启动 `/init`；`api.rs` 暴露任务相关 syscall。
- `kernel/src/net/`：`mod.rs` 实现 loopback IPv4/IPv6 TCP/UDP 网络状态、socket token、每 socket 队列与地址/选项；`api.rs` 实现 socket、bind/listen/accept/connect、send/recv/sendmsg/recvmsg、shutdown、setsockopt/getsockopt、pselect6、setsid 与 getrusage 系统调用分派。
- `kernel/src/fs/`：`ext4.rs` 将 `crate::driver::VirtioBlk` 适配为 `ext4_view::Ext4Read` 并挂载只读 `ext4-view` 文件系统；`vfs.rs` 定义 `Vfs` trait（含 `truncate`）与全局 VFS 挂载；`fs_impls/` 提供根文件系统、EXT4 overlay、内存文件系统、procfs 与 devfs；`mod.rs` 挂载磁盘、安装根文件系统、创建 `/tmp` 并写入内嵌 `/init`。
- `kernel/src/driver/`：在 `ostd` 的 DMA/MMIO 原语之上实现 `virtio::Transport`（MMIO 与 PCI）与 `virtio::DmaBuffer` 适配器，并通过 `kernel::driver` 暴露 `VirtioBlk`、`VirtioNet`、`probe_block`、`probe_net`、`BlockError`、`SECTOR_SIZE`；`probe_net` 探测 virtio-net 设备并构造设备基础对象，尚未接入网络栈。
- `kernel/src/hal/`：内核侧硬件抽象 facade，转发 `ostd::hal` 的 `USER_MODE_SUPPORTED`、`CLONE_TLS_ARG`、`CLONE_CHILD_TID_ARG`、`exit`、`ram_range`。
- `kernel/src/sync/`、`kernel/src/syscall/`、`kernel/src/logging.rs`：同步原语、系统调用分发与基础设施、基于 `log` 的控制台日志。
- `kernel/src/fs/`、`mm/`、`task/`、`hal/`、`sync/`、`syscall/`、`net/` 各自包含 `api.rs`，作为该子系统的系统调用 API 模块。
- `tests/src/`：`page.rs` 页分配器自测；`frame_lock.rs` 内容页帧锁表自检（范围、索引、读写互斥）、多页用户访问锁、只读页拒绝写入与 COW 解析/权限扩展/跨页回归测试；`block.rs` 块设备读写、错误路径与越界测试；`ext4.rs` EXT4 超级块、根目录与文件读取 smoke 测试；`lib.rs` 的 `run_disk_tests` 根据磁盘超级块魔数自动选择 EXT4 smoke 或块设备正确性测试。
- `tests/src/main.rs`：定义测试内核二进制 `sparkle-test-kernel` 的入口 `kernel_main`：依次调用 `sparkle_kernel::logging::init()`、`sparkle_kernel::mm::init()`、`sparkle_tests::run_page_allocator()`、`sparkle_tests::run_frame_lock_tests()`（失败则 `exit(1)`）、`sparkle_tests::run_disk_tests(sparkle_kernel::fs::mount)`，最后调用 `sparkle_kernel::hal::exit(0)`。
- `tests/user/`：`init.c` 与 `init_start.S` 构成内嵌用户态 `/init`，由 `kernel/build.rs` 在构建时针对目标架构编译并嵌入内核；`hello.S` 为 `user-smoke`/`user-smoke-la` 的用户态 write/getpid/exit 冒烟程序。

## 系统调用基础设施

- `syscall-macros/` 提供过程宏：`#[syscall_api]` 标注内联模块，`#[syscall(Name, Num)]` 标注模块内的处理函数。
- 宏为模块生成模块内 `enum Syscall { Name = Num, ... }` 与 `pub fn dispatch(num: u16, args: &SyscallArgs) -> Option<SyscallResult>`；分派通过编译期生成的 `match` 完成，不依赖链接段。
- 宏校验同一模块内的 syscall 名与编号唯一；无处理函数的模块生成空 `enum Syscall {}` 与始终返回 `None` 的 `dispatch`。
- `kernel/src/syscall/mod.rs` 定义 `SyscallArgs { args: [usize; 6] }`、Linux 负数风格 `Errno`（`as_isize()` 转换为负值）与类型别名 `SyscallResult = Result<isize, Errno>`；提供用户字符串/argv 读取辅助函数，按 `net → fs → mm → task → hal → sync → syscall` 顺序查询各子系统 `api::dispatch` 并重导出两个宏；`net/api.rs` 对 socket 类型 fd 上的 `fcntl`/`close`/`read`/`write` 先行处理，其余 fd 返回 `None` 交回 fs 模块。
- C-ABI 入口 `sparkle_syscall_dispatch(num, a0..a5)` 将未知编号、超出 `u16` 的编号与各模块未处理的编号统一映射为 `ENOSYS`。
- 用户态系统调用入口通过各架构 trap 进入 `ostd` trap handler，保存 `TrapFrame` 后调用 `__sparkle_trap_rust`；`TrapFrame` 的寄存器布局与字段偏移由 `ostd::hal` 的架构模块定义，内核只实现 trap 策略。

### 当前 syscall 覆盖

| 子系统 | 已注册 syscall（名称与编号） |
| --- | --- |
| `fs`（37） | `GetCwd` 17、`Dup` 23、`Dup3` 24、`Fcntl` 25、`Ioctl` 29、`MkdirAt` 34、`UnlinkAt` 35、`RenameAt` 38、`Umount2` 39、`Mount` 40、`Statfs` 43、`Fstatfs` 44、`Truncate` 45、`Ftruncate` 46、`FaccessAt` 48、`Chdir` 49、`OpenAt` 56、`Close` 57、`Pipe2` 59、`GetDents64` 61、`Lseek` 62、`Read` 63、`Write` 64、`Writev` 66、`Pread64` 67、`Pwrite64` 68、`Ppoll` 73、`Readlinkat` 78、`NewFstatat` 79、`Fstat` 80、`Fsync` 82、`Fdatasync` 83、`UtimensAt` 88、`SocketPair` 199、`RenameAt2` 276、`Statx` 291、`FaccessAt2` 439 |
| `mm`（4） | `Brk` 214、`Munmap` 215、`Mmap` 222、`Mprotect` 226 |
| `task`（45） | `GetPid` 172、`GetTid` 178、`GetPpid` 173、`Exit` 93、`ExitGroup` 94、`SchedYield` 124、`Clone` 220、`Execve` 221、`Wait4` 260、`Times` 153、`Uname` 160、`GetTimeOfDay` 169、`GetUid` 174、`GetEuid` 175、`GetGid` 176、`GetEgid` 177、`SetUid` 146、`SetGid` 144、`SetReUid` 145、`SetReGid` 143、`SetResUid` 147、`SetResGid` 149、`SetTidAddress` 96、`SetRobustList` 99、`RtSigaction` 134、`RtSigprocmask` 135、`RtSigreturn` 139、`ClockGettime` 113、`ClockGetres` 114、`ClockNanosleep` 115、`Prlimit64` 261、`GetRandom` 278、`Kill` 129、`Tkill` 130、`Tgkill` 131、`Sysinfo` 179、`SchedSetParam` 118、`SchedSetScheduler` 119、`SchedGetScheduler` 120、`SchedGetParam` 121、`SchedSetAffinity` 122、`SchedGetAffinity` 123、`SchedGetPriorityMax` 125、`SchedGetPriorityMin` 126、`Nanosleep` 101 |
| `sync`（1） | `Futex` 98 |
| `syscall`（1） | `Syslog` 116 |
| `net`（18） | `Pselect6` 72、`Setsid` 157、`Getrusage` 165、`Socket` 198、`Bind` 200、`Listen` 201、`Accept` 202、`Connect` 203、`Getsockname` 204、`Getpeername` 205、`Sendto` 206、`Recvfrom` 207、`Setsockopt` 208、`Getsockopt` 209、`Shutdown` 210、`Sendmsg` 211、`Recvmsg` 212、`Accept4` 242 |

以上为独立系统调用编号共 106 个；`net/api.rs` 另外优先拦截 socket 类型 fd 上的 `Fcntl` 25、`Close` 57、`Read` 63、`Write` 64。

部分系统调用为兼容性最小实现：凭证类（uid/gid）返回 0，信号类（`RtSig*`）无信号投递，调度参数类多为无操作或固定返回值（`SchedGetAffinity` 返回 CPU0 掩码、`SchedGetPriorityMax/Min` 返回 99/1），`Fsync`/`Fdatasync` 不落盘直接成功，`Mount`/`Umount2` 只验证目标目录存在，`Readlinkat` 返回 `EINVAL`，`Ioctl` 除 RTC 读取外返回 `ENOTTY`，`Statfs`/`Fstatfs` 返回固定参数，`Setsid` 返回当前 pid，`Getrusage` 清零用户 `rusage`，网络 socket 选项仅实现常见子集且 `Pselect6` 将非 socket fd 视为就绪；具体以各 `api.rs` 实现为准。

## 硬件抽象层

### 公共接口

`ostd/src/hal/mod.rs` 集中管理平台差异并按目标架构导出统一接口：

- 常量：`PAGE_SIZE`（4096）、`FRAME_POOL_MB`（由 `SPARKLE_FRAME_POOL_MB` 配置，默认 128）、`FRAME_POOL_BYTES`、`ARCH_NAME`、`ELF_MACHINE`、`USER_MODE_SUPPORTED`、`CLONE_TLS_ARG`、`CLONE_CHILD_TID_ARG`、`USER_VA_LIMIT`、`USER_STACK_TOP`、`USER_STACK_PAGES`（256）、`USER_STACK_INITIAL_OFFSET`（16）。
- 函数：`console_write`/`console_write_bytes`、`exit`、`halt`、`fence`、`flush_tlb`、`busy_wait_ms`、`current_time_us`/`current_time_ms`、`ram_range()`、`kernel_identity_range()`、`mmio_identity_range()`、`virtio_mmio_slots()`、`pci_ecam()`、`pci_mmio_window()`；及内部使用的 `paging` 后端、`TrapFrame`、`enter_user_root`、`switch_root`。
- 用户态进入封装位于 `ostd::task`：`enter_user` 与 `enter_user_root_phys` 转发到 HAL 的 `enter_user_root`。
- `ostd::sync` 提供自旋 `RwLock<T>`、`Mutex<T>` 与 `SingleHart<T>`；`SingleHart` 用于标记只在单 hart 执行流中持有、通过外部锁串行化的非 `Send` 值（如 `ext4_view::Ext4`）。

### riscv64

- 启动入口 `_start` 位于 `ostd/src/hal/riscv64/mod.rs` 的 `global_asm!`：设置栈为 `__stack_top`、清零 `.bss`、调用 `kernel_main`，异常返回时进入 `wfi` 循环。
- 平台：QEMU `virt`，加载地址 `0x80200000`，OpenSBI（`-bios default`）以 S-mode 启动；串口 16550 MMIO `0x10000000`；关机通过 SBI SRST（`ecall`，EID `0x53525354`，`a6 = 0`）；待机为 `wfi`；时间由 `rdtime`/`timebase` 10 MHz 加 1 s 偏移换算微秒/毫秒；`fence` 使用 `fence` 指令。
- 内存：`ram_range()` 为 `0x84000000 .. 0x84000000 + FRAME_POOL_BYTES`；`kernel_identity_range()` 为 `0x80000000 .. 0x90000000`（2 MiB 大页 identity map）；`mmio_identity_range()` 为 `0x10000000 .. 0x10010000`（4 KiB 页）；每份用户地址空间在 `AddressSpace::new()` 中通过 `PagingArch::map_kernel` 建立这些内核/MMIO identity 映射。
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
3. `fs::init()` 通过 `driver::probe_block()` 探测 virtio-blk（先 MMIO 后 PCI），以只读方式挂载 EXT4；成功后安装由 EXT4 overlay + procfs + devfs 组成的根文件系统，创建 `/tmp` 目录，并在 `/init` 不存在时写入构建期嵌入的 `/init`。无块设备或挂载失败时记录告警/错误并返回，后续加载 `/init` 失败会以 `exit(1)` 结束。
4. `task::run_init()` 确保根文件系统存在 `/tmp`，从 VFS 读取 `/init`，通过 ELF 加载器建立地址空间、映射用户栈并装入 `argc/argv/envp/auxv`，创建 PID 1 任务并经 `enter_user_root_phys` 进入用户态。用户态 `/init` 扫描根目录及子目录中发现的 `*_testcode.sh` 测试组，按组输出 `#### OS COMP TEST GROUP START <label> ####` / `END` 标记并执行测例；全部任务结束后调度器调用 `hal::exit(0)`。
5. 测试内核 `sparkle-test-kernel` 使用同一 `_start` 启动路径；其 `kernel_main` 在日志与内存初始化后运行页分配器自测与 frame-lock/COW 回归测试（失败则 `exit(1)`），再通过 `run_disk_tests` 按磁盘内容运行 EXT4 smoke 或块设备正确性测试，最后 `hal::exit(0)`。块设备测试不参与普通内核启动。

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
| virtio 传输（blk/net） | virtio-mmio（8 槽位） | PCI（ECAM `0x20000000`，BAR4 MMIO 窗口 `0x40000000`） |
| 时钟频率/计时 | `TIMEBASE_HZ = 10_000_000` | 依据 `cpucfg` 计算，缺省 100 MHz |

内核驱动在传输层之上提供 `driver::probe_block()` 与 `driver::probe_net()`。`probe_net` 以 MMIO device id 1 或 PCI 设备 ID `0x1000`/`0x1041` 探测 virtio-net，构造 `VirtioNet` 并完成设备复位、`NetFeatures`（`MAC`、`STATUS`、modern `VERSION_1`）协商、接收/发送队列（索引 0/1）配置与 MAC 地址读取；当前不执行包收发，也未接入 `kernel/src/net` 的 loopback 网络栈。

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

- 地址空间策略位于 `ostd::mm::address_space`：`AddressSpace` 承载架构无关的页表遍历、映射/权限更新、COW、fork、TLB 刷新与用户内存访问闭包，提供 `new`、`map_user_page`、`set_user_page_perm`、`unmap_user_page`、`resolve_cow`、`fork`、`activate`、`root_phys_addr`、`with_user_read`、`with_user_write`、`read_user`、`write_user`；`PageTable` 是 `AddressSpace` 的类型别名。`RootPageNumber` 定义在 `ostd::mm::address_space`，根页表物理页号与页表页存储分开保存；`ostd::hal::paging::Arch` 实现内部 `PagingArch` trait，仅负责各架构的 PTE 编解码、叶子权限转换、硬件写位清除、页表层级与 `map_kernel` 钩子。riscv64 与 loongarch64 各自实现该后端，主机目标使用 `paging_stub` 且 `SUPPORTED = false`。
- 页表描述符：`AddressSpace` 持有根页号 `root: RootPageNumber` 与页表页集合 `tables: Vec<TablePage>`；根页表的物理页号与页表页描述分开保存。每个 `TablePage` 包含页表页自身的 `FrameTracker`、可选的 `meta: Option<Vec<PteMeta>>`（每项对应一个 PTE）和一把 `RwLock<()>`。
- 叶页表页的元数据按需分配：`PteMeta` 只在首次写入/更新某页表页的表项时分配（`ensure_meta` 尝试预留 512 项并全部初始化），非叶页表页不分配元数据数组。`PteMeta` 保存 `frame: Option<Arc<FrameTracker>>`、`writable`、`cow`、`dirty`；`writable` 表示逻辑写权限，与硬件写位分开跟踪；COW 页（`cow=true`）的硬件写位在 PTE 写入与权限更新时保持清除（riscv64 `PTE_W`、loongarch64 `PTE_D`），`resolve_cow` 只解析逻辑可写的 COW 页；只读 COW 页逻辑上不可写，即使经 `mprotect`/重映射更新权限，硬件写位仍保持清除直到 COW 解析完成。
- 硬件页表不维护 VMA 树；进程共享层 `SharedSpace` 中的 `MmState` 维护匿名延迟映射范围（`BTreeMap` 保存 `LazyVma { end, perm }` 与起始地址）以及驻留页集合，用于需求分页、`munmap`/`mprotect` 范围更新与 fork 克隆；页面权限、COW 与 dirty 状态仍存放在叶 PTE 元数据中。
- `map_user_page` 在目标页不存在时分配零页并写入 PTE 与元数据，已存在用户页时更新/扩展权限；对 COW 页更新 PTE 权限时会清除硬件写位。所有映射、权限更新、解除映射、COW 解析、fork 以及地址空间切换都在硬件页表更新后刷新 TLB：riscv64 使用 `sfence.vma`，loongarch64 使用 `invtlb 0x0`（配 `dbar 0`）；`switch_root` 与 `enter_user_root` 同样刷新 TLB。
- 内核 image/MMIO 访问：riscv64 在每份用户根页表中建立 `kernel_identity_range` 与 `mmio_identity_range` identity 映射（2 MiB/4 KiB 页），因此 trap 进入内核时无需切换根页表；loongarch64 内核通过启动期配置的 DMW0 直接映射访问低 PLV0 物理 identity 区域，用户地址空间只通过 PGDL/PGDH 的四级页表映射用户空间。
- 当前返回用户页表的翻译结果均为带页表页锁/内容页帧锁保护的路径或按页切片，不再暴露可越界的裸用户切片接口。

### 锁协议与用户内存访问

- 页表页锁：每个 `TablePage` 拥有独立 `RwLock<()>`。读取表项、解析页表路径在目标页表页读锁下完成；修改 PTE、读/写 `PteMeta` 在目标页表页写锁下完成。`read_entry`/`write_entry`/`write_entry_meta`/`update_entry_perm`/`mark_cow` 是页表页锁的访问边界；叶页表解析在读取帧 `Arc` 后释放页表页锁，不把页表页锁跨到用户闭包中。
- 内容页帧锁表：`ostd::mm::frame_lock` 维护全局静态 `FRAME_LOCKS: [RwLock<()>; FRAME_POOL_BYTES / PAGE_SIZE]`，表项数量在编译期由 `SPARKLE_FRAME_POOL_MB` 决定；`ostd::mm::init` 调用 `frame_lock::init(start, end)` 记录当前物理页池基址与页数，并断言区间页数不超过锁表容量。`lock_for(phys)` 以 `(phys - pool_base) / PAGE_SIZE` 直接索引，运行时无分配、无查表；池外地址返回 `None`。`ostd::mm::frame_lock_self_check()` 校验锁表范围、相邻页索引不混叠、读写互斥与池外地址无锁。
- 内容页帧锁只保护页框内容；页表页内容、PTE 与 `PteMeta` 仍由页表页锁保护。用户内容页帧的生命周期由 `PteMeta` 中的 `Arc<FrameTracker>` 维持，COW 共享页被多个页表项共同引用；锁表本身不负责帧的分配、回收或引用计数。
- 用户内存访问顺序（`SharedSpace::with_user_read`/`with_user_write` 与底层 `AddressSpace` 闭包接口）：
  1. 进程共享层先在 `MmState` 锁下调用 `map_lazy_range`，按 `LazyVma` 权限将请求范围内尚未驻留的匿名页映射为真实页（读访问要求 VMA 具有 `READ` 或 `WRITE`，写访问要求 `WRITE`；无法满足时返回 `None`）；随后进入地址空间闭包接口。
  2. 地址空间侧校验地址范围不越过 `USER_VA_LIMIT`（以及 `checked_add` 溢出）；按页拆分，每页在叶页表读锁下解析并 `clone` 该页关联的 `FrameTracker`（`Arc`），随后释放页表锁。写访问在解析前对每页调用 `resolve_cow`，若遇到可写 COW 页先完成复制并安装私有可写页，只读页则失败。
  3. 收集各页 PFN，写访问要求同一缓冲区中各页 PFN 互不重复（否则返回 `None`，避免创建指向同一物理页的多个 `&mut` 切片别名）；读访问对 PFN 排序去重；写访问还校验去重后数量与页数相等。
  4. 按 PFN 升序依次获取内容页帧锁的读 guard（读接口）或写 guard（写接口），保持到闭包结束；`FrameTracker` 的 `Arc` 防止页框在闭包期间被释放。
  5. 按页构造 `&[u8]` / `&mut [u8]` 切片并交给闭包；切片跨页不保证物理连续，类型转换在 `ostd` 之外按切片处理，不能跨切片直接 cast。闭包内禁止阻塞 I/O、重 CPU 计算或再次进入用户态拷贝；锁为自旋锁。
- `read_user`/`write_user` 是上述闭包接口在单段字节 buffer 上的便利封装；内核 `copy_from_user`/`copy_to_user` 和 `getdents64` 等路径均通过当前进程的 `SharedSpace`/`AddressSpace` 使用闭包接口访问用户内存，不向调用者返回裸物理地址，例如 `getdents64` 通过 `with_user_write` 写入目录项。`SharedSpace`/`AddressSpace::with_user_*` 的返回值为 `Option<R>`，越界、未映射、缺少读/写权限、未分配元数据或页表查询失败时返回 `None`。

### COW、fork 与虚存系统调用

- `SharedSpace::fork()`（经 `AddressSpace::fork()` 与 `MmState` 克隆）为子进程创建独立页表与共享映射状态：遍历父页表的用户映射，通过 `PteMeta` 取得底层 `FrameTracker` 的共享引用并共享页面；可写或已标记 COW 的页在父表与子表中都清除硬件写位并标记 `cow = true`（riscv64 清除 PTE `W`，loongarch64 清除 PTE `D`），只读页保持只读权限。fork 结束后刷新 TLB。
- COW 解析：`resolve_cow(va)` 检查目标用户页的 `PteMeta`。仅当逻辑 `writable` 为真时允许解析：非 COW 页若硬件可写直接返回成功；可写 COW 页分配新的零页、拷贝旧页内容、安装带原权限加 `WRITE` 的私有 PTE、`cow = false`、`writable = true`、`dirty = true` 并刷新 TLB；逻辑只读的 COW 页返回失败，不由 COW 解析赋予写权限。用户写故障由 `__sparkle_trap_rust` 调用 `process::handle_page_fault` → 当前进程 `SharedSpace::handle_fault`（先尝试 `resolve_cow`，再尝试匿名延迟映射）；用户写访问闭包也会在取页前自动解析 COW。
- `brk`：由 `MmState` 维护 `brk_start`/`brk`（线程共享、fork 克隆）；`brk(0)` 查询当前 `brk`；增大 `brk` 时为从旧 `brk` 上取整到页到新 `brk` 上取整的每页立即映射匿名读写页，失败保持原 `brk`；缩小 `brk` 只更新 `brk` 标记，不解除已映射页；低于 `brk_start` 的请求被钳制回当前 `brk`。
- `mmap`：要求 `len > 0`、地址页对齐（地址为 0 时由内核分配）、`offset` 页对齐；`addr == 0` 从 `mmap_next`（初始 `0x40000000`）页对齐分配并把 `mmap_next` 推进到新末尾；`addr != 0` 且非 `MAP_FIXED` 时若与既有匿名映射范围重叠则回退到 `mmap_next`，`mmap_next` 始终保持单调不减（`max`）。`prot` 按位映射为 `UserPerm` 的 READ/WRITE/EXEC。`MAP_ANONYMOUS`（`0x20`）路径（忽略 `fd`）只登记 `LazyVma` 权限范围，不在映射时分配物理页；页面在用户访问闭包、非写页故障（`handle_lazy_page_fault`）或可写 COW/延迟页写故障（`handle_fault`）时按需映射并清零。未设置 `MAP_ANONYMOUS` 且 `fd < 0` 返回 `EBADF`；`fd` 指向打开文件时读取该文件当前内容作为文件映射数据，映射全部页并拷入 `offset` 之后的数据后再设置最终权限（文件映射为急切复制，不按需读取）。
- `MAP_FIXED`（`0x10`）：在映射前先通过 `MmState::unmap_range` 解除目标范围内的旧映射与 VMA 覆盖，随后按匿名延迟映射或文件数据规则建立新映射，不复用旧内容；普通非 `MAP_FIXED` 映射不会主动解除已有映射。
- `munmap`：要求页对齐且 `len > 0`，通过 `MmState` 移除范围内 VMA、清除驻留记录并解除对应页表映射；`mprotect`：要求页对齐，更新 `MmState` 范围内的 `LazyVma` 权限并对已驻留页更新 PTE 权限与刷新 TLB；两者按页操作，不维护独立页表 VMA 树。
- 未链接路径的兼容捷径（已知限制，直至实现 inode 引用）：文件描述符按路径而非 inode 对象标识文件；对已解除链接的文件执行 `ftruncate` 时无法定位数据，若路径不再存在则返回成功但不改变内容；`mmap` 该 fd 时若读取路径失败且路径已不存在，则按零页匿名映射处理，而不是返回原文件内容。
- 所有页表修改都会立即刷新对应架构 TLB；`switch_root`/`enter_user_root` 在切换地址空间时也会刷新，保证切换后使用新根页表。

## 进程、调度与用户态

### 任务管理器与调度

- `kernel/src/task/process.rs` 中的 `TaskManager` 是全局任务表：`procs: BTreeMap<usize, Box<Process>>`、`queue: BinaryHeap<SchedEntry>`、`current`、`next_pid`、`next_seq`；通过 `spin::Lazy<Mutex<Option<TaskManager>>>` 惰性初始化，`start_init()` 加载 `/init` 后建立 PID 1。
- `Process` 记录 `pid`、`tgid`、`ppid`、状态、退出码、`space: Option<SharedSpace>`、保存的 `TrapFrame`、`cwd`、`comm`、文件描述符表（上限 1024）、等待子进程信息、管道等待信息、定时等待/futex 截止时间、`clear_child_tid`、`priority`、`resched`/`jump_to_user` 等；`brk_start`/`brk`、`mmap_next`、`LazyVma` 与驻留页集合由 `SharedSpace` 内的 `MmState` 管理。
- `SharedSpace(Arc<SharedSpaceInner>)` 持有 `Mutex<AddressSpace>` 与 `Mutex<MmState>`，支持 `CLONE_VM`/线程共享同一地址空间与映射状态；`fork` 为子进程创建独立页表与克隆的 `MmState`（COW 地址空间），`execve` 替换为新地址空间与 `MmState`；`Process` 状态包括 `Runnable`、`WaitingChild`、`WaitingPipe`、`Sleeping`、`WaitingFutex`、`Zombie`。
- 协作调度：进程只在系统调用返回、`sched_yield`、阻塞等待、退出或 `clone` 标记重调度时切换；`finish_syscall` 保存/恢复 `TrapFrame` 并切换到当前可运行任务。运行队列 `SchedEntry` 按 `priority` 降序、再按入队序号 FIFO（同序号按 pid）出队；没有可运行任务但存在睡眠/futex 超时任务时，内核通过 `busy_wait_ms` 等待到最近截止时间后唤醒，不会进入硬件定时器中断调度。无 SMP/hart 间调度。

### clone、execve 与 ELF 加载

- `clone` 按 Linux clone 标志处理：`CLONE_VM`（共享地址空间）、`CLONE_THREAD`（共享 tgid）、`CLONE_SETTLS`（写入 trap frame TLS 寄存器）、`CLONE_PARENT_SETTID`/`CLONE_CHILD_SETTID`/`CLONE_CHILD_CLEARTID`（用户 tid 写入与退出清零）、`new_sp` 设置子任务栈；ABI 参数位置由 HAL 的 `CLONE_TLS_ARG`/`CLONE_CHILD_TID_ARG` 决定，两架构不同。未带 `CLONE_VM` 时子进程通过 `AddressSpace::fork()` 获得 COW 地址空间。内部标志 `CLONE_REPLACE` 用于让 `execve` 复用 clone 路径。
- `execve`：读取并规范化路径，支持最多 4 层 `#!` shebang（解析解释器与可选参数，重写 argv），从 VFS 读取 ELF 并加载新地址空间，重置用户寄存器/trap 上下文，替换当前 `space` 后 `jump_to_user` 直接进入新程序入口；失败返回对应错误而不破坏旧地址空间（在新空间加载成功后才替换）。
- ELF 加载器 `task/elf.rs`：校验 ELF64 小端、`ELF_MACHINE`、`ET_EXEC`/`ET_DYN`；映射 `PT_LOAD` 段（按页先以可写映射写入文件数据，再设置最终 `PF_R/W/X` 权限），处理 `PT_PHDR`/`PT_INTERP`；对 `ET_DYN` 使用固定装载基址（主程序 `0x0010_0000`，解释器 `0x2000_0000`），只有一个 `PT_INTERP` 解释器时将其 ELF 一并加载并把入口设为解释器入口，在 auxv 中提供 `AT_PHDR/AT_PHENT/AT_PHNUM/AT_PAGESZ/AT_BASE/AT_ENTRY/AT_EXECFN` 等；用户栈固定为 `USER_STACK_TOP = 0x7fff_f000` 起 256 页（1 MiB），初始栈帧包含 `argc/argv/envp/auxv` 与 `AT_RANDOM` 数据。`read_user_cstring` 路径/字符串上限 256 字节，argv 最多 32 项。
- `start_init` 通过 VFS 读取 `/init` 并加载为用户态 PID 1；`init.c` 发现测试组后通过 `clone` + `execve`（或直接 `execve` busybox sh 脚本）+ `wait4` 串行运行测例。

### 等待、退出、信号、定时与 futex

- `wait4`：支持指定 pid、`-1` 等待任意子进程与 `WNOHANG`（`options & 1`），有僵尸子进程时回收并把 4 字节状态（`exit_code << 8`）写回用户地址；无子进程返回 `ECHILD`，无就绪子进程且未设 `WNOHANG` 时进入 `WaitingChild`，子进程退出时唤醒并写状态。线程退出时立即从任务表移除，不作为 `wait4` 的僵尸子进程。
- `exit`/`exit_group`：记录 `exit_code & 0xff` 并处理 `clear_child_tid`（写 0 并 `futex_wake`）；普通进程（`tgid == pid`）置为 `Zombie`、关闭管道/socket 读写端并唤醒对应等待者，父进程正等待时唤醒父进程并回收子进程，否则保留僵尸项等待父进程 `wait4`；线程（`tgid != pid`）不关闭进程 fd、不产生可等待僵尸，立即从任务表移除。`exit_group` 当前调用与 `exit` 相同的单任务退出路径。
- `kill`/`tkill`/`tgkill`：校验信号 0..64，`sig == 0` 仅做存在性探测；非 0 信号对普通进程置为 `Zombie` 并记录 `128 + (sig & 0x7f)`、关闭管道/socket 读写端并唤醒等待者，对线程立即移除；不支持信号处理函数或真实信号排队。
- 定时：`nanosleep`/`clock_nanosleep` 将当前进程置为 `Sleeping` 并记录唤醒时间，调度器在无其他可运行任务时忙等至最近截止时间；`clock_gettime`/`gettimeofday`/`times`/`sysinfo` 基于 HAL 单调时钟返回时间/固定内存信息。
- `futex`：支持 `FUTEX_WAIT`（读取用户 u32 比较期望值，不等返回 `EAGAIN`，超时返回 `ETIMEDOUT`）、`FUTEX_WAKE`、`FUTEX_WAIT_BITSET`、`FUTEX_WAKE_BITSET`、`FUTEX_REQUEUE`/`FUTEX_CMP_REQUEUE` 的最小实现；等待任务进入 `WaitingFutex`，唤醒或超时后重新入队。未实现优先级继承、bitset 掩码精确匹配等完整语义。

### 管道、socketpair 与 init 测试驱动

- 管道与 socketpair 共享 `MemVfs` 中的有界队列：每个 pipe 容量 16 KiB；读空管道且有写端时阻塞等待，写满且有读端时阻塞等待，读到无写端 EOF 或写端无读端时分别返回 0/`EPIPE`；关闭或退出管道/socket 端时唤醒对向等待者。`pipe2` 返回读写两端；`socketpair` 支持 `AF_UNIX`（domain 1）、`SOCK_STREAM`（type 低字节 1）、protocol 0，由两条反向 pipe 组成双向队列。
- 内嵌 `/init` 在 `/` 及子目录中查找 `*_testcode.sh` 作为测试组；对存在 busybox 可执行文件的组通过 `/bin/busybox sh <script>` 运行脚本，否则直接读取 `run-all.sh` 的 `tests="..."` 列表或扫描组目录中的 ELF 文件，为每个测例打印 `Testing <name> :` 后 `clone` + `execve` 并等待。组起止标记与官方测试脚本格式一致，用于 `official-test` 校验。

### 环回网络栈（loopback）

- `kernel/src/net` 实现 AF_INET/AF_INET6 的环回 socket 栈，使用进程内按 socket token 索引的 `Socket` 状态与队列，不经过真实网卡或 virtio-net。TCP 为面向连接的字节队列（每个对端接收队列上限 256 KiB），UDP 为报文队列（每 socket 最多 16 个报文、单个报文最大 65536 字节）；支持 IPv4 `127.0.0.1`、IPv6 `::1` 与 IPv4-mapped IPv6 地址转换，未绑定端口从 40000 起分配。
- 支持的 socket 操作包括 `socket`（`AF_INET`/`AF_INET6`，`SOCK_STREAM`/`SOCK_DGRAM`）、`bind`、`listen`、`accept`/`accept4`、`connect`、`getsockname`、`getpeername`、`sendto`/`recvfrom`、`sendmsg`/`recvmsg`、`read`/`write`、`shutdown`、`setsockopt`/`getsockopt`（`SO_REUSEADDR`、`SO_SNDBUF`、`SO_RCVBUF`、`TCP_NODELAY`、`IPV6_V6ONLY` 等常见选项子集）、`fcntl` 的 `O_NONBLOCK` /`F_GETFL`/`F_SETFL`、`close`，以及 `pselect6` 的 socket 就绪等待；`accept`/`connect`/`read`/`write` 在无数据、队列满或未就绪时可通过任务 `WaitingFutex` 阻塞并在网络事件或超时后重试。当前 `pselect6` 只计算 socket 就绪状态，非 socket fd 直接视为可读/可写。
- 当前官方测试中 loopback TCP/UDP 栈覆盖 `iperf` 测例 6/6；网络栈尚未接入 `virtio-net`，无 ICMP/raw socket/路由与真实网卡收发。

## 文件系统与 VFS

- `kernel/src/fs/vfs.rs` 定义 `Vfs` trait（`exists`、`is_dir`、`metadata`、`read_file`、`create_file`、`mkdir`、`unlink`、`rename`、`remove_dir`、`write_at`、`truncate`、`read_at`、`list_dir` 及 pipe 操作）和全局 `Mutex<Option<Box<dyn Vfs>>>` 挂载点；`normalize` 统一路径规范化。
- `kernel/src/fs/mod.rs::init()` 探测 virtio-blk、挂载只读 `ext4-view`，调用 `install_from_ext4` 安装 `RootFs`，创建 `/tmp` 目录，并在 `/init` 不存在时把 `kernel/build.rs` 嵌入的 freestanding `/init` 写入根文件系统；`task::run_init()` 在启动 `/init` 前再次确保 `/tmp` 存在。`RootFs` 将 `/proc` 路由到 `ProcFs`、`/dev` 路由到 `DevFs`，其余路径交给 `Ext4Overlay`，目录列表在根目录追加 `proc`、`dev`。
- `Ext4Overlay` 以 `ext4_view::Ext4`（只读基础层，使用 `ostd::sync::SingleHart` 包装）叠加可写内存树 `MemVfs` 与 whiteout 集合：新文件/目录修改留在内存，首次写入/截断/重命名基础文件时从 EXT4 读入并物化；支持 `/bin`、`/lib`、`/lib64`、`/usr/lib`、`/usr/lib64` 到 `/glibc` 或 `/musl` 套件目录的别名映射（包含 `/lib/`、`/lib64/`、`/usr/lib/`、`/usr/lib64/` 前缀下的路径回退）以及 `/bin/*` 到套件 busybox 的回退，以适配官方 release 镜像布局。写入不会回写块设备，重启即丢失。
- `MemVfs` 使用 `BTreeMap<String, VNode>` 保存目录/文件内容、inode 与权限，支持创建、按偏移写入扩展与 `truncate`（按新长度补零或截断）、重命名（含子树）、删除与管道队列（`VecDeque<u8>`）；未实现块粒度磁盘同步与真实 inode 分配策略。
- `O_TRUNC`（`0x200`）在 `openat` 打开已有文件时调用 `Vfs::truncate(path, 0)`，失败返回 `ENOENT`；`Ext4Overlay` 对基础文件先物化再截断，`DevFs::truncate` 对任意设备路径返回成功（设备 `O_TRUNC` 无副作用）；`openat` 的 `O_TMPFILE | O_DIRECTORY` 在 `/tmp` 下创建 `.tmpfile-<pid>-<seq>` 文件并返回读写文件描述符。`truncate`/`ftruncate` 调整文件长度；`pread64`/`pwrite64` 在不改变文件偏移的情况下读写；`fsync`/`fdatasync` 验证 fd 后直接成功，不执行持久化写回。
- `ProcFs` 提供 `/proc/mounts`、`/proc/meminfo`、`/proc/uptime` 及 `/proc/<pid>/{stat,status,cmdline}`（`/proc/self` 指向当前 pid），并列出进程目录；`DevFs` 提供 `/dev/null`、`/dev/zero`、`/dev/random`、`/dev/urandom`、`/dev/tty`、`/dev/console`、`/dev/rtc`、`/dev/rtc0`、`/dev/misc/rtc` 及 `/dev`、`/dev/misc` 目录，其中 null/tty/console 写入丢弃、读返回 0，zero 读填充 0，random/urandom 以时间与原子计数器混合的 xorshift 伪随机字节填充读取缓冲（非阻塞、非密码学安全熵源），RTC 通过 `ioctl(RTC_RD_TIME)` 读取 HAL 当前时间换算的 `rtc_time` 结构；设备路径的 `fstat`/`stat` 报告对应字符设备 `rdev` 主次设备号。
- `ftruncate` 对路径已不存在的 fd 返回成功但不改变任何数据，`mmap` 对路径已不存在的文件 fd 回退为匿名零页映射；这是文件描述符按路径而非 inode 引用建模时的兼容捷径（见内存与地址空间限制）。
- `mount`/`umount2` 只验证挂载点目录存在并返回成功，不建立真实挂载表；`statfs`/`fstatfs` 返回固定的 ext4 魔数 `0xef53` 与块大小等字段；`ioctl` 除 RTC 读取外返回 `ENOTTY`。
- 块设备接口：`virtio::VirtioBlk<T: Transport>` 通过 `Transport`（MMIO 或 PCI）与 `DmaBuffer` 执行扇区读写并校验请求长度、对齐、容量与溢出；`kernel::driver::probe_block()` 先探测 riscv64 virtio-mmio 槽位，再探测 PCI ECAM 上的 virtio-blk 设备；`kernel::driver::probe_net()` 以相同传输/DMA 适配探测 virtio-net 并构造尚未接入网络栈的 `VirtioNet` 基础对象；块层不提供写入回写文件系统语义。

## 当前状态与已知限制

已实现：双架构（riscv64/loongarch64）启动、串口输出、主动关机、时间计数、页表与 trap、用户态进入与 `/init` 运行；可配置内核堆/物理页池/帧缓存/DMA 池；页表页锁、内容页帧锁表、帧缓存、COW 只读保护与 `fork`；需求分页匿名 `mmap` 及 `brk`/`munmap`/`mprotect`/`MAP_FIXED`/TLB 刷新；`TaskManager` 协作调度、`fork`/`clone` 线程共享地址空间与线程生命周期、`execve`（含 shebang 与 ELF 解释器）、`wait4`、定时阻塞、futex、有界管道与 socketpair；loopback IPv4/IPv6 TCP/UDP socket 栈（官方 `iperf` 测例 6/6）；EXT4 只读挂载 + 内存 overlay（含 `/usr/lib`、`/usr/lib64` 映射）、procfs、devfs（含 `/dev/urandom`）、`/tmp`/`O_TRUNC`/`O_TMPFILE`、内嵌 `/init` 测试驱动；virtio-blk MMIO/PCI 驱动与 virtio-net 设备探测/特性协商/队列基础；页分配器、frame-lock/COW 回归测试、块设备与 EXT4 smoke 自测；106 个已注册 syscall；官方 `libcbench` 测例通过。

已知限制：

- 单 hart 协作调度，无时钟中断抢先调度与 SMP；空闲等待通过忙等实现，官方 QEMU 命令默认 `-smp 1`。
- 信号、凭证与权限检查仅为兼容占位：所有进程视为 uid/gid 0，无真实信号投递/处理；调度策略、优先级、亲和性设置不改变运行队列行为；`exit_group` 当前与单任务 `exit` 共用路径，线程退出不参与 `wait4`；`setsid` 仅返回当前 pid。
- 文件描述符按路径而非 inode 对象建模：解除链接文件的 `ftruncate` 返回成功但不改变数据、`mmap` 回退为零页匿名映射（兼容捷径，直到实现 inode 引用）；文件系统写入只保存在内存 overlay，不回写块设备；`mount`/`umount2` 不维护挂载表；`statfs` 返回固定值；`fsync`/`fdatasync` 不执行持久化；`/dev/urandom` 为基于时间与计数器的 xorshift 伪随机源，非密码学安全熵源。
- `mmap` 的匿名映射采用需求分页，但文件映射在建立时急切读入并复制全部内容；不支持 `MAP_SHARED` 写回、交换、按需文件缺页或 `mremap`；`brk` 缩小时不解除已映射页；页面权限与 COW 仍以单页表元数据为唯一硬件依据，`MmState` 仅记录匿名范围与驻留页。
- 网络栈仅为进程内 loopback IPv4/IPv6 TCP/UDP，不支持 ICMP、raw socket、真实路由或网卡收发；`pselect6` 对非 socket fd 直接视为就绪、socket 选项为常见子集；`virtio-net` 仅实现设备探测、特性协商、收发队列配置与 MAC 读取，未实现包收发也未接入内核网络栈。
- `/dev` 为固定设备表与最小设备语义，无真实字符设备驱动；ELF 加载采用固定装载基址（主程序 `0x100000`、解释器 `0x20000000`）与单个解释器，路径上限 256 字节、argv 上限 32 项；无形式化验证；host 目标仅为桩实现。
