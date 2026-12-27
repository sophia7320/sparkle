use ostd::mm::{AddressSpace, PAGE_SIZE, UserAddr, UserPerm};

use super::helpers::{TEST_BASE, check_bytes, check_page_edges, fork_cow_pair, write_page_edges};

pub(super) fn cow_resolution_check() -> Result<(), &'static str> {
    let mut parent = AddressSpace::new().ok_or("address space allocation failed")?;
    let va0 = UserAddr::from_usize(TEST_BASE + 0x10000);
    let va1 = UserAddr::from_usize(TEST_BASE + 0x11000);
    for va in [va0, va1] {
        if !parent.map_user_page(va, UserPerm::READ | UserPerm::WRITE) {
            return Err("map cow test page failed");
        }
    }
    if !parent.write_user(va0, b"parent-page0") || !parent.write_user(va1, b"parent-page1") {
        return Err("seed cow pages failed");
    }
    if !parent.set_user_page_perm(va1, UserPerm::READ) {
        return Err("make second page read-only failed");
    }

    let mut child = parent.fork().ok_or("fork failed")?;
    check_bytes(&parent, va0, b"parent-page0", "parent page0 before cow")?;
    check_bytes(&child, va0, b"parent-page0", "child page0 before cow")?;
    check_bytes(&child, va1, b"parent-page1", "child page1 before cow")?;
    let multi_page = child
        .with_user_read(va0, 2 * PAGE_SIZE, |buffers| {
            buffers.len() == 2
                && buffers[0].starts_with(b"parent-page0")
                && buffers[1].starts_with(b"parent-page1")
        })
        .ok_or("multi-page cow read rejected")?;
    if !multi_page {
        return Err("multi-page cow read mismatch");
    }

    if !child.write_user(va0, b"child-page0") {
        return Err("child cow write failed");
    }
    check_bytes(
        &parent,
        va0,
        b"parent-page0",
        "parent page0 clobbered by child",
    )?;
    check_bytes(&child, va0, b"child-page0", "child page0 write lost")?;
    if child.with_user_write(va1, 1, |_| ()).is_some() {
        return Err("write to shared read-only page accepted");
    }
    if child.resolve_cow(va1) {
        return Err("resolve_cow accepted non-cow read-only page");
    }
    if parent.with_user_write(va1, 1, |_| ()).is_some() {
        return Err("parent write to read-only page accepted");
    }

    if !parent.write_user(va0, b"parent-page0-v2") {
        return Err("parent cow write failed");
    }
    check_bytes(
        &child,
        va0,
        b"child-page0",
        "child page0 clobbered by parent",
    )?;
    check_bytes(&parent, va0, b"parent-page0-v2", "parent page0 write lost")?;
    if !parent.resolve_cow(va0) {
        return Err("resolve_cow rejected writable private page");
    }
    check_bytes(
        &parent,
        va0,
        b"parent-page0-v2",
        "resolve_cow changed private content",
    )?;
    if parent.resolve_cow(UserAddr::from_usize(TEST_BASE + 0x12000)) {
        return Err("resolve_cow accepted unmapped page");
    }

    let mut grandchild = child.fork().ok_or("second fork failed")?;
    if !grandchild.resolve_cow(va0) {
        return Err("resolve_cow rejected cow page");
    }
    check_bytes(
        &grandchild,
        va0,
        b"child-page0",
        "resolve_cow lost cow content",
    )?;
    if !grandchild.resolve_cow(va0) {
        return Err("resolve_cow not idempotent");
    }
    if !grandchild.write_user(va0, b"grandchild-page0") {
        return Err("grandchild write failed");
    }
    check_bytes(
        &child,
        va0,
        b"child-page0",
        "child page0 clobbered by grandchild",
    )?;
    check_bytes(
        &grandchild,
        va0,
        b"grandchild-page0",
        "grandchild page0 write lost",
    )?;

    if !grandchild.unmap_user_page(va1) {
        return Err("unmap failed");
    }
    if grandchild.unmap_user_page(va1) {
        return Err("unmap of unmapped page accepted");
    }
    if grandchild
        .with_user_read(va0, 2 * PAGE_SIZE, |_| ())
        .is_some()
    {
        return Err("read across unmapped page accepted");
    }
    check_bytes(
        &grandchild,
        va0,
        b"grandchild-page0",
        "page0 lost after unmap",
    )?;

    if !grandchild.set_user_page_perm(va0, UserPerm::READ) {
        return Err("set read-only failed");
    }
    if grandchild.with_user_write(va0, 1, |_| ()).is_some() {
        return Err("write after set read-only accepted");
    }
    check_bytes(
        &grandchild,
        va0,
        b"grandchild-page0",
        "content changed by set read-only",
    )?;
    if !grandchild.set_user_page_perm(va0, UserPerm::READ | UserPerm::WRITE) {
        return Err("restore write permission failed");
    }
    if !grandchild.write_user(va0, b"grandchild-v2") {
        return Err("write after restore failed");
    }
    check_bytes(
        &grandchild,
        va0,
        b"grandchild-v2",
        "write after restore lost",
    )?;
    Ok(())
}

