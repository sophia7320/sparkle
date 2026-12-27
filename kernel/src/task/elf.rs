use alloc::string::String;
use alloc::vec::Vec;
use ostd::hal::{
    ARCH_NAME, ELF_MACHINE, SIGRETURN_TRAMPOLINE_BYTES, SIGRETURN_TRAMPOLINE_VA,
    USER_STACK_INITIAL_OFFSET, USER_STACK_PAGES, USER_STACK_TOP, USER_VA_LIMIT,
};
use ostd::mm::{AddressSpace, MemoryAddr, PAGE_SIZE, UserAddr, UserPerm};

const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];

/// Returns whether `bytes` begins with the ELF magic number.
pub fn is_elf(bytes: &[u8]) -> bool {
    bytes.starts_with(&ELF_MAGIC)
}

const ELFCLASS64: u8 = 2;
const ELFDATA2LSB: u8 = 1;
const ET_EXEC: u16 = 2;
const ET_DYN: u16 = 3;
const PT_LOAD: u32 = 1;
const PT_INTERP: u32 = 3;
const PT_PHDR: u32 = 6;
const PF_X: u32 = 1;
const PF_W: u32 = 2;
const PF_R: u32 = 4;

const PIE_BASE: usize = 0x0010_0000;
const INTERP_BASE: usize = 0x2000_0000;
pub(crate) const USER_STACK_EAGER_PAGES: usize = 16;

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
    pub main_entry: UserAddr,
    pub base: UserAddr,
    pub brk_start: UserAddr,
    pub phdr: UserAddr,
    pub phentsize: u16,
    pub phnum: u16,
}

struct ImageInfo {
    entry: UserAddr,
    brk_end: UserAddr,
    phdr: UserAddr,
    phentsize: u16,
    phnum: u16,
    interp: Option<String>,
}

