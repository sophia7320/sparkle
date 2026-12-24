use ext4_view::{Ext4, Ext4Error};
use sparkle_kernel::driver::{VirtioBlk, probe_block};
use sparkle_console::println;

const EXT4_SUPERBLOCK_MAGIC: u16 = 0xEF53;
const EXT4_MAGIC_OFFSET: usize = 0x438;

pub fn run_ext4_smoke(mount: fn(VirtioBlk) -> Result<Ext4, Ext4Error>) {
    let Some(blk) = probe_block() else {
        println!("virtio-blk: not found");
        return;
    };
    run_ext4_smoke_with(blk, mount);
}

pub(crate) fn run_ext4_smoke_with(
    mut blk: VirtioBlk,
    mount: fn(VirtioBlk) -> Result<Ext4, Ext4Error>,
) {
    let capacity = blk.capacity_sectors();
    println!("virtio-blk: capacity {} sectors", capacity);

    let mut buf = [0u8; 4096];
    match blk.read_sectors(0, &mut buf) {
        Ok(()) => {
            let magic = u16::from_le_bytes([buf[EXT4_MAGIC_OFFSET], buf[EXT4_MAGIC_OFFSET + 1]]);
            if magic == EXT4_SUPERBLOCK_MAGIC {
                println!("ext4 superblock: OK");
            } else {
                println!("ext4 superblock: unexpected magic {:#06x}", magic);
                return;
            }
        }
        Err(err) => {
            println!("virtio-blk: read error {:?}", err);
            return;
        }
    }

    run_ext4_smoke_inner(blk, mount);
}

fn run_ext4_smoke_inner(
    blk: VirtioBlk,
    mount: fn(VirtioBlk) -> Result<Ext4, Ext4Error>,
) {
    let filesystem = match mount(blk) {
        Ok(filesystem) => filesystem,
        Err(err) => {
            println!("ext4 mount: failed: {err}");
            return;
        }
    };
    println!("ext4 mount: OK");

    match filesystem.read_dir("/") {
        Ok(entries) => {
            let mut count = 0usize;
            for entry in entries {
                match entry {
                    Ok(entry) => {
                        count += 1;
                        if count <= 16 {
                            println!("ext4 root: {}", entry.path().display());
                        }
                    }
                    Err(err) => {
                        println!("ext4 read_dir error: {err}");
                        return;
                    }
                }
            }
            println!("ext4 root entries: {count}");
        }
        Err(err) => println!("ext4 read_dir failed: {err}"),
    }

    match filesystem.exists("/basic/hello.txt") {
        Ok(true) => match filesystem.read("/basic/hello.txt") {
            Ok(data) => {
                if data.as_slice() == b"sparkle-ext4-ok\n" {
                    println!("ext4 read: OK");
                } else {
                    println!("ext4 read: mismatch ({} bytes)", data.len());
                }
            }
            Err(err) => println!("ext4 read failed: {err}"),
        },
        Ok(false) => {}
        Err(err) => println!("ext4 exists failed: {err}"),
    }
}
