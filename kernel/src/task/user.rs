use ostd::hal::{
    ELF_MACHINE, USER_STACK_INITIAL_OFFSET, USER_STACK_PAGES, USER_STACK_TOP,
};
use ostd::mm::{
    AddressSpace, PAGE_SIZE, USER_PERM_EXEC, USER_PERM_READ, USER_PERM_WRITE, enter_user,
};
use sparkle_console::println;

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

fn load_elf(elf: &[u8]) -> Option<(AddressSpace, usize)> {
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
    let entry = read_u64(elf, 24)? as usize;
    let phoff = read_u64(elf, 32)? as usize;
    let phentsize = read_u16(elf, 54)? as usize;
    let phnum = read_u16(elf, 56)? as usize;
    if phentsize < 56 {
        return None;
    }

    let mut space = AddressSpace::new()?;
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
        if page_start >= page_end || page_end > (1usize << 39) {
            return None;
        }
        let perm = user_perm(flags);
        let mut page = page_start;
        while page < page_end {
            if !space.map_user_page(page, perm | USER_PERM_WRITE) {
                return None;
            }
            page += PAGE_SIZE;
        }
        if !space.write_user(vaddr, &elf[offset..file_end]) {
            return None;
        }
        page = page_start;
        while page < page_end {
            if !space.set_user_page_perm(page, perm) {
                return None;
            }
            page += PAGE_SIZE;
        }
    }

    let stack_start = USER_STACK_TOP.checked_sub(USER_STACK_PAGES * PAGE_SIZE)?;
    let mut page = stack_start;
    while page < USER_STACK_TOP {
        if !space.map_user_page(page, USER_PERM_READ | USER_PERM_WRITE) {
            return None;
        }
        page += PAGE_SIZE;
    }

    Some((space, entry))
}

fn fail(message: &str) -> ! {
    println!("user smoke: FAILED: {message}");
    crate::hal::exit(1)
}

pub fn run_user_test() -> ! {
    let Some(blk) = virtio::probe_block() else {
        fail("virtio-blk device not found");
    };
    let filesystem = match crate::fs::mount(blk) {
        Ok(filesystem) => filesystem,
        Err(err) => {
            println!("user smoke: ext4 mount failed: {err}");
            crate::hal::exit(1)
        }
    };
    #[cfg(feature = "basic-test")]
    let test_path = "/basic/getpid";
    #[cfg(not(feature = "basic-test"))]
    let test_path = "/basic/hello";
    let elf = match filesystem.read(test_path) {
        Ok(elf) => elf,
        Err(err) => {
            println!("user smoke: read {} failed: {err}", test_path);
            crate::hal::exit(1)
        }
    };
    let (space, entry) = match load_elf(&elf) {
        Some(loaded) => loaded,
        None => fail("invalid ELF or mapping failed"),
    };
    println!("user smoke: entering U-mode at {:#x}", entry);
    enter_user(&space, entry, USER_STACK_TOP - USER_STACK_INITIAL_OFFSET)
}
