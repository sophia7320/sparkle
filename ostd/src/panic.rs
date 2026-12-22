use core::panic::PanicInfo;

use crate::{hal, println};

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    println!("kernel panic: {info}");
    hal::halt();
}