pub(super) fn cow_permission_extension_check() -> Result<(), &'static str> {
    let va = UserAddr::from_usize(TEST_BASE + 0x20000);
    let (mut parent, mut child) = fork_cow_pair(va, b"parent-a")?;
    if !parent.set_user_page_perm(va, UserPerm::READ | UserPerm::WRITE) {
        return Err("parent set rw permission failed");
    }
    check_bytes(&parent, va, b"parent-a", "parent mprotect lost content")?;
    check_bytes(
        &child,
        va,
        b"parent-a",
        "child after parent mprotect mismatch",
    )?;
    if !child.write_user(va, b"child-a") {
        return Err("child write after parent mprotect failed");
    }
    check_bytes(
        &parent,
        va,
        b"parent-a",
        "child write mutated parent after mprotect",
    )?;
    check_bytes(&child, va, b"child-a", "child write after mprotect lost")?;
    if !parent.write_user(va, b"parent-a2") {
        return Err("parent write after mprotect failed");
    }
    check_bytes(
        &child,
        va,
        b"child-a",
        "parent write mutated child after mprotect",
    )?;
    check_bytes(
        &parent,
        va,
        b"parent-a2",
        "parent write after mprotect lost",
    )?;

    let va = UserAddr::from_usize(TEST_BASE + 0x21000);
    let (mut parent, mut child) = fork_cow_pair(va, b"parent-b")?;
    if !child.set_user_page_perm(va, UserPerm::READ | UserPerm::WRITE) {
        return Err("child set rw permission failed");
    }
    if !parent.map_user_page(va, UserPerm::READ | UserPerm::WRITE) {
        return Err("parent remap rw permission failed");
    }
    check_bytes(&parent, va, b"parent-b", "parent remap lost content")?;
    check_bytes(&child, va, b"parent-b", "child after remap mismatch")?;
    if !child.write_user(va, b"child-b") {
        return Err("child write after remap failed");
    }
    check_bytes(
        &parent,
        va,
        b"parent-b",
        "child write mutated parent after remap",
    )?;
    check_bytes(&child, va, b"child-b", "child write after remap lost")?;
    if !parent.write_user(va, b"parent-b2") {
        return Err("parent write after child remap failed");
    }
    check_bytes(
        &child,
        va,
        b"child-b",
        "parent write mutated child after remap",
    )?;
    check_bytes(&parent, va, b"parent-b2", "parent write after remap lost")?;
    Ok(())
}

