//! 自旋 RwLock/Mutex 状态机的 Verus 证明模型。
//!
//! 对应源码：`ostd/src/sync.rs`
//! - `WRITER = 1 << (usize::BITS - 1)`，`READER_MASK = WRITER - 1`。
//!   目标为 64 位，因此 `WRITER = 0x8000_0000_0000_0000`，
//!   `READER_MASK = 0x7fff_ffff_ffff_ffff`。
//! - `try_read` 要求写者位为 0 且读者位不全为 1，成功后读者数 +1；
//! - `try_write` 要求状态为 0，成功后写入 `WRITER`；
//! - `RwLockReadGuard::drop` 对读者数 -1；`RwLockWriteGuard::drop` 清零；
//! - `Mutex::try_lock` 用布尔 `compare_exchange(false, true)`，drop 清零。
//!
//! 模型只验证原子状态转移的线性化语义，不建模 CAS 重试循环、公平性、
//! 内存序以及 UnsafeCell 的实际数据访问。

use vstd::prelude::*;

verus! {

const WRITER: u64 = 9223372036854775808;
const READER_MASK: u64 = 9223372036854775807;

/// 合法状态：读者计数 `0..=READER_MASK`（写者位为 0），或独占写者 `WRITER`。
spec fn valid_state(state: u64) -> bool {
    state <= 9223372036854775807 || state == 9223372036854775808
}

/// 对应 `RwLock::try_read` 的一次成功/失败转移。
fn try_read(state: u64) -> (res: Option<u64>)
    requires
        valid_state(state),
    ensures
        match res {
            Some(next) => {
                state < 9223372036854775807 && next as int == state as int + 1 && next
                    <= 9223372036854775807 && valid_state(next)
            },
            None => state == 9223372036854775807 || state == 9223372036854775808,
        },
{
    if (state & 9223372036854775808) != 0 {
        proof {
            assert(state >= 9223372036854775808) by(bit_vector)
                requires
                    (state & 9223372036854775808) != 0;
            assert(state == 9223372036854775808);
        }
        return None;
    }
    if (state & 9223372036854775807) == 9223372036854775807 {
        proof {
            assert(state >= 9223372036854775807) by(bit_vector)
                requires
                    (state & 9223372036854775807) == 9223372036854775807;
            assert(state <= 9223372036854775807) by(bit_vector)
                requires
                    (state & 9223372036854775808) == 0;
            assert(state == 9223372036854775807);
        }
        return None;
    }
    proof {
        assert(state < 9223372036854775807) by(bit_vector)
            requires
                (state & 9223372036854775808) == 0,
                (state & 9223372036854775807) != 9223372036854775807;
        assert(state <= 9223372036854775806);
    }
    let next = state + 1;
    proof {
        assert(next < 9223372036854775808);
        assert(next <= 9223372036854775807) by(nonlinear_arith)
            requires
                state <= 9223372036854775806,
                next == state + 1;
        assert((next & 9223372036854775808) == 0) by(bit_vector)
            requires
                next <= 9223372036854775807;
        assert(valid_state(next));
    }
    Some(next)
}

/// 对应 `RwLock::try_write` 的一次成功/失败转移。
fn try_write(state: u64) -> (res: Option<u64>)
    requires
        valid_state(state),
    ensures
        match res {
            Some(next) => state == 0 && next == 9223372036854775808 && valid_state(next),
            None => state != 0,
        },
{
    if state != 0 {
        return None;
    }
    Some(WRITER)
}

/// 对应 `RwLockReadGuard::drop`：`fetch_sub(1)`。
fn drop_read(state: u64) -> (next: u64)
    requires
        valid_state(state),
        state >= 1,
        state <= 9223372036854775807,
    ensures
        next as int == state as int - 1,
        valid_state(next),
        next <= 9223372036854775806,
{
    let next = state - 1;
    proof {
        assert(next <= 9223372036854775806);
        assert((next & 9223372036854775808) == 0) by(bit_vector)
            requires
                next <= 9223372036854775806;
        assert(valid_state(next));
    }
    next
}

/// 对应 `RwLockWriteGuard::drop`：`store(0)`。
fn drop_write(state: u64) -> (next: u64)
    requires
        state == 9223372036854775808,
    ensures
        next == 0,
        valid_state(next),
{
    0
}

/// 初始状态 `state = 0`。
fn initial_state() -> (state: u64)
    ensures
        state == 0,
        valid_state(state),
{
    0
}

/// 定理：读者获取在到达 `READER_MASK` 前可继续、写者与读者互斥；
/// 所有转移保持合法状态。
fn verify_reader_writer_exclusion() -> (ok: bool)
    ensures
        ok,
{
    let s0 = initial_state();
    let s1 = try_read(s0);
    proof {
        assert(s1 == Some(1));
    }
    let r = match s1 {
        Some(value) => value,
        None => 0,
    };
    let blocked_write = try_write(r);
    proof {
        assert(blocked_write == None);
    }
    let s2 = try_read(r);
    proof {
        assert(s2 == Some(2));
    }
    let r2 = match s2 {
        Some(value) => value,
        None => 0,
    };
    let popped = drop_read(r2);
    proof {
        assert(popped == r);
    }
    let w = try_write(s0);
    proof {
        assert(w == Some(9223372036854775808));
    }
    let blocked_read = try_read(9223372036854775808);
    proof {
        assert(blocked_read == None);
    }
    let released = drop_write(9223372036854775808);
    proof {
        assert(released == 0);
    }
    let full_readers = try_read(9223372036854775807);
    proof {
        assert(full_readers == None);
    }
    true
}

/// 定理：从同一读者状态获取只会 +1，不越过 `READER_MASK`。
fn verify_reader_count_bound(state: u64) -> (res: Option<u64>)
    requires
        valid_state(state),
        state < 9223372036854775807,
    ensures
        match res {
            Some(next) => next as int == state as int + 1 && next <= 9223372036854775807,
            None => false,
        },
{
    try_read(state)
}

/// Mutex 状态机：`try_lock` 仅在未锁时成功，`unlock` 释放。
fn mutex_try_lock(locked: bool) -> (res: Option<bool>)
    ensures
        match res {
            Some(next) => !locked && next,
            None => locked,
        },
{
    if locked {
        None
    } else {
        Some(true)
    }
}

fn mutex_unlock() -> (locked: bool)
    ensures
        !locked,
{
    false
}

fn verify_mutex_exclusion() -> (ok: bool)
    ensures
        ok,
{
    let lock1 = mutex_try_lock(false);
    let lock2 = mutex_try_lock(true);
    proof {
        assert(lock1 == Some(true));
        assert(lock2 == None);
    }
    let unlocked = mutex_unlock();
    let lock3 = mutex_try_lock(unlocked);
    proof {
        assert(lock3 == Some(true));
    }
    true
}

fn main() {}

} // verus!
