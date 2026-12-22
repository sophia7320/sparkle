//! Linked-in kernel main flow.

#[unsafe(no_mangle)]
pub extern "C" fn main() -> ! {
    crate::tests::run();
    crate::hal::exit(0);
}