pub(super) fn cow_permission_matrix_check() -> Result<(), &'static str> {
    let va = UserAddr::from_usize(TEST_BASE + 0x22000);
    let (mut parent, mut child) = fork_cow_pair(va, b"parent-c")?;
    if !parent.map_user_page(va, UserPerm::READ | UserPerm::WRITE) {
        return Err("parent map rw extension failed");
    }
    check_bytes(
        &parent,
        va,
        b"parent-c",
        "parent map extension lost content",
    )?;
    if !parent.write_user(va, b"parent-c2") {
        return Err("parent write after map extension failed");
    }
    check_bytes(
        &child,
        va,
        b"parent-c",
        "child mutated by parent after map extension",
    )?;
    check_bytes(&parent, va, b"parent-c2", "parent map extension write lost")?;
    if !child.write_user(va, b"child-c") {
        return Err("child write after parent map extension failed");
    }
    check_bytes(
        &parent,
        va,
        b"parent-c2",
        "parent mutated by child after map extension",
    )?;
    check_bytes(
        &child,
        va,
        b"child-c",
        "child write after parent map extension lost",
    )?;

    let va = UserAddr::from_usize(TEST_BASE + 0x23000);
    let (mut parent, mut child) = fork_cow_pair(va, b"parent-d")?;
    if !child.set_user_page_perm(va, UserPerm::READ | UserPerm::WRITE) {
        return Err("child set rw extension failed");
    }
    check_bytes(
        &parent,
        va,
        b"parent-d",
        "parent after child set extension mismatch",
    )?;
    if !child.write_user(va, b"child-d") {
        return Err("child write after set extension failed");
    }
    check_bytes(
        &parent,
        va,
        b"parent-d",
        "parent mutated by child set extension write",
    )?;
    check_bytes(&child, va, b"child-d", "child set extension write lost")?;
    if !parent.write_user(va, b"parent-d2") {
        return Err("parent write after child set extension failed");
    }
    check_bytes(
        &child,
        va,
        b"child-d",
        "child mutated by parent after set extension",
    )?;
    check_bytes(
        &parent,
        va,
        b"parent-d2",
        "parent write after child set extension lost",
    )?;

    let va = UserAddr::from_usize(TEST_BASE + 0x24000);
    let (mut parent, child) = fork_cow_pair(va, b"parent-e")?;
    if !parent.set_user_page_perm(va, UserPerm::READ | UserPerm::WRITE) {
        return Err("parent set rw before refork failed");
    }
    if !parent.write_user(va, b"parent-e2") {
        return Err("parent write before refork failed");
    }
    check_bytes(
        &child,
        va,
        b"parent-e",
        "child mutated by parent extension write",
    )?;
    let mut grandchild = parent
        .fork()
        .ok_or("fork after permission extension failed")?;
    check_bytes(
        &grandchild,
        va,
        b"parent-e2",
        "grandchild after extension fork mismatch",
    )?;
    if !grandchild.write_user(va, b"grandchild-e") {
        return Err("grandchild write after extension fork failed");
    }
    check_bytes(
        &parent,
        va,
        b"parent-e2",
        "parent mutated by grandchild after extension fork",
    )?;
    check_bytes(
        &grandchild,
        va,
        b"grandchild-e",
        "grandchild extension fork write lost",
    )?;
    Ok(())
}

pub(super) fn cow_readonly_after_fork_check() -> Result<(), &'static str> {
    let va = UserAddr::from_usize(TEST_BASE + 0x28000);
    let (mut parent, child) = fork_cow_pair(va, b"parent-ro")?;
    if !parent.set_user_page_perm(va, UserPerm::READ) {
        return Err("parent set read-only on cow page failed");
    }
    if parent.with_user_write(va, 1, |_| ()).is_some() {
        return Err("cow write after set read-only accepted");
    }
    if parent.write_user(va, b"x") {
        return Err("cow scalar write after set read-only accepted");
    }
    check_bytes(
        &parent,
        va,
        b"parent-ro",
        "parent content changed by rejected write",
    )?;
    check_bytes(&child, va, b"parent-ro", "child changed by rejected write")?;
    if !parent.set_user_page_perm(va, UserPerm::READ | UserPerm::WRITE) {
        return Err("parent restore rw after set read-only failed");
    }
    if !parent.write_user(va, b"parent-ro2") {
        return Err("parent cow write after restore failed");
    }
    check_bytes(
        &child,
        va,
        b"parent-ro",
        "child mutated by parent after restore",
    )?;
    check_bytes(
        &parent,
        va,
        b"parent-ro2",
        "parent write after restore lost",
    )?;

    let va = UserAddr::from_usize(TEST_BASE + 0x29000);
    let (parent, mut child) = fork_cow_pair(va, b"child-ro")?;
    if !child.map_user_page(va, UserPerm::READ) {
        return Err("child map read-only on cow page failed");
    }
    if child.with_user_write(va, 1, |_| ()).is_some() {
        return Err("cow write after map read-only accepted");
    }
    if child.write_user(va, b"x") {
        return Err("cow scalar write after map read-only accepted");
    }
    check_bytes(
        &parent,
        va,
        b"child-ro",
        "parent changed by rejected child write",
    )?;
    check_bytes(
        &child,
        va,
        b"child-ro",
        "child content changed by rejected write",
    )?;
    if !child.map_user_page(va, UserPerm::READ | UserPerm::WRITE) {
        return Err("child remap rw after map read-only failed");
    }
    if !child.write_user(va, b"child-ro2") {
        return Err("child cow write after remap failed");
    }
    check_bytes(
        &parent,
        va,
        b"child-ro",
        "parent mutated by child after remap",
    )?;
    check_bytes(&child, va, b"child-ro2", "child write after remap lost")?;
    Ok(())
}

