//! Kernel console formatting built on `ostd::hal`'s raw byte writer.

#![no_std]

use core::fmt::{self, Write};

use ostd::hal;

pub fn write_fmt(args: fmt::Arguments<'_>) {
    struct Writer;

    impl Write for Writer {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            hal::console_write(s);
            Ok(())
        }
    }

    let _ = Writer.write_fmt(args);
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => {{
        $crate::write_fmt(format_args!($($arg)*));
    }};
}

#[macro_export]
macro_rules! println {
    () => {{
        $crate::print!("\n");
    }};
    ($($arg:tt)*) => {{
        $crate::print!($($arg)*);
        $crate::print!("\n");
    }};
}
