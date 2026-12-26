use alloc::vec::Vec;
use ostd::hal::{
    ARCH_NAME, ELF_MACHINE, USER_STACK_INITIAL_OFFSET, USER_STACK_PAGES, USER_STACK_TOP,
    USER_VA_LIMIT,
};
use ostd::mm::{AddressSpace, MemoryAddr, PAGE_SIZE, UserAddr, UserPerm};

const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];
const ELFCLASS64: u8 = 2;
const ELFDATA2LSB: u8 = 1;
const ET_EXEC: u16 = 2;
const PT_LOAD: u32 = 1;
const PT_PHDR: u32 = 6;
const PF_X: u32 = 1;
const PF_W: u32 = 2;
const PF_R: u32 = 4;

fn read_u16(data: &[u8], off: usize) -> Option<u16> {
    let bytes: [u8; 2] = data.get(off..off.checked_add(2)?)?.try_into().ok()?;
    Some(u16::from_le_bytes(bytes))
}

fn read_u32(data: &[u8], off: usize) -> Option<u32> {
    let bytes: [u8; 4] = data.get(off..off.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn read_u64(data: &[u8], off: usize) -> Option<u64> {
    let bytes: [u8; 8] = data.get(off..off.checked_add(8)?)?.try_into().ok()?;
    Some(u64::from_le_bytes(bytes))
}

fn align_up(value: usize) -> Option<usize> {
    value
        .checked_add(PAGE_SIZE - 1)
        .map(|v| v & !(PAGE_SIZE - 1))
}

fn user_perm(flags: u32) -> UserPerm {
    let mut perm = UserPerm::empty();
    if flags & PF_R != 0 {
        perm |= UserPerm::READ;
    }
    if flags & PF_W != 0 {
        perm |= UserPerm::WRITE;
    }
    if flags & PF_X != 0 {
        perm |= UserPerm::EXEC;
    }
    perm
}

pub struct LoadedElf {
    pub space: AddressSpace,
    pub entry: UserAddr,
    pub brk_start: UserAddr,
    pub phdr: UserAddr,
    pub phentsize: u16,
    pub phnum: u16,
}

pub fn load_elf(elf: &[u8]) -> Option<LoadedElf> {
    if elf.get(0..4)? != ELF_MAGIC
        || *elf.get(4)? != ELFCLASS64
        || *elf.get(5)? != ELFDATA2LSB
        || read_u16(elf, 16)? != ET_EXEC
    {
        return None;
    }
    let machine = read_u16(elf, 18)?;
    if machine != ELF_MACHINE {
        return None;
    }
    let entry = UserAddr::from_usize(read_u64(elf, 24)? as usize);
    let phoff = read_u64(elf, 32)? as usize;
    let phentsize = read_u16(elf, 54)? as usize;
    let phnum = read_u16(elf, 56)? as usize;
    if phentsize < 56 {
        return None;
    }

    let mut space = AddressSpace::new()?;
    let mut brk_start = UserAddr::default();
    let mut page_perms: Vec<(usize, UserPerm)> = Vec::new();
    let mut phdr_addr = None;
    let mut first_load = None;
    for index in 0..phnum {
        let ph = phoff.checked_add(index.checked_mul(phentsize)?)?;
        let p_type = read_u32(elf, ph)?;
        if p_type == PT_PHDR {
            phdr_addr = Some(read_u64(elf, ph + 16)? as usize);
            continue;
        }
        if p_type != PT_LOAD {
            continue;
        }
        let flags = read_u32(elf, ph + 4)?;
        let offset = read_u64(elf, ph + 8)? as usize;
        let vaddr = read_u64(elf, ph + 16)? as usize;
        if first_load.is_none() {
            first_load = Some((offset, vaddr));
        }
        let filesz = read_u64(elf, ph + 32)? as usize;
        let memsz = read_u64(elf, ph + 40)? as usize;
        if filesz > memsz {
            return None;
        }
        let file_end = offset.checked_add(filesz)?;
        if file_end > elf.len() {
            return None;
        }
        if memsz == 0 {
            continue;
        }
        let seg_end = vaddr.checked_add(memsz)?;
        let page_start = vaddr & !(PAGE_SIZE - 1);
        let page_end = align_up(seg_end)?;
        if page_start >= page_end || page_end > USER_VA_LIMIT {
            return None;
        }
        brk_start = core::cmp::max(brk_start, UserAddr::from_usize(page_end));
        let perm = user_perm(flags);
        for page in (page_start..page_end).step_by(PAGE_SIZE) {
            if !space.map_user_page(UserAddr::from_usize(page), perm | UserPerm::WRITE) {
                return None;
            }
            if let Some((_, existing)) = page_perms.iter_mut().find(|(addr, _)| *addr == page) {
                *existing |= perm;
            } else {
                page_perms.try_reserve(1).ok()?;
                page_perms.push((page, perm));
            }
        }
        if !space.write_user(UserAddr::from_usize(vaddr), &elf[offset..file_end]) {
            return None;
        }
    }
    let phdr_addr = match phdr_addr {
        Some(addr) => addr,
        None => {
            let (offset, vaddr) = first_load?;
            let delta = phoff.saturating_sub(offset);
            vaddr.checked_add(delta)?
        }
    };
    for (page, perm) in page_perms {
        if !space.set_user_page_perm(UserAddr::from_usize(page), perm) {
            return None;
        }
    }

    let stack_start = USER_STACK_TOP
        .as_usize()
        .checked_sub(USER_STACK_PAGES * PAGE_SIZE)?;
    for page in (stack_start..USER_STACK_TOP.as_usize()).step_by(PAGE_SIZE) {
        if !space.map_user_page(UserAddr::from_usize(page), UserPerm::READ | UserPerm::WRITE) {
            return None;
        }
    }

    Some(LoadedElf {
        space,
        entry,
        brk_start,
        phdr: UserAddr::from_usize(phdr_addr),
        phentsize: phentsize as u16,
        phnum: phnum as u16,
    })
}

/// Writes an initial `argc/argv/envp` frame onto the user stack.
pub fn setup_user_stack(loaded: &LoadedElf, argv: &[&str]) -> Option<UserAddr> {
    let space = &loaded.space;
    let base_usize = (USER_STACK_TOP
        .as_usize()
        .checked_sub(0x1000 + USER_STACK_INITIAL_OFFSET)?)
        & !0xf;
    let base = UserAddr::from_usize(base_usize);
    let mut string_cursor = base.checked_add(0x400)?;
    let write =
        |addr: UserAddr, data: &[u8]| -> Option<()> { space.write_user(addr, data).then_some(()) };
    let mut write_string = |text: &str| -> Option<UserAddr> {
        let bytes = text.as_bytes();
        let end = string_cursor.checked_add(bytes.len() + 1)?;
        if end >= USER_STACK_TOP {
            return None;
        }
        if !space.write_user(string_cursor, bytes) || !space.write_user(end.sub(1), &[0]) {
            return None;
        }
        let pointer = string_cursor;
        string_cursor = end;
        Some(pointer)
    };
    let mut argv_pointers = Vec::new();
    for arg in argv {
        argv_pointers.push(write_string(arg)?);
    }
    let execfn = if let Some(pointer) = argv_pointers.first() {
        *pointer
    } else {
        write_string("/init")?
    };
    let path_pointer = write_string("PATH=/sbin:/usr/sbin:/bin:/usr/bin")?;
    let platform_pointer = write_string(ARCH_NAME)?;
    let random_bytes = [0x5a; 16];
    let random_end = string_cursor.checked_add(random_bytes.len())?;
    if random_end >= USER_STACK_TOP {
        return None;
    }
    write(string_cursor, &random_bytes)?;
    let random_pointer = string_cursor;
    string_cursor = random_end;

    if !space.write_user(base, &(argv.len() as u64).to_le_bytes()) {
        return None;
    }
    let mut cursor = base.checked_add(8)?;
    for pointer in &argv_pointers {
        write(cursor, &(pointer.as_usize() as u64).to_le_bytes())?;
        cursor = cursor.checked_add(8)?;
    }
    write(cursor, &0u64.to_le_bytes())?;
    cursor = cursor.checked_add(8)?;
    write(cursor, &(path_pointer.as_usize() as u64).to_le_bytes())?;
    cursor = cursor.checked_add(8)?;
    write(cursor, &0u64.to_le_bytes())?;
    cursor = cursor.checked_add(8)?;

    let auxv: [(u64, u64); 18] = [
        (3, loaded.phdr.as_usize() as u64),
        (4, u64::from(loaded.phentsize)),
        (5, u64::from(loaded.phnum)),
        (6, PAGE_SIZE as u64),
        (7, 0),
        (8, 0),
        (9, loaded.entry.as_usize() as u64),
        (11, 0),
        (12, 0),
        (13, 0),
        (14, 0),
        (15, platform_pointer.as_usize() as u64),
        (16, 0),
        (17, 100),
        (23, 0),
        (25, random_pointer.as_usize() as u64),
        (26, 0),
        (31, execfn.as_usize() as u64),
    ];
    for (key, value) in auxv {
        write(cursor, &key.to_le_bytes())?;
        cursor = cursor.checked_add(8)?;
        write(cursor, &value.to_le_bytes())?;
        cursor = cursor.checked_add(8)?;
    }
    write(cursor, &0u64.to_le_bytes())?;
    cursor = cursor.checked_add(8)?;
    write(cursor, &0u64.to_le_bytes())?;
    let _ = string_cursor;
    Some(base)
}
