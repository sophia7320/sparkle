//! 物理帧缓存与帧数取整的 Verus 证明模型。
//!
//! 对应源码：`ostd/src/mm/frame.rs`
//! - `FrameCache::new`/`take`/`put`（容量 `FRAME_CACHE_CAPACITY = 256`，默认
//!   `SPARKLE_FRAME_CACHE_PAGES = 256`）。
//! - `FrameTracker::alloc` 的 `pages == 0` 拒绝与 `checked_next_power_of_two`
//!   取整；`size = pages * PAGE_SIZE`。
//! - `Drop` 仅在 `pages == 1` 时尝试放入缓存，满缓存时回退 `free_pages`。
//!
//! 使用 `u64` 建模 64 位目标上的页号/页数；缓存容量用 `usize` 与源码一致。
//! `pages` 用 `Vec<u64>` 表示栈式缓存，等价于源码的 `pages[len]` 数组 + `len`。

use vstd::prelude::*;

verus! {

const FRAME_CACHE_CAPACITY: usize = 256;
const FRAME_CACHE_CAPACITY_U64: u64 = 256;
const PAGE_SIZE: u64 = 4096;
const MAX_POWER: u64 = 9223372036854775808;

proof fn lemma_pow2_le_max(p: u64)
    requires
        p != 0,
        (p & ((p - 1) as u64)) == 0,
    ensures
        p <= 9223372036854775808,
{
    assert(p <= 9223372036854775808) by(bit_vector)
        requires
            p != 0,
            (p & ((p - 1) as u64)) == 0;
}

/// 帧缓存模型：栈顶为最近 `put` 的页号。
struct FrameCache {
    pages: Vec<u64>,
    capacity: usize,
}

impl FrameCache {
    fn new(capacity: usize) -> (cache: Self)
        ensures
            cache.pages@.len() == 0,
            cache.capacity == capacity,
    {
        Self {
            pages: Vec::new(),
            capacity,
        }
    }

    /// 对应 `FrameCache::take`：空缓存返回 `None`，否则弹出栈顶页号。
    fn take(&mut self) -> (res: Option<u64>)
        requires
            old(self).pages@.len() <= old(self).capacity,
        ensures
            final(self).capacity == old(self).capacity,
            match res {
                Some(pfn) => {
                    old(self).pages@.len() > 0 && pfn == old(self).pages@[old(self).pages@.len()
                        - 1] && final(self).pages@.len() == old(self).pages@.len() - 1
                        && final(self).pages@ == old(self).pages@.subrange(
                        0,
                        old(self).pages@.len() - 1,
                    )
                },
                None => old(self).pages@.len() == 0 && final(self).pages@ == old(self).pages@,
            },
    {
        if self.pages.is_empty() {
            return None;
        }
        self.pages.pop()
    }

    /// 对应 `FrameCache::put`：缓存未满时压入页号并返回 `true`，否则返回
    /// `false` 且不修改缓存。
    fn put(&mut self, pfn: u64) -> (res: bool)
        requires
            old(self).pages@.len() <= old(self).capacity,
            old(self).capacity <= FRAME_CACHE_CAPACITY,
        ensures
            final(self).capacity == old(self).capacity,
            match res {
                true => {
                    old(self).pages@.len() < old(self).capacity && final(self).pages@.len()
                        == old(self).pages@.len() + 1 && final(self).pages@[final(self).pages@.len()
                        - 1] == pfn && final(self).pages@.subrange(
                        0,
                        old(self).pages@.len() as int,
                    ) == old(self).pages@
                },
                false => old(self).pages@.len() == old(self).capacity && final(self).pages@
                    == old(self).pages@,
            },
    {
        if self.pages.len() >= self.capacity {
            return false;
        }
        self.pages.push(pfn);
        true
    }

    /// 对应 `FrameCache::take` 后 `PhysAddr::from_usize(pfn * PAGE_SIZE)`。
    fn take_phys(&mut self) -> (res: Option<u64>)
        requires
            old(self).pages@.len() <= old(self).capacity,
            old(self).capacity <= FRAME_CACHE_CAPACITY,
            forall|i: int| 0 <= i < old(self).pages@.len() ==> old(self).pages@[i]
                <= u64::MAX / PAGE_SIZE,
        ensures
            final(self).capacity == old(self).capacity,
            match res {
                Some(phys) => {
                    old(self).pages@.len() > 0 && (phys as int) == (old(self).pages@[old(self).pages@.len()
                        - 1] as int) * (PAGE_SIZE as int) && (phys as int) <= u64::MAX as int
                        && final(self).pages@.len() == old(self).pages@.len() - 1
                        && final(self).pages@ == old(self).pages@.subrange(
                        0,
                        old(self).pages@.len() - 1,
                    )
                },
                None => old(self).pages@.len() == 0 && final(self).pages@ == old(self).pages@,
            },
    {
        let Some(pfn) = self.take() else {
            return None;
        };
        proof {
            assert(pfn <= u64::MAX / PAGE_SIZE);
        }
        Some(pfn * PAGE_SIZE)
    }
}

/// 对应 `pages.checked_next_power_of_two()`：0 或溢出返回 `None`；
/// 成功值 `>= pages`、为 2 的幂，且是满足条件的最小幂（`p == 1 || p/2 < pages`）。
fn next_power_of_two_checked(pages: u64) -> (res: Option<u64>)
    ensures
        match res {
            Some(p) => {
                pages > 0 && p >= pages && (p & ((p - 1) as u64)) == 0 && (p == 1 || p / 2
                    < pages)
            },
            None => pages == 0 || pages > 9223372036854775808,
        },
{
    if pages == 0 {
        return None;
    }
    let mut p: u64 = 1;
    proof {
        assert((p & ((p - 1) as u64)) == 0) by(bit_vector)
            requires
                p == 1;
    }
    while p < pages
        invariant
            pages > 0,
            1 <= p <= 9223372036854775808,
            (p & ((p - 1) as u64)) == 0,
            p == 1 || p / 2 < pages,
        decreases (u64::MAX - p),
    {
        if p == 9223372036854775808 {
            proof {
                assert(p < pages);
            }
            return None;
        }
        proof {
            assert(p <= u64::MAX / 2) by(nonlinear_arith)
                requires
                    p < 9223372036854775808,
                    (u64::MAX as int) == 18446744073709551615;
        }
        let next = p * 2;
        proof {
            assert(next == p << 1) by(bit_vector)
                requires
                    p <= u64::MAX / 2,
                    next == p * 2;
            assert(next > p);
            assert((next & ((next - 1) as u64)) == 0) by(bit_vector)
                requires
                    p >= 1,
                    (p & ((p - 1) as u64)) == 0,
                    next == p << 1;
            lemma_pow2_le_max(next);
            assert(next <= 9223372036854775808);
            assert(next / 2 == p);
            assert(next / 2 < pages);
        }
        p = next;
    }
    Some(p)
}

/// 对应 `FrameTracker::alloc` 的页数处理：0 拒绝、否则向上取整为 2 的幂。
fn round_frame_pages(pages: u64) -> (res: Option<u64>)
    ensures
        match res {
            Some(rounded) => {
                pages > 0 && rounded >= pages && (rounded & ((rounded - 1) as u64)) == 0
                    && (rounded == 1 || rounded / 2 < pages)
            },
            None => pages == 0 || pages > 9223372036854775808,
        },
{
    next_power_of_two_checked(pages)
}

/// 定理：单页帧（`pages == 1`）取整后仍为 1，是唯一会查询缓存的路径。
fn verify_single_page_cache_path(cache: &mut FrameCache) -> (ok: bool)
    requires
        old(cache).pages@.len() <= old(cache).capacity,
        old(cache).capacity <= FRAME_CACHE_CAPACITY,
        forall|i: int| 0 <= i < old(cache).pages@.len() ==> old(cache).pages@[i]
            <= u64::MAX / PAGE_SIZE,
    ensures
        ok,
{
    let rounded = round_frame_pages(1);
    proof {
        match rounded {
            Some(r) => {
                lemma_pow2_le_max(r);
                assert(r >= 1);
                assert((r & ((r - 1) as u64)) == 0);
                assert(r == 1 || r / 2 < 1);
                if r != 1 {
                    assert(r >= 2);
                    assert(r / 2 >= 1) by(nonlinear_arith)
                        requires
                            r >= 2,
                            r <= 9223372036854775808;
                    assert(false);
                }
                assert(r == 1);
            }
            None => {
                assert(1 > 9223372036854775808);
                assert(false);
            }
        }
        assert(rounded == Some(1));
    }
    let _hit = cache.take_phys();
    let multi = round_frame_pages(2);
    proof {
        match multi {
            Some(r) => {
                lemma_pow2_le_max(r);
                assert(r >= 2);
                assert((r & ((r - 1) as u64)) == 0);
                assert(r == 1 || r / 2 < 2);
                if r != 1 {
                    assert(r / 2 < 2);
                    assert(r / 2 == 1) by(nonlinear_arith)
                        requires
                            r >= 2,
                            r / 2 < 2,
                            r <= 9223372036854775808;
                }
                assert(r == 2) by {
                    assert(r != 1);
                    assert(r / 2 == 1);
                    assert(r != 3) by(bit_vector)
                        requires
                            (r & ((r - 1) as u64)) == 0;
                    assert(r <= 3) by(nonlinear_arith)
                        requires
                            r / 2 == 1;
                    assert(r == 2);
                }
            }
            None => {
                assert(2 > 9223372036854775808);
                assert(false);
            }
        }
        assert(multi == Some(2));
    }
    true
}

/// 定理：缓存 `put` 后可被 `take` 原样取回（栈式 LIFO），且容量不越界。
fn verify_cache_roundtrip(cache: &mut FrameCache, pfn: u64) -> (ok: bool)
    requires
        old(cache).pages@.len() < old(cache).capacity,
        old(cache).capacity <= FRAME_CACHE_CAPACITY,
        old(cache).pages@.len() <= old(cache).capacity,
        pfn <= u64::MAX / PAGE_SIZE,
        forall|i: int| 0 <= i < old(cache).pages@.len() ==> old(cache).pages@[i]
            <= u64::MAX / PAGE_SIZE,
    ensures
        ok,
        final(cache).pages@.len() == old(cache).pages@.len(),
        final(cache).capacity == old(cache).capacity,
{
    let ghost before = cache.pages@;
    let put_ok = cache.put(pfn);
    proof {
        assert(put_ok);
        assert(cache.pages@.len() == before.len() + 1);
        assert(cache.pages@.subrange(0, before.len() as int) == before);
        assert(cache.pages@[before.len() as int] == pfn);
        assert forall|i: int| 0 <= i < cache.pages@.len() implies cache.pages@[i]
            <= u64::MAX / PAGE_SIZE by {
            if i < before.len() {
                assert(cache.pages@[i] == before[i]);
            } else {
                assert(i == before.len());
                assert(cache.pages@[i] == pfn);
            }
        }
    }
    let ghost mid = cache.pages@;
    let got = cache.take_phys();
    proof {
        assert(got == Some((pfn * PAGE_SIZE) as u64));
        assert(mid.len() == before.len() + 1);
        assert(mid.subrange(0, before.len() as int) == before);
        assert(mid[before.len() as int] == pfn);
        assert(cache.pages@ == mid.subrange(0, mid.len() - 1));
        assert(cache.pages@.len() == before.len());
        assert(cache.pages@ == before);
    }
    put_ok && got == Some(pfn * PAGE_SIZE)
}

/// 定理：`FrameCache::put` 满缓存返回 `false` 且不丢数据，未满时 `put`+`take`
/// 保持内容不变。
fn verify_capacity_bounds(cache: &mut FrameCache) -> (ok: bool)
    requires
        old(cache).pages@.len() <= old(cache).capacity,
        old(cache).capacity <= FRAME_CACHE_CAPACITY,
    ensures
        ok,
        final(cache).pages@.len() == old(cache).pages@.len(),
        final(cache).capacity == old(cache).capacity,
{
    let len_before = cache.pages.len();
    let full = cache.pages.len() == cache.capacity;
    let res_full = cache.put(0);
    if full {
        proof {
            assert(!res_full);
            assert(cache.pages@ == old(cache).pages@);
        }
    } else {
        proof {
            assert(res_full);
            assert(cache.pages@.len() == old(cache).pages@.len() + 1);
        }
        let got = cache.take();
        proof {
            assert(got == Some(0));
            assert(cache.pages@ == old(cache).pages@);
        }
    }
    let _ = len_before;
    true
}

/// 定理：`free_pages` 对零页或未对齐地址直接返回，不下发释放。
fn verify_free_pages_guard(addr: u64, count: u64) -> (ok: bool)
    ensures
        ok == (count != 0 && addr % PAGE_SIZE == 0),
{
    !(count == 0 || addr % PAGE_SIZE != 0)
}

fn main() {}

} // verus!
