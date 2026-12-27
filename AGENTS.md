# AGENTS.md — sparkle

## 项目定位

sparkle 是一个用 Rust 编写的类 Linux 操作系统，面向操作系统大赛与 QEMU 平台。目标：

- 现代、高性能的内核实现；
- 严格的安全保证，最小化 `unsafe` 代码并集中隔离；
- 遵循 POSIX 语义，兼容 Linux 系统调用，能够运行 BusyBox；
- 支持 `riscv64` 与 `loongarch64` 架构，在 QEMU 上启动和运行；

## 路线图

当前阶段目标与子里程碑见 `ROADMAP.md`：收敛官方测试流程中 `libctest` 的套件/环境残留项与 `unixbench` 慢速超时问题，继续推进其余测试集覆盖；已完成的兼容性补齐与里程碑见 `ROADMAP.md`。

## 架构约束

采用框内核（framekernel）架构：

- `ostd/`：操作系统标准库。封装启动流程、体系结构相关代码、底层硬件访问以及全部 `unsafe` 代码，并向上提供安全接口。
- `kernel/`：内核主体。使用安全 Rust 编写，只通过 `ostd` 的安全接口访问硬件与底层资源。
- 内存管理、调度、进程、VFS、系统调用等组件按子系统划分，保持边界清晰。

`unsafe` 只允许出现在 `ostd` 中。`kernel` 及后续组件不得直接使用 `unsafe`；确需底层能力时，在 `ostd` 中封装后再暴露安全接口。

## 正确性保证

- 通过安全 Rust、`unsafe` 隔离、代码评审与 `tests/` 自测保证正确性。
- 不使用形式化验证工具。

## 目标平台

| 架构 | Rust target | QEMU 机器 | 加载地址 | 引导方式 |
| --- | --- | --- | --- | --- |
| riscv64 | `riscv64gc-unknown-none-elf` | `virt` | `0x80200000` | OpenSBI |
| loongarch64 | `loongarch64-unknown-none` | `virt` | `0x200000` | QEMU 直接加载 ELF |

评测环境（`zhouzhouyi/os-contest:20260510`）默认工具链为 `nightly-2025-01-18`（rustc 1.86），已安装两架构 target。内核代码必须保持与该工具链兼容。

工具链与编辑器规则：

- 仓库根 `rust-toolchain.toml` 固定 `nightly-2025-01-18`；`cargo`/`rustc` 必须使用该 pin。
- 不向 `rust-toolchain.toml` 添加 `rust-analyzer` 等可选组件；评测环境可能离线且不预装该组件。
- `rust-analyzer` 本体独立使用 stable 二进制：Neovim/rustaceanvim 直接指向 `~/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/rust-analyzer`。
- 不使用 `rustup run stable rust-analyzer`，避免给 RA 进程设置 `RUSTUP_TOOLCHAIN=stable` 导致其子进程 `cargo`/`rustc` 忽略项目工具链 pin。

## 评测约束

