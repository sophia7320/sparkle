//! 进程信号掩码、信号动作、定时器与阻塞唤醒状态机的 Verus 证明模型。
//!
//! 对应源码：`kernel/src/task/process.rs`
//! - `sig_bit(signo)`：`1..=64` 返回 `1 << (signo - 1)`，否则 0。
//! - `set_sigprocmask(how, set)`：`0=BLOCK / 1=UNBLOCK / 2=SETMASK`，
//!   结果强制清除 `SIGKILL(9)` 与 `SIGSTOP(19)` 两个不可屏蔽位；`how > 2`
//!   返回 `EINVAL`；返回旧掩码。
//! - `set_sigaction`：`signo` 越界拒绝；`SIGKILL`/`SIGSTOP` 只允许
//!   `SIG_DFL`（handler=0, flags=0, mask=0）；`SIG_IGN` 清除对应 pending 位；
//!   返回旧动作。源码把动作安装到同 `tgid` 的所有进程；模型抽象为单进程。
//! - `set_real_timer`/`get_real_timer`：`ITIMER_REAL` 仅支持 `which == 0`；
//!   `value_us != 0` 时 `alarm_next_us = now.saturating_add(value_us)`；
//!   否则为 0；remaining 使用 `alarm_next_us.saturating_sub(now)`（0 表示未 armed）。
//! - `exit_wait_status(code)`：`(code & 0xff) << 8`；`signal_wait_status(sig)`：
//!   `sig & 0x7f`。
//! - `complete_sigwait_locked`：等待匹配后按 `sig_codes`/`sig_pids` 填 siginfo，
//!   `write_siginfo` 写 signo@[0..4]、code@[8..12]、pid@[16..20]。
//! - `finish_syscall`：`suppress_resched` 清除 resched 并抑制下一次排队；
//!   `deliver_pending_locked` 在非 suppress 且（woke 或存在其他 runnable）时入队；
//!   `wake_grace` 在非 suppress 且无 `resched` 时逐次递减并抑制下一次排队。
//! - `dequeue_runnable`：无可运行项时返回 `usize::MAX` 哨兵；`handle_timer_interrupt`
//!   的兜底调度在当前进程仍为 `Runnable` 时先重新入队再出队，保证不丢失当前进程。
//! - `sigsuspend_current`/`deliver_pending_locked`/`complete_sigwait_locked`：
//!   `rt_sigsuspend` 安装清除 KILL/STOP 的临时掩码并记录旧掩码，投递信号时恢复旧掩码；
//!   `complete_sigwait_locked` 清 `sigsuspend_active`。
//! - `wait4_current`/子进程退出/强杀唤醒：`pid <= 0` 表示任意子进程。
//! - `clone_process`：父进程先于子进程入队。
//! - `default_rlimits`/`prlimit_current`：16 个资源，stack(3)=8MiB/INF,
//!   nofile(7)=1024/1024；非法 resource/新 cur>max 返回 EINVAL，非法 pid 返回 ESRCH。
//! - `handle_robust_futex`/`wake_robust_list`：owner-died 位写回并唤醒 waiter，
//!   链表遍历受 `ROBUST_LIST_LIMIT=128` 限制。
//! - `interrupt_blocked_proc`：阻塞态 `Sleeping`/`WaitingPipe`/`WaitingFutex`/
//!   `WaitingPoll`/`WaitingChild` 被唤醒为 `Runnable` 并清空对应等待字段；
//!   `Runnable`/`Zombie` 返回 false 且不变。
//! - `get_robust_list`：仅允许当前任务或 pid=0，写回 robust list 头指针与 ABI 长度 24。
//!
//! 模型抽象掉 `TASK_MANAGER` 锁、进程表/hash、信号处理函数调用与 trap frame。

use vstd::prelude::*;

