# 硬件抽象层（HAL）

[架构总览](../README.md) / 硬件抽象层

## 边界

HAL 是唯一允许出现架构相关代码与 `unsafe` 汇编/平台访问的层，位于 `ostd/src/hal/**`。上层通过统一接口访问启动、串口、关机、时间、定时器、内存图、页表后端、trap 入口与信号帧；`kernel/src/hal/` 仅是 `pub use ostd::hal::*` 的安全 facade，不携带架构条件编译。

```mermaid
flowchart LR
    kernel["kernel::hal（re-export）"] --> public["ostd::hal 公共接口"]
    public --> rv["hal/riscv64"]
    public --> la["hal/loongarch64"]
    public --> host["hal/host（编译期回退）"]
    rv --> paging_rv["paging::Arch（Sv39）"]
    la --> paging_la["paging::Arch（四级页表）"]
    public --> signal["TrapFrame / SignalInfo / 信号帧编解码"]
    public --> task["ostd::task::enter_user*"]
```

## 公共接口

### 常量

`ostd/src/hal/mod.rs` 按目标架构导出统一常量：

| 常量 | 含义 |
| --- | --- |
| `PAGE_SIZE` | 固定 4096 字节 |
| `FRAME_POOL_MB` / `FRAME_POOL_BYTES` | 物理页池大小（Makefile 默认 256 MiB；未设置环境变量时 `ostd/build.rs`/源码回退 128 MiB，可由 `SPARKLE_FRAME_POOL_MB` 配置） |
| `ARCH_NAME` / `ELF_MACHINE` | 架构名称与 ELF `e_machine` |
| `USER_MODE_SUPPORTED` | 是否支持进入用户态；host 目标为 `false` |
| `CLONE_TLS_ARG` / `CLONE_CHILD_TID_ARG` | `clone` ABI 中 TLS/tid 参数位置 |
| `USER_VA_LIMIT` | 用户虚拟地址上限 |
| `USER_STACK_TOP` / `USER_STACK_PAGES` / `USER_STACK_INITIAL_OFFSET` | 用户栈布局参数 |
| `RT_SIGFRAME_SIZE` / `RT_SIGFRAME_UC_OFFSET` | 信号帧总大小与 `ucontext` 偏移 |
| `SIGRETURN_TRAMPOLINE_VA` / `SIGRETURN_TRAMPOLINE_BYTES` | `rt_sigreturn` trampoline 固定地址与指令字节数 |

### 函数

- 控制台与电源：`console_write`、`console_write_bytes`、`exit`、`halt`、`fence`。
- 时间与定时器：`current_time_us`、`current_time_ms`、`busy_wait_ms`、`enable_timer_interrupt`、`acknowledge_timer_interrupt`、`set_next_timer_after_us`。
- 内存图与设备：`flush_tlb`、`ram_range()`、`kernel_identity_range()`、`mmio_identity_range()`、`virtio_mmio_slots()`、`pci_ecam()`、`pci_mmio_window()`。
- 用户态与 trap：`TrapFrame`、`enter_user_root`、`switch_root`、`encode_rt_sigframe`、`decode_rt_sigframe`。
- 页表后端：`ostd::hal::paging::Arch` 实现 crate 内部 `PagingArch` trait；接口见 [ostd/hal/paging](../../interface/ostd/hal/paging.md)。

### 信号帧数据类型

位于 `ostd::hal`：

| 类型 | 字段/语义 |
| --- | --- |
| `SignalInfo` | `signo`、`errno`、`code`、`pid`；编码到 `siginfo_t` 的 `si_signo/si_errno/si_code/si_pid` |
| `SignalAltStack` | `sp`、`flags`、`size` |
| `SignalFrameState` | `mask` 与 `altstack` |

`TrapFrame` 布局与字段偏移由 `ostd` 定义并与内核共享 ABI；内核只决定 trap 处理策略。用户态进入封装 `ostd::task::enter_user`/`enter_user_root_phys` 转发到 HAL 的 `enter_user_root`。

### 同步边界

`ostd::sync` 提供忙等自旋 `RwLock<T>`、`Mutex<T>` 与 `SingleHart<T>`。`SingleHart<T>` 用于标记只在单 hart 执行流中持有、由外部锁串行化的非 `Send` 值（如 `ext4_view::Ext4`）；它不提供额外的并发同步。

## 架构实现

| 架构 | 启动与页表 | 中断与定时器 | 详细文档 |
| --- | --- | --- | --- |
| riscv64 | OpenSBI S-mode、Sv39 三级页表、trap 栈与 `sret` | SBI TIME 扩展、supervisor timer、`sie.STIE` | [riscv64.md](riscv64.md) |
| loongarch64 | QEMU 直接加载 ELF、DMW0 identity、四级页表、TLB refill | `ECFG.IM.TIMER`、一次性 `TCFG`、`TICLR` | [loongarch64.md](loongarch64.md) |
| host | 所有页表/trap/用户态操作返回失败或空实现 | 无 | [host.md](host.md) |

## 相关接口

- [ostd/hal/mod.md](../../interface/ostd/hal/mod.md)：公共常量、函数与数据结构签名。
- [ostd/hal/riscv64.md](../../interface/ostd/hal/riscv64.md)
- [ostd/hal/loongarch64.md](../../interface/ostd/hal/loongarch64.md)
- [ostd/hal/host.md](../../interface/ostd/hal/host.md)
- [ostd/hal/paging.md](../../interface/ostd/hal/paging.md)
- [ostd/sync.md](../../interface/ostd/sync.md)
- [启动流程](../boot.md)
