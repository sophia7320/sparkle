# 启动流程与目标平台

[架构总览](README.md) / 启动流程

## 启动链路

```mermaid
flowchart TD
    start["_start（ostd/src/hal/<arch>）"] --> stack["设置内核栈、清零 .bss、平台 CSR 初始化"]
    stack --> kmain["kernel_main"]
    kmain --> log["logging::init()"]
    log --> mm["mm::init()：内核堆 + 物理页池 + 内容页帧锁表"]
    mm --> user{"USER_MODE_SUPPORTED"}
    user -- 是 --> fsinit["fs::init()：probe_block → 只读 EXT4 → RootFs → /tmp → 内嵌 /init"]
    fsinit --> runinit["task::run_init()：读取 /init → ELF 加载 → PID 1"]
    runinit --> enable["start_init：enable_timer_interrupt(); enter_user_root_phys"]
    enable --> init["用户态 /init：扫描 *_testcode.sh，串行执行测试组"]
    init --> exit0["全部任务结束 → hal::exit(0)"]
    user -- 否 --> exit0
```

## 普通内核启动步骤

1. **架构入口**：各架构 `_start` 位于 `ostd/src/hal/<arch>/mod.rs` 的 `global_asm!`，设置栈为 `__stack_top`、清零 `.bss`、完成 CSR/页表模式初始化，然后调用 `kernel_main`；异常返回时进入对应 `halt` 循环。
2. **日志与内存**：`kernel_main` 依次调用 `logging::init()`、`mm::init()`；`mm::init()` 初始化 `ostd` 堆、物理页分配器与内容页帧锁表。
3. **用户态路径**：当 `hal::USER_MODE_SUPPORTED` 为真时（riscv64 与 loongarch64 均为真），调用 `fs::init()` 与 `task::run_init()`，最后调用 `hal::exit(0)`；返回类型为 `!`。
4. **文件系统初始化**：`fs::init()` 通过 `driver::probe_block()` 探测 virtio-blk（先 MMIO 后 PCI），挂载只读 EXT4；成功后安装由 `Ext4Overlay + ProcFs + DevFs` 组成的 `RootFs`，创建 `/tmp`，并在 `/init` 不存在时写入构建期内嵌的 `/init`。无块设备或挂载失败时记录告警/错误并返回；后续 `/init` 加载失败以 `exit(1)` 结束。
5. **任务初始化**：`task::run_init()` 确保 `/tmp` 存在，从 VFS 读取 `/init`，经 ELF 加载器建立地址空间、用户栈、`rt_sigreturn` trampoline 页与 `argc/argv/envp/auxv`，创建 PID 1 任务；`start_init` 启用 supervisor timer 后经 `enter_user_root_phys` 进入用户态。
6. **测试驱动**：内嵌 `/init` 在根目录及子目录发现 `*_testcode.sh` 测试组，按优先级稳定排序并串行执行，输出官方格式的 `#### OS COMP TEST GROUP START/END <label> ####` 标记；全部任务结束后调度器调用 `hal::exit(0)`。

## 测试内核启动

`sparkle-test-kernel`（`tests/src/main.rs`）复用同一 `_start` 路径：

1. `kernel_main` 初始化 `sparkle_kernel::logging` 与 `sparkle_kernel::mm`。
2. 运行 `sparkle_tests::run_page_allocator()` 与 `run_frame_lock_tests()`；失败则 `hal::exit(1)`。
3. 调用 `run_disk_tests(sparkle_kernel::fs::mount)`：按磁盘内容选择 EXT4 smoke 或块设备正确性测试。
4. 最后 `hal::exit(0)`。块设备测试不参与普通内核启动。

## 关机与失败策略

- 正常运行结束调用 `hal::exit(0)`；panic handler 打印日志后调用 `hal::exit(1)`，不进入无限等待。
- 测试失败通过进程退出码、测试输出或 panic 体现，并由自然关机结束；官方运行不使用 timeout 作为通过条件。
- 官方验证使用 `OFFICIAL_FULL_TIMEOUT=0` / `OFFICIAL_TIMEOUT=0`；`timeout 124` 视为失败。

## 目标平台

| 架构 | Rust target | QEMU 机器 | 加载地址 | 引导方式 | 页表 |
| --- | --- | --- | --- | --- | --- |
| riscv64 | `riscv64gc-unknown-none-elf` | `virt` | `0x80200000` | OpenSBI（`-bios default`），S-mode | Sv39 三级 |
| loongarch64 | `loongarch64-unknown-none` | `virt` | `0x200000` | QEMU 直接加载 ELF | 四级页表 |

| 功能 | riscv64 | loongarch64 |
| --- | --- | --- |
| 串口（16550） | MMIO `0x10000000` | MMIO `0x1fe001e0` |
| 关机 | SBI SRST（`ecall`，EID `0x53525354`） | ACPI GED S5（`0x100e001c` 写 `0x34`） |
| 待机 | `wfi` | `spin_loop` |
| 时间源 | `rdtime`（10 MHz timebase + 1 s 偏移） | `rdtime.d` + `cpucfg` 计时频率 |
| virtio 传输 | virtio-mmio（8 槽位，`0x10001000` 起） | PCI ECAM `0x20000000`，BAR4 MMIO `0x40000000` |
| 链接脚本 | `ostd/src/hal/linker/riscv64.ld` | `ostd/src/hal/linker/loongarch64.ld` |

`probe_block()` 与 `probe_net()` 均在 `kernel/src/driver/` 中通过 `virtio::Transport` 适配 MMIO/PCI 传输；`probe_net()` 以 MMIO device id 1 或 PCI 设备 ID `0x1000`/`0x1041` 探测 virtio-net，完成复位、`MAC/STATUS/VERSION_1` 特性协商、接收/发送队列配置与 MAC 读取；当前未接入包收发与内核网络栈。详见 [network.md](network.md) 与 [fs/storage.md](fs/storage.md)。

## 链接脚本与内存布局

- 链接脚本保留 `.text.entry` 入口段，节布局为 `.text`、`.rodata`、`.data`、`.bss` 与 64 KiB `.stack`，并定义 `__stack_top`、`__bss_start`、`__bss_end`。
- 架构内存图、内核 identity 映射与用户地址空间布局见 [HAL](hal/README.md) 与 [内存地址空间](memory/address_space.md)。
- 内核堆、物理页池、帧缓存与 DMA 池的容量由构建期 `SPARKLE_*` 变量配置，见 [内存分配](memory/allocation.md)。

## 相关文档

- [HAL 公共接口](hal/README.md)
- [riscv64 平台](hal/riscv64.md)
- [loongarch64 平台](hal/loongarch64.md)
- [测试流程与验证](testing.md)