- 评测在项目根目录执行 `make all`，必须生成根目录下的 ELF 文件 `kernel-rv` 与 `kernel-la`。
- 评测用 QEMU 以 `-kernel kernel-rv` / `-kernel kernel-la` 启动，并附加 `-smp`、`-m`、`-drive`（EXT4 测试磁盘）、virtio-blk/net、`-icount`、`-no-reboot` 等参数；内核需在多核参数下正常启动。
- 内核输出测试结果后必须主动关机（riscv64 通过 SBI SRST，loongarch64 通过 ACPI GED S5），使 QEMU 进程退出。
- 评测 clone 仓库时会过滤所有隐藏文件与目录；构建不得依赖 `.cargo` 等隐藏目录，如确需使用需改名并在 Makefile 中处理。
- 构建期间禁止在线下载依赖，禁止提交二进制第三方库；第三方库必须以源码形式随仓库提交。
- 当前内核支持 riscv64 与 loongarch64 启动、用户态执行、多级页表与 trap、supervisor timer 中断与用户态定时抢占、需求分页匿名 `mmap`（单次非保留上限固定 20 MiB、跳过内核 identity VA、退出空间延迟释放）、线程共享地址空间与生命周期、信号（`SigAction` 线程组广播/屏蔽字/pending/`sig_codes`/`sig_pids`/altstack、`rt_sig*`、`rt_sigtimedwait`、`rt_sigframe`/trampoline、`SIGSEGV`/`SIGCHLD`/`SIGALRM`、致命信号终止线程组）、robust futex 退出处理、`RLIMIT_NOFILE`/`prlimit64`、`ITIMER_REAL`（`getitimer`/`setitimer`）与阻塞等待 `EINTR`、共享 `FileDescription`/`FdSlot`/`FdTable`/`FileObject` fd 层（`FD_CLOEXEC`、`fcntl` FD/FL flags、`O_CLOEXEC`/`O_NONBLOCK`、`utimensat`/时间戳、`readv`/`writev`）与解除链接文件快照保留、`ppoll`/`pselect6` 就绪与超时、`/dev/shm`、EXT4 overlay（`ld-musl-*` 解释器映射、`/dev/cpu_dma_latency`）、loopback IPv4/IPv6 TCP/UDP（`iperf` 6/6）、内存/进程/VFS 系统调用及内嵌 `/init` 测试驱动；`virtio-net` 仅实现设备探测、特性协商与队列基础，尚未接入网络栈。官方测试流程由 `official-test`/`official-full`/`official-full-parallel` 覆盖（并行 runner 按套件隔离工作目录/日志）；两架构单次启动全量 glibc 11 组均自然关机（`glibc libctest` 保留 36 个基线/环境失败）；riscv64 glibc/musl 全量组与 loongarch64 glibc 全量组自然退出；Stage 10 双架构 glibc 分组（`basic,busybox,lua,libcbench,lmbench,netperf,cyclictest`）自然关机通过；`iozone`/`unixbench` 在 `-icount` 下推进较慢，默认关闭外部 timeout；loongarch64 静态 glibc 的 `fwscanf`/`fgetwc_buffering` 受上游 glibc 缺陷影响，loongarch64 musl `cyclictest` 受 rootfs musl libc 调度参数系统调用缺失影响但自然退出。
- 已知限制：单 hart，无 SMP 与内核抢占；信号为单 pending 位无排队、无 `sigaltstack` 系统调用/`SA_RESTART`/`sigwaitinfo`、无作业停止/继续控制；解除链接保留是路径键控的内存快照而非真实 inode 引用（无硬链接/nlink 共享）；文件写入只保存在内存 overlay，不回写块设备；`execve` 使用传入 `envp`（为空时默认 `PATH=...`，`ARCH_NAME` 经 auxv `AT_PLATFORM` 提供）；`wait4` 状态仅写 `exit_code << 8` 四字节；`prlimit64` 仅 `RLIMIT_NOFILE` 约束 fd 分配；`mlock`/`munlock`/`munlockall` 恒成功、`mlockall`/`mlock2` 仅校验 flags；robust list 最多遍历 128 项且仅置 `FUTEX_OWNER_DIED`。

## 目录结构

