use ostd::hal::TrapFrame;
use sparkle_console::println;

/// Rust trap policy invoked by the architecture trap entry in `ostd`.
#[unsafe(no_mangle)]
pub extern "C" fn __sparkle_trap_rust(frame: &mut TrapFrame) {
    if frame.is_syscall() {
        let args = frame.syscall_args();
        frame.advance_sepc(4);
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
        crate::task::process::finish_syscall(frame, result);
        return;
    }

    println!(
        "user trap: cause={} sepc={:#x} stval={:#x}",
        frame.cause(),
        frame.sepc(),
        frame.stval()
    );
    ostd::hal::exit(1)
}
