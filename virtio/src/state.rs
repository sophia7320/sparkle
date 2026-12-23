/// Lifecycle state of the single-request block driver queue.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlkState {
    Idle,
    InFlight,
    Poisoned,
}

/// Completion outcome of a request that was in flight.
#[derive(Clone, Copy, PartialEq, Eq)]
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
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum UsedOutcome {
    Valid,
    Jump,
    BadId,
}

/// Starts a request; only Idle can transition to InFlight.
pub(crate) fn begin(state: BlkState) -> Option<BlkState> {
    if state == BlkState::Idle {
        Some(BlkState::InFlight)
    } else {
        None
    }
}

/// Applies a request outcome; protocol violations and timeouts poison the queue.
pub(crate) fn finish(state: BlkState, outcome: Outcome) -> BlkState {
    if state != BlkState::InFlight {
        BlkState::Poisoned
    } else if outcome == Outcome::Completed || outcome == Outcome::Io {
        BlkState::Idle
    } else {
        BlkState::Poisoned
    }
}

/// Classifies the used-ring state for a single in-flight request.
pub(crate) fn classify_used(used_idx: u16, last_used_idx: u16, entry_id: u32) -> UsedOutcome {
    if used_idx != last_used_idx.wrapping_add(1) {
        UsedOutcome::Jump
    } else if entry_id != 0 {
        UsedOutcome::BadId
    } else {
        UsedOutcome::Valid
    }
}

/// Whether the queue is ready to accept a new request.
pub(crate) fn is_idle(state: BlkState) -> bool {
    state == BlkState::Idle
}
