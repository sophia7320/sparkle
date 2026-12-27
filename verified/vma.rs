//! 用户地址空间 VMA 查询、重叠检测、gap 计算与区间切分的 Verus 证明模型。
//!
//! 对应源码：`kernel/src/task/process.rs`
//! - `MmState::vma_perm`：查找覆盖 `page` 的 VMA 权限（`start <= page < end`）。
//! - `MmState::overlaps`：BTreeMap 范围扫描 `key.max(start) < end && vma.end > start`
//!   判断 `[start,end)` 是否存在重叠 VMA。
//! - `gaps_in`：按排序 VMA 扫描 `[start,end)` 之间的空洞；`cursor` 单调推进。
//! - `remove_vmas_range` / `set_vma_perms`：对重叠 VMA 按 `[start,end)` 切分为
//!   左侧保留、重叠段（修改权限或删除）、右侧保留。
//! - `map_lazy_page` 权限规则：`need == READ` 时允许 `READ` 或 `WRITE`；
//!   其他 need 需要精确包含对应位；空权限拒绝。
//!
//! 模型用 `Vec<Vma>`（按 start 升序）抽象 BTreeMap；不建模 resident BTreeSet、
//! AddressSpace 映射调用、页表锁与 lazy allocation 的实际页分配。

use vstd::prelude::*;

