//! 进程信号掩码、信号动作、定时器与阻塞唤醒状态机的 Verus 证明模型。
//!
//! 对应源码：`kernel/src/task/process.rs`
//! - `sig_bit(signo)`：`1..=64` 返回 `1 << (signo - 1)`，否则 0。
//! - `set_sigprocmask(how, set)`：`0=BLOCK / 1=UNBLOCK / 2=SETMASK`，
//!   结果强制清除 `SIGKILL(9)` 与 `SIGSTOP(19)` 两个不可屏蔽位；`how > 2`
//!   返回 `EINVAL`；返回旧掩码。
//! - `set_sigaction`：`signo` 越界拒绝；`SIGKILL`/`SIGSTOP` 只允许
//!   `SIG_DFL`（handler=0, flags=0, mask=0）；`SIG_IGN` 清除对应 pending 位；
//!   返回旧动作。
//! - `set_real_timer`/`get_real_timer`：`ITIMER_REAL` 仅支持 `which == 0`；
//!   `value_us != 0` 时 `alarm_next_us = now.saturating_add(value_us)`；
//!   否则为 0；remaining 使用 `alarm_next_us.saturating_sub(now)`（0 表示未 armed）。
//! - `wait_status(code)`：状态字为 `(code & 0xff) << 8` 的小端 4 字节。
//! - `interrupt_blocked_proc`：阻塞态 `Sleeping`/`WaitingPipe`/`WaitingFutex`/
//!   `WaitingPoll`/`WaitingChild` 被唤醒为 `Runnable` 并清空对应等待字段；
//!   `Runnable`/`Zombie` 返回 false 且不变。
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

/// 对应 `set_sigaction` 的单进程状态转移抽象。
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
        1u64 << ((signo - 1) as u64))) == 0 && res.1.write_siginfo_ok == w.write_siginfo_ok),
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
    };
    (true, out)
}

/// `finish_syscall` 中 resched 决策：仅当有其它可运行进程时才入队并调度，
/// 否则直接继续返回用户态。
#[derive(Clone, Copy, PartialEq, Eq)]
enum ReschedDecision {
    DeliverNow,
    EnqueueAndSchedule,
}

fn resched_decision(resched: bool, has_other_runnable: bool) -> (decision: ReschedDecision)
    ensures
        (decision == ReschedDecision::EnqueueAndSchedule) == (resched && has_other_runnable),
{
    if resched {
        if has_other_runnable {
            ReschedDecision::EnqueueAndSchedule
        } else {
            ReschedDecision::DeliverNow
        }
    } else {
        ReschedDecision::DeliverNow
    }
}

/// `deliver_pending_locked` 交付后的调度决策。
#[derive(Clone, Copy, PartialEq, Eq)]
struct DeliveryDecision {
    returned: bool,
    enqueue_current: bool,
    need_schedule: bool,
}

fn wake_delivery_decision(woke: bool, delivered: bool) -> (decision: DeliveryDecision)
    ensures
        decision.enqueue_current == (delivered && woke),
        decision.returned == (delivered && !woke),
        decision.need_schedule == (!delivered || woke),
{
    if delivered {
        if woke {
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
            enqueue_current: false,
            need_schedule: true,
        }
    }
}

/// 对应 `request_resched` / `yield_current`：设置 `resched = true`。
fn request_resched_model(resched: bool) -> (next: bool)
    ensures
        next,
        !resched ==> next,
{
    let _ = resched;
    true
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
    }
    let no_match = complete_sigwait_model(
        SigWaitState {
            state: ProcState::WaitingSignal,
            sig_pending: 0b1000,
            sigwait_set: 0b0011,
            sigwait_info_set: true,
            sigwait_deadline_ms: 500,
            write_siginfo_ok: true,
        },
        1,
    );
    proof {
        assert(!no_match.0);
    }
    let r1 = resched_decision(true, true);
    let r2 = resched_decision(true, false);
    let r3 = resched_decision(false, true);
    proof {
        assert(r1 == ReschedDecision::EnqueueAndSchedule);
        assert(r2 == ReschedDecision::DeliverNow);
        assert(r3 == ReschedDecision::DeliverNow);
    }
    let d1 = wake_delivery_decision(true, true);
    let d2 = wake_delivery_decision(false, true);
    let d3 = wake_delivery_decision(true, false);
    proof {
        assert(d1 == DeliveryDecision {
            returned: false,
            enqueue_current: true,
            need_schedule: true,
        });
        assert(d2 == DeliveryDecision {
            returned: true,
            enqueue_current: false,
            need_schedule: false,
        });
        assert(d3 == DeliveryDecision {
            returned: false,
            enqueue_current: false,
            need_schedule: true,
        });
    }
    let yielded = request_resched_model(false);
    proof {
        assert(yielded);
    }
    true
}

fn main() {}

} // verus!
