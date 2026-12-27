use crate::driver::VirtioBlk;
use alloc::boxed::Box;
use core::error::Error;
use core::fmt::{self, Display, Formatter};
use ext4_view::{Ext4, Ext4Error, Ext4Read};

#[derive(Debug)]
struct BlockIoError;

impl Display for BlockIoError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "block device read failed")
    }
}

impl Error for BlockIoError {}

type BoxError = Box<dyn Error + Send + Sync + 'static>;

/// Adapts the virtio block device to the `ext4_view::Ext4Read` trait.
struct VirtioReader {
    blk: VirtioBlk,
}

impl Ext4Read for VirtioReader {
    fn read(
        &mut self,
        start_byte: u64,
        dst: &mut [u8],
    ) -> Result<(), Box<dyn Error + Send + Sync + 'static>> {
        let mut done = 0usize;
        while done < dst.len() {
            let abs = start_byte
                .checked_add(done as u64)
                .ok_or_else(|| -> BoxError { Box::new(BlockIoError) })?;
            let sector = abs / 512;
            let offset = (abs % 512) as usize;
            let remaining = dst.len() - done;
            if offset == 0 && remaining >= 512 {
                let take = core::cmp::min(remaining & !511, virtio::MAX_REQUEST_BYTES);
                self.blk
                    .read_sectors(sector, &mut dst[done..done + take])
                    .map_err(|_| -> BoxError { Box::new(BlockIoError) })?;
                done += take;
                continue;
            }
            let take = core::cmp::min(remaining, 512 - offset);
            let mut buf = [0u8; 512];
            self.blk
                .read_sectors(sector, &mut buf)
                .map_err(|_| -> BoxError { Box::new(BlockIoError) })?;
            dst[done..done + take].copy_from_slice(&buf[offset..offset + take]);
            done += take;
        }
        Ok(())
    }
}

pub fn mount(blk: VirtioBlk) -> Result<Ext4, Ext4Error> {
    Ext4::load(Box::new(VirtioReader { blk }))
}
