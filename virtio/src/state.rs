use vstd::prelude::*;

verus! {

/// Lifecycle state of the single-request block driver queue.
#[derive(Clone, Copy, PartialEq, Eq, Structural)]
pub(crate) enum BlkState {
    Idle,
    InFlight,
    Poisoned,
}

/// Completion outcome of a request that was in flight.
#[derive(Clone, Copy, PartialEq, Eq, Structural)]
pub(crate) enum Outcome {
    /// Used ring valid and status == 0.
    Completed,
    /// Used ring valid and status != 0 (normal completion with device error).
    Io,
    /// Used ring index jump or used entry id mismatch.
    ProtocolViolation,
    /// Polling timed out; device may still own the buffers.
    Timeout,
}

/// Classification of the used-ring state for a single in-flight request.
#[derive(Clone, Copy, PartialEq, Eq, Structural)]
pub(crate) enum UsedOutcome {
    Valid,
    Jump,
    BadId,
}

/// Starts a request; only Idle can transition to InFlight.
pub(crate) fn begin(state: BlkState) -> (r: Option<BlkState>)
    ensures
        state == BlkState::Idle ==> r == Some(BlkState::InFlight),
        state != BlkState::Idle ==> r == None,
{
    if state == BlkState::Idle {
        Some(BlkState::InFlight)
    } else {
        None
    }
}

/// Applies a request outcome; protocol violations and timeouts poison the queue.
pub(crate) fn finish(state: BlkState, outcome: Outcome) -> (next: BlkState)
    ensures
        state != BlkState::InFlight ==> next == BlkState::Poisoned,
        state == BlkState::InFlight
            && (outcome == Outcome::Completed || outcome == Outcome::Io)
            ==> next == BlkState::Idle,
        state == BlkState::InFlight
            && (outcome == Outcome::ProtocolViolation || outcome == Outcome::Timeout)
            ==> next == BlkState::Poisoned,
{
    if state != BlkState::InFlight {
        BlkState::Poisoned
    } else if outcome == Outcome::Completed || outcome == Outcome::Io {
        BlkState::Idle
    } else {
        BlkState::Poisoned
    }
}

/// Classifies the used-ring state for a single in-flight request.
pub(crate) fn classify_used(used_idx: u16, last_used_idx: u16, entry_id: u32) -> (r: UsedOutcome)
    ensures
        match r {
            UsedOutcome::Valid => used_idx == last_used_idx.wrapping_add(1) && entry_id == 0,
            UsedOutcome::BadId => used_idx == last_used_idx.wrapping_add(1) && entry_id != 0,
            UsedOutcome::Jump => used_idx != last_used_idx.wrapping_add(1),
        },
{
    if used_idx != last_used_idx.wrapping_add(1) {
        UsedOutcome::Jump
    } else if entry_id != 0 {
        UsedOutcome::BadId
    } else {
        UsedOutcome::Valid
    }
}

/// Whether the queue is ready to accept a new request.
pub(crate) fn is_idle(state: BlkState) -> (r: bool)
    ensures
        state == BlkState::Idle ==> r,
        state != BlkState::Idle ==> !r,
{
    state == BlkState::Idle
}

} // verus!
