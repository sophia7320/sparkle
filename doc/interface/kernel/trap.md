# `kernel::trap`

私有模块（`mod trap;`），实现用户态 trap 的内核策略入口，由 `ostd` 各架构 trap 现场保存/恢复汇编调用。

## 对外符号

```rust
#[unsafe(no_mangle)]
pub extern "C" fn __sparkle_trap_rust(frame: &mut TrapFrame)
```

- `TrapFrame` 来自 `ostd::hal::TrapFrame`（定义与字段布局属于 `ostd::hal` 各架构模块；内核只通过其安全方法读取/更新寄存器与 trap 原因）。
- 入口契约：调用时 `frame` 指向已保存的当前用户 trap 现场；函数返回后由 `ostd` trap 入口按更新后的 `frame` 恢复用户上下文。
- 当前行为按顺序：
  1. **定时器中断**：若 `frame.is_timer_interrupt()` 为真，调用 `crate::task::process::handle_timer_interrupt(frame)` 并直接 `return`；该函数确认并重新装载 supervisor timer、处理到期 alarm/sleep/futex/poll 与 pending 信号，并按需更新 `frame` 或切换进程。
  2. **写页故障**：若 `frame.is_write_page_fault()` 为真，取 `va = frame.stval()` 调用 `crate::task::process::handle_page_fault(va)`；成功则直接 `return`。失败则调用 `crate::task::process::handle_user_fault(frame)` 并按 `SIGSEGV` 路径处理（可投递用户处理函数；否则终止/关机），随后 `return`。
  3. **系统调用**：若 `frame.is_syscall()` 为真：
     - `let args = frame.syscall_args();`（6 个 `usize` 参数）；
     - `frame.advance_sepc(4);`（跳过 4 字节 syscall 指令；两架构均按 4 字节指令处理）；
     - `crate::task::process::prepare_syscall(frame);`（激活当前地址空间并保存 trap 现场到当前进程 `ctx`）；
     - 调用 `crate::syscall::sparkle_syscall_dispatch(frame.syscall_number(), args[0], …, args[5])` 得到 `isize`；
     - `crate::task::process::finish_syscall(frame, result);` 写回返回值、交付 pending 信号并在需要时切换到下一可运行进程；随后 `return`。
  4. **非写页故障（按需映射）**：调用 `crate::task::process::handle_lazy_page_fault(frame.stval())`；成功则 `return`（按需映射匿名页）。
  5. **其余未解析用户 trap / 故障**：调用 `crate::task::process::handle_user_fault(frame)`（投递 `SIGSEGV`；在 `RT_SIGFRAME_SIZE == 0` 的配置下打印 `user page fault` 并 `exit(1)`；用户处理函数存在时设置信号帧并返回用户态）。

## 不变量与边界

- 定时器 trap 最先处理，随后是页故障/系统调用；syscall 的 `advance_sepc(4)` 发生在 `prepare_syscall` 之前，因此保存的 `ctx` 返回 PC 指向 syscall 的下一条指令；需要阻塞重试的路径通过 `TrapFrame::rewind_sepc(4)` 把保存的 `ctx` 回退到 syscall 指令（见 `task/process.md`、`fs/api.md`、`net/api.md`），信号打断时由 `task/process.rs` 的 `interrupt_blocked_proc` 按需 `advance_sepc(4)` 撤销回退并写入 `EINTR`。
- 用户页故障的写路径先经 `process::handle_page_fault`（COW + 匿名延迟页），非写路径经 `process::handle_lazy_page_fault`；失败统一进入 `process::handle_user_fault`（`SIGSEGV` 投递或终止）。
- 信号帧编解码由 `task/process.rs` 调用 `ostd::hal::{encode_rt_sigframe, decode_rt_sigframe}`；`rt_sigreturn` 由 `task::api::sys_rt_sigreturn` → `process::sigreturn_current` 处理，trap 入口本身不单独识别 `rt_sigreturn`。
- 零成本说明：trap 入口直接静态分派到固定函数链，无动态表或堆分配；日志仅在错误/不支持信号帧路径格式化。