```
sparkle/
├── Cargo.toml              # workspace
├── Makefile                # 构建与 QEMU 运行入口
├── ROADMAP.md              # 阶段目标与子里程碑进度
├── doc/                    # 声明式项目文档（由独立文档 agent 管理，索引见 doc/README.md）
│   ├── architecture/       # 架构主题文档：README、principles、components、boot、hal/、memory/、task/、fs/、syscalls、network、testing、limits、visualization.html
│   ├── interface/          # 按 crate 与源码目录组织的接口契约
│   └── build.md            # 构建、运行与评测约束
├── ostd/                   # 操作系统标准库（全部 unsafe 所在处）
│   └── src/
│       ├── config.rs       # 编译期环境变量解析辅助
│       ├── hal/            # 硬件抽象层：启动、串口、关机、时间、屏障、平台内存图与硬件原语
│       │   ├── signal.rs   # 架构无关信号帧元数据（SignalInfo/SignalAltStack/SignalFrameState）
│       │   ├── riscv64/    # riscv64 启动、平台、Sv39 页表、TrapFrame/trap 入口、定时器与信号帧编解码
│       │   ├── loongarch64/ # loongarch64 启动、平台、四级页表、TrapFrame/trap 入口、定时器与信号帧编解码
│       │   ├── host/       # 主机回退
│       │   └── linker/     # 各架构链接脚本
│       ├── dma.rs          # 静态 DMA 池与 volatile 访问
│       ├── alloc.rs        # buddy_system_allocator 堆封装与全局分配器 facade
│       ├── mm/             # 物理页分配、FrameTracker 与地址空间
│       │   ├── mod.rs      # buddy_system_allocator FrameAllocator、物理页初始化与 mm 导出
│       │   ├── frame.rs    # FrameTracker 物理页 RAII 所有权与单页帧缓存
│       │   ├── frame_lock.rs # 按物理页框号直接索引的全局内容页帧 RwLock 表
│       │   └── address_space/ # AddressSpace 策略、PageTable 包装与用户内存访问闭包
│       ├── task/           # 用户态进入封装：enter_user / enter_user_root_phys（底层 trap 原语来自 HAL）
│       ├── sync.rs         # 自旋 RwLock、Mutex 与 SingleHart
│       └── mmio.rs         # volatile MMIO 访问
├── console/                # 共享控制台格式化 crate（sparkle-console，print!/println!）
├── virtio/                 # 独立 virtio 协议/队列/块设备与网络设备基础库，定义 DmaBuffer、Transport trait，不依赖 ostd
├── tests/                  # 独立自测 crate（sparkle-tests，提供测试库与 sparkle-test-kernel 测试内核）
│   ├── src/                # 页分配器、frame-lock/COW 回归、block 正确性与 ext4 冒烟测试；main.rs 为测试内核入口
│   └── user/               # 内嵌用户态 /init（init.c/init_start.S）与 hello.S 冒烟程序
├── syscall-macros/         # 过程宏 crate（syscall_api / syscall 注解注册与分派）
├── scripts/                # run_official_full_parallel.py：官方全量测试分组并行 runner
├── vendor/                 # 离线第三方依赖（含 ext4-view、buddy_system_allocator 等）
└── kernel/                 # 内核主体（安全 Rust）
    ├── build.rs            # 按架构注入 HAL 链接脚本并嵌入用户态 /init
    └── src/
        ├── lib.rs          # 内核库：各子系统模块导出
        ├── main.rs         # 正常内核入口 kernel_main：初始化文件系统与用户 init，末尾 exit
        ├── logging.rs      # 基于 log 的控制台日志
        ├── panic.rs        # panic handler（打印后主动关机）
        ├── trap.rs         # 用户 trap 策略（timer 中断、页故障、syscall 分派；TrapFrame 布局在 ostd::hal）
        ├── driver/         # 硬件驱动实现：virtio-blk/net 传输（实现 virtio::Transport）与 DMA 适配
        ├── fs/             # 文件系统：ext4_view、VFS、fs_impls；fd.rs（FileDescription/FdTable/FileObject 与 fd 分派）；api 模块
        ├── mm/             # 内存管理：全局分配器与物理页初始化；api 模块
        ├── net/            # loopback IPv4/IPv6 TCP/UDP 网络栈、手工 dispatch 与 socket 就绪辅助；api.rs
        ├── task/           # TaskManager、SharedSpace/MmState、进程调度、信号/SigAction、定时器与 timer 抢占、ELF64/用户栈加载；api 模块
        ├── hal/            # 硬件抽象 facade（重导出 ostd::hal）；api 模块
        ├── sync/           # 同步原语；api 模块
        └── syscall/        # 系统调用参数类型、中央 dispatch 与宏导出；api 模块
```

## 构建与运行

```sh
make all                # 构建并生成根目录下的 kernel-rv 与 kernel-la（评测入口）
make run-riscv64        # 在 QEMU 上运行 riscv64 内核
make run-loongarch64    # 在 QEMU 上运行 loongarch64 内核
make user-smoke         # 构建并运行 riscv64 用户态 write/getpid/exit 冒烟测试
make official-test      # 官方测试流程（OFFICIAL_GROUP/OFFICIAL_ARCH 可选）
make official-full      # 官方全量测试串行流程
make official-full-parallel JOBS=4 # 官方全量分组并行（OFFICIAL_FULL_PORT_BASE/OFFICIAL_GROUP/OFFICIAL_FULL_TIMEOUT 可选）
make clean
```

内核为 `no_std`、`no_main`，入口符号为 `_start`（位于 `ostd` 的 `global_asm!`），完成栈设置与 `.bss` 清零后调用 `kernel_main`。

## 开发约定

- `ostd` 之外禁止引入 `unsafe`；新增底层能力先在 `ostd` 内封装并评审。
- 架构/硬件差异只在 `ostd::hal` 内按目标架构细分；`hal` 之外的模块（包括 `ostd::task`、`mm`）保持架构无关，平台能力由 `hal` 提供统一接口。
- 依赖必须适配 `no_std` 与目标架构，不引入无法验证或不必要的依赖。
- 用户态 ABI 与系统调用以 Linux 兼容为目标，保持 POSIX 语义。
- 涉及启动路径的改动必须实际在 QEMU 上验证两个架构。
- 修改构建流程后必须用评测工具链（`CARGO="cargo +nightly-2025-01-18" make all`）和评测 QEMU 参数验证。
- 不扩大当前任务范围；文档采用声明式写法，只描述当前事实、设计与约束。

