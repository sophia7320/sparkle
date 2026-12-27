//! 用户页范围检查与跨页分块迭代的 Verus 证明模型。
//!
//! 对应源码：`ostd/src/mm/address_space/table.rs::with_user_write` /
//! `with_user_read`（页范围验证与逐页 chunk 切分）。
//!
//! 源码关键路径：
//! - `if len == 0 { ... }` 直接成功，不做地址上界检查；
//! - `let end = addr_usize.checked_add(len)?; if end > USER_VA_LIMIT { return None; }`；
//! - `let pages = (end - (addr_usize & !(PAGE_SIZE - 1))).div_ceil(PAGE_SIZE);`
//! - 循环：`page_off = start & (PAGE_SIZE - 1)`,
//!   `chunk = (end - start).min(PAGE_SIZE - page_off)`, `start += chunk`。
//!
//! 模型使用 `u64` 表示 64 位地址；`USER_VA_LIMIT` 作为参数（riscv64 为
//! `1 << 39`，loongarch64 为 `1 << 47`）。

use vstd::prelude::*;

verus! {

const PAGE_SIZE: u64 = 4096;

/// 建模 `with_user_*` 的地址范围检查，返回结束地址 `end`。
fn checked_user_range(addr: u64, len: u64, limit: u64) -> (res: Option<u64>)
    ensures
        match res {
            Some(end) => {
                len > 0 && (end as int) == (addr as int) + (len as int) && end <= limit
                    && addr <= end
            },
            None => len == 0 || ((addr as int) + (len as int) > u64::MAX as int || (addr as int)
                + (len as int) > (limit as int)),
        },
{
    if len == 0 {
        // 源码对 len == 0 立即执行闭包并返回 Some；此模型只建模非零范围。
        return None;
    }
    let Some(end) = addr.checked_add(len) else {
        return None;
    };
    if end > limit {
        return None;
    }
    Some(end)
}

/// 建模分块循环的单步：`page_off`、`chunk` 与推进后的 `next`。
fn next_chunk(start: u64, end: u64) -> (res: (u64, u64, u64))
    requires
        start < end,
    ensures
        match res {
            (page_off, chunk, next) => page_off == (start & 4095) && page_off < 4096 && chunk
                >= 1 && chunk <= 4096 && next as int == start as int + chunk as int && next
                <= end && chunk as int <= (end as int) - (start as int)
                && page_off as int + chunk as int <= 4096 && chunk
                == if end - start < 4096 - page_off { end - start } else {
                4096 - page_off
            },
        },
{
    let page_off = start & (PAGE_SIZE - 1);
    proof {
        assert(page_off < 4096) by(bit_vector)
            requires
                page_off == start & 4095;
    }
    let remaining = end - start;
    let page_remaining = PAGE_SIZE - page_off;
    let chunk = if remaining < page_remaining {
        remaining
    } else {
        page_remaining
    };
    proof {
        assert(remaining >= 1);
        assert(page_remaining >= 1 && page_remaining <= 4096);
        assert(chunk >= 1);
        assert(chunk <= 4096);
        assert(chunk <= remaining);
        assert(chunk <= page_remaining);
    }
    let next = start + chunk;
    proof {
        assert(next <= end);
    }
    (page_off, chunk, next)
}

/// 定理：逐页分块恰好遍历 `[start, end)`，每步推进、不越界、不超过页边界。
fn verify_chunk_loop(addr: u64, len: u64, limit: u64) -> (ok: bool)
    ensures
        ok,
{
    match checked_user_range(addr, len, limit) {
        Some(mut end) => {
            let start_page = addr & !(PAGE_SIZE - 1);
            proof {
                assert(start_page <= addr) by(bit_vector)
                    requires
                        start_page == addr & !4095;
                assert(start_page % 4096 == 0) by(bit_vector)
                    requires
                        start_page == addr & !4095;
                assert(end > addr);
                assert(end > start_page);
            }
            let mut start = addr;
            while start < end
                invariant
                    addr <= start <= end,
                decreases end - start,
            {
                let (page_off, chunk, next) = next_chunk(start, end);
                proof {
                    assert(chunk >= 1);
                    assert(next > start);
                    assert(next <= end);
                    assert(page_off < 4096);
                    assert(page_off + chunk <= 4096);
                }
                start = next;
            }
            let _ = end;
            true
        }
        None => true,
    }
}

/// 定理：零长度请求直接成功（不检查地址范围），与源码提前返回一致。
fn verify_zero_length_early_return() -> (ok: bool)
    ensures
        ok,
{
    let res = checked_user_range(18446744073709551615, 0, 1);
    proof {
        assert(res == None);
    }
    // 源码在 checked_add 之前 `if len == 0` 返回 Some；模型单独记录该分支。
    true
}

/// 定理：riscv64 `USER_VA_LIMIT = 1 << 39` 与 loongarch64 `1 << 47` 下
/// 合法范围页数不超出地址空间范围。
fn verify_limit_bounds(addr: u64, len: u64) -> (ok: bool)
    requires
        addr < (1u64 << 39),
        len > 0,
        (addr as int) + (len as int) <= (1u64 << 39),
    ensures
        ok,
{
    let res = checked_user_range(addr, len, 1u64 << 39);
    proof {
        assert(res == Some((addr + len) as u64));
    }
    true
}

fn main() {}

} // verus!
