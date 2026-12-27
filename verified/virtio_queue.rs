//! virtio 队列索引/偏移与状态机的 Verus 证明模型。
//!
//! 对应源码：`virtio/src/queue.rs` 与 `virtio/src/state.rs`
//! - `ring_slot` / `desc_offset` / `avail_ring_offset` / `used_entry_offset`
//!   直接对应 `virtio/src/queue.rs` 中同名函数。
//! - `begin` / `finish` / `classify_used` 对应 `virtio/src/state.rs` 中同名函数。
//! - 队列超时后进入 `Poisoned` 且不再接受新请求，对应项目约束
//!   "queue timeout is terminal"。
//!
//! 证明目标：
//! 1. `ring_slot` 结果始终 `< QUEUE_SIZE (16)`；
//! 2. 描述符/avail/used 环偏移不越出各自区域与队列缓冲；
//! 3. `begin` 仅允许 `Idle -> InFlight`；`finish` 在 `Timeout`、
//!    `ProtocolViolation` 或非 `InFlight` 状态下都会进入/保持 `Poisoned`；
//! 4. `classify_used` 的 `Valid`/`Jump`/`BadId` 判定与源码分支严格一致。

use vstd::prelude::*;

verus! {

const QUEUE_SIZE: u64 = 16;
const DESC_OFFSET: u64 = 0;
const AVAIL_OFFSET: u64 = 256;
const USED_OFFSET: u64 = 4096;
const DESC_SIZE: u64 = 16;
const AVAIL_RING_OFFSET: u64 = 4;
const USED_RING_OFFSET: u64 = 4;
const QUEUE_BUFFER_SIZE: u64 = 8192;

#[derive(PartialEq, Eq)]
enum BlkState {
    Idle,
    InFlight,
    Poisoned,
}

#[derive(PartialEq, Eq)]
enum Outcome {
    Completed,
    ProtocolViolation,
    Timeout,
}

#[derive(PartialEq, Eq)]
enum UsedOutcome {
    Valid,
    Jump,
    BadId,
}

/// 对应 `queue::ring_slot`：`(idx as usize) % QUEUE_SIZE`。
fn ring_slot(idx: u16) -> (slot: u64)
    ensures
        slot < 16,
        slot == (idx as u64) % 16,
{
    let slot = (idx as u64) % 16;
    proof {
        assert(slot < 16) by(nonlinear_arith)
            requires
                slot == (idx as u64) % 16,
                idx as u64 >= 0;
    }
    slot
}

/// 对应 `queue::desc_offset`：描述符表内字节偏移。
fn desc_offset(index: u64) -> (off: u64)
    requires
        index < 16,
    ensures
        off == 0 + index * 16,
        off + 16 <= 256,
{
    proof {
        assert(index <= u64::MAX / 16);
    }
    let off = DESC_OFFSET + index * DESC_SIZE;
    proof {
        assert(off == index * 16);
        assert(off + 16 <= 256) by(nonlinear_arith)
            requires
                index < 16,
                off == index * 16;
    }
    off
}

/// 对应 `queue::avail_ring_offset`：avail.ring 槽位字节偏移。
fn avail_ring_offset(slot: u64) -> (off: u64)
    requires
        slot < 16,
    ensures
        off == 256 + 4 + slot * 2,
        off + 2 <= 4096,
{
    proof {
        assert(slot <= u64::MAX / 2);
    }
    let off = AVAIL_OFFSET + AVAIL_RING_OFFSET + slot * 2;
    proof {
        assert(off + 2 <= 4096) by(nonlinear_arith)
            requires
                slot < 16,
                off == 256 + 4 + slot * 2;
    }
    off
}

/// 对应 `queue::used_entry_offset`：used.ring 槽位字节偏移。
fn used_entry_offset(slot: u64) -> (off: u64)
    requires
        slot < 16,
    ensures
        off == 4096 + 4 + slot * 8,
        off + 8 <= 8192,
{
    proof {
        assert(slot <= u64::MAX / 8);
    }
    let off = USED_OFFSET + USED_RING_OFFSET + slot * 8;
    proof {
        assert(off + 8 <= 8192) by(nonlinear_arith)
            requires
                slot < 16,
                off == 4096 + 4 + slot * 8;
    }
    off
}

/// 定理：`submit` 发布 avail ring 槽位时槽位与偏移都在界内。
fn verify_submit_slot_offset(avail_idx: u16) -> (ok: bool)
    ensures
        ok,
{
    let slot = ring_slot(avail_idx);
    let off = avail_ring_offset(slot);
    proof {
        assert(slot < 16);
        assert(off + 2 <= 4096);
    }
    true
}

/// 对应 `state::begin`：只有 `Idle` 可以开始一次请求。
fn begin(state: BlkState) -> (res: Option<BlkState>)
    ensures
        match res {
            Some(next) => state == BlkState::Idle && next == BlkState::InFlight,
            None => state != BlkState::Idle,
        },
{
    match state {
        BlkState::Idle => Some(BlkState::InFlight),
        _ => None,
    }
}

/// 对应 `state::finish`：正常完成回到 `Idle`，其余情况一律 `Poisoned`。
fn finish(state: BlkState, outcome: Outcome) -> (res: BlkState)
    ensures
        (state == BlkState::InFlight && outcome == Outcome::Completed) ==> res
            == BlkState::Idle,
        (state != BlkState::InFlight || outcome != Outcome::Completed) ==> res
            == BlkState::Poisoned,
        outcome == Outcome::Timeout ==> res == BlkState::Poisoned,
        outcome == Outcome::ProtocolViolation ==> res == BlkState::Poisoned,
        state == BlkState::Poisoned ==> res == BlkState::Poisoned,
        state == BlkState::Idle ==> res == BlkState::Poisoned,
{
    match (state, outcome) {
        (BlkState::InFlight, Outcome::Completed) => BlkState::Idle,
        _ => BlkState::Poisoned,
    }
}

/// 对应 `state::classify_used`。
fn classify_used(used_idx: u16, last_used_idx: u16, entry_id: u32) -> (res: UsedOutcome)
    ensures
        (res == UsedOutcome::Valid) ==> (used_idx == last_used_idx.wrapping_add(1)
            && entry_id == 0),
        (res == UsedOutcome::Jump) ==> (used_idx != last_used_idx.wrapping_add(1)),
        (res == UsedOutcome::BadId) ==> (used_idx == last_used_idx.wrapping_add(1)
            && entry_id != 0),
        (used_idx != last_used_idx.wrapping_add(1)) ==> (res == UsedOutcome::Jump),
        (used_idx == last_used_idx.wrapping_add(1) && entry_id != 0) ==> (res
            == UsedOutcome::BadId),
        (used_idx == last_used_idx.wrapping_add(1) && entry_id == 0) ==> (res
            == UsedOutcome::Valid),
{
    if used_idx != last_used_idx.wrapping_add(1) {
        UsedOutcome::Jump
    } else if entry_id != 0 {
        UsedOutcome::BadId
    } else {
        UsedOutcome::Valid
    }
}

/// 定理：队列进入 `Poisoned` 后 `begin` 拒绝新请求，`finish` 保持 `Poisoned`；
/// 超时与协议违规也一定进入 `Poisoned`。
fn verify_poison_is_terminal() -> (ok: bool)
    ensures
        ok,
{
    let blocked = begin(BlkState::Poisoned);
    let after_completed = finish(BlkState::Poisoned, Outcome::Completed);
    let after_violation = finish(BlkState::Poisoned, Outcome::ProtocolViolation);
    let after_timeout = finish(BlkState::Poisoned, Outcome::Timeout);
    let flight_timeout = finish(BlkState::InFlight, Outcome::Timeout);
    let flight_violation = finish(BlkState::InFlight, Outcome::ProtocolViolation);
    let flight_completed = finish(BlkState::InFlight, Outcome::Completed);
    let idle_begin = begin(BlkState::Idle);
    let flight_begin = begin(BlkState::InFlight);
    proof {
        assert(blocked == None);
        assert(flight_begin == None);
        assert(after_completed == BlkState::Poisoned);
        assert(after_violation == BlkState::Poisoned);
        assert(after_timeout == BlkState::Poisoned);
        assert(flight_timeout == BlkState::Poisoned);
        assert(flight_violation == BlkState::Poisoned);
        assert(flight_completed == BlkState::Idle);
        assert(idle_begin == Some(BlkState::InFlight));
        assert(blocked == None && flight_begin == None && after_completed == BlkState::Poisoned
            && after_violation == BlkState::Poisoned && after_timeout == BlkState::Poisoned
            && flight_timeout == BlkState::Poisoned && flight_violation == BlkState::Poisoned
            && flight_completed == BlkState::Idle && idle_begin == Some(BlkState::InFlight));
    }
    true
}

/// 定理：`classify_used` 对任意输入输出唯一且受约束的分类。
fn verify_classify_used(used_idx: u16, last_used_idx: u16, entry_id: u32) -> (ok: bool)
    ensures
        ok,
{
    let res = classify_used(used_idx, last_used_idx, entry_id);
    let expected = last_used_idx.wrapping_add(1);
    proof {
        if used_idx != expected {
            assert(res == UsedOutcome::Jump);
        } else if entry_id != 0 {
            assert(res == UsedOutcome::BadId);
        } else {
            assert(res == UsedOutcome::Valid);
        }
    }
    true
}

fn main() {}

} // verus!
