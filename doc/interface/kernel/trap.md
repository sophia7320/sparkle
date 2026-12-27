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
  1. **写页故障**：若 `frame.is_write_page_fault()` 为真，取 `va = frame.stval()` 调用 `crate::task::process::handle_page_fault(va)`；成功则直接 `return`。失败则 `log::error!` 记录 `cause/sepc/stval` 并调用 `ostd::hal::exit(1)` 关机，不返回。
  2. **系统调用**：若 `frame.is_syscall()` 为真：
     - `let args = frame.syscall_args();`（6 个 `usize` 参数）；
     - `frame.advance_sepc(4);`（跳过 4 字节 syscall 指令；两架构均按 4 字节指令处理）；
     - `crate::task::process::prepare_syscall(frame);`（激活当前地址空间并保存 trap 现场到当前进程 `ctx`）；
     - 调用 `crate::syscall::sparkle_syscall_dispatch(frame.syscall_number(), args[0], …, args[5])` 得到 `isize`；
     - `crate::task::process::finish_syscall(frame, result);` 写回返回值并在需要时切换到下一可运行进程；随后 `return`。
  3. **非写页故障**：若 `!frame.is_write_page_fault() && crate::task::process::handle_lazy_page_fault(frame.stval())` 为真则 `return`（按需映射匿名页）。
  4. **未处理的用户 trap**：`log::error!` 记录 `cause/sepc/stval` 并 `ostd::hal::exit(1)`。

## 当前约束与边界

- 内核当前未处理 timer interrupt 分支：`frame.is_timer_interrupt()`（HAL 提供）在本模块未被检查；若进入 timer trap 会落入未处理用户 trap 路径并关机。`kernel/src` 当前也不调用 HAL 的 `enable_timer_interrupt`/`acknowledge_timer_interrupt`/`set_next_timer_after_us`，调度采用协作式切换。
- 信号相关 trap 未实现：`rt_sigreturn` 处理函数当前直接返回 `Ok(0)`（见 `task/api.md`），trap 策略未调用 HAL 的 `decode_rt_sigframe`/`encode_rt_sigframe`。
- 用户页故障的写路径只经 `process::handle_page_fault`（先 COW 再匿名延迟页），非写路径只经 `process::handle_lazy_page_fault`；两者均通过当前进程 `SharedSpace` 完成，失败返回 `false`。
- 不变量：`advance_sepc(4)` 发生在 `prepare_syscall` 之前，因此保存的 `ctx` 的返回 PC 指向 syscall 的下一条指令；需要阻塞重试的路径通过 `TrapFrame::rewind_sepc(4)` 把保存的 `ctx` 回退到 syscall 指令（见 `task/process.md`、`fs/api.md`、`net/api.md`）。
- 零成本说明：trap 入口直接静态分派到固定函数链，无动态表或堆分配；日志仅在错误路径格式化。
