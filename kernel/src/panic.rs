use core::panic::PanicInfo;

use sparkle_console::println;

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    println!("kernel panic: {info}");
    ostd::hal::exit(1);
}
