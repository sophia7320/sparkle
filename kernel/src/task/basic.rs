//! Driver for the official `basic` test suite.

use sparkle_console::println;

pub const BASIC_TESTS: [&str; 32] = [
    "brk",
    "chdir",
    "clone",
    "close",
    "dup2",
    "dup",
    "execve",
    "exit",
    "fork",
    "fstat",
    "getcwd",
    "getdents",
    "getpid",
    "getppid",
    "gettimeofday",
    "mkdir_",
    "mmap",
    "mount",
    "munmap",
    "openat",
    "open",
    "pipe",
    "read",
    "sleep",
    "times",
    "umount",
    "uname",
    "unlink",
    "wait",
    "waitpid",
    "write",
    "yield",
];

pub fn test_name(index: usize) -> Option<&'static str> {
    #[cfg(feature = "basic-single")]
    {
        if index == 0 {
            return Some(option_env!("SPARKLE_BASIC_TEST").unwrap_or("getpid"));
        }
        return None;
    }
    #[cfg(not(feature = "basic-single"))]
    {
        BASIC_TESTS.get(index).copied()
    }
}

pub fn print_group_start() {
    println!("#### OS COMP TEST GROUP START basic ####");
}

pub fn print_group_end() {
    println!("#### OS COMP TEST GROUP END basic ####");
}

pub fn run_basic_suite() -> ! {
    let Some(blk) = virtio::probe_block() else {
        log::error!("basic: virtio-blk device not found");
        crate::hal::exit(1)
    };
    let filesystem = match crate::fs::mount(blk) {
        Ok(filesystem) => filesystem,
        Err(err) => {
            log::error!("basic: ext4 mount failed: {err}");
            crate::hal::exit(1)
        }
    };
    if crate::fs::vfs::install_from_ext4(&filesystem).is_err() {
        log::error!("basic: failed to import ext4 tree");
        crate::hal::exit(1)
    }
    drop(filesystem);
    print_group_start();
    crate::task::process::start_suite()
}
