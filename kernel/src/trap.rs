use ostd::mm::TrapFrame;
use sparkle_console::println;

/// Rust trap policy invoked by the riscv64 trap entry in `ostd`.
#[unsafe(no_mangle)]
pub extern "C" fn __sparkle_trap_rust(frame: &mut TrapFrame) {
    if frame.is_syscall() {
        let args = frame.syscall_args();
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        frame.advance_sepc(4);
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        crate::task::process::prepare_syscall(frame);
        let result = crate::syscall::sparkle_syscall_dispatch(
            frame.syscall_number(),
            args[0],
            args[1],
            args[2],
            args[3],
            args[4],
            args[5],
        );
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            crate::task::process::finish_syscall(frame, result);
            return;
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            frame.set_syscall_return(result);
            frame.advance_sepc(4);
            return;
        }
    }

    println!(
        "user trap: cause={} sepc={:#x} stval={:#x}",
        frame.cause(),
        frame.sepc(),
        frame.stval()
    );
    ostd::hal::exit(1)
}
