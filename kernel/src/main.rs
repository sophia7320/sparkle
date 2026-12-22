#![no_std]
#![no_main]

use ostd::println;

#[unsafe(no_mangle)]
pub extern "C" fn kernel_main() -> ! {
    println!("Hello, world!");
    ostd::arch::exit(0);
}
