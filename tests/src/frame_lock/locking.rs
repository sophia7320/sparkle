use ostd::hal::USER_VA_LIMIT;
use ostd::mm::{AddressSpace, PAGE_SIZE, UserAddr, UserPerm};

use super::helpers::{TEST_BASE, check_bytes, check_pattern, page_va, write_pattern};

pub(super) fn user_access_locking_check() -> Result<(), &'static str> {
    let mut space = AddressSpace::new().ok_or("address space allocation failed")?;
    for index in 0..4 {
        if !space.map_user_page(page_va(index), UserPerm::READ | UserPerm::WRITE) {
            return Err("map rw page failed");
        }
    }
    if !space.write_user(page_va(3), b"ro-page") {
        return Err("seed read-only page failed");
    }
    if !space.set_user_page_perm(page_va(3), UserPerm::READ) {
        return Err("set read-only permission failed");
    }
    let start_offset = 123;
    let tail = 168;
    let lengths = [PAGE_SIZE - start_offset, PAGE_SIZE, tail];
    let len = lengths.iter().sum();
    let start = UserAddr::from_usize(page_va(0).as_usize() + start_offset);
    let write_result = space
        .with_user_write(start, len, |buffers| {
            if buffers.len() != lengths.len() {
                return Err("write buffer count mismatch");
            }
            if !buffers
                .iter()
                .zip(lengths)
                .all(|(buffer, expected)| buffer.len() == expected)
            {
                return Err("write buffer length mismatch");
            }
            write_pattern(buffers)
        })
        .ok_or("multi-page write rejected")?;
    write_result?;

    let read_result = space
        .with_user_read(start, len, |buffers| {
            if buffers.len() != lengths.len() {
                return Err("read buffer count mismatch");
            }
            if !buffers
                .iter()
                .zip(lengths)
                .all(|(buffer, expected)| buffer.len() == expected)
            {
                return Err("read buffer length mismatch");
            }
            check_pattern(buffers)
        })
        .ok_or("multi-page read rejected")?;
    read_result?;

    let mut head = [0u8; 4];
    if !space.read_user(start, &mut head) || head != [0, 1, 2, 3] {
        return Err("scalar read mismatch");
    }
    check_bytes(&space, page_va(3), b"ro-page", "read-only page mismatch")?;
    if space.with_user_write(page_va(3), 1, |_| ()).is_some() {
        return Err("write to read-only page accepted");
    }
    if space.write_user(page_va(3), b"x") {
        return Err("scalar write to read-only page accepted");
    }

    let boundary = UserAddr::from_usize(TEST_BASE + 3 * PAGE_SIZE - 1);
    if !space.write_user(boundary, &[0x5a]) {
        return Err("seed page boundary byte failed");
    }
    if space.with_user_write(boundary, 2, |_| ()).is_some() {
        return Err("write across read-only boundary accepted");
    }
    let mut last = [0u8; 1];
    if !space.read_user(boundary, &mut last) || last[0] != 0x5a {
        return Err("failed write clobbered writable page");
    }
    check_bytes(
        &space,
        page_va(3),
        b"ro-page",
        "failed write clobbered read-only page",
    )?;

    if !space.map_user_page(page_va(3), UserPerm::READ | UserPerm::WRITE) {
        return Err("re-map existing page failed");
    }
    if !space.write_user(page_va(3), b"rw-again") {
        return Err("write after extending permission failed");
    }
    check_bytes(
        &space,
        page_va(3),
        b"rw-again",
        "write after extending permission lost",
    )?;

    let unmapped = UserAddr::from_usize(TEST_BASE + 8 * PAGE_SIZE);
    if space.with_user_read(unmapped, 1, |_| ()).is_some() {
        return Err("read from unmapped page accepted");
    }
    if space.with_user_write(unmapped, 1, |_| ()).is_some() {
        return Err("write to unmapped page accepted");
    }
    let limit = UserAddr::from_usize(USER_VA_LIMIT);
    if space.with_user_read(limit, 1, |_| ()).is_some() {
        return Err("read past user VA limit accepted");
    }
    if space.with_user_write(limit, 1, |_| ()).is_some() {
        return Err("write past user VA limit accepted");
    }
    if space
        .with_user_read(UserAddr::from_usize(usize::MAX), 2, |_| ())
        .is_some()
    {
        return Err("read with overflowing range accepted");
    }
    if space
        .with_user_write(UserAddr::from_usize(usize::MAX), 2, |_| ())
        .is_some()
    {
        return Err("write with overflowing range accepted");
    }
    let empty_read = space
        .with_user_read(page_va(0), 0, |buffers| buffers.is_empty())
        .ok_or("zero-length read rejected")?;
    if !empty_read {
        return Err("zero-length read produced slices");
    }
    let empty_write = space
        .with_user_write(page_va(0), 0, |buffers| buffers.is_empty())
        .ok_or("zero-length write rejected")?;
    if !empty_write {
        return Err("zero-length write produced slices");
    }
    Ok(())
}
