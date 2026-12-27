//! 页表索引与地址对齐性质的 Verus 证明模型。
//!
//! 对应源码：`ostd/src/mm/address_space/table.rs`
//! - `INDEX_BITS = 9`、`ENTRIES_PER_TABLE = 1 << INDEX_BITS = 512` 对应同文件常量。
//! - `index(raw, level)` 对应 `AddressSpace::index`：
//!   `(raw >> (12 + INDEX_BITS * level)) & (ENTRIES_PER_TABLE - 1)`。
//! - `entry_offset` 建模 `read_pte`/`write_entry` 中的 `entry_index * 8`。
//! - `align_down_4k`/`align_offset_4k` 对应 `vendor/ax-memory-addr` 中的实现。
//! - `root_from_phys`/`root_phys_addr` 对应 `RootPageNumber::from_phys` 与
//!   `RootPageNumber::phys_addr`。
//! - 叶子路径层级对应 `ensure_leaf_table`/`leaf_location` 的 `1..LEVELS` 循环；
//!   当前架构 `LEVELS` 为 riscv64=3、loongarch64=4，故最大 `level = 3`。
//!
//! 地址宽度说明：两目标架构均为 64 位，本模型用 `u64` 表示地址与索引；
//! 源码中的 `usize` 在目标平台上位宽为 64 位（Verus 默认 usize 位宽不足 64，
//! 直接建模 `usize` 会把合法的 39 位移位误判为溢出）。

use vstd::prelude::*;

verus! {

const INDEX_BITS: u64 = 9;
const ENTRIES_PER_TABLE: u64 = 1 << INDEX_BITS;
const PAGE_SIZE: u64 = 4096;
const PAGE_OFFSET_BITS: u64 = 12;
const ENTRY_BYTES: u64 = 8;
const MAX_LEVELS: u64 = 4;

/// 对应 `AddressSpace::index` 的索引抽取。
///
/// `level < 4` 对应两架构实际使用层级（0..3），保证移位量
/// `12 + 9 * level <= 39 < 64`。
fn index(raw: u64, level: u64) -> (idx: u64)
    requires
        level < MAX_LEVELS,
    ensures
        idx < 512,
        idx == (raw >> (PAGE_OFFSET_BITS + INDEX_BITS * level)) & 511,
{
    let shift = PAGE_OFFSET_BITS + INDEX_BITS * level;
    proof {
        assert(shift <= 39) by(nonlinear_arith)
            requires
                level < MAX_LEVELS,
                shift == PAGE_OFFSET_BITS + INDEX_BITS * level,
                MAX_LEVELS == 4,
                PAGE_OFFSET_BITS == 12,
                INDEX_BITS == 9;
        assert(shift < 64);
    }
    let idx = (raw >> shift) & 511;
    proof {
        assert(idx < 512) by(bit_vector)
            requires
                idx == (raw >> shift) & 511;
    }
    idx
}

/// 对应 PTE 字节偏移 `entry_index * 8`，证明其不越过页边界。
fn entry_offset(entry_index: u64) -> (offset: u64)
    requires
        entry_index < 512,
    ensures
        offset == entry_index * 8,
        offset + 8 <= 4096,
        offset % 8 == 0,
{
    proof {
        assert(entry_index <= u64::MAX / 8);
        assert(entry_index <= 512);
    }
    let offset = entry_index * 8;
    proof {
        assert(offset + 8 <= 4096) by(nonlinear_arith)
            requires
                entry_index < 512,
                offset == entry_index * 8;
        assert(offset % 8 == 0) by(nonlinear_arith)
            requires
                offset == entry_index * 8;
    }
    offset
}

/// 对应 `crate::align_offset(addr, PAGE_SIZE)`：`addr & (PAGE_SIZE - 1)`。
fn align_offset_4k(addr: u64) -> (offset: u64)
    ensures
        offset < 4096,
        offset == addr & 4095,
{
    let offset = addr & 4095;
    proof {
        assert(offset < 4096) by(bit_vector)
            requires
                offset == addr & 4095;
    }
    offset
}

/// 对应 `crate::align_down(addr, PAGE_SIZE)`：`addr & !(PAGE_SIZE - 1)`。
fn align_down_4k(addr: u64) -> (aligned: u64)
    ensures
        aligned <= addr,
        aligned % 4096 == 0,
        aligned + (addr & 4095) == addr,
        aligned == addr & !4095,
{
    let aligned = addr & !4095;
    proof {
        assert(aligned <= addr) by(bit_vector)
            requires
                aligned == addr & !4095;
        assert(aligned % 4096 == 0) by(bit_vector)
            requires
                aligned == addr & !4095;
        assert(aligned + (addr & 4095) == addr) by(bit_vector)
            requires
                aligned == addr & !4095;
    }
    aligned
}

/// 对应 `RootPageNumber::from_phys`：`phys / PAGE_SIZE`。
fn root_from_phys(phys: u64) -> (pfn: u64)
    ensures
        pfn == phys / 4096,
{
    phys / 4096
}

/// 对应 `RootPageNumber::phys_addr`：`pfn * PAGE_SIZE`。
fn root_phys_addr(pfn: u64) -> (phys: u64)
    requires
        pfn <= u64::MAX / 4096,
    ensures
        phys == pfn * 4096,
{
    pfn * 4096
}

/// 定理：页对齐物理地址经 `from_phys` / `phys_addr` 往返保持不变。
fn verify_root_roundtrip(phys: u64) -> (out: u64)
    requires
        phys % 4096 == 0,
    ensures
        out == phys,
{
    let pfn = root_from_phys(phys);
    proof {
        assert(pfn <= u64::MAX / 4096);
    }
    let out = root_phys_addr(pfn);
    proof {
        assert(out == phys) by(nonlinear_arith)
            requires
                pfn == phys / 4096,
                phys % 4096 == 0,
                out == pfn * 4096;
    }
    out
}

/// 定理：`leaf_location`/`ensure_leaf_table` 遍历的所有层级
/// `1..LEVELS`（且叶子层级 0）都满足 `index` 的前置条件与索引上界。
fn verify_leaf_path_levels(raw: u64, levels: u64) -> (ok: bool)
    requires
        1 <= levels <= MAX_LEVELS,
    ensures
        ok,
{
    let _leaf = index(raw, 0);
    let mut level: u64 = 1;
    while level < levels
        invariant
            1 <= level <= levels,
            levels <= MAX_LEVELS,
        decreases levels - level,
    {
        let _idx = index(raw, level);
        level = level + 1;
    }
    true
}

fn main() {}

} // verus!
