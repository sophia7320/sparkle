//! 帧内容锁索引安全性的 Verus 证明模型。
//!
//! 对应源码：`ostd/src/mm/frame_lock.rs`
//! - 常量 `PAGE_SIZE`、`FRAME_POOL_BYTES / PAGE_SIZE` 对应默认构建配置
//!   （Makefile 导出 `SPARKLE_FRAME_POOL_MB ?= 256`；`ostd/src/hal/mod.rs`
//!   在未设置环境变量时回退 128 MiB）。
//! - `init` 的计数上界断言对应 `init`。
//! - `lock_index` 对应 `lock_for` 中 `raw < base` 拒绝与 `index < limit` 判断。
//! - `checked_pool_end` / `checked_below` 对应 `self_check` 中的
//!   `checked_sub(PAGE_SIZE)` 与 `checked_mul`/`checked_add` 溢出检查。
//!
//! 证明目标：
//! 1. `lock_for` 接受的物理地址映射到 `[0, limit)` 且 `< FRAME_LOCK_COUNT`；
//! 2. 低于 `base`、等于池尾 `end` 的地址返回 `None`；
//! 3. 相邻物理页映射到不同的锁索引；
//! 4. 池范围计算对溢出显式给出 `None`，不产生回绕索引。

use vstd::prelude::*;

