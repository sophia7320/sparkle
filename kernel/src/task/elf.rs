use alloc::vec::Vec;
use ostd::hal::{
    ELF_MACHINE, USER_STACK_INITIAL_OFFSET, USER_STACK_PAGES, USER_STACK_TOP, USER_VA_LIMIT,
};
use ostd::mm::{
    AddressSpace, MemoryAddr, PAGE_SIZE, USER_PERM_EXEC, USER_PERM_READ, USER_PERM_WRITE,
    UserAddr,
};

const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];
const ELFCLASS64: u8 = 2;
const ELFDATA2LSB: u8 = 1;
const ET_EXEC: u16 = 2;
const PT_LOAD: u32 = 1;
const PF_X: u32 = 1;
const PF_W: u32 = 2;
const PF_R: u32 = 4;

fn read_u16(data: &[u8], off: usize) -> Option<u16> {
    let bytes = data.get(off..off.checked_add(2)?)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn read_u32(data: &[u8], off: usize) -> Option<u32> {
    let bytes = data.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn read_u64(data: &[u8], off: usize) -> Option<u64> {
    let bytes = data.get(off..off.checked_add(8)?)?;
    Some(u64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ]))
}

fn align_up(value: usize) -> Option<usize> {
    value.checked_add(PAGE_SIZE - 1).map(|v| v & !(PAGE_SIZE - 1))
}

fn user_perm(flags: u32) -> u8 {
    let mut perm = 0;
    if flags & PF_R != 0 {
        perm |= USER_PERM_READ;
    }
    if flags & PF_W != 0 {
        perm |= USER_PERM_WRITE;
    }
    if flags & PF_X != 0 {
        perm |= USER_PERM_EXEC;
    }
    perm
}

pub struct LoadedElf {
    pub space: AddressSpace,
    pub entry: UserAddr,
    pub brk_start: UserAddr,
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
    for index in 0..phnum {
        let ph = phoff.checked_add(index.checked_mul(phentsize)?)?;
        if read_u32(elf, ph)? != PT_LOAD {
            continue;
        }
        let flags = read_u32(elf, ph + 4)?;
        let offset = read_u64(elf, ph + 8)? as usize;
        let vaddr = read_u64(elf, ph + 16)? as usize;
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
        let mut page = page_start;
        while page < page_end {
            if !space.map_user_page(UserAddr::from_usize(page), perm | USER_PERM_WRITE) {
                return None;
            }
            page += PAGE_SIZE;
        }
        if !space.write_user(UserAddr::from_usize(vaddr), &elf[offset..file_end]) {
            return None;
        }
        page = page_start;
        while page < page_end {
            if !space.set_user_page_perm(UserAddr::from_usize(page), perm) {
                return None;
            }
            page += PAGE_SIZE;
        }
    }

    let stack_start = UserAddr::from_usize(
        USER_STACK_TOP
            .as_usize()
            .checked_sub(USER_STACK_PAGES * PAGE_SIZE)?,
    );
    let mut page = stack_start;
    while page < USER_STACK_TOP {
        if !space.map_user_page(page, USER_PERM_READ | USER_PERM_WRITE) {
            return None;
        }
        page += PAGE_SIZE;
    }

    Some(LoadedElf {
        space,
        entry,
        brk_start,
    })
}

/// Writes an initial `argc/argv/envp` frame onto the user stack.
pub fn setup_user_stack(space: &AddressSpace, argv: &[&str]) -> Option<UserAddr> {
    let base = UserAddr::from_usize(
        (USER_STACK_TOP.as_usize() - 0x100 - USER_STACK_INITIAL_OFFSET) & !0xf,
    );
    let mut string_cursor = base.checked_add(0x40)?;
    let mut pointers = Vec::new();
    for arg in argv {
        let bytes = arg.as_bytes();
        let end = string_cursor.checked_add(bytes.len() + 1)?;
        if end >= USER_STACK_TOP {
            return None;
        }
        if !space.write_user(string_cursor, bytes)
            || !space.write_user(end.sub(1), &[0])
        {
            return None;
        }
        pointers.push(string_cursor);
        string_cursor = end;
    }
    if !space.write_user(base, &(argv.len() as u64).to_le_bytes()) {
        return None;
    }
    let mut cursor = base.checked_add(8)?;
    for pointer in pointers {
        if !space.write_user(cursor, &(pointer.as_usize() as u64).to_le_bytes()) {
            return None;
        }
        cursor = cursor.checked_add(8)?;
    }
    if !space.write_user(cursor, &0u64.to_le_bytes()) {
        return None;
    }
    cursor = cursor.checked_add(8)?;
    if !space.write_user(cursor, &0u64.to_le_bytes()) {
        return None;
    }
    Some(base)
}