verus! {

const PERM_READ: u8 = 1;
const PERM_WRITE: u8 = 2;
const PERM_EXEC: u8 = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Vma {
    start: u64,
    end: u64,
    perm: u8,
}

spec fn vma_wellformed(vma: Vma) -> bool {
    vma.start < vma.end
}

spec fn vmas_sorted(vmas: Seq<Vma>) -> bool {
    forall|i: int, j: int| 0 <= i < j < vmas.len() ==> vmas[i].start <= vmas[j].start
}

spec fn vmas_wellformed(vmas: Seq<Vma>) -> bool {
    forall|i: int| 0 <= i < vmas.len() ==> vma_wellformed(vmas[i])
}

/// 权限位判断（用算术表达位测试，避免 spec 位运算歧义；与 bitflags 等价）。
spec fn has_read(perm: u8) -> bool {
    perm % 2 == 1
}

spec fn has_write(perm: u8) -> bool {
    (perm / 2) % 2 == 1
}

spec fn has_exec(perm: u8) -> bool {
    (perm / 4) % 2 == 1
}

/// 对应 `map_lazy_page` 中的允许判定。
fn map_lazy_allowed(perm: u8, need: u8) -> (allowed: bool)
    ensures
        perm == 0 ==> !allowed,
        (perm != 0 && need == 1) ==> (allowed == (has_read(perm) || has_write(perm))),
        (perm != 0 && need == 2) ==> (allowed == has_write(perm)),
        (perm != 0 && need == 4) ==> (allowed == has_exec(perm)),
        (perm != 0 && need != 1 && need != 2 && need != 4) ==> !allowed,
{
    if perm == 0 {
        return false;
    }
    let allowed = if need == PERM_READ {
        (perm % 2 == 1) || ((perm / 2) % 2 == 1)
    } else if need == PERM_WRITE {
        (perm / 2) % 2 == 1
    } else if need == PERM_EXEC {
        (perm / 4) % 2 == 1
    } else {
        false
    };
    proof {
        assert(need == 1 ==> (allowed == (has_read(perm) || has_write(perm))));
        assert(need == 2 ==> (allowed == has_write(perm)));
        assert(need == 4 ==> (allowed == has_exec(perm)));
        assert(need != 1 && need != 2 && need != 4 ==> !allowed);
    }
    allowed
}

/// 对应 `MmState::vma_perm`：返回覆盖 `page` 的 VMA 权限。
fn vma_perm_model(vmas: &Vec<Vma>, page: u64) -> (res: Option<u8>)
    requires
        vmas_sorted(vmas@),
        vmas_wellformed(vmas@),
    ensures
        match res {
            Some(perm) => exists|i: int| 0 <= i < vmas@.len() && vmas@[i].start <= page && page
                < vmas@[i].end && vmas@[i].perm == perm,
            None => forall|i: int| 0 <= i < vmas@.len() ==> !(vmas@[i].start <= page && page
                < vmas@[i].end),
        },
{
    let mut i: usize = 0;
    while i < vmas.len()
        invariant
            0 <= i <= vmas@.len(),
            vmas_wellformed(vmas@),
            forall|k: int| 0 <= k < i ==> !(vmas@[k].start <= page && page < vmas@[k].end),
        decreases vmas@.len() - i,
    {
        let vma = vmas[i];
        if vma.start <= page && page < vma.end {
            proof {
                assert(exists|k: int| 0 <= k < vmas@.len() && vmas@[k].start <= page && page
                    < vmas@[k].end && vmas@[k].perm == vma.perm);
            }
            return Some(vma.perm);
        }
        proof {
            assert(!(vmas@[i as int].start <= page && page < vmas@[i as int].end));
        }
        i = i + 1;
    }
    proof {
        assert forall|k: int| 0 <= k < vmas@.len() implies !(vmas@[k].start <= page && page
            < vmas@[k].end) by {
            assert(0 <= k < vmas@.len());
        }
    }
    None
}

spec fn max_u64(a: u64, b: u64) -> u64 {
    if a > b { a } else { b }
}

/// 对应 `MmState::overlaps`。
fn overlaps_model(vmas: &Vec<Vma>, start: u64, end: u64) -> (res: bool)
    ensures
        res == (exists|i: int| 0 <= i < vmas@.len() && max_u64(vmas@[i].start, start) < end
            && vmas@[i].end > start),
{
    let mut i: usize = 0;
    while i < vmas.len()
        invariant
            0 <= i <= vmas@.len(),
            forall|k: int| 0 <= k < i ==> !(max_u64(vmas@[k].start, start) < end && vmas@[k].end
                > start),
        decreases vmas@.len() - i,
    {
        let vma = vmas[i];
        if (if vma.start > start { vma.start } else { start }) < end && vma.end > start {
            proof {
                assert(exists|k: int| 0 <= k < vmas@.len() && max_u64(vmas@[k].start, start) < end
                    && vmas@[k].end > start);
            }
            return true;
        }
        proof {
            assert(!(max_u64(vmas@[i as int].start, start) < end && vmas@[i as int].end > start));
        }
        i = i + 1;
    }
    proof {
        assert forall|k: int| 0 <= k < vmas@.len() implies !(max_u64(vmas@[k].start, start) < end
            && vmas@[k].end > start) by {
            assert(0 <= k < vmas@.len());
        }
        assert(!(exists|k: int| 0 <= k < vmas@.len() && max_u64(vmas@[k].start, start) < end
            && vmas@[k].end > start));
    }
    false
}

/// 追加一个有序空洞 `[gap_start, gap_end)`，保持空洞边界与排序不变量。
fn push_gap(gaps: &mut Vec<(u64, u64)>, start: u64, end: u64, gap_start: u64, gap_end: u64)
    requires
        start <= gap_start && gap_start < gap_end && gap_end <= end,
        forall|k: int| 0 <= k < old(gaps)@.len() ==> start <= old(gaps)@[k].0 && old(gaps)@[k].0
            < old(gaps)@[k].1 && old(gaps)@[k].1 <= end,
        forall|k: int| 0 <= k && k + 1 < old(gaps)@.len() ==> old(gaps)@[k].1 <= old(gaps)@[k + 1].0,
        old(gaps)@.len() > 0 ==> old(gaps)@[old(gaps)@.len() - 1].1 <= gap_start,
    ensures
        forall|k: int| 0 <= k < final(gaps)@.len() ==> start <= final(gaps)@[k].0
            && final(gaps)@[k].0 < final(gaps)@[k].1 && final(gaps)@[k].1 <= end,
        forall|k: int| 0 <= k && k + 1 < final(gaps)@.len() ==> final(gaps)@[k].1
            <= final(gaps)@[k + 1].0,
        final(gaps)@[final(gaps)@.len() - 1] == (gap_start, gap_end),
{
    let ghost before = gaps@;
    let ghost before_len: int = before.len() as int;
    gaps.push((gap_start, gap_end));
    proof {
        assert(gaps@[before_len] == (gap_start, gap_end));
        assert forall|k: int| 0 <= k < gaps@.len() implies start <= gaps@[k].0
            && gaps@[k].0 < gaps@[k].1 && gaps@[k].1 <= end by {
            if k < before_len {
                assert(gaps@[k] == before[k]);
            } else {
                assert(k == before_len);
            }
        }
        assert forall|k: int| 0 <= k && k + 1 < gaps@.len() implies gaps@[k].1
            <= gaps@[k + 1].0 by {
            if k + 1 < before_len {
                assert(gaps@[k] == before[k] && gaps@[k + 1] == before[k + 1]);
            } else if k + 1 == before_len {
                if before_len > 0 {
                    assert(gaps@[k] == before[k]);
                    assert(before[k].1 <= gap_start);
                    assert(gaps@[k + 1].0 == gap_start);
                } else {
                    assert(false);
                }
            } else {
                assert(k + 1 > before_len);
            }
        }
    }
}

/// 对应 `gaps_in`：计算排序 VMA 在 `[start,end)` 中未覆盖的区间。
fn gaps_model(vmas: &Vec<Vma>, start: u64, end: u64) -> (gaps: Vec<(u64, u64)>)
    requires
        vmas_sorted(vmas@),
        vmas_wellformed(vmas@),
        start <= end,
    ensures
        start >= end ==> gaps@.len() == 0,
        forall|k: int| 0 <= k < gaps@.len() ==> start <= gaps@[k].0 && gaps@[k].0 < gaps@[k].1
            && gaps@[k].1 <= end,
        forall|k: int| 0 <= k && k + 1 < gaps@.len() ==> gaps@[k].1 <= gaps@[k + 1].0,
{
    let mut gaps: Vec<(u64, u64)> = Vec::new();
    let mut cursor = start;
    let mut i: usize = 0;
    while i < vmas.len()
        invariant
            0 <= i <= vmas@.len(),
            vmas_sorted(vmas@),
            vmas_wellformed(vmas@),
            start <= cursor <= end,
            forall|k: int| 0 <= k < gaps@.len() ==> #[trigger] gaps@[k].0 >= start && gaps@[k].0
                < gaps@[k].1 && gaps@[k].1 <= end,
            forall|k: int| 0 <= k && k + 1 < gaps@.len() ==> #[trigger] gaps@[k].1 <= gaps@[k + 1].0,
            gaps@.len() > 0 ==> gaps@[gaps@.len() - 1].1 <= cursor,
            start == end ==> cursor == end && gaps@.len() == 0,
        decreases vmas@.len() - i,
    {
        let vma = vmas[i];
        proof {
            assert((i as int) < vmas@.len());
            assert(vmas@[i as int] == vma);
            assert(vmas@[i as int].start < vmas@[i as int].end);
            assert(vma.start < vma.end);
        }
        if vma.end <= start || vma.start >= end {
            i = i + 1;
            continue;
        }
        let overlap_start = if vma.start > start { vma.start } else { start };
        let gap_end = if overlap_start < end { overlap_start } else { end };
        proof {
            assert(gap_end <= end);
            assert(overlap_start < vma.end);
        }
        let ghost old_cursor = cursor;
        let pushed = overlap_start > cursor;
        if pushed {
            proof {
                assert(cursor < gap_end);
            }
            push_gap(&mut gaps, start, end, cursor, gap_end);
        }
        let clipped_end = if vma.end < end { vma.end } else { end };
        proof {
            assert(gap_end <= clipped_end) by {
                if overlap_start < end {
                    assert(gap_end == overlap_start);
                    assert(overlap_start < vma.end);
                    assert(overlap_start <= clipped_end);
                } else {
                    assert(gap_end == end);
                    assert(vma.end > end);
                    assert(clipped_end == end);
                }
            }
        }
        if clipped_end > cursor {
            proof {
                if gaps@.len() > 0 {
                    if pushed {
                        assert(gaps@[gaps@.len() - 1].1 == gap_end);
                        assert(gaps@[gaps@.len() - 1].1 <= clipped_end);
                    } else {
                        assert(gaps@[gaps@.len() - 1].1 <= old_cursor);
                        assert(gaps@[gaps@.len() - 1].1 <= clipped_end);
                    }
                }
            }
            cursor = clipped_end;
        } else {
            proof {
                if gaps@.len() > 0 {
                    if pushed {
                        assert(gaps@[gaps@.len() - 1].1 == gap_end);
                        assert(gap_end <= clipped_end);
                        assert(clipped_end <= cursor);
                    } else {
                        assert(gaps@[gaps@.len() - 1].1 <= old_cursor);
                        assert(old_cursor == cursor);
                    }
                }
            }
        }
        proof {
            if gaps@.len() > 0 {
                assert(gaps@[gaps@.len() - 1].1 <= cursor);
            }
        }
        i = i + 1;
    }
    if cursor < end {
        proof {
            if gaps@.len() > 0 {
                assert(gaps@[gaps@.len() - 1].1 <= cursor);
            }
        }
        push_gap(&mut gaps, start, end, cursor, end);
    }
    proof {
        assert forall|k: int| 0 <= k && k + 1 < gaps@.len() implies gaps@[k].1 <= gaps@[k + 1].0 by {
            assert(0 <= k && k + 1 < gaps@.len());
        }
        if start == end {
            assert(cursor == end && gaps@.len() == 0);
        }
    }
    gaps
}

/// `remove_vmas_range` 对单个 VMA 的切分结果。
#[derive(Clone, Copy, PartialEq, Eq)]
struct ClipResult {
    left: Option<Vma>,
    right: Option<Vma>,
}

/// 对应 `remove_vmas_range` 中重叠 VMA 的切分：左侧 `[key,start)` 保留原权限，
/// 右侧 `[end,vma.end)` 保留原权限，中间被删除。
fn clip_remove(vma: Vma, start: u64, end: u64) -> (res: ClipResult)
    requires
        vma_wellformed(vma),
        start < end,
    ensures
        match res {
            ClipResult { left, right } => {
                (match left {
                    Some(v) => v.start == vma.start && v.end <= start && v.perm == vma.perm,
                    None => true,
                }) && (match right {
                    Some(v) => v.start == end && v.end == vma.end && v.perm == vma.perm,
                    None => true,
                }) && (match left {
                    Some(v) => v.start < v.end,
                    None => true,
                }) && (match right {
                    Some(v) => v.start < v.end,
                    None => true,
                }) && (vma.end <= start ==> left.is_none() && right.is_none()) && (vma.start
                    >= end ==> left.is_none() && right.is_none()) && (vma.start < start && start
                    < vma.end ==> left == Some(Vma { start: vma.start, end: start, perm: vma.perm })
                ) && (vma.start < end && end < vma.end ==> right == Some(Vma {
                    start: end,
                    end: vma.end,
                    perm: vma.perm,
                })) && (left is Some ==> match left {
                    Some(v) => !(v.start < end && v.end > start),
                    None => true,
                }) && (right is Some ==> match right {
                    Some(v) => !(v.start < end && v.end > start),
                    None => true,
                })
            },
        },
{
    if vma.end <= start || vma.start >= end {
        return ClipResult {
            left: None,
            right: None,
        };
    }
    let left = if vma.start < start {
        Some(Vma {
            start: vma.start,
            end: start,
            perm: vma.perm,
        })
    } else {
        None
    };
    let right = if vma.end > end {
        Some(Vma {
            start: end,
            end: vma.end,
            perm: vma.perm,
        })
    } else {
        None
    };
    proof {
        if let Some(v) = left {
            assert(v.end <= start);
            assert(!(v.start < end && v.end > start));
        }
        if let Some(v) = right {
            assert(v.start == end);
            assert(!(v.start < end && v.end > start));
        }
    }
    ClipResult { left, right }
}

/// `set_vma_perms` 对单个 VMA 的切分结果：左侧/右侧保留原权限，重叠段改新权限。
#[derive(Clone, Copy, PartialEq, Eq)]
struct SplitResult {
    left: Option<Vma>,
    middle: Option<Vma>,
    right: Option<Vma>,
}

/// 对应 `set_vma_perms` 中单个重叠 VMA 的切分。
fn split_set_perm(vma: Vma, start: u64, end: u64, perm: u8) -> (res: SplitResult)
    requires
        vma_wellformed(vma),
        start < end,
    ensures
        match res {
            SplitResult { left, middle, right } => {
                (match left {
                    Some(v) => v.start == vma.start && v.end <= start && v.perm == vma.perm,
                    None => true,
                }) && (match middle {
                    Some(v) => v.perm == perm && v.start == (if vma.start > start {
                        vma.start
                    } else {
                        start
                    }) && v.end == (if vma.end < end { vma.end } else { end }),
                    None => true,
                }) && (match right {
                    Some(v) => v.start == end && v.end == vma.end && v.perm == vma.perm,
                    None => true,
                }) && (vma.end <= start || vma.start >= end ==> left.is_none()
                    && middle.is_none() && right.is_none()) && (vma.start < end && vma.end > start
                    ==> middle == Some(Vma {
                    start: if vma.start > start { vma.start } else { start },
                    end: if vma.end < end { vma.end } else { end },
                    perm,
                }) && (vma.start < start ==> left == Some(Vma {
                    start: vma.start,
                    end: start,
                    perm: vma.perm,
                })) && (vma.start >= start ==> left.is_none()) && (vma.end > end ==> right
                    == Some(Vma { start: end, end: vma.end, perm: vma.perm })) && (vma.end <= end
                    ==> right.is_none()))
            },
        },
{
    if vma.end <= start || vma.start >= end {
        return SplitResult {
            left: None,
            middle: None,
            right: None,
        };
    }
    let left = if vma.start < start {
        Some(Vma {
            start: vma.start,
            end: start,
            perm: vma.perm,
        })
    } else {
        None
    };
    let overlap_start = if vma.start > start { vma.start } else { start };
    let overlap_end = if vma.end < end { vma.end } else { end };
    let middle = if overlap_start < overlap_end {
        Some(Vma {
            start: overlap_start,
            end: overlap_end,
            perm,
        })
    } else {
        None
    };
    let right = if vma.end > end {
        Some(Vma {
            start: end,
            end: vma.end,
            perm: vma.perm,
        })
    } else {
        None
    };
    SplitResult {
        left,
        middle,
        right,
    }
}

/// 对应 `process.rs::overlaps_kernel_identity`。
fn overlaps_kernel_identity_model(
    start: usize,
    end: usize,
    kernel_start: usize,
    kernel_end: usize,
) -> (overlaps: bool)
    ensures
        overlaps == (start < kernel_end && end > kernel_start),
{
    start < kernel_end && end > kernel_start
}

/// 源码 `MAX_SINGLE_ALLOC_BYTES = 20 * 1024 * 1024`（2026-12 master）。
const MAX_SINGLE_ALLOC_BYTES: usize = 20 * 1024 * 1024;

/// 对应 `process.rs` 的 brk 扩展限制：单次增量不超过 `MAX_SINGLE_ALLOC_BYTES` 且
/// 新地址不超过 `USER_VA_LIMIT`。
fn brk_extension_allowed(
    delta: usize,
    addr: usize,
    user_limit: usize,
    max_single: usize,
) -> (allowed: bool)
    ensures
        allowed == (delta <= max_single && addr <= user_limit),
{
    delta <= max_single && addr <= user_limit
}

/// 对应 `process.rs::mmap` 的 committed 分配上限检查：非 reserved 且
/// `total > MAX_SINGLE_ALLOC_BYTES` 时返回 ENOMEM。
fn single_alloc_allowed(total: usize, reserved: bool, max_single: usize) -> (allowed: bool)
    ensures
        allowed == (reserved || total <= max_single),
{
    reserved || total <= max_single
}

spec fn next_mmap_candidate(start: u64, total: u64, kernel_start: u64, kernel_end: u64) -> u64 {
    if start < kernel_end && (start as int) + (total as int) > (kernel_start as int) {
        kernel_end
    } else {
        start
    }
}

/// 对应 `process.rs::next_mmap_addr` 的内核 identity 区间跳过与用户上限检查
/// （页对齐由调用方保证/抽象）。
fn next_mmap_addr_model(
    start: u64,
    total: u64,
    kernel_start: u64,
    kernel_end: u64,
    user_limit: u64,
) -> (res: Option<u64>)
    requires
        start <= user_limit,
        kernel_start <= kernel_end,
        total <= u64::MAX - start,
        total <= u64::MAX - kernel_end,
    ensures
        res == if next_mmap_candidate(start, total, kernel_start, kernel_end) <= user_limit && (
        total as int) <= (user_limit as int) - (next_mmap_candidate(
            start,
            total,
            kernel_start,
            kernel_end,
        ) as int) {
            Some(next_mmap_candidate(start, total, kernel_start, kernel_end))
        } else {
            None
        },
{
    let mut candidate = start;
    if candidate < kernel_end && candidate + total > kernel_start {
        candidate = kernel_end;
    }
    proof {
        assert(candidate == next_mmap_candidate(start, total, kernel_start, kernel_end));
    }
    if candidate > user_limit || total > user_limit - candidate {
        return None;
    }
    Some(candidate)
}

/// 对应 `process.rs::allocate_mmap_addr`：从 `mmap_next` 起按 `next_mmap_addr`
/// 跳过内核 identity，遇 VMA 重叠则推进到候选区末尾，返回首个无重叠区间起点。
fn allocate_mmap_addr_model(
    vmas: &Vec<Vma>,
    mmap_next: u64,
    total: u64,
    kernel_start: u64,
    kernel_end: u64,
    user_limit: u64,
) -> (res: Option<u64>)
    requires
        vmas_sorted(vmas@),
        vmas_wellformed(vmas@),
        total > 0,
        mmap_next <= user_limit,
        kernel_start <= kernel_end,
        total <= u64::MAX - user_limit,
        user_limit <= u64::MAX - total,
        total <= u64::MAX - kernel_end,
    ensures
        match res {
            Some(start) => start >= mmap_next && start <= user_limit && (start as int) + (total
                as int) <= (user_limit as int) && !(exists|i: int|
                0 <= i < vmas@.len() && max_u64(vmas@[i].start, start) < (start + total)
                    && vmas@[i].end > start),
            None => true,
        },
{
    let mut candidate = mmap_next;
    while candidate <= user_limit
        invariant
            candidate <= user_limit,
            candidate >= mmap_next,
            total > 0,
            total <= u64::MAX - candidate,
            kernel_start <= kernel_end,
            total <= u64::MAX - kernel_end,
            user_limit <= u64::MAX - total,
        decreases user_limit - candidate,
    {
        let next = next_mmap_addr_model(candidate, total, kernel_start, kernel_end, user_limit);
        let start = match next {
            Some(value) => value,
            None => return None,
        };
        proof {
            if candidate < kernel_end && candidate + total > kernel_start {
                assert(next_mmap_candidate(candidate, total, kernel_start, kernel_end)
                    == kernel_end);
                assert(kernel_end > candidate);
            } else {
                assert(next_mmap_candidate(candidate, total, kernel_start, kernel_end)
                    == candidate);
            }
            assert(start == next_mmap_candidate(candidate, total, kernel_start, kernel_end));
            assert(start >= candidate);
            assert(start + total <= user_limit);
        }
        let end = match start.checked_add(total) {
            Some(value) => value,
            None => return None,
        };
        proof {
            assert(start >= candidate);
            assert(total > 0);
            assert(end as int == (start as int) + (total as int));
            assert((start as int) + (total as int) > (candidate as int));
            assert(end > candidate);
            assert(end <= user_limit);
            assert((end as int) <= (user_limit as int));
            assert((user_limit as int) <= (u64::MAX as int) - (total as int));
            assert((end as int) <= (u64::MAX as int) - (total as int));
            assert((total as int) <= (u64::MAX as int) - (end as int));
            assert(total <= u64::MAX - end);
        }
        if !overlaps_model(vmas, start, end) {
            proof {
                assert(!(exists|i: int| 0 <= i < vmas@.len() && max_u64(vmas@[i].start, start)
                    < end && vmas@[i].end > start));
                assert(start >= mmap_next);
                assert(start <= user_limit);
                assert((start as int) + (total as int) <= (user_limit as int));
            }
            return Some(start);
        }
        candidate = end;
    }
    None
}

/// 定理：新增 mmap/brk 边界检查的核心后果。
fn verify_mmap_allocation_guards() -> (ok: bool)
    ensures
        ok,
{
    let hit = overlaps_kernel_identity_model(0x1000, 0x4000, 0x2000, 0x3000);
    let miss = overlaps_kernel_identity_model(0x4000, 0x5000, 0x2000, 0x3000);
    let skipped = next_mmap_addr_model(0x1000, 0x2000, 0x2000, 0x3000, 0x10000);
    let overflow = next_mmap_addr_model(0xf000, 0x2000, 0x2000, 0x3000, 0x10000);
    let big = single_alloc_allowed(0x2000, false, 0x1000);
    let reserved = single_alloc_allowed(0x2000, true, 0x1000);
    let small = single_alloc_allowed(0x800, false, 0x1000);
    let at_cap = single_alloc_allowed(MAX_SINGLE_ALLOC_BYTES, false, MAX_SINGLE_ALLOC_BYTES);
    let over_cap = single_alloc_allowed(MAX_SINGLE_ALLOC_BYTES + 1, false, MAX_SINGLE_ALLOC_BYTES);
    let brk_too_big = brk_extension_allowed(0x2000, 0x4000, 0x10000, 0x1000);
    let brk_above_limit = brk_extension_allowed(0x100, 0x20000, 0x10000, 0x1000);
    let brk_ok = brk_extension_allowed(0x100, 0x4000, 0x10000, 0x1000);
    proof {
        assert(hit);
        assert(!miss);
        assert(skipped == Some(0x3000));
        assert(overflow == None);
        assert(!big);
        assert(reserved);
        assert(small);
        assert(at_cap && !over_cap);
        assert(!brk_too_big);
        assert(!brk_above_limit);
        assert(brk_ok);
    }
    true
}

/// 定理：VMA 重叠/权限规则与区间切分核心性质。
fn verify_vma_operations() -> (ok: bool)
    ensures
        ok,
{
    let vmas = vec![
        Vma {
            start: 0x1000,
            end: 0x3000,
            perm: 3,
        },
        Vma {
            start: 0x4000,
            end: 0x5000,
            perm: 4,
        },
    ];
    let perm = vma_perm_model(&vmas, 0x2000);
    let no_perm = vma_perm_model(&vmas, 0x3500);
    let ov = overlaps_model(&vmas, 0x2f00, 0x4100);
    let gaps = gaps_model(&vmas, 0x1000, 0x6000);
    proof {
        match perm {
            Some(value) => {
                assert(value == 3);
            }
            None => {
                assert(0x1000 <= 0x2000 && 0x2000 < 0x3000);
                assert(vmas@[0].start <= 0x2000 && 0x2000 < vmas@[0].end);
                assert(false);
            }
        }
        match no_perm {
            Some(_) => {
                assert(false);
            }
            None => {}
        }
        assert(ov);
        assert forall|k: int| 0 <= k < gaps@.len() implies gaps@[k].0 < gaps@[k].1 by {
            assert(0 <= k < gaps@.len());
        }
    }
    let split = clip_remove(
        Vma {
            start: 0x1000,
            end: 0x8000,
            perm: 3,
        },
        0x3000,
        0x4000,
    );
    proof {
        assert(split.left == Some(Vma { start: 0x1000, end: 0x3000, perm: 3 }));
        assert(split.right == Some(Vma { start: 0x4000, end: 0x8000, perm: 3 }));
    }
    let sp = split_set_perm(
        Vma {
            start: 0x1000,
            end: 0x8000,
            perm: 3,
        },
        0x3000,
        0x4000,
        1,
    );
    proof {
        assert(sp.middle == Some(Vma { start: 0x3000, end: 0x4000, perm: 1 }));
        assert(sp.left == Some(Vma { start: 0x1000, end: 0x3000, perm: 3 }));
        assert(sp.right == Some(Vma { start: 0x4000, end: 0x8000, perm: 3 }));
    }
    let allow_w = map_lazy_allowed(2, 1);
    let deny_w = map_lazy_allowed(1, 2);
    let allow_x = map_lazy_allowed(4, 4);
    let empty = map_lazy_allowed(0, 1);
    proof {
        assert(allow_w);
        assert(!deny_w);
        assert(allow_x);
        assert(!empty);
    }
    true
}

fn main() {}

} // verus!