pub(super) fn multi_page_cow_range_check() -> Result<(), &'static str> {
    let va = UserAddr::from_usize(TEST_BASE + 0x25000);
    let initial = [0x11, 0x22, 0x33, 0x44];
    let parent_edges = [0x51, 0x62, 0x73, 0x84];
    let child_edges = [0x91, 0xa2, 0xb3, 0xc4];
    let mut parent = AddressSpace::new().ok_or("address space allocation failed")?;
    for index in 0..2 {
        if !parent.map_user_page(
            UserAddr::from_usize(va.as_usize() + index * PAGE_SIZE),
            UserPerm::READ | UserPerm::WRITE,
        ) {
            return Err("map multi-page cow test failed");
        }
    }
    write_page_edges(&mut parent, va, initial, "seed multi-page edges failed")?;
    let mut child = parent.fork().ok_or("fork multi-page failed")?;
    let second = UserAddr::from_usize(va.as_usize() + PAGE_SIZE);
    if !parent.set_user_page_perm(va, UserPerm::READ | UserPerm::WRITE)
        || !parent.map_user_page(second, UserPerm::READ | UserPerm::WRITE)
    {
        return Err("extend multi-page cow permissions failed");
    }
    check_page_edges(
        &parent,
        va,
        initial,
        "parent extension lost multi-page content",
    )?;
    check_page_edges(
        &child,
        va,
        initial,
        "child before multi-page cow write mismatch",
    )?;
    write_page_edges(
        &mut parent,
        va,
        parent_edges,
        "parent multi-page cow write rejected",
    )?;
    check_page_edges(&parent, va, parent_edges, "parent multi-page write lost")?;
    check_page_edges(&child, va, initial, "parent multi-page write mutated child")?;
    check_page_edges(
        &parent,
        va,
        parent_edges,
        "parent multi-page content before child write mismatch",
    )?;
    write_page_edges(
        &mut child,
        va,
        child_edges,
        "child multi-page cow write rejected",
    )?;
    check_page_edges(&child, va, child_edges, "child multi-page write lost")?;
    check_page_edges(
        &parent,
        va,
        parent_edges,
        "child multi-page write mutated parent",
    )?;

    let va = UserAddr::from_usize(TEST_BASE + 0x27000);
    let second = UserAddr::from_usize(va.as_usize() + PAGE_SIZE);
    let edges = [0x21, 0x32, 0x43, 0x54];
    let mut parent = AddressSpace::new().ok_or("address space allocation failed")?;
    for index in 0..2 {
        if !parent.map_user_page(
            UserAddr::from_usize(va.as_usize() + index * PAGE_SIZE),
            UserPerm::READ | UserPerm::WRITE,
        ) {
            return Err("map multi-page failure test failed");
        }
    }
    write_page_edges(
        &mut parent,
        va,
        edges,
        "seed multi-page failure edges failed",
    )?;
    if !parent.set_user_page_perm(second, UserPerm::READ) {
        return Err("make second failure test page read-only failed");
    }
    let child = parent.fork().ok_or("fork failure test failed")?;
    if !parent.set_user_page_perm(va, UserPerm::READ | UserPerm::WRITE) {
        return Err("extend first failure test page failed");
    }
    if parent.with_user_write(va, 2 * PAGE_SIZE, |_| ()).is_some() {
        return Err("multi-page write across read-only page accepted");
    }
    check_page_edges(
        &parent,
        va,
        edges,
        "failed multi-page write clobbered parent",
    )?;
    check_page_edges(&child, va, edges, "failed multi-page write clobbered child")?;
    if !parent.write_user(va, &[0x77]) {
        return Err("write after failed multi-page range failed");
    }
    check_bytes(
        &child,
        va,
        &[edges[0]],
        "child mutated after failed multi-page range",
    )?;
    check_bytes(
        &parent,
        va,
        &[0x77],
        "parent write after failed multi-page range lost",
    )?;
    Ok(())
}