verus! {

const SIGKILL: i32 = 9;
const SIGSTOP: i32 = 19;
const SIG_DFL: u64 = 0;
const SIG_IGN: u64 = 1;

/// 对应 `sig_bit`。
fn sig_bit(signo: i32) -> (bit: u64)
    ensures
        (1 <= signo && signo <= 64) ==> (bit != 0 && bit == 1u64 << ((signo - 1) as u64)),
        (signo < 1 || signo > 64) ==> bit == 0,
{
    if signo < 1 || signo > 64 {
        0
    } else {
        proof {
            assert(((signo - 1) as u64) < 64);
        }
        let bit = 1u64 << ((signo - 1) as u64);
        proof {
            assert(bit != 0) by(bit_vector)
                requires
                    bit == 1u64 << ((signo - 1) as u64),
                    ((signo - 1) as u64) < 64;
            assert(bit == 1u64 << ((signo - 1) as u64));
        }
        bit
    }
}


/// 对应 `set_sigprocmask` 对掩码的计算；返回 `(old, new)`。
fn set_sigprocmask_model(
    old: u64,
    how: u64,
    set: Option<u64>,
) -> (res: Result<(u64, u64), ()>)
    ensures
        match res {
            Ok((old_out, new_mask)) => {
                old_out == old && how <= 2 && (match set {
                    None => new_mask == old,
                    Some(bits) => {
                        let raw = if how == 0 {
                            old | bits
                        } else if how == 1 {
                            old & !bits
                        } else {
                            bits
                        };
                        new_mask == (raw & !262400) && (new_mask & 262400) == 0
                    },
                })
            },
            Err(()) => how > 2,
        },
{
    if how > 2 {
        return Err(());
    }
    let mut mask = old;
    if let Some(bits) = set {
        mask = match how {
            0 => old | bits,
            1 => old & !bits,
            _ => bits,
        };
        let forbid: u64 = 262400;
        mask = mask & !forbid;
        proof {
            assert((mask & 262400) == 0) by(bit_vector)
                requires
                    mask == (if how == 0 {
                        old | bits
                    } else if how == 1 {
                        old & !bits
                    } else {
                        bits
                    }) & !262400;
        }
    } else {
        proof {
            // 没有新集合时源码不修改 sig_mask；旧值可能包含 KILL/STOP 位？
            // 源码只在 set 存在时清理 forbid 位，因此模型保持 old 原样。
        }
    }
    Ok((old, mask))
}

/// 对应 `set_sigaction` 的单进程状态转移抽象（多线程同组安装抽象为一份状态）。
#[derive(Clone, Copy, PartialEq, Eq)]
struct SigActionModel {
    handler: u64,
    flags: u64,
    restorer: u64,
    mask: u64,
}

fn set_sigaction_model(
    signo: i32,
    action: Option<SigActionModel>,
    old_action: SigActionModel,
    pending: u64,
) -> (res: Result<(SigActionModel, u64), ()>)
    ensures
        match res {
            Ok((prev, new_pending)) => {
                prev == old_action && 1 <= signo && signo <= 64 && match action {
                    None => new_pending == pending,
                    Some(act) => {
                        // SIGKILL/SIGSTOP 只能设置 SIG_DFL 状态。
                        ((signo == 9 || signo == 19) ==> (act.handler == 0 && act.flags == 0
                            && act.mask == 0)) && (act.handler == 1 ==> (new_pending
                            & (1u64 << ((signo - 1) as u64))) == 0) && (                act.handler != 1 ==> new_pending == pending)
                    },
                }
            },
            Err(()) => {
                signo < 1 || signo > 64 || (match action {
                    Some(act) => (signo == 9 || signo == 19) && (act.handler != 0 || act.flags
                        != 0 || act.mask != 0),
                    None => false,
                })
            },
        },
        (signo < 1 || signo > 64) ==> res == Err(()),
        (signo == 9 || signo == 19) ==> match action {
            Some(act) => (act.handler != 0 || act.flags != 0 || act.mask != 0) ==> res == Err(()),
            None => true,
        },
{
    if signo < 1 || signo > 64 {
        return Err(());
    }
    let Some(act) = action else {
        return Ok((old_action, pending));
    };
    if signo == SIGKILL || signo == SIGSTOP {
        if act.handler != SIG_DFL || act.flags != 0 || act.mask != 0 {
            return Err(());
        }
    }
    let mut new_pending = pending;
    if act.handler == SIG_IGN {
        let bit = sig_bit(signo);
        proof {
            assert(bit == 1u64 << ((signo - 1) as u64));
            assert((pending & !bit) & bit == 0) by(bit_vector)
                requires
                    bit == 1u64 << ((signo - 1) as u64);
        }
        new_pending = pending & !bit;
        proof {
            assert((new_pending & bit) == 0) by(bit_vector)
                requires
                    new_pending == pending & !bit;
        }
    }
    Ok((old_action, new_pending))
}

/// 定理：`set_sigaction` 在非法 signo 或 SIGKILL/SIGSTOP 非 SIG_DFL 时返回 Err。
fn verify_sigaction_rejections() -> (ok: bool)
    ensures
        ok,
{
    let old_action = SigActionModel {
        handler: 1,
        flags: 0,
        restorer: 0,
        mask: 0,
    };
    let bad_sig = set_sigaction_model(0, None, old_action, 0);
    let kill_custom = set_sigaction_model(9, Some(old_action), old_action, 0);
    proof {
        assert(bad_sig == Err(()));
        assert(kill_custom == Err(()));
    }
    true
}

/// `ITIMER_REAL` 状态。
#[derive(Clone, Copy, PartialEq, Eq)]
struct RealTimer {
    next_us: u64,
    interval_us: u64,
}

spec fn remaining_us(timer: RealTimer, now_us: u64) -> u64 {
    if timer.next_us == 0 {
        0
    } else if timer.next_us > now_us {
        (timer.next_us - now_us) as u64
    } else {
        0
    }
}

/// 对应 `set_real_timer`：返回旧的 `(interval, remaining)` 与更新后的定时器状态。
fn set_real_timer_model(
    timer: RealTimer,
    now_us: u64,
    new: Option<(u64, u64)>,
) -> (res: (u64, u64, RealTimer))
    ensures
        res.0 == timer.interval_us,
        res.1 == remaining_us(timer, now_us),
        res.1 <= timer.next_us,
        match new {
            None => res.2 == timer,
            Some((interval_us, value_us)) => {
                res.2.interval_us == interval_us && (value_us == 0 ==> res.2.next_us == 0)
                    && (value_us != 0 ==> res.2.next_us == if (now_us as int) + (value_us as int)
                        <= u64::MAX as int {
                        (now_us + value_us) as u64
                    } else {
                        u64::MAX
                    }) && (res.2.next_us == 0 ==> value_us == 0)
            },
        },
{
    let old_interval = timer.interval_us;
    let old_remaining = if timer.next_us != 0 {
        timer.next_us.saturating_sub(now_us)
    } else {
        0
    };
    let mut next_timer = timer;
    if let Some((interval_us, value_us)) = new {
        next_timer.interval_us = interval_us;
        next_timer.next_us = if value_us != 0 {
            now_us.saturating_add(value_us)
        } else {
            0
        };
    }
    (old_interval, old_remaining, next_timer)
}

/// 对应 `get_real_timer` 的 remaining 计算。
fn get_real_timer_model(timer: RealTimer, now_us: u64) -> (res: (u64, u64))
    ensures
        res.0 == timer.interval_us,
        res.1 == remaining_us(timer, now_us),
        res.1 <= timer.next_us,
{
    let remaining = if timer.next_us != 0 {
        timer.next_us.saturating_sub(now_us)
    } else {
        0
    };
    (timer.interval_us, remaining)
}

/// 对应 `exit_wait_status(code)`：`(code & 0xff) << 8`。
fn exit_wait_status(code: i32) -> (status: i32)
    ensures
        status as int == ((code & 0xff) as int) * 256,
        0 <= status <= 65280,
        (status & 0xff) == 0,
{
    let masked = code & 0xff;
    proof {
        assert(0 <= masked <= 255) by(bit_vector)
            requires
                masked == code & 0xff;
    }
    let status = masked * 256;
    proof {
        assert(status as int == (masked as int) * 256);
        assert(0 <= status <= 65280);
        assert((status & 0xff) == 0) by(bit_vector)
            requires
                status == (masked as i32) * 256;
    }
    status
}

/// 对应 `signal_wait_status(sig)`：`sig & 0x7f`。
fn signal_wait_status(sig: i32) -> (status: i32)
    ensures
        status == (sig & 0x7f),
        0 <= status <= 127,
{
    let status = sig & 0x7f;
    proof {
        assert(0 <= status <= 127) by(bit_vector)
            requires
                status == sig & 0x7f;
    }
    status
}

/// 信号等待（sigtimedwait）状态抽象。
#[derive(Clone, Copy, PartialEq, Eq)]
struct SigWaitState {
    state: ProcState,
    sig_pending: u64,
    sigwait_set: u64,
    sigwait_info_set: bool,
    sigwait_deadline_ms: u64,
    write_siginfo_ok: bool,
    sigsuspend_active: bool,
}

/// 对应 `complete_sigwait_locked`：选择 `matched` 中由 `signo` 指定的信号
/// （源码用 `matched.trailing_zeros() + 1` 选择最低置位，本模型将选择结果作为
/// 参数并要求该位确实在 `matched` 中），清除该 pending 位并清空等待字段。
fn complete_sigwait_model(w: SigWaitState, signo: i32) -> (res: (bool, SigWaitState))
    requires
        1 <= signo <= 64,
    ensures
        (w.state != ProcState::WaitingSignal || (w.sig_pending & w.sigwait_set) == 0)
            ==> (res.0 == false && res.1 == w),
        (w.state == ProcState::WaitingSignal && (w.sig_pending & w.sigwait_set) != 0) ==> (
        res.0 && res.1.state == ProcState::Runnable && res.1.sigwait_set == 0
            && !res.1.sigwait_info_set && res.1.sigwait_deadline_ms == 0 && res.1.sig_pending
            == (w.sig_pending & !(1u64 << ((signo - 1) as u64))) && (res.1.sig_pending & (
        1u64 << ((signo - 1) as u64))) == 0 && res.1.write_siginfo_ok == w.write_siginfo_ok
            && !res.1.sigsuspend_active),
{
    match w.state {
        ProcState::WaitingSignal => {}
        _ => {
            proof {
                assert(w.state != ProcState::WaitingSignal);
                assert(w.state != ProcState::WaitingSignal || (w.sig_pending & w.sigwait_set)
                    == 0);
            }
            return (false, w);
        }
    }
    if (w.sig_pending & w.sigwait_set) == 0 {
        proof {
            assert((w.sig_pending & w.sigwait_set) == 0);
            assert(w.state != ProcState::WaitingSignal || (w.sig_pending & w.sigwait_set) == 0);
        }
        return (false, w);
    }
    let bit = 1u64 << ((signo - 1) as u64);
    let pending = w.sig_pending;
    let new_pending = pending & !bit;
    proof {
        assert((new_pending & bit) == 0) by(bit_vector)
            requires
                new_pending == pending & !bit;
        assert(new_pending == (w.sig_pending & !bit));
        assert(bit == 1u64 << ((signo - 1) as u64));
        assert(w.state == ProcState::WaitingSignal);
        assert((w.sig_pending & w.sigwait_set) != 0);
        assert((new_pending & (1u64 << ((signo - 1) as u64))) == 0);
    }
    let out = SigWaitState {
        state: ProcState::Runnable,
        sig_pending: new_pending,
        sigwait_set: 0,
        sigwait_info_set: false,
        sigwait_deadline_ms: 0,
        write_siginfo_ok: w.write_siginfo_ok,
        sigsuspend_active: false,
    };
    (true, out)
}

/// `finish_syscall` 中 `Runnable` 且有 pending_result 时的预调度决策。
#[derive(Clone, Copy, PartialEq, Eq)]
struct FinishPreDecision {
    enqueue_current: bool,
    need_schedule: bool,
    suppress_next: bool,
    deliver_now: bool,
    wake_grace: u32,
}

fn finish_pre_decision(
    suppress_resched: bool,
    resched: bool,
    wake_grace: u32,
) -> (decision: FinishPreDecision)
    ensures
        suppress_resched ==> (decision.suppress_next && decision.deliver_now
            && !decision.enqueue_current && !decision.need_schedule
            && decision.wake_grace == wake_grace),
        (!suppress_resched && resched) ==> (!decision.suppress_next
            && decision.enqueue_current && decision.need_schedule && !decision.deliver_now
            && decision.wake_grace == wake_grace),
        (!suppress_resched && !resched && wake_grace > 0) ==> (decision.suppress_next
            && decision.deliver_now && !decision.enqueue_current && !decision.need_schedule
            && decision.wake_grace == wake_grace - 1),
        (!suppress_resched && !resched && wake_grace == 0) ==> (!decision.suppress_next
            && decision.deliver_now && !decision.enqueue_current && !decision.need_schedule
            && decision.wake_grace == 0),
{
    if suppress_resched {
        FinishPreDecision {
            enqueue_current: false,
            need_schedule: false,
            suppress_next: true,
            deliver_now: true,
            wake_grace,
        }
    } else if resched {
        FinishPreDecision {
            enqueue_current: true,
            need_schedule: true,
            suppress_next: false,
            deliver_now: false,
            wake_grace,
        }
    } else if wake_grace > 0 {
        FinishPreDecision {
            enqueue_current: false,
            need_schedule: false,
            suppress_next: true,
            deliver_now: true,
            wake_grace: wake_grace - 1,
        }
    } else {
        FinishPreDecision {
            enqueue_current: false,
            need_schedule: false,
            suppress_next: false,
            deliver_now: true,
            wake_grace: 0,
        }
    }
}

/// `deliver_pending_locked` 交付后的调度决策（含 `suppress_next` 与
/// `has_other_runnable` 分支）。
#[derive(Clone, Copy, PartialEq, Eq)]
struct DeliveryDecision {
    returned: bool,
    enqueue_current: bool,
    need_schedule: bool,
}

fn wake_delivery_decision(
    suppress_next: bool,
    woke: bool,
    delivered: bool,
    has_other_runnable: bool,
) -> (decision: DeliveryDecision)
    ensures
        decision.enqueue_current == decision.need_schedule,
        decision.returned == (delivered && (suppress_next || (!woke && !has_other_runnable))),
        decision.need_schedule == (!delivered || (delivered && !suppress_next && (woke
            || has_other_runnable))),
{
    if delivered {
        if !suppress_next && (woke || has_other_runnable) {
            DeliveryDecision {
                returned: false,
                enqueue_current: true,
                need_schedule: true,
            }
        } else {
            DeliveryDecision {
                returned: true,
                enqueue_current: false,
                need_schedule: false,
            }
        }
    } else {
        DeliveryDecision {
            returned: false,
            enqueue_current: true,
            need_schedule: true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct SchedFlags {
    resched: bool,
    suppress_resched: bool,
}

/// 对应 `request_resched` / `yield_current`：设置 `resched = true`。
fn request_resched_model(flags: SchedFlags) -> (next: SchedFlags)
    ensures
        next.resched,
        next.suppress_resched == flags.suppress_resched,
{
    SchedFlags {
        resched: true,
        suppress_resched: flags.suppress_resched,
    }
}

/// 对应 `suppress_resched`：设置 `suppress_resched = true`。
fn suppress_resched_model(flags: SchedFlags) -> (next: SchedFlags)
    ensures
        next.suppress_resched,
        next.resched == flags.resched,
{
    SchedFlags {
        resched: flags.resched,
        suppress_resched: true,
    }
}

/// 对应 `write_siginfo` 的 128 字节布局与零地址短路。
#[derive(Clone, Copy, PartialEq, Eq)]
struct SigInfoLayout {
    signo: u32,
    code: i32,
    pid: u32,
}

fn siginfo_layout(signo: i32, code: i32, pid: usize) -> (layout: SigInfoLayout)
    requires
        pid <= 0xffff_ffff,
    ensures
        layout.signo == signo as u32,
        layout.code == code,
        layout.pid == pid as u32,
{
    SigInfoLayout {
        signo: signo as u32,
        code,
        pid: pid as u32,
    }
}

fn write_siginfo_decision(
    addr_zero: bool,
    space_present: bool,
    signo: i32,
    code: i32,
    pid: usize,
) -> (res: (bool, SigInfoLayout))
    requires
        pid <= 0xffff_ffff,
    ensures
        addr_zero ==> res.0,
        (!addr_zero && !space_present) ==> !res.0,
        (!addr_zero && space_present) ==> res.0,
        res.1.signo == signo as u32 && res.1.code == code && res.1.pid == pid as u32,
{
    let layout = siginfo_layout(signo, code, pid);
    if addr_zero {
        return (true, layout);
    }
    if !space_present {
        return (false, layout);
    }
    (true, layout)
}

/// 对应 `complete_sigwait_locked` 写入结果：写成功返回 signo，否则 EFAULT。
fn complete_sigwait_result(signo: i32, write_ok: bool) -> (res: Result<i32, ()>)
    requires
        1 <= signo <= 64,
    ensures
        write_ok ==> res == Ok(signo),
        !write_ok ==> res == Err(()),
{
    if write_ok {
        Ok(signo)
    } else {
        Err(())
    }
}

/// 对应 `default_rlimits` 的每个资源默认值。
#[derive(Clone, Copy, PartialEq, Eq)]
struct Rlimit {
    cur: u64,
    max: u64,
}

const RLIMIT_COUNT: usize = 16;
const RLIMIT_STACK: usize = 3;
const RLIMIT_NOFILE: usize = 7;
const RLIM_INFINITY: u64 = u64::MAX;
const DEFAULT_STACK_RLIMIT: u64 = 8 * 1024 * 1024;
const DEFAULT_NOFILE_RLIMIT: u64 = 1024;

fn default_rlimit(resource: usize) -> (limit: Rlimit)
    ensures
        resource == RLIMIT_STACK ==> limit == (Rlimit {
            cur: DEFAULT_STACK_RLIMIT,
            max: RLIM_INFINITY,
        }),
        resource == RLIMIT_NOFILE ==> limit == (Rlimit {
            cur: DEFAULT_NOFILE_RLIMIT,
            max: DEFAULT_NOFILE_RLIMIT,
        }),
        resource != RLIMIT_STACK && resource != RLIMIT_NOFILE ==> limit == (Rlimit {
            cur: RLIM_INFINITY,
            max: RLIM_INFINITY,
        }),
{
    if resource == RLIMIT_STACK {
        Rlimit {
            cur: DEFAULT_STACK_RLIMIT,
            max: RLIM_INFINITY,
        }
    } else if resource == RLIMIT_NOFILE {
        Rlimit {
            cur: DEFAULT_NOFILE_RLIMIT,
            max: DEFAULT_NOFILE_RLIMIT,
        }
    } else {
        Rlimit {
            cur: RLIM_INFINITY,
            max: RLIM_INFINITY,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PrlimitError {
    Einval,
    Esrch,
}

fn prlimit_current_model(
    resource: usize,
    pid: i32,
    current_pid: u32,
    proc_exists: bool,
    old: Rlimit,
    new_limit: Option<Rlimit>,
) -> (res: Result<(Rlimit, Rlimit), PrlimitError>)
    ensures
        match res {
            Ok((prev, next)) => {
                resource < RLIMIT_COUNT && proc_exists && (pid == 0 || pid as u32
                    == current_pid) && prev == old && match new_limit {
                    None => next == old,
                    Some(value) => value.cur <= value.max && next == value,
                }
            },
            Err(PrlimitError::Einval) => {
                resource >= RLIMIT_COUNT || !proc_exists || (match new_limit {
                    Some(value) => value.cur > value.max,
                    None => false,
                })
            },
            Err(PrlimitError::Esrch) => {
                resource < RLIMIT_COUNT && proc_exists && pid != 0 && pid as u32
                    != current_pid
            },
        },
{
    if resource >= RLIMIT_COUNT {
        return Err(PrlimitError::Einval);
    }
    if !proc_exists {
        return Err(PrlimitError::Einval);
    }
    if pid != 0 && pid as u32 != current_pid {
        return Err(PrlimitError::Esrch);
    }
    if let Some(value) = new_limit {
        if value.cur > value.max {
            return Err(PrlimitError::Einval);
        }
        return Ok((old, value));
    }
    Ok((old, old))
}

const FUTEX_TID_MASK: u32 = 0x3fff_ffff;
const FUTEX_OWNER_DIED: u32 = 0x4000_0000;
const FUTEX_WAITERS: u32 = 0x8000_0000;
const ROBUST_LIST_LIMIT: usize = 128;

/// 对应 `handle_robust_futex` 的目标检查：TID 匹配且 OWNER_DIED 未置位。
fn robust_futex_matches(value: u32, tid: usize) -> (matched: bool)
    requires
        tid <= 0xffff_ffff,
    ensures
        matched == ((value & FUTEX_TID_MASK) == (tid as u32) && (value & FUTEX_OWNER_DIED)
            == 0),
{
    (value & FUTEX_TID_MASK) == (tid as u32) && (value & FUTEX_OWNER_DIED) == 0
}

/// 对应 owner-died 写回值：`(value & FUTEX_WAITERS) | FUTEX_OWNER_DIED`。
fn robust_futex_died_value(value: u32) -> (died: u32)
    ensures
        (died & FUTEX_OWNER_DIED) != 0,
        (died & FUTEX_TID_MASK) == 0,
        (died & FUTEX_WAITERS) == (value & FUTEX_WAITERS),
{
    let died = (value & FUTEX_WAITERS) | FUTEX_OWNER_DIED;
    proof {
        assert((died & FUTEX_OWNER_DIED) != 0) by(bit_vector)
            requires
                died == (value & FUTEX_WAITERS) | FUTEX_OWNER_DIED;
        assert((died & FUTEX_TID_MASK) == 0) by(bit_vector)
            requires
                died == (value & FUTEX_WAITERS) | FUTEX_OWNER_DIED;
        assert((died & FUTEX_WAITERS) == (value & FUTEX_WAITERS)) by(bit_vector)
            requires
                died == (value & FUTEX_WAITERS) | FUTEX_OWNER_DIED;
    }
    died
}

/// 对应是否把该地址加入唤醒列表：WAITERS 置位时才唤醒。
fn robust_futex_wakes(value: u32) -> (wakes: bool)
    ensures
        wakes == ((value & FUTEX_WAITERS) != 0),
{
    (value & FUTEX_WAITERS) != 0
}

/// 对应 `wake_robust_list` 的遍历上限：循环至多执行 `ROBUST_LIST_LIMIT` 次。
fn robust_walk_steps(limit: usize) -> (steps: usize)
    ensures
        steps <= ROBUST_LIST_LIMIT,
        steps == if limit < ROBUST_LIST_LIMIT { limit } else { ROBUST_LIST_LIMIT },
{
    let cap = limit.min(ROBUST_LIST_LIMIT);
    let mut remaining = cap;
    let mut steps: usize = 0;
    while remaining > 0
        invariant
            cap <= ROBUST_LIST_LIMIT,
            remaining <= ROBUST_LIST_LIMIT,
            steps <= ROBUST_LIST_LIMIT,
            steps + remaining == cap,
        decreases remaining,
    {
        proof {
            assert(steps + 1 <= cap);
        }
        remaining = remaining - 1;
        steps = steps + 1;
        proof {
            assert(steps + remaining == cap);
        }
    }
    steps
}

const ROBUST_LIST_HEAD_SIZE: usize = 24;

#[derive(Clone, Copy, PartialEq, Eq)]
enum RobustListError {
    Esrch,
    Efault,
}

/// 对应 `get_robust_list` 的 pid 校验、空地址检查与写回结果。
fn get_robust_list_model(
    pid: i32,
    current: usize,
    head: u64,
    head_ptr: usize,
    len_ptr: usize,
    writes_ok: bool,
) -> (res: Result<(u64, u64), RobustListError>)
    requires
        current <= i32::MAX as usize,
    ensures
        match res {
            Ok((written_head, written_len)) => (pid == 0 || pid == current as i32) && head_ptr
                != 0 && len_ptr != 0 && writes_ok && written_head == head && written_len
                == ROBUST_LIST_HEAD_SIZE as u64,
            Err(RobustListError::Esrch) => pid != 0 && pid != current as i32,
            Err(RobustListError::Efault) => (pid == 0 || pid == current as i32) && (head_ptr == 0
                || len_ptr == 0 || !writes_ok),
        },
{
    if pid != 0 && pid != current as i32 {
        return Err(RobustListError::Esrch);
    }
    if head_ptr == 0 || len_ptr == 0 || !writes_ok {
        return Err(RobustListError::Efault);
    }
    Ok((head, ROBUST_LIST_HEAD_SIZE as u64))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProcState {
    Runnable,
    WaitingChild,
    WaitingPipe,
    Sleeping,
    WaitingFutex,
    WaitingPoll,
    WaitingSignal,
    Zombie,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct WaitState {
    state: ProcState,
    sleep_until_ms: u64,
    futex_deadline_ms: u64,
    has_pending_pipe: bool,
    poll_active: bool,
    poll_deadline_ms: u64,
    sigwait_set: u64,
    sigwait_info_set: bool,
    sigwait_deadline_ms: u64,
    wait_pid: i32,
    sigsuspend_active: bool,
}

/// 对应 `interrupt_blocked_proc` 的状态/等待字段清理。
fn interrupt_blocked_proc_model(w: WaitState) -> (res: (bool, WaitState))
    ensures
        match w.state {
            ProcState::Sleeping => {
                res.0 && res.1.state == ProcState::Runnable && res.1.sleep_until_ms == 0
            },
            ProcState::WaitingFutex => {
                res.0 && res.1.state == ProcState::Runnable && res.1.futex_deadline_ms == 0
                    && res.1.sigsuspend_active == w.sigsuspend_active
            },
            ProcState::WaitingPipe => {
                res.0 && res.1.state == ProcState::Runnable && !res.1.has_pending_pipe
            },
            ProcState::WaitingPoll => {
                res.0 && res.1.state == ProcState::Runnable && !res.1.poll_active
                    && res.1.poll_deadline_ms == 0
            },
            ProcState::WaitingSignal => {
                res.0 && res.1.state == ProcState::Runnable && res.1.sigwait_set == 0
                    && !res.1.sigwait_info_set && res.1.sigwait_deadline_ms == 0
            },
            ProcState::WaitingChild => {
                res.0 && res.1.state == ProcState::Runnable && res.1.wait_pid == 0
            },
            _ => !res.0 && res.1 == w,
        },
{
    match w.state {
        ProcState::Sleeping => {
            let mut out = w;
            out.sleep_until_ms = 0;
            out.state = ProcState::Runnable;
            (true, out)
        }
        ProcState::WaitingFutex => {
            let mut out = w;
            out.futex_deadline_ms = 0;
            out.state = ProcState::Runnable;
            (true, out)
        }
        ProcState::WaitingPipe => {
            let mut out = w;
            out.has_pending_pipe = false;
            out.state = ProcState::Runnable;
            (true, out)
        }
        ProcState::WaitingPoll => {
            let mut out = w;
            out.poll_active = false;
            out.poll_deadline_ms = 0;
            out.state = ProcState::Runnable;
            (true, out)
        }
        ProcState::WaitingSignal => {
            let mut out = w;
            out.sigwait_set = 0;
            out.sigwait_info_set = false;
            out.sigwait_deadline_ms = 0;
            out.state = ProcState::Runnable;
            (true, out)
        }
        ProcState::WaitingChild => {
            let mut out = w;
            out.wait_pid = 0;
            out.state = ProcState::Runnable;
            (true, out)
        }
        _ => (false, w),
    }
}

/// `rt_sigsuspend` 的掩码与阻塞状态抽象。
#[derive(Clone, Copy, PartialEq, Eq)]
struct SigsuspendState {
    sig_mask: u64,
    sigsuspend_saved: u64,
    sigsuspend_active: bool,
    sig_pending: u64,
}

spec fn sigsuspend_new_mask(mask: u64) -> u64 {
    mask & !262400u64
}

spec fn sigsuspend_deliverable(s: SigsuspendState, mask: u64) -> bool {
    (s.sig_pending & !sigsuspend_new_mask(mask)) != 0 || (s.sig_pending & (1u64 << 8)) != 0
}

/// 对应 `sigsuspend_current`：安装清除 KILL/STOP 的新掩码、保存旧掩码并置
/// `sigsuspend_active`；存在可投递信号时返回 EINTR（`res.1 == false`），否则阻塞。
fn sigsuspend_model(s: SigsuspendState, mask: u64) -> (res: (SigsuspendState, bool))
    ensures
        res.0.sig_mask == sigsuspend_new_mask(mask),
        res.0.sigsuspend_saved == s.sig_mask,
        res.0.sigsuspend_active,
        res.0.sig_pending == s.sig_pending,
        (sigsuspend_new_mask(mask) & 262400u64) == 0,
        res.1 == !sigsuspend_deliverable(s, mask),
        res.1 ==> (s.sig_pending & !sigsuspend_new_mask(mask)) == 0,
        res.1 ==> (s.sig_pending & (1u64 << 8)) == 0,
{
    let new_mask = mask & !262400u64;
    let saved = s.sig_mask;
    let deliverable = (s.sig_pending & !new_mask) != 0 || (s.sig_pending & (1u64 << 8)) != 0;
    proof {
        assert((new_mask & 262400u64) == 0) by(bit_vector)
            requires
                new_mask == mask & !262400u64;
    }
    let out = SigsuspendState {
        sig_mask: new_mask,
        sigsuspend_saved: saved,
        sigsuspend_active: true,
        sig_pending: s.sig_pending,
    };
    (out, !deliverable)
}

/// 对应 `deliver_pending_locked` 在投递信号时恢复/保持信号掩码。
#[derive(Clone, Copy, PartialEq, Eq)]
struct DeliveryMaskRestore {
    sig_mask: u64,
    sigsuspend_active: bool,
    delivered_with_mask: u64,
}

fn delivery_mask_restore(
    sig_mask: u64,
    sigsuspend_saved: u64,
    sigsuspend_active: bool,
) -> (res: DeliveryMaskRestore)
    ensures
        sigsuspend_active ==> (res.sig_mask == sigsuspend_saved && !res.sigsuspend_active
            && res.delivered_with_mask == sigsuspend_saved),
        !sigsuspend_active ==> (res.sig_mask == sig_mask && !res.sigsuspend_active
            && res.delivered_with_mask == sig_mask),
{
    if sigsuspend_active {
        DeliveryMaskRestore {
            sig_mask: sigsuspend_saved,
            sigsuspend_active: false,
            delivered_with_mask: sigsuspend_saved,
        }
    } else {
        DeliveryMaskRestore {
            sig_mask,
            sigsuspend_active: false,
            delivered_with_mask: sig_mask,
        }
    }
}

/// `dequeue_runnable` 的哨兵结果：无候选时返回 `usize::MAX`。
const PID_SENTINEL: usize = usize::MAX;

fn dequeue_model(has_runnable: bool, pid: usize) -> (res: usize)
    requires
        pid < PID_SENTINEL,
    ensures
        has_runnable ==> (res == pid && res != PID_SENTINEL),
        !has_runnable ==> res == PID_SENTINEL,
{
    if has_runnable {
        pid
    } else {
        PID_SENTINEL
    }
}

/// 对应 `handle_timer_interrupt` 的兜底调度：当前进程仍为 `Runnable` 时先重新入队，
/// 再出队；返回 `(是否重新入队, 出队结果)`。
fn handle_timer_fallback_model(
    current_pid: usize,
    current_runnable: bool,
    other_pid: Option<usize>,
) -> (res: (bool, usize))
    requires
        current_pid < PID_SENTINEL,
        match other_pid {
            Some(pid) => pid < PID_SENTINEL,
            None => true,
        },
    ensures
        res.0 == current_runnable,
        match other_pid {
            Some(pid) => res.1 == pid && res.1 != PID_SENTINEL,
            None => res.1 == if current_runnable {
                current_pid
            } else {
                PID_SENTINEL
            },
        },
        (current_runnable || other_pid.is_some()) ==> res.1 != PID_SENTINEL,
        !current_runnable && other_pid.is_none() ==> res.1 == PID_SENTINEL,
{
    match other_pid {
        Some(pid) => (current_runnable, pid),
        None => (current_runnable, if current_runnable {
            current_pid
        } else {
            PID_SENTINEL
        }),
    }
}

/// 对应 `rearm_timer` 中的调度 tick：仅当存在可投递信号时臂化，
/// 与 `tgid != pid` 线程组状态无关。
fn rearm_tick_deadline(
    deliverable: bool,
    now_us: u64,
    timeslice_us: u64,
) -> (res: Option<u64>)
    ensures
        deliverable ==> match res {
            Some(t) => t == if (now_us as int) + (timeslice_us as int) <= u64::MAX as int {
                (now_us + timeslice_us) as u64
            } else {
                u64::MAX
            },
            None => false,
        },
        !deliverable ==> res.is_none(),
{
    if deliverable {
        Some(now_us.saturating_add(timeslice_us))
    } else {
        None
    }
}

/// 对应 `wait4_current` / 退出与强杀唤醒的子进程匹配：`pid <= 0` 匹配任意子进程。
fn wait_target_matches(ppid: usize, current: usize, pid: i32, child_pid: usize) -> (matches: bool)
    requires
        child_pid <= i32::MAX as usize,
    ensures
        matches == (ppid == current && (pid <= 0 || pid == child_pid as i32)),
{
    ppid == current && (pid <= 0 || pid == child_pid as i32)
}

fn wait_wake_matches(wait_pid: i32, child_pid: i32) -> (matches: bool)
    ensures
        matches == (wait_pid <= 0 || wait_pid == child_pid),
{
    wait_pid <= 0 || wait_pid == child_pid
}

/// 对应 `clone_process` 的入队顺序：父进程先入队，子进程后入队。
#[derive(Clone, Copy, PartialEq, Eq)]
struct EnqueueOrder {
    first: usize,
    second: usize,
}

fn clone_enqueue_order(parent_pid: usize, child_pid: usize) -> (order: EnqueueOrder)
    requires
        parent_pid != child_pid,
    ensures
        order.first == parent_pid && order.second == child_pid,
{
    EnqueueOrder {
        first: parent_pid,
        second: child_pid,
    }
}

/// 定理：`get_robust_list` 当前进程/任意进程选择、空指针和写回失败分支。
fn verify_get_robust_list() -> (ok: bool)
    ensures
        ok,
{
    let ok_self = get_robust_list_model(0, 7, 0x1000, 0x2000, 0x3000, true);
    let ok_pid = get_robust_list_model(7, 7, 0x1000, 0x2000, 0x3000, true);
    let wrong_pid = get_robust_list_model(8, 7, 0x1000, 0x2000, 0x3000, true);
    let null_head = get_robust_list_model(0, 7, 0x1000, 0, 0x3000, true);
    let write_fault = get_robust_list_model(0, 7, 0x1000, 0x2000, 0x3000, false);
    proof {
        assert(ok_self == Ok((0x1000u64, 24u64)));
        assert(ok_pid == Ok((0x1000u64, 24u64)));
        assert(wrong_pid == Err(RobustListError::Esrch));
        assert(null_head == Err(RobustListError::Efault));
        assert(write_fault == Err(RobustListError::Efault));
    }
    true
}

/// 定理：sigsuspend 掩码保存/恢复、dequeue 哨兵与定时兜底调度、wait pid<=0 匹配、
/// clone 父先入队以及仅可投递信号才臂化 tick。
fn verify_scheduler_and_sigsuspend() -> (ok: bool)
    ensures
        ok,
{
    let mask = 0xffff_ffff_ffff_ffffu64;
    let blocked = SigsuspendState {
        sig_mask: 0x1,
        sigsuspend_saved: 0,
        sigsuspend_active: false,
        sig_pending: 0,
    };
    let res = sigsuspend_model(blocked, mask);
    let restored = delivery_mask_restore(res.0.sig_mask, res.0.sigsuspend_saved, true);
    let kept = delivery_mask_restore(0x2, 0x1, false);
    proof {
        let p = blocked.sig_pending;
        let nmask = sigsuspend_new_mask(mask);
        assert(p == 0);
        assert((p & !nmask) == 0) by(bit_vector)
            requires
                p == 0;
        assert((p & (1u64 << 8)) == 0) by(bit_vector)
            requires
                p == 0;
        assert(!sigsuspend_deliverable(blocked, mask));
        assert(res.1);
        assert(res.0.sig_mask == (mask & !262400u64));
        assert((res.0.sig_mask & 262400u64) == 0);
        assert(res.0.sigsuspend_saved == 1);
        assert(res.0.sigsuspend_active);
        assert(restored.sig_mask == 1);
        assert(!restored.sigsuspend_active);
        assert(restored.delivered_with_mask == 1);
        assert(kept.sig_mask == 0x2 && kept.delivered_with_mask == 0x2);
    }
    let pending_masked = SigsuspendState {
        sig_mask: 0x1,
        sigsuspend_saved: 0,
        sigsuspend_active: false,
        sig_pending: 1u64 << 9,
    };
    let res_pending = sigsuspend_model(pending_masked, 0x1 << 9);
    proof {
        let p = pending_masked.sig_pending;
        let nmask = sigsuspend_new_mask(0x1u64 << 9);
        assert(p == 1u64 << 9);
        assert(nmask == p) by(bit_vector)
            requires
                p == 1u64 << 9,
                nmask == (0x1u64 << 9) & !262400u64;
        assert((p & !nmask) == 0) by(bit_vector)
            requires
                p == nmask;
        assert((p & (1u64 << 8)) == 0) by(bit_vector)
            requires
                p == 1u64 << 9;
        assert(!sigsuspend_deliverable(pending_masked, 0x1u64 << 9));
        assert(res_pending.1);
        assert(res_pending.0.sigsuspend_active);
    }
    let pending_unmasked = SigsuspendState {
        sig_mask: 0x1,
        sigsuspend_saved: 0,
        sigsuspend_active: false,
        sig_pending: 1u64 << 10,
    };
    let res_unmasked = sigsuspend_model(pending_unmasked, 0x1 << 9);
    proof {
        let p = pending_unmasked.sig_pending;
        let nmask = sigsuspend_new_mask(0x1u64 << 9);
        assert(p == 1u64 << 10);
        assert(nmask == 1u64 << 9) by(bit_vector)
            requires
                nmask == (0x1u64 << 9) & !262400u64;
        assert((p & !nmask) != 0) by(bit_vector)
            requires
                p == 1u64 << 10,
                nmask == 1u64 << 9;
        assert(sigsuspend_deliverable(pending_unmasked, 0x1u64 << 9));
        assert(!res_unmasked.1);
    }
    let sentinel = dequeue_model(false, 7);
    let found = dequeue_model(true, 7);
    proof {
        assert(sentinel == PID_SENTINEL);
        assert(found == 7 && found != PID_SENTINEL);
    }
    let fallback_self = handle_timer_fallback_model(7, true, None);
    let fallback_other = handle_timer_fallback_model(7, true, Some(9));
    let fallback_none = handle_timer_fallback_model(7, false, None);
    proof {
        assert(fallback_self == (true, 7));
        assert(fallback_other == (true, 9));
        assert(fallback_none == (false, PID_SENTINEL));
    }
    let wait_any = wait_target_matches(5, 5, 0, 11);
    let wait_neg = wait_wake_matches(-1, 11);
    let wait_zero = wait_wake_matches(0, 11);
    let wait_equal = wait_wake_matches(11, 11);
    let wait_mismatch = wait_target_matches(5, 5, 12, 11);
    let order = clone_enqueue_order(20, 21);
    let armed = rearm_tick_deadline(true, 100, 500);
    let idle = rearm_tick_deadline(false, 100, 500);
    proof {
        assert(wait_any);
        assert(wait_neg && wait_zero && wait_equal);
        assert(!wait_mismatch);
        assert(order.first == 20 && order.second == 21);
        assert(armed == Some(600));
        assert(idle.is_none());
    }
    // 当前可运行且没有其他候选时，兜底调度必须选回当前进程而不是哨兵。
    let current_pid = 7usize;
    let r = handle_timer_fallback_model(current_pid, true, None);
    proof {
        assert(r.1 == current_pid);
        assert(r.1 != PID_SENTINEL);
    }
    true
}

/// 定理：不可屏蔽位在设置掩码后始终为 0（有 `set` 时），以及 SIG_IGN 清除 pending 位。
fn verify_signal_masks() -> (ok: bool)
    ensures
        ok,
{
    let old = 0x1234_5678u64;
    let res = set_sigprocmask_model(old, 0, Some(0xffff_ffff_ffff_ffff));
    let ok_mask = match res {
        Ok((o, m)) => {
            proof {
                assert(m & 262400 == 0);
                assert(o == old);
            }
            m & 262400 == 0
        }
        Err(()) => false,
    };
    let bad = set_sigprocmask_model(old, 3, None);
    proof {
        match bad {
            Err(()) => {}
            Ok(_) => {
                assert(false);
            }
        }
    }
    let action = SigActionModel {
        handler: SIG_IGN,
        flags: 0,
        restorer: 0,
        mask: 0,
    };
    let old_action = SigActionModel {
        handler: SIG_DFL,
        flags: 0,
        restorer: 0,
        mask: 0,
    };
    let sig = set_sigaction_model(9, Some(action), old_action, 0xffff);
    proof {
        match sig {
            Err(()) => {}
            Ok(_) => {
                assert(action.handler == 0);
                assert(action.handler == 1);
                assert(false);
            }
        }
    }
    let sig2 = set_sigaction_model(2, Some(action), old_action, 0xffff);
    match sig2 {
        Ok((prev, pending)) => {
            proof {
                assert(prev == old_action);
                assert((pending & (1u64 << 1)) == 0);
            }
        }
        Err(()) => {}
    }
    ok_mask && true
}

/// 定理：`set_real_timer` 的 remaining 与 next 关系，以及 disarm/value=0 分支。
fn verify_timer_state() -> (ok: bool)
    ensures
        ok,
{
    let timer = RealTimer {
        next_us: 1000,
        interval_us: 100,
    };
    let armed = set_real_timer_model(timer, 300, Some((200, 500)));
    proof {
        assert(armed.0 == 100);
        assert(armed.1 == 700);
        assert(armed.2 == RealTimer { next_us: 800, interval_us: 200 });
    }
    let disarmed = set_real_timer_model(timer, 300, Some((200, 0)));
    proof {
        assert(disarmed.2.next_us == 0);
        assert(disarmed.2.interval_us == 200);
    }
    let unchanged = set_real_timer_model(timer, 300, None);
    proof {
        assert(unchanged.2 == timer);
    }
    let got = get_real_timer_model(timer, 300);
    proof {
        assert(got == (100, 700));
    }
    true
}

/// 定理：阻塞态被中断后变为 Runnable 并清理对应等待字段，非阻塞态不变。
fn verify_interrupt_blocked_states() -> (ok: bool)
    ensures
        ok,
{
    let base = WaitState {
        state: ProcState::Runnable,
        sleep_until_ms: 1,
        futex_deadline_ms: 2,
        has_pending_pipe: true,
        poll_active: true,
        poll_deadline_ms: 3,
        sigwait_set: 5,
        sigwait_info_set: true,
        sigwait_deadline_ms: 6,
        wait_pid: 4,
        sigsuspend_active: false,
    };
    let runnable = interrupt_blocked_proc_model(base);
    proof {
        assert(!runnable.0);
        assert(runnable.1 == base);
    }
    let mut sleeping = base;
    sleeping.state = ProcState::Sleeping;
    let woken = interrupt_blocked_proc_model(sleeping);
    proof {
        assert(woken.0);
        assert(woken.1.state == ProcState::Runnable);
        assert(woken.1.sleep_until_ms == 0);
    }
    let mut zombie = base;
    zombie.state = ProcState::Zombie;
    let z = interrupt_blocked_proc_model(zombie);
    proof {
        assert(!z.0);
    }
    let mut waiting_sig = base;
    waiting_sig.state = ProcState::WaitingSignal;
    let ws = interrupt_blocked_proc_model(waiting_sig);
    proof {
        assert(ws.0);
        assert(ws.1.state == ProcState::Runnable);
        assert(ws.1.sigwait_set == 0);
        assert(!ws.1.sigwait_info_set);
        assert(ws.1.sigwait_deadline_ms == 0);
    }
    true
}

/// 定理：`exit_wait_status` 与 `signal_wait_status` 的编码，以及 sigwait 匹配
/// 清除对应 pending 位/等待字段。
fn verify_wait_status_and_sigwait() -> (ok: bool)
    ensures
        ok,
{
    let w = exit_wait_status(0x1234);
    let w2 = exit_wait_status(42);
    let sigst = signal_wait_status(-1);
    let sigst2 = signal_wait_status(0x86);
    proof {
        assert((0x1234i32 & 0xff) == 0x34) by(bit_vector);
        assert((42i32 & 0xff) == 42) by(bit_vector);
        assert(((-1i32) & 0x7f) == 0x7f) by(bit_vector);
        assert((0x86i32 & 0x7f) == 6) by(bit_vector);
        assert(w == 0x34 * 256);
        assert(w2 == 42 * 256);
        assert((w & 0xff) == 0);
        assert(sigst == 0x7f);
        assert(sigst2 == 6);
    }
    let waiting = SigWaitState {
        state: ProcState::WaitingSignal,
        sig_pending: 0b1001,
        sigwait_set: 0b1011,
        sigwait_info_set: true,
        sigwait_deadline_ms: 500,
        write_siginfo_ok: true,
        sigsuspend_active: true,
    };
    proof {
        assert((0b1001u64 & 0b1011u64) != 0) by(bit_vector);
        assert(((0b1001u64 & 0b1011u64) & (1u64 << 0)) != 0) by(bit_vector);
        assert((0b1000u64 & 0b0011u64) == 0) by(bit_vector);
        assert((0b1001u64 & !(1u64 << 0)) == 0b1000) by(bit_vector);
    }
    let complete = complete_sigwait_model(waiting, 1);
    proof {
        assert(complete.0);
        assert(complete.1.state == ProcState::Runnable);
        assert(complete.1.sig_pending == 0b1000);
        assert(complete.1.sigwait_set == 0);
        assert(!complete.1.sigwait_info_set);
        assert(complete.1.sigwait_deadline_ms == 0);
        assert(!complete.1.sigsuspend_active);
    }
    let no_match = complete_sigwait_model(
        SigWaitState {
            state: ProcState::WaitingSignal,
            sig_pending: 0b1000,
            sigwait_set: 0b0011,
            sigwait_info_set: true,
            sigwait_deadline_ms: 500,
            write_siginfo_ok: true,
            sigsuspend_active: false,
        },
        1,
    );
    proof {
        assert(!no_match.0);
    }
    let p1 = finish_pre_decision(true, true, 3);
    let p2 = finish_pre_decision(false, true, 3);
    let p3 = finish_pre_decision(false, false, 0);
    let p4 = finish_pre_decision(false, false, 3);
    proof {
        assert(p1.suppress_next && p1.deliver_now && !p1.enqueue_current
            && !p1.need_schedule && p1.wake_grace == 3);
        assert(!p2.suppress_next && p2.enqueue_current && p2.need_schedule
            && !p2.deliver_now && p2.wake_grace == 3);
        assert(!p3.suppress_next && p3.deliver_now && !p3.enqueue_current
            && !p3.need_schedule && p3.wake_grace == 0);
        assert(p4.suppress_next && p4.deliver_now && !p4.enqueue_current
            && !p4.need_schedule && p4.wake_grace == 2);
    }
    let d1 = wake_delivery_decision(false, true, true, false);
    let d2 = wake_delivery_decision(false, false, true, false);
    let d3 = wake_delivery_decision(false, true, false, false);
    let d4 = wake_delivery_decision(true, true, true, true);
    let d5 = wake_delivery_decision(false, false, true, true);
    proof {
        assert(d1.enqueue_current && !d1.returned && d1.need_schedule);
        assert(d2.returned && !d2.enqueue_current && !d2.need_schedule);
        assert(!d3.returned && d3.enqueue_current && d3.need_schedule);
        assert(d4.returned && !d4.enqueue_current && !d4.need_schedule);
        assert(d5.enqueue_current && !d5.returned && d5.need_schedule);
    }
    let flags = SchedFlags {
        resched: false,
        suppress_resched: false,
    };
    let requested = request_resched_model(flags);
    let suppressed = suppress_resched_model(flags);
    proof {
        assert(requested.resched && !requested.suppress_resched);
        assert(suppressed.suppress_resched && !suppressed.resched);
    }
    let info = write_siginfo_decision(false, true, 2, 0x1234, 7);
    let info_zero = write_siginfo_decision(true, false, 2, 1, 8);
    let info_fault = write_siginfo_decision(false, false, 2, 1, 8);
    let sig_ok = complete_sigwait_result(2, true);
    let sig_fault = complete_sigwait_result(2, false);
    proof {
        assert(info.0);
        assert(info.1 == SigInfoLayout {
            signo: 2,
            code: 0x1234,
            pid: 7,
        });
        assert(info_zero.0);
        assert(!info_fault.0);
        assert(sig_ok == Ok(2));
        assert(sig_fault == Err(()));
    }
    let stack_limit = default_rlimit(RLIMIT_STACK);
    let nofile_limit = default_rlimit(RLIMIT_NOFILE);
    let other_limit = default_rlimit(0);
    proof {
        assert(stack_limit.cur == 8 * 1024 * 1024 && stack_limit.max == u64::MAX);
        assert(nofile_limit == Rlimit {
            cur: 1024,
            max: 1024,
        });
        assert(other_limit == Rlimit {
            cur: u64::MAX,
            max: u64::MAX,
        });
    }
    let old_limit = Rlimit {
        cur: 10,
        max: 20,
    };
    let set = Rlimit {
        cur: 5,
        max: 15,
    };
    let update = prlimit_current_model(7, 0, 42, true, old_limit, Some(set));
    let bad_res = prlimit_current_model(16, 0, 42, true, old_limit, None);
    let bad_pid = prlimit_current_model(7, 1, 42, true, old_limit, None);
    let bad_pair = prlimit_current_model(7, 0, 42, true, old_limit, Some(Rlimit {
        cur: 30,
        max: 20,
    }));
    proof {
        assert(update == Ok((old_limit, set)));
        assert(bad_res == Err(PrlimitError::Einval));
        assert(bad_pid == Err(PrlimitError::Esrch));
        assert(bad_pair == Err(PrlimitError::Einval));
    }
    let tid = 99usize;
    let owned: u32 = 0x8000_0063;
    let match_ok = robust_futex_matches(owned, tid);
    let match_waiters = robust_futex_matches(owned, tid + 1);
    let died = robust_futex_died_value(owned);
    let wakes = robust_futex_wakes(owned);
    let steps = robust_walk_steps(1000);
    proof {
        assert(tid as u32 == 99);
        assert((owned & FUTEX_TID_MASK) == 99) by(bit_vector)
            requires
                owned == 0x8000_0063u32;
        assert((owned & FUTEX_TID_MASK) == tid as u32);
        assert((owned & FUTEX_OWNER_DIED) == 0) by(bit_vector)
            requires
                owned == 0x8000_0063u32;
        assert((owned & FUTEX_WAITERS) != 0) by(bit_vector)
            requires
                owned == 0x8000_0063u32;
        assert(match_ok);
        assert(!match_waiters);
        assert((died & FUTEX_OWNER_DIED) != 0);
        assert((died & FUTEX_WAITERS) != 0);
        assert(wakes);
        assert(steps == 128);
    }
    true
}

fn main() {}

} // verus!
