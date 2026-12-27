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

/// 对应 `wait_status(code)`：返回 `((code & 0xff) << 8).to_le_bytes()`。
fn wait_status(code: i32) -> (bytes: [u8; 4])
    ensures
        bytes[0] == 0,
        bytes[1] as int == (code & 0xff) as int,
        bytes[2] == 0,
        bytes[3] == 0,
{
    let masked = code & 0xff;
    proof {
        assert(0 <= masked <= 255) by(bit_vector)
            requires
                masked == code & 0xff;
    }
    let low = masked as u8;
    [0u8, low, 0, 0]
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProcState {
    Runnable,
    WaitingChild,
    WaitingPipe,
    Sleeping,
    WaitingFutex,
    WaitingPoll,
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
    true
}

/// 定理：wait_status 小端字节映射。
fn verify_wait_status() -> (ok: bool)
    ensures
        ok,
{
    let w = wait_status(0x1234);
    let w2 = wait_status(42);
    proof {
        assert((0x1234i32 & 0xff) == 0x34) by(bit_vector);
        assert((42i32 & 0xff) == 42) by(bit_vector);
        assert(w[0] == 0);
        assert(w[1] == 0x34);
        assert(w[2] == 0);
        assert(w[3] == 0);
        assert(w2[1] == 42);
        assert(w2[0] == 0 && w2[2] == 0 && w2[3] == 0);
    }
    true
}

fn main() {}

} // verus!
