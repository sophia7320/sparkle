use ostd::mm::{PAGE_SIZE, alloc_pages, free_pages};
use sparkle_console::println;

pub fn run_page_allocator() {
    let Some(one) = alloc_pages(1) else {
        println!("page allocator: FAILED (alloc 1)");
        return;
    };
    let Some(four) = alloc_pages(4) else {
        free_pages(one, 1);
        println!("page allocator: FAILED (alloc 4)");
        return;
    };
    if one.as_usize() % PAGE_SIZE != 0
        || four.as_usize() % (PAGE_SIZE * 4) != 0
        || one == four
    {
        free_pages(one, 1);
        free_pages(four, 4);
        println!("page allocator: FAILED (alignment)");
        return;
    }
    free_pages(one, 1);
    free_pages(four, 4);
    println!("page allocator: OK");
}