verus! {

const PAGE_SIZE: usize = 4096;
const FRAME_POOL_MB: usize = 256;
const FRAME_POOL_BYTES: usize = FRAME_POOL_MB * 1024 * 1024;
const FRAME_LOCK_COUNT: usize = FRAME_POOL_BYTES / PAGE_SIZE;

/// 对应 `frame_lock::init` 的计数合法性检查。
fn valid_pool_limit(limit: usize) -> (ok: bool)
    ensures
        ok ==> (limit as int) <= ((FRAME_LOCK_COUNT as int)),
        !ok ==> (limit as int) > ((FRAME_LOCK_COUNT as int)),
{
    limit <= FRAME_LOCK_COUNT
}

/// `lock_for` 的数学规范（int 域，避免 usize 溢出）。
spec fn lock_index_spec(raw: int, base: int, limit: int) -> Option<int> {
    if raw < base {
        None
    } else {
        let index = (raw - base) / (((PAGE_SIZE as int)));
        if index < limit {
            Some(index)
        } else {
            None
        }
    }
}

/// 对应 `frame_lock::lock_for` 的纯索引计算。
///
/// 源码：
/// ```text
/// if raw < base { return None; }
/// let index = (raw - base) / PAGE_SIZE;
/// (index < limit).then(|| &FRAME_LOCKS[index])
/// ```
///
/// 这里只返回索引，不建模全局数组与锁对象本身。
fn lock_index(raw: usize, base: usize, limit: usize) -> (res: Option<usize>)
    requires
        limit <= FRAME_LOCK_COUNT,
    ensures
        match res {
            Some(index) => {
                lock_index_spec((raw as int), (base as int), (limit as int)) == Some((index as int))
                    && raw >= base && (index as int) == ((raw as int) - (base as int)) / (((PAGE_SIZE as int)))
                    && (index as int) < (limit as int) && index < FRAME_LOCK_COUNT
            },
            None => lock_index_spec((raw as int), (base as int), (limit as int)) == None,
        },
{
    if raw < base {
        return None;
    }
    let index = (raw - base) / PAGE_SIZE;
    if index < limit {
        proof {
            assert((raw as int) - (base as int) == ((raw - base) as int));
            assert((((raw - base) as int)) / (((PAGE_SIZE as int))) == (index as int))
                by(nonlinear_arith)
                requires
                    (index as int) == ((raw - base) as int) / (PAGE_SIZE as int),
                    ((raw - base) as int) == ((raw as int) - (base as int)),
                    PAGE_SIZE > 0;
        }
        Some(index)
    } else {
        proof {
            assert((raw as int) - (base as int) == ((raw - base) as int));
            assert((((raw - base) as int)) / (((PAGE_SIZE as int))) == (index as int))
                by(nonlinear_arith)
                requires
                    (index as int) == ((raw - base) as int) / (PAGE_SIZE as int),
                    ((raw - base) as int) == ((raw as int) - (base as int)),
                    PAGE_SIZE > 0;
        }
        None
    }
}

/// 单页物理地址计算，建模 `self_check` 循环中的 `base + index * PAGE_SIZE`。
fn frame_addr(base: usize, index: usize) -> (phys: usize)
    requires
        base % PAGE_SIZE == 0,
        index <= FRAME_LOCK_COUNT,
        (base as int) + (index as int) * ((PAGE_SIZE as int)) <= ((usize::MAX as int)),
    ensures
        (phys as int) == (base as int) + (index as int) * ((PAGE_SIZE as int)),
        phys % PAGE_SIZE == 0,
{
    let phys = base + index * PAGE_SIZE;
    proof {
        // base 与 index * PAGE_SIZE 均为 PAGE_SIZE 的整数倍。
        assert((phys as int) == (base as int) + (index as int) * ((PAGE_SIZE as int)));
        assert((phys as int) % (((PAGE_SIZE as int))) == 0) by(nonlinear_arith)
            requires
                (base as int) % (((PAGE_SIZE as int))) == 0,
                (phys as int) == (base as int) + (index as int) * ((PAGE_SIZE as int));
    }
    phys
}

/// 对应 `self_check` 中池尾地址的溢出安全计算：
/// `limit.checked_mul(PAGE_SIZE).and_then(|span| base.checked_add(span))`。
fn checked_pool_end(base: usize, limit: usize) -> (end: Option<usize>)
    ensures
        match end {
            Some(value) => (value as int) == (base as int) + (limit as int) * ((PAGE_SIZE as int)),
            None => (base as int) + (limit as int) * ((PAGE_SIZE as int)) > ((usize::MAX as int)),
        },
{
    let product = limit.checked_mul(PAGE_SIZE);
    if let Some(span) = product {
        proof {
            assert(span == limit * PAGE_SIZE);
            assert((span as int) == (limit as int) * ((PAGE_SIZE as int)));
        }
        base.checked_add(span)
    } else {
        None
    }
}

/// 对应 `self_check` 中 `base.checked_sub(PAGE_SIZE)`。
fn checked_below(base: usize) -> (below: Option<usize>)
    ensures
        match below {
            Some(value) => (value as int) == (base as int) - ((PAGE_SIZE as int)) && base >= PAGE_SIZE,
            None => base < PAGE_SIZE,
        },
{
    base.checked_sub(PAGE_SIZE)
}

/// 定理：池内任一页 `base + index * PAGE_SIZE` 解析成功，且索引合法、互不相同。
fn verify_pool_frame(base: usize, limit: usize, index: usize) -> (res: Option<usize>)
    requires
        limit <= FRAME_LOCK_COUNT,
        base % PAGE_SIZE == 0,
        index < limit,
        (base as int) + (index as int) * ((PAGE_SIZE as int)) <= ((usize::MAX as int)),
    ensures
        res == Some(index),
        res.unwrap() < FRAME_LOCK_COUNT,
{
    let phys = frame_addr(base, index);
    proof {
        assert((phys as int) >= (base as int));
        assert((phys as int) - (base as int) == (index as int) * ((PAGE_SIZE as int)));
        assert(((phys as int) - (base as int)) / (((PAGE_SIZE as int))) == (index as int))
            by(nonlinear_arith)
            requires
                (phys as int) - (base as int) == (index as int) * ((PAGE_SIZE as int)),
                PAGE_SIZE > 0;
    }
    lock_index(phys, base, limit)
}

/// 定理：相邻两页 `base + index * PAGE_SIZE` 与 `base + (index + 1) * PAGE_SIZE`
/// 得到不同的锁索引（源码 `self_check` 的 "adjacent frames alias one lock" 检查）。
proof fn lemma_adjacent_pages_have_distinct_locks(
    base: usize,
    limit: usize,
    index: usize,
)
    requires
        limit <= FRAME_LOCK_COUNT,
        index + 1 < limit,
        (base as int) + ((index as int) + 1) * ((PAGE_SIZE as int)) <= ((usize::MAX as int)),
    ensures
        lock_index_spec(
            ((base + index * PAGE_SIZE) as int),
            (base as int),
            (limit as int),
        ) == Some((index as int)),
        lock_index_spec(
            ((base + (index + 1) * PAGE_SIZE) as int),
            (base as int),
            (limit as int),
        ) == Some((index as int) + 1),
        lock_index_spec(
            ((base + index * PAGE_SIZE) as int),
            (base as int),
            (limit as int),
        ) != lock_index_spec(
            ((base + (index + 1) * PAGE_SIZE) as int),
            (base as int),
            (limit as int),
        ),
{
    let first = base + index * PAGE_SIZE;
    let second = base + (index + 1) * PAGE_SIZE;
    assert((first as int) >= (base as int));
    assert((second as int) >= (base as int));
    assert((first as int) - (base as int) == (index as int) * ((PAGE_SIZE as int)));
    assert((second as int) - (base as int) == ((index as int) + 1) * ((PAGE_SIZE as int)));
    assert(((first as int) - (base as int)) / (((PAGE_SIZE as int))) == (index as int)) by(nonlinear_arith)
        requires
            (first as int) - (base as int) == (index as int) * ((PAGE_SIZE as int)),
            PAGE_SIZE > 0;
    assert(((second as int) - (base as int)) / (((PAGE_SIZE as int))) == (index as int) + 1)
        by(nonlinear_arith)
        requires
            (second as int) - (base as int) == ((index as int) + 1) * ((PAGE_SIZE as int)),
            PAGE_SIZE > 0;
}

/// 定理：`lock_for` 拒绝池外地址（低于 base 或等于池尾 end）。
proof fn lemma_outside_pool_has_no_lock(base: usize, limit: usize)
    requires
        limit <= FRAME_LOCK_COUNT,
        base >= PAGE_SIZE,
        (base as int) + (limit as int) * ((PAGE_SIZE as int)) <= ((usize::MAX as int)),
    ensures
        lock_index_spec(((base - PAGE_SIZE) as int), (base as int), (limit as int)) == None,
        lock_index_spec(
            ((base + limit * PAGE_SIZE) as int),
            (base as int),
            (limit as int),
        ) == None,
{
    // base - PAGE_SIZE < base，由 raw < base 分支直接拒绝。
    assert(((base - PAGE_SIZE) as int) < (base as int));
    // 池尾地址满足 raw >= base，且 (raw - base) / PAGE_SIZE == limit，
    // 不满足 index < limit。
    assert(((base + limit * PAGE_SIZE) as int) >= (base as int));
    assert((((base + limit * PAGE_SIZE) as int) - (base as int)) / (((PAGE_SIZE as int))) == (limit as int))
        by(nonlinear_arith)
        requires
            PAGE_SIZE > 0,
            ((base + limit * PAGE_SIZE) as int) >= (base as int);
}

/// 定理：池范围溢出时 `checked_pool_end` 返回 `None`，不会生成回绕的池尾。
fn verify_overflowing_pool_end_is_rejected(base: usize, limit: usize) -> (end: Option<usize>)
    requires
        limit <= FRAME_LOCK_COUNT,
        (base as int) + (limit as int) * ((PAGE_SIZE as int)) > ((usize::MAX as int)),
    ensures
        end == None,
{
    checked_pool_end(base, limit)
}

fn main() {}

} // verus!
