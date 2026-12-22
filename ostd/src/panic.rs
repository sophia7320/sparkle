use core::panic::PanicInfo;

use crate::{arch, println};

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    println!("kernel panic: {info}");
    arch::halt();
}
