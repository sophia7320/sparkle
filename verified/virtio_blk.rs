//! virtio-blk 扇区请求校验与请求缓冲布局的 Verus 证明模型。
//!
//! 对应源码：`virtio/src/blk.rs`
//! - `validate_request(sector, len, capacity)`：`len == 0` 直接成功（不检查
//!   sector/capacity）；非零要求 `len % SECTOR_SIZE == 0 && len <= MAX_REQUEST_BYTES`；
//!   然后 `count = len / 512`，`sector.checked_add(count)` 不溢出且
//!   `end <= capacity`。
//! - 请求缓冲布局：header @0（16 字节）、data @512（最多 4096 字节，结束
//!   <=4608）、status @4608（1 字节）均在 `REQUEST_BUFFER_SIZE = 8192` 内且
//!   不重叠；请求使用描述符索引 0/1/2（`< QUEUE_SIZE = 16`）。
//!
//! 模型不建模 DMA 读写、队列 submit/wait_used、设备状态协商与传输实现。

use vstd::prelude::*;

verus! {

const SECTOR_SIZE: u64 = 512;
const MAX_REQUEST_BYTES: u64 = 4096;
const REQUEST_BUFFER_SIZE: u64 = 8192;
const HEADER_OFFSET: u64 = 0;
const HEADER_SIZE: u64 = 16;
const DATA_OFFSET: u64 = 512;
const STATUS_OFFSET: u64 = 4608;
const STATUS_SIZE: u64 = 1;
const QUEUE_SIZE: u64 = 16;
const REQUEST_DESCRIPTORS: u64 = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockError {
    InvalidArgument,
    OutOfRange,
    Io,
    Timeout,
}

/// 对应 `validate_request`。
fn validate_request(sector: u64, len: u64, capacity: u64) -> (res: Result<(), BlockError>)
    ensures
        (len == 0) ==> res == Ok(()),
        (len > 0 && len % 512 == 0 && len <= 4096 && (sector as int) + ((len / 512) as int)
            <= (capacity as int) && (sector as int) + ((len / 512) as int) <= (u64::MAX as int))
            ==> res == Ok(()),
        (len > 0 && (len % 512 != 0 || len > 4096)) ==> res == Err(BlockError::InvalidArgument),
        (len > 0 && len % 512 == 0 && len <= 4096 && ((sector as int) + ((len / 512) as int)
            > (capacity as int) || (sector as int) + ((len / 512) as int) > (u64::MAX as int)))
            ==> res == Err(BlockError::OutOfRange),
        (res == Ok(()) && len > 0) ==> (len % 512 == 0 && len <= 4096 && (sector as int) + (
        (len / 512) as int) <= (capacity as int) && (sector as int) + ((len / 512) as int)
            <= (u64::MAX as int)),
        (res == Err(BlockError::InvalidArgument)) ==> (len > 0 && (len % 512 != 0 || len > 4096)),
        (res == Err(BlockError::OutOfRange)) ==> (len > 0 && len % 512 == 0 && len <= 4096
            && ((sector as int) + ((len / 512) as int) > (capacity as int) || (sector as int) + (
        (len / 512) as int) > (u64::MAX as int))),
        res != Err(BlockError::Io),
        res != Err(BlockError::Timeout),
{
    if len == 0 {
        return Ok(());
    }
    if len % SECTOR_SIZE != 0 || len > MAX_REQUEST_BYTES {
        return Err(BlockError::InvalidArgument);
    }
    let count = (len / SECTOR_SIZE) as u64;
    let Some(end) = sector.checked_add(count) else {
        return Err(BlockError::OutOfRange);
    };
    if end > capacity {
        return Err(BlockError::OutOfRange);
    }
    proof {
        assert((end as int) == (sector as int) + (count as int));
        assert((count as int) == ((len / SECTOR_SIZE) as int));
    }
    Ok(())
}

/// 请求缓冲各区域偏移布局。
#[derive(Clone, Copy, PartialEq, Eq)]
struct RequestLayout {
    header_start: u64,
    header_end: u64,
    data_start: u64,
    data_end: u64,
    status_start: u64,
    status_end: u64,
}

/// 对应 `VirtioBlk::submit` 对 DATA_OFFSET/STATUS_OFFSET 与 `len` 的使用。
fn request_layout(len: u64) -> (layout: RequestLayout)
    requires
        len > 0 && len <= 4096 && len % 512 == 0,
    ensures
        layout.header_start == 0,
        layout.header_end == 16,
        layout.data_start == 512,
        layout.data_end as int == 512 + (len as int),
        layout.status_start == 4608,
        layout.status_end == 4609,
        // 三段互不重叠且都在请求缓冲内。
        layout.header_end <= layout.data_start,
        layout.data_end <= layout.status_start,
        layout.status_end <= 8192,
        layout.header_end <= 8192,
        layout.data_end <= 8192,
        // 请求描述符数量 3 小于队列大小 16。
        3 <= 16,
{
    let header_start = HEADER_OFFSET;
    let header_end = HEADER_OFFSET + HEADER_SIZE;
    let data_start = DATA_OFFSET;
    let data_end = DATA_OFFSET + len;
    let status_start = STATUS_OFFSET;
    let status_end = STATUS_OFFSET + STATUS_SIZE;
    proof {
        assert(header_end == 16);
        assert(header_start == 0);
        assert(data_start == 512);
        assert(data_end == data_start + len);
        assert((data_end as int) == 512 + (len as int));
        assert(data_end <= 4608) by(nonlinear_arith)
            requires
                len <= 4096,
                (data_end as int) == 512 + (len as int);
        assert(status_start == 4608);
        assert(status_end == 4609);
        assert(status_end <= REQUEST_BUFFER_SIZE);
        assert(header_end <= data_start);
        assert(data_end <= status_start);
        assert(header_end <= REQUEST_BUFFER_SIZE);
        assert(data_end <= REQUEST_BUFFER_SIZE);
    }
    RequestLayout {
        header_start,
        header_end,
        data_start,
        data_end,
        status_start,
        status_end,
    }
}

/// 定理：validate_request 边界与具体用例（零长度、非扇区对齐、超限、容量边界、
/// sector 加法溢出）。
fn verify_validate_request_cases() -> (ok: bool)
    ensures
        ok,
{
    let zero = validate_request(9223372036854775808, 0, 0);
    let aligned = validate_request(0, 512, 8);
    let unaligned = validate_request(0, 513, 8);
    let too_big = validate_request(0, 4097, 8);
    let over_cap = validate_request(8, 512, 8);
    let overflow = validate_request(u64::MAX, 512, u64::MAX);
    let edge_ok = validate_request(7, 512, 8);
    proof {
        assert(zero == Ok(()));
        assert(unaligned == Err(BlockError::InvalidArgument));
        assert(too_big == Err(BlockError::InvalidArgument));
        assert(over_cap == Err(BlockError::OutOfRange));
        assert(overflow == Err(BlockError::OutOfRange));
        match edge_ok {
            Ok(()) => {
                assert(7 + 1 <= 8);
            }
            Err(_) => {
                assert(false);
            }
        }
        match aligned {
            Ok(()) => {}
            Err(_) => {}
        }
    }
    true
}

/// 定理：最大合法请求（4096 字节）的布局仍在请求缓冲内且不与 status 重叠。
fn verify_max_request_layout() -> (ok: bool)
    ensures
        ok,
{
    let layout = request_layout(4096);
    proof {
        assert(layout.header_start == 0);
        assert(layout.header_end == 16);
        assert(layout.data_start == 512);
        assert(layout.data_end == 4608);
        assert(layout.status_start == 4608);
        assert(layout.status_end == 4609);
        assert(layout.data_end == layout.status_start);
        assert(layout.status_end <= 8192);
    }
    true
}

fn main() {}

} // verus!