fn load_image(space: &mut AddressSpace, elf: &[u8], bias: usize) -> Option<ImageInfo> {
    if !is_elf(elf) || *elf.get(4)? != ELFCLASS64 || *elf.get(5)? != ELFDATA2LSB {
        return None;
    }
    let elf_type = read_u16(elf, 16)?;
    if elf_type != ET_EXEC && elf_type != ET_DYN {
        return None;
    }
    if read_u16(elf, 18)? != ELF_MACHINE {
        return None;
    }
    let entry = UserAddr::from_usize(bias.checked_add(read_u64(elf, 24)? as usize)?);
    let phoff = read_u64(elf, 32)? as usize;
    let phentsize = read_u16(elf, 54)? as usize;
    let phnum = read_u16(elf, 56)? as usize;
    if phentsize < 56 || phnum == 0 {
        return None;
    }

    let mut brk_end = 0usize;
    let mut page_perms: Vec<(usize, UserPerm)> = Vec::new();
    let mut phdr_addr = None;
    let mut first_load = None;
    let mut interp = None;
    for index in 0..phnum {
        let ph = phoff.checked_add(index.checked_mul(phentsize)?)?;
        let p_type = read_u32(elf, ph)?;
        if p_type == PT_INTERP {
            let offset = read_u64(elf, ph + 8)? as usize;
            let filesz = read_u64(elf, ph + 32)? as usize;
            let bytes = elf.get(offset..offset.checked_add(filesz)?)?;
            let end = bytes
                .iter()
                .position(|&byte| byte == 0)
                .unwrap_or(bytes.len());
            let text = core::str::from_utf8(&bytes[..end]).ok()?;
            if text.is_empty() || !text.starts_with('/') {
                return None;
            }
            interp = Some(String::from(text));
            continue;
        }
        if p_type == PT_PHDR {
            let vaddr = read_u64(elf, ph + 16)? as usize;
            phdr_addr = Some(bias.checked_add(vaddr)?);
            continue;
        }
        if p_type != PT_LOAD {
            continue;
        }
        let flags = read_u32(elf, ph + 4)?;
        let offset = read_u64(elf, ph + 8)? as usize;
        let p_vaddr = read_u64(elf, ph + 16)? as usize;
        if first_load.is_none() {
            first_load = Some((offset, p_vaddr));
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
        let vaddr = bias.checked_add(p_vaddr)?;
        let seg_end = vaddr.checked_add(memsz)?;
        let page_start = vaddr & !(PAGE_SIZE - 1);
        let page_end = align_up(seg_end)?;
        if page_start >= page_end || page_end > USER_VA_LIMIT {
            return None;
        }
        brk_end = core::cmp::max(brk_end, page_end);
        let perm = user_perm(flags);
        for page in (page_start..page_end).step_by(PAGE_SIZE) {
            if !space.map_user_page_no_flush(UserAddr::from_usize(page), perm | UserPerm::WRITE) {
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
    let phdr = match phdr_addr {
        Some(addr) => addr,
        None => {
            let (offset, p_vaddr) = first_load?;
            let delta = phoff.saturating_sub(offset);
            bias.checked_add(p_vaddr.checked_add(delta)?)?
        }
    };
    for (page, perm) in page_perms {
        if !space.set_user_page_perm_no_flush(UserAddr::from_usize(page), perm) {
            return None;
        }
    }
    Some(ImageInfo {
        entry,
        brk_end: UserAddr::from_usize(brk_end),
        phdr: UserAddr::from_usize(phdr),
        phentsize: phentsize as u16,
        phnum: phnum as u16,
        interp,
    })
}

pub fn load_elf(
    elf: &[u8],
    read_file: &mut impl FnMut(&str) -> Option<Vec<u8>>,
) -> Option<LoadedElf> {
    let elf_type = read_u16(elf, 16)?;
    let main_bias = if elf_type == ET_EXEC { 0 } else { PIE_BASE };
    let mut space = AddressSpace::new()?;
    let main = load_image(&mut space, elf, main_bias)?;
    let mut entry = main.entry;
    let mut base = UserAddr::default();
    if let Some(interp_path) = main.interp {
        let interp_bytes = read_file(&interp_path)?;
        let interp_type = read_u16(&interp_bytes, 16)?;
        let interp_bias = if interp_type == ET_DYN {
            INTERP_BASE
        } else {
            0
        };
        let interp = load_image(&mut space, &interp_bytes, interp_bias)?;
        entry = interp.entry;
        base = UserAddr::from_usize(interp_bias);
    }

    let stack_start = USER_STACK_TOP
        .as_usize()
        .checked_sub(USER_STACK_PAGES * PAGE_SIZE)?;
    let eager_pages = core::cmp::min(USER_STACK_EAGER_PAGES, USER_STACK_PAGES);
    let eager_start = USER_STACK_TOP
        .as_usize()
        .checked_sub(eager_pages * PAGE_SIZE)?;
    if eager_start < stack_start {
        return None;
    }
    for page in (eager_start..USER_STACK_TOP.as_usize()).step_by(PAGE_SIZE) {
        if !space
            .map_user_page_no_flush(UserAddr::from_usize(page), UserPerm::READ | UserPerm::WRITE)
        {
            return None;
        }
    }
    if !SIGRETURN_TRAMPOLINE_BYTES.is_empty() {
        let page = SIGRETURN_TRAMPOLINE_VA.align_down_4k();
        if !space.map_user_page_no_flush(page, UserPerm::READ | UserPerm::WRITE) {
            return None;
        }
        if !space.write_user(page, SIGRETURN_TRAMPOLINE_BYTES) {
            return None;
        }
        if !space.set_user_page_perm_no_flush(page, UserPerm::READ | UserPerm::EXEC) {
            return None;
        }
    }

    Some(LoadedElf {
        space,
        entry,
        main_entry: main.entry,
        base,
        brk_start: main.brk_end,
        phdr: main.phdr,
        phentsize: main.phentsize,
        phnum: main.phnum,
    })
}

fn fill_entropy(bytes: &mut [u8]) {
    let mut state = ostd::hal::current_time_us() ^ (bytes.as_mut_ptr() as usize as u64);
    state ^= 0x9e37_79b9_7f4a_7c15;
    for byte in bytes {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = state as u8;
    }
}

fn stack_write(space: &mut AddressSpace, addr: UserAddr, data: &[u8]) -> Option<()> {
    space.write_user(addr, data).then_some(())
}

fn stack_write_string(
    space: &mut AddressSpace,
    cursor: &mut UserAddr,
    text: &str,
) -> Option<UserAddr> {
    let bytes = text.as_bytes();
    let end = cursor.checked_add(bytes.len() + 1)?;
    if end >= USER_STACK_TOP {
        return None;
    }
    if !space.write_user(*cursor, bytes) || !space.write_user(end.sub(1), &[0]) {
        return None;
    }
    let pointer = *cursor;
    *cursor = end;
    Some(pointer)
}

/// Writes an initial `argc/argv/envp/auxv` frame onto the user stack.
pub fn setup_user_stack(loaded: &mut LoadedElf, argv: &[&str], envp: &[&str]) -> Option<UserAddr> {
    let space = &mut loaded.space;
    let base_usize = (USER_STACK_TOP
        .as_usize()
        .checked_sub(0x1000 + USER_STACK_INITIAL_OFFSET)?)
        & !0xf;
    let base = UserAddr::from_usize(base_usize);
    let env_count = envp.len().max(1);
    let pointer_words = 41 + argv.len() + env_count;
    let string_offset = (pointer_words * 8 + 15) & !15;
    let mut string_cursor = base.checked_add(string_offset.max(0x100))?;
    let mut argv_pointers = Vec::new();
    for arg in argv {
        argv_pointers.push(stack_write_string(space, &mut string_cursor, arg)?);
    }
    let execfn = if let Some(pointer) = argv_pointers.first() {
        *pointer
    } else {
        stack_write_string(space, &mut string_cursor, "/init")?
    };
    let mut env_pointers = Vec::new();
    if envp.is_empty() {
        env_pointers.push(stack_write_string(
            space,
            &mut string_cursor,
            "PATH=/sbin:/usr/sbin:/bin:/usr/bin",
        )?);
    } else {
        for var in envp {
            env_pointers.push(stack_write_string(space, &mut string_cursor, var)?);
        }
    }
    let platform_pointer = stack_write_string(space, &mut string_cursor, ARCH_NAME)?;
    let mut random_bytes = [0u8; 16];
    fill_entropy(&mut random_bytes);
    let random_end = string_cursor.checked_add(random_bytes.len())?;
    if random_end >= USER_STACK_TOP {
        return None;
    }
    stack_write(space, string_cursor, &random_bytes)?;
    let random_pointer = string_cursor;
    string_cursor = random_end;

    if !space.write_user(base, &(argv.len() as u64).to_le_bytes()) {
        return None;
    }
    let mut cursor = base.checked_add(8)?;
    for pointer in &argv_pointers {
        stack_write(space, cursor, &(pointer.as_usize() as u64).to_le_bytes())?;
        cursor = cursor.checked_add(8)?;
    }
    stack_write(space, cursor, &0u64.to_le_bytes())?;
    cursor = cursor.checked_add(8)?;
    for pointer in &env_pointers {
        stack_write(space, cursor, &(pointer.as_usize() as u64).to_le_bytes())?;
        cursor = cursor.checked_add(8)?;
    }
    stack_write(space, cursor, &0u64.to_le_bytes())?;
    cursor = cursor.checked_add(8)?;

    let auxv = [
        (3u64, loaded.phdr.as_usize() as u64),
        (4, u64::from(loaded.phentsize)),
        (5, u64::from(loaded.phnum)),
        (6, PAGE_SIZE as u64),
        (7, loaded.base.as_usize() as u64),
        (8, 0),
        (9, loaded.main_entry.as_usize() as u64),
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
        stack_write(space, cursor, &key.to_le_bytes())?;
        cursor = cursor.checked_add(8)?;
        stack_write(space, cursor, &value.to_le_bytes())?;
        cursor = cursor.checked_add(8)?;
    }
    stack_write(space, cursor, &0u64.to_le_bytes())?;
    cursor = cursor.checked_add(8)?;
    stack_write(space, cursor, &0u64.to_le_bytes())?;
    let _ = string_cursor;
    Some(base)
}