## Rust 风格约定

- 优先使用迭代器与组合子（`map`、`filter_map`、`flat_map`、`zip`、`for_each`、`any`、`all`、`find` 等）；能用迭代表达的遍历/转换不再手写索引游标。
- 函数式缺少值时优先 `Option`/`Result` 与 `?`、`let ... else`、`if let`、`matches!`，避免多层 `match`/`if let` 嵌套和 `Some(Some(...))`。
- 可失败路径返回 `Result`，在 ABI/边界处统一转换错误；避免用哨兵值或裸错误码表达失败，避免在可失败路径使用 `unwrap`/`expect`。
- 用户输入或可能溢出的算术使用 `checked_*`/`saturating_*`；布尔判断使用 `is_some_and`/`is_none_or` 等表达意图。
- 优先借用，避免不必要的 `clone`、`Vec` 复制和中间缓冲；直接写入用户内存时将页切片通过 `flat_map` 展平为 `&mut u8` 迭代器，与源迭代器 `zip` 后通过 `for_each` 逐字节赋值。
- 保持 `no_std`、`alloc` 与目标架构兼容；不要引入不适合裸机环境的 `std` 习惯或新依赖。
- `unsafe` 只存在于 `ostd`，且必须写明 SAFETY 契约和调用前提；安全接口不得暴露未定义行为或裸物理地址。
- 风格改动必须保持行为、ABI、内存布局和公开接口不变；仅为真实可读性/惯用性改进，不做无意义 churn。
- 写完 Rust 代码后运行 `cargo fmt --all`。
- 修改后运行对应范围检查；完整构建和冒烟测试只在集成节点执行。

## 多 Agent 协作规范

### 权限与区域

- 每个 agent 只对被分派到的文件夹或文件有写入权限；权限必须在分派任务时显式指派，并同时列出可读路径。
- 写入权限按区域互斥，同一文件同一时刻只有一个写者；扩权前必须释放原区域或等原持有者完成。
- 共享文件（`Cargo.toml`、`Cargo.lock`、`Makefile`、`AGENTS.md`、`ROADMAP.md` 等）默认归主 agent 所有，agent 不得直接编辑，只能请求主 agent 修改。
- `doc/` 目录由独立的文档 agent 统一管理；其他 agent 不得直接写入 `doc/`，文档变更需请求文档 agent。
- agent 不得删除、重命名权限外的文件。

### 接口与信息

- 接口遵循最小、简洁的原则。
- 主 agent 分派时提供共享接口契约：类型、签名、语义、错误处理、所有权/借用约束、内存布局。
- agent 不得擅自修改接口契约；需要变更时提交变更请求（原因、期望签名、影响文件），由主 agent 裁决并统一更新。
- 任务输入包含目标、非目标、接口契约、可写/可读路径、相关代码位置摘要与验收命令；agent 只持有最少够用信息，不重复扫描仓库；缺信息先询问，不猜测。

### 阻塞与请求

- 缺少所需资源（如未提供某个函数、需要新增接口）时，不得自行实现，也不得用临时 stub、mock 或重复实现绕过；必须向主 agent 或上层 agent 汇报并请求，阻塞等待请求完成后再继续。
- 请求必须说明：缺失的接口/资源、期望的最小签名与语义、当前阻塞点、已完成且独立的部分。

### 验证与完成

- agent 只运行覆盖自身改动的窄检查（如单 crate 构建），不跑全仓库构建，不启动 QEMU；最终集成、两架构构建与评测风格 QEMU 验证由主 agent 在合并后统一执行。
- agent 不修改生成物，不新增第三方依赖，不联网下载，不改全局工具链，不修改评测约束。
- 完成报告包含：修改文件清单、对外接口/行为变化、已运行检查及结果、未解决问题与风险、需主 agent 集成的事项；未运行的验证必须明确标注。
- 完成定义：指定工具链与目标编译通过、无新增 warning、符合接口契约、验收检查通过、无越权修改；否则视为未完成。

### Git 与文档

- agent 不执行 `git add`、`git commit`、`git checkout`、`git reset`、`git clean` 等操作，由主 agent 统一提交。
- 文档改动遵循声明式写法，只描述当前事实、设计与约束，不写工作日志或过程叙事。
