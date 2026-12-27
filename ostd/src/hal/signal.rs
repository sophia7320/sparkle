//! Architecture-neutral metadata stored in user signal frames.

/// Signal information written into the `siginfo_t` header of a user `rt_sigframe`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SignalInfo {
    /// Signal number (`si_signo`).
    pub signo: i32,
    /// Error number (`si_errno`).
    pub errno: i32,
    /// Signal code (`si_code`).
    pub code: i32,
    /// Sending process id (`si_pid`).
    pub pid: u32,
}

/// Alternate signal stack state stored in a user `rt_sigframe`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SignalAltStack {
    /// Alternate stack pointer (`ss_sp`).
    pub sp: usize,
    /// Alternate stack flags (`ss_flags`).
    pub flags: i32,
    /// Alternate stack size (`ss_size`).
    pub size: usize,
}

/// Signal-frame state restored alongside the user register context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignalFrameState {
    /// Saved signal mask (`uc_sigmask`).
    pub mask: u64,
    /// Saved alternate signal stack (`uc_stack`).
    pub altstack: SignalAltStack,
}
