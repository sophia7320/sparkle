//! DMA/MMIO 布局与访问边界检查的 Verus 证明模型。
//!
//! 对应源码：
//! - `ostd/src/dma.rs::alloc_layout` / `DmaBuffer::alloc` / `check` / `check_aligned`
//! - `ostd/src/mmio.rs::MmioRegion::new` / `check` / `check_aligned`
//!
//! 使用 `u64` 建模 64 位目标上的 `usize` 地址/长度；默认 DMA 池大小
//! `DMA_POOL_KB = 64`，即 `POOL_SIZE = 65536` 字节。
//!
//! 证明内容：
//! 1. `alloc_layout` 只接受非零 2 的幂对齐；成功结果的 `aligned` 对齐到
//!    `align`、`aligned >= offset`、`end = aligned + size` 不溢出且不越过池尾；
//! 2. 缓冲 pool 的 bump 分配单调前进、不越池、成功分配区间不重叠；
//! 3. `check` 的 `offset <= len && len - offset >= size` 判定与
//!    `offset + size <= len` 等价且不会下溢；`check_aligned` 额外保证 `offset`
//!    与基址对齐。

use vstd::arithmetic::div_mod::*;
use vstd::prelude::*;

verus! {

const POOL_SIZE: u64 = 64 * 1024;

/// 与 `u64::is_power_of_two` 等价的判定。
fn is_power_of_two(value: u64) -> (ok: bool)
    ensures
        ok == (value != 0 && (value & ((value - 1) as u64)) == 0),
{
    value != 0 && (value & (value - 1)) == 0
}

/// 对应 `dma::alloc_layout(offset, size, align)`，池上界参数化为 `pool_size`。
fn alloc_layout(
    offset: u64,
    size: u64,
    align: u64,
    pool_size: u64,
) -> (res: Option<(u64, u64)>)
    ensures
        match res {
            Some((aligned, end)) => {
                align != 0 && (align & ((align - 1) as u64)) == 0 && aligned % align == 0
                    && aligned >= offset && (aligned - offset) < align && end == aligned + size
                    && end <= pool_size && (aligned as int) + (size as int) <= u64::MAX as int
                    && (end as int) == (aligned as int) + (size as int)
            },
            None => true,
        },
{
    if align == 0 || !is_power_of_two(align) {
        return None;
    }
    let rem = offset % align;
    let pad = if rem == 0 {
        0
    } else {
        align - rem
    };
    proof {
        assert(rem < align);
        assert(pad < align);
        assert(pad == 0 || pad == align - rem);
    }
    let aligned = match offset.checked_add(pad) {
        Some(value) => value,
        None => return None,
    };
    proof {
        assert(aligned == offset + pad);
        assert(aligned >= offset);
        assert(aligned - offset < align);
        if pad == 0 {
            assert(offset % align == 0);
            assert(aligned % align == 0);
        } else {
            assert(pad == align - rem);
            lemma_fundamental_div_mod(offset as int, align as int);
            let q = (offset as int) / (align as int);
            assert((offset as int) == (align as int) * q + (rem as int));
            assert((aligned as int) == (offset as int) + (pad as int));
            assert((aligned as int) == (align as int) * (q + 1)) by(nonlinear_arith)
                requires
                    align > 0,
                    0 <= rem < align,
                    aligned as int == offset as int + pad as int,
                    pad as int == align as int - rem as int,
                    offset as int == align as int * q + rem;
            lemma_mod_multiples_basic(q + 1, align as int);
            assert((aligned as int) % (align as int) == 0);
            assert(aligned % align == 0);
        }
    }
    let end = match aligned.checked_add(size) {
        Some(value) => value,
        None => return None,
    };
    if end > pool_size {
        return None;
    }
    Some((aligned, end))
}

/// 定理：零对齐和低于 2 的幂对齐被拒绝。
fn verify_invalid_align_rejected(offset: u64, size: u64, align: u64) -> (ok: bool)
    requires
        align == 0 || (align & ((align - 1) as u64)) != 0,
    ensures
        ok,
{
    let res = alloc_layout(offset, size, align, POOL_SIZE);
    proof {
        assert(res.is_none());
    }
    res.is_none()
}

/// 定理：池尾之后/跨越池尾的分配被拒绝。
fn verify_pool_overflow_rejected(offset: u64, size: u64, align: u64) -> (ok: bool)
    requires
        align != 0,
        (align & ((align - 1) as u64)) == 0,
        offset % align == 0,
        (offset as int) + (size as int) > POOL_SIZE as int,
        (offset as int) + (size as int) <= u64::MAX as int,
    ensures
        ok,
{
    let res = alloc_layout(offset, size, align, POOL_SIZE);
    proof {
        assert(res.is_none());
    }
    res.is_none()
}

/// 建模 `DmaBuffer::check` / `MmioRegion::check` 的边界判定。
fn bounds_check(offset: u64, len: u64, size: u64) -> (ok: bool)
    ensures
        ok == (offset <= len && len - offset >= size),
        ok ==> (offset as int) + (size as int) <= (len as int) && offset <= len,
        !ok ==> offset > len || (offset <= len && len - offset < size),
{
    if offset > len {
        return false;
    }
    if size <= len - offset {
        proof {
            assert((offset as int) + (size as int) <= (len as int));
        }
        true
    } else {
        false
    }
}

/// 建模 `check_aligned`：边界 + 访问偏移对齐 + 基址对齐。
fn bounds_check_aligned(
    base: u64,
    offset: u64,
    len: u64,
    size: u64,
    align: u64,
) -> (ok: bool)
    requires
        align > 0,
    ensures
        ok ==> {
            && offset <= len
            && (offset as int) + (size as int) <= (len as int)
            && offset % align == 0
            && base % align == 0
        },
{
    if !bounds_check(offset, len, size) {
        return false;
    }
    if offset % align != 0 || base % align != 0 {
        return false;
    }
    true
}

/// DMA bump 池抽象：成功分配推进 `next`，区间单调不重叠且不越过池尾。
struct BumpPool {
    next: u64,
    pool_size: u64,
}

fn bump_alloc(pool: &mut BumpPool, size: u64, align: u64) -> (res: Option<(u64, u64)>)
    requires
        old(pool).next <= old(pool).pool_size,
    ensures
        match res {
            Some((aligned, end)) => {
                aligned >= old(pool).next && end == aligned + size && end <= final(pool).pool_size
                    && final(pool).next == end && final(pool).pool_size == old(pool).pool_size
                    && aligned % align == 0 && align != 0 && (align & ((align - 1) as u64)) == 0
            },
            None => final(pool).next == old(pool).next && final(pool).pool_size
                == old(pool).pool_size,
        },
{
    let offset = pool.next;
    let pool_size = pool.pool_size;
    let Some((aligned, end)) = alloc_layout(offset, size, align, pool_size) else {
        return None;
    };
    proof {
        assert(aligned >= offset);
        assert(end == aligned + size);
    }
    pool.next = end;
    Some((aligned, end))
}

/// 定理：MMIO 基址 8 字节对齐条件与偏移 8 字节对齐检查。
fn verify_mmio_alignment(base: u64, offset: u64, len: u64) -> (ok: bool)
    requires
        base % 8 == 0,
        offset <= len,
    ensures
        ok ==> (offset as int) + 8 <= (len as int) && offset % 8 == 0,
{
    bounds_check_aligned(base, offset, len, 8, 8)
}

/// 定理：默认池上成功分配的 size 不超过池大小。
fn verify_default_pool_layout(offset: u64, size: u64, align: u64) -> (ok: bool)
    ensures
        ok ==> size <= 65536,
{
    match alloc_layout(offset, size, align, POOL_SIZE) {
        Some((aligned, end)) => {
            proof {
                assert(aligned <= end);
                assert(end <= 65536);
            }
            true
        }
        None => false,
    }
}

fn main() {}

} // verus!
