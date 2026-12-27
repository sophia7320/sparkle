use sparkle_console::println;

mod cow;
mod helpers;
mod locking;

pub fn run_frame_lock_tests() -> bool {
    let result = ostd::mm::frame_lock_self_check()
        .and_then(|()| locking::user_access_locking_check())
        .and_then(|()| cow::cow_resolution_check())
        .and_then(|()| cow::cow_permission_extension_check())
        .and_then(|()| cow::cow_permission_matrix_check())
        .and_then(|()| cow::cow_readonly_after_fork_check())
        .and_then(|()| cow::multi_page_cow_range_check());
    match result {
        Ok(()) => {
            println!("frame lock: OK");
            true
        }
        Err(reason) => {
            println!("frame lock: FAILED ({reason})");
            false
        }
    }
}
