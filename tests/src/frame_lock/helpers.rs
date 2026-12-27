use ostd::mm::{AddressSpace, PAGE_SIZE, UserAddr, UserPerm};

pub(super) const TEST_BASE: usize = 0x2000_0000;

pub(super) fn page_va(index: usize) -> UserAddr {
    UserAddr::from_usize(TEST_BASE + index * PAGE_SIZE)
}

pub(super) fn pattern_byte(buffer_index: usize, offset: usize) -> u8 {
    ((buffer_index * 53 + offset) % 251) as u8
}

pub(super) fn write_pattern(buffers: &mut [&mut [u8]]) -> Result<(), &'static str> {
    for (buffer_index, buffer) in buffers.iter_mut().enumerate() {
        for (offset, slot) in buffer.iter_mut().enumerate() {
            *slot = pattern_byte(buffer_index, offset);
        }
    }
    Ok(())
}

pub(super) fn check_pattern(buffers: &[&[u8]]) -> Result<(), &'static str> {
    for (buffer_index, buffer) in buffers.iter().enumerate() {
        for (offset, &byte) in buffer.iter().enumerate() {
            if byte != pattern_byte(buffer_index, offset) {
                return Err("multi-page pattern mismatch");
            }
        }
    }
    Ok(())
}

pub(super) fn fork_cow_pair(
    va: UserAddr,
    seed: &[u8],
) -> Result<(AddressSpace, AddressSpace), &'static str> {
    let mut parent = AddressSpace::new().ok_or("address space allocation failed")?;
    if !parent.map_user_page(va, UserPerm::READ | UserPerm::WRITE) {
        return Err("map cow permission page failed");
    }
    if !parent.write_user(va, seed) {
        return Err("seed cow permission page failed");
    }
    let child = parent.fork().ok_or("fork failed")?;
    Ok((parent, child))
}

pub(super) fn write_page_edges(
    space: &mut AddressSpace,
    va: UserAddr,
    edges: [u8; 4],
    what: &'static str,
) -> Result<(), &'static str> {
    let written = space
        .with_user_write(va, 2 * PAGE_SIZE, |buffers| {
            if buffers.len() != 2 || buffers[0].len() != PAGE_SIZE || buffers[1].len() != PAGE_SIZE
            {
                return false;
            }
            buffers[0][0] = edges[0];
            buffers[0][PAGE_SIZE - 1] = edges[1];
            buffers[1][0] = edges[2];
            buffers[1][PAGE_SIZE - 1] = edges[3];
            true
        })
        .ok_or(what)?;
    if written { Ok(()) } else { Err(what) }
}

pub(super) fn check_page_edges(
    space: &AddressSpace,
    va: UserAddr,
    edges: [u8; 4],
    what: &'static str,
) -> Result<(), &'static str> {
    let checked = space
        .with_user_read(va, 2 * PAGE_SIZE, |buffers| {
            buffers.len() == 2
                && buffers[0].len() == PAGE_SIZE
                && buffers[1].len() == PAGE_SIZE
                && buffers[0][0] == edges[0]
                && buffers[0][PAGE_SIZE - 1] == edges[1]
                && buffers[1][0] == edges[2]
                && buffers[1][PAGE_SIZE - 1] == edges[3]
        })
        .ok_or(what)?;
    if checked { Ok(()) } else { Err(what) }
}

pub(super) fn check_bytes(
    space: &AddressSpace,
    va: UserAddr,
    expected: &[u8],
    what: &'static str,
) -> Result<(), &'static str> {
    let mut actual = [0u8; 16];
    if expected.len() > actual.len() {
        return Err("expected bytes exceed buffer");
    }
    let actual = &mut actual[..expected.len()];
    if !space.read_user(va, actual) || &*actual != expected {
        return Err(what);
    }
    Ok(())
}
