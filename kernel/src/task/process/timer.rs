//! `ITIMER_REAL` interval timer state.

use crate::syscall::Errno;

use super::{TASK_MANAGER, find_proc_mut, with_current_process};

/// Arms or disarms `ITIMER_REAL` and returns the previous `(interval_us, remaining_us)`.
pub fn set_real_timer(which: i32, new: Option<(u64, u64)>) -> Result<(u64, u64), Errno> {
    if which != 0 {
        return Err(Errno::EINVAL);
    }
    let mut guard = TASK_MANAGER.lock();
    let state = guard.as_mut().ok_or(Errno::EINVAL)?;
    let current = state.current;
    let proc = find_proc_mut(state, current).ok_or(Errno::EINVAL)?;
    let now = ostd::hal::current_time_us();
    let old_interval = proc.alarm_interval_us;
    let old_remaining = if proc.alarm_next_us != 0 {
        proc.alarm_next_us.saturating_sub(now)
    } else {
        0
    };
    if let Some((interval_us, value_us)) = new {
        proc.alarm_interval_us = interval_us;
        proc.alarm_next_us = if value_us != 0 {
            now.saturating_add(value_us)
        } else {
            0
        };
    }
    Ok((old_interval, old_remaining))
}

/// Returns the current `ITIMER_REAL` state as `(interval_us, remaining_us)`.
pub fn get_real_timer(which: i32) -> Result<(u64, u64), Errno> {
    if which != 0 {
        return Err(Errno::EINVAL);
    }
    with_current_process(|proc| {
        let now = ostd::hal::current_time_us();
        let remaining = if proc.alarm_next_us != 0 {
            proc.alarm_next_us.saturating_sub(now)
        } else {
            0
        };
        (proc.alarm_interval_us, remaining)
    })
    .ok_or(Errno::EINVAL)
}
