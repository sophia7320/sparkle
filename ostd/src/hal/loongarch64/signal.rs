//! LoongArch64 Linux-compatible `rt_sigframe` layout and user trampoline.
//!
//! The frame is a 128-byte `siginfo_t` followed by a 448-byte `ucontext`
//! (`uc_mcontext.sc_regs[32]`, `sc_pc`, `sc_flags`). A handler receives the
//! signal number in `a0`, the frame base in `a1`, the `ucontext` in `a2`, and
//! `SIGRETURN_TRAMPOLINE_VA` in `ra`. The frame ends at `sc_extcontext`; no
//! extended FPU/LSX/LASX context or end marker is emitted, and sigreturn
//! rejects frames that carry unsupported extension state.

use crate::hal::signal::{SignalAltStack, SignalFrameState, SignalInfo};
use crate::mm::UserAddr;

use super::trap::TrapFrame;

/// Size in bytes of the fixed-size Linux `rt_sigframe` placed on the user stack.
pub const RT_SIGFRAME_SIZE: usize = 576;
/// Byte offset from the signal-frame base to the `ucontext` passed to a handler.
pub const RT_SIGFRAME_UC_OFFSET: usize = 128;
/// Fixed user virtual address of the `rt_sigreturn` trampoline page.
pub const SIGRETURN_TRAMPOLINE_VA: UserAddr = UserAddr::from_usize(0x0000_003f_ffff_f000);
/// Machine code of the `rt_sigreturn` trampoline (`ori a7, zero, 139; syscall 0`).
pub const SIGRETURN_TRAMPOLINE_BYTES: &[u8] = &[0x0b, 0x2c, 0x82, 0x03, 0x00, 0x00, 0x2b, 0x00];

const INFO_OFFSET: usize = 0;
const UC_OFFSET: usize = RT_SIGFRAME_UC_OFFSET;
const UC_STACK_OFFSET: usize = UC_OFFSET + 16;
const UC_SIGMASK_OFFSET: usize = UC_OFFSET + 40;
const UC_MCONTEXT_OFFSET: usize = UC_OFFSET + 176;
const MCONTEXT_REGS_OFFSET: usize = UC_MCONTEXT_OFFSET + 8;
const MCONTEXT_FLAGS_OFFSET: usize = UC_MCONTEXT_OFFSET + 264;
// `sc_flags` records address errors (bits 30 and 31) and FP usage (bit 0).
// FP/LSX/LASX extension context is unsupported, so only address-error flags
// are accepted on sigreturn.
const SC_ADDRERR_RD: u32 = 1 << 30;
const SC_ADDRERR_WR: u32 = 1 << 31;
const SC_SUPPORTED_FLAGS: u32 = SC_ADDRERR_RD | SC_ADDRERR_WR;

const _: () = assert!(RT_SIGFRAME_SIZE % 16 == 0);
const _: () = assert!(UC_MCONTEXT_OFFSET + 272 == RT_SIGFRAME_SIZE);
const _: () = assert!(MCONTEXT_REGS_OFFSET + 32 * 8 <= MCONTEXT_FLAGS_OFFSET);
const _: () = assert!(MCONTEXT_FLAGS_OFFSET + 4 <= RT_SIGFRAME_SIZE);

fn write_u32(out: &mut [u8; RT_SIGFRAME_SIZE], offset: usize, value: u32) {
    out[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn write_u64(out: &mut [u8; RT_SIGFRAME_SIZE], offset: usize, value: u64) {
    out[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    Some(u32::from_le_bytes(bytes.get(offset..end)?.try_into().ok()?))
}

fn read_u64(bytes: &[u8], offset: usize) -> Option<u64> {
    let end = offset.checked_add(8)?;
    Some(u64::from_le_bytes(bytes.get(offset..end)?.try_into().ok()?))
}

/// Encodes `frame` into a Linux-compatible loongarch64 `rt_sigframe`.
pub fn encode_rt_sigframe(
    frame: &TrapFrame,
    info: SignalInfo,
    mask: u64,
    altstack: SignalAltStack,
) -> Option<[u8; RT_SIGFRAME_SIZE]> {
    let mut out = [0u8; RT_SIGFRAME_SIZE];
    write_u32(&mut out, INFO_OFFSET, info.signo as u32);
    write_u32(&mut out, INFO_OFFSET + 4, info.errno as u32);
    write_u32(&mut out, INFO_OFFSET + 8, info.code as u32);
    write_u32(&mut out, INFO_OFFSET + 16, info.pid);
    write_u64(&mut out, UC_STACK_OFFSET, altstack.sp as u64);
    write_u32(&mut out, UC_STACK_OFFSET + 8, altstack.flags as u32);
    write_u64(&mut out, UC_STACK_OFFSET + 16, altstack.size as u64);
    write_u64(&mut out, UC_SIGMASK_OFFSET, mask);
    write_u64(&mut out, UC_MCONTEXT_OFFSET, frame.sepc().as_usize() as u64);
    for index in 1..32 {
        let value = frame.reg(index)? as u64;
        write_u64(&mut out, MCONTEXT_REGS_OFFSET + index * 8, value);
    }
    Some(out)
}

/// Restores the user register context from `bytes` into `frame`.
///
/// Only general-purpose registers and the user PC are replaced; supervisory
/// trap-return state is preserved. Returns the saved mask and alternate stack,
/// or `None` when the frame carries unsupported extension state.
pub fn decode_rt_sigframe(
    bytes: &[u8; RT_SIGFRAME_SIZE],
    frame: &mut TrapFrame,
) -> Option<SignalFrameState> {
    if read_u32(bytes, MCONTEXT_FLAGS_OFFSET)? & !SC_SUPPORTED_FLAGS != 0 {
        return None;
    }
    let mask = read_u64(bytes, UC_SIGMASK_OFFSET)?;
    let altstack = SignalAltStack {
        sp: read_u64(bytes, UC_STACK_OFFSET)? as usize,
        flags: read_u32(bytes, UC_STACK_OFFSET + 8)? as i32,
        size: read_u64(bytes, UC_STACK_OFFSET + 16)? as usize,
    };
    let pc = read_u64(bytes, UC_MCONTEXT_OFFSET)? as usize;
    let mut regs = [0usize; 32];
    for index in 1..32 {
        regs[index] = read_u64(bytes, MCONTEXT_REGS_OFFSET + index * 8)? as usize;
    }
    frame.set_sepc(UserAddr::from_usize(pc));
    for index in 1..32 {
        if !frame.set_reg(index, regs[index]) {
            return None;
        }
    }
    Some(SignalFrameState { mask, altstack })
}
