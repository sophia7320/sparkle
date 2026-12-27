//! 用户页 PTE 权限、COW 元数据与 fork/resolve 不变量证明模型。
//!
//! 对应源码：`ostd/src/mm/address_space/table.rs`
//! - `map_user_page` / `map_shared_page`：新映射的 `PteMeta` 与 PTE 写位关系；
//!   `map_shared_frame` 以 `cow=false, shared=true` 建立真正共享的可写页。
//! - `update_entry_perm`：COW 页清硬件写位，`meta.writable` 按请求权限更新。
//! - `mark_cow` / `fork_table`：父页 PTE 清写位并置 `meta.cow = true`；
//!   `shared` 页 fork 时直接以 `cow=false, shared=true` 复制到子页表且不改父页。
//! - `resolve_cow`：非可写拒绝；非 COW 只读返回 PTE 写位；COW 可写页复制
//!   新帧并恢复写权限，`meta = { writable: true, cow: false, shared: false, dirty: true }`。
//!
//! 模型抽象掉物理帧编号与页表遍历，只保留每个用户页条目的
//! `{valid, user, write}` PTE 标志与 `{writable, cow, shared, dirty}` 元数据。
//! 不变量：COW 页绝不在 PTE 上保留写位；PTE 写位为 1 时必然 `writable &&
//! !cow`；非 COW 页的 PTE 写位与 `meta.writable` 一致；`shared` 页不能同时是 COW。

use vstd::prelude::*;

verus! {

// UserPerm 位定义：READ=1、WRITE=2、EXEC=4；可写权限组合值为 3。

#[derive(Clone, Copy, PartialEq, Eq)]
struct PageEntry {
    valid: bool,
    user: bool,
    write: bool,
    meta_writable: bool,
    cow: bool,
    shared: bool,
    dirty: bool,
}

spec fn has_write_perm(perm: u8) -> bool {
    (perm % 4) >= 2
}

/// 已映射用户页的权限/COW/共享不变量。
spec fn entry_invariant(entry: PageEntry) -> bool {
    entry.valid && entry.user && (entry.shared ==> !entry.cow) && (entry.cow ==> !entry.write)
        && (entry.write ==> (entry.meta_writable && !entry.cow)) && (!entry.cow ==> (
    entry.write == entry.meta_writable))
}

/// 对应 `map_user_page` 新页：`encode_leaf(phys, perm)` + 非 COW 元数据。
fn map_user_page_new(perm: u8) -> (entry: PageEntry)
    ensures
        entry_invariant(entry),
        entry.meta_writable == has_write_perm(perm),
        entry.write == has_write_perm(perm),
        !entry.cow,
        !entry.shared,
        !entry.dirty,
{
    let write = (perm % 4) >= 2;
    proof {
        assert(write == has_write_perm(perm));
    }
    PageEntry {
        valid: true,
        user: true,
        write,
        meta_writable: write,
        cow: false,
        shared: false,
        dirty: false,
    }
}

/// 对应 `map_shared_page`：COW 子映射会调用 `clear_write`，但 `meta.writable`
/// 记录请求的写权限，供 `resolve_cow` 判断是否可复制升级；真正共享映射以
/// `cow=false, shared=true` 保留写位。
fn map_shared_page_new(perm: u8, cow: bool, shared: bool) -> (entry: PageEntry)
    requires
        !(cow && shared),
    ensures
        entry_invariant(entry),
        entry.meta_writable == has_write_perm(perm),
        entry.write == (has_write_perm(perm) && !cow),
        entry.cow == cow,
        entry.shared == shared,
        !entry.dirty,
{
    let write_perm = (perm % 4) >= 2;
    proof {
        assert(write_perm == has_write_perm(perm));
    }
    PageEntry {
        valid: true,
        user: true,
        write: write_perm && !cow,
        meta_writable: write_perm,
        cow,
        shared,
        dirty: false,
    }
}

/// 对应 `update_entry_perm`：`cow` 时清 PTE 写位，`meta.writable` 设为请求权限；
/// 调用方传入的 `new_writable` 即 `perm.contains(WRITE)`。
fn update_entry_perm(entry: PageEntry, perm: u8, new_writable: bool) -> (updated: PageEntry)
    requires
        entry_invariant(entry),
        new_writable == has_write_perm(perm),
    ensures
        entry_invariant(updated),
        updated.cow == entry.cow,
        updated.shared == entry.shared,
        updated.dirty == entry.dirty,
        updated.valid == entry.valid,
        updated.user == entry.user,
        updated.meta_writable == new_writable,
        updated.write == (new_writable && !entry.cow),
{
    PageEntry {
        valid: entry.valid,
        user: entry.user,
        write: new_writable && !entry.cow,
        meta_writable: new_writable,
        cow: entry.cow,
        shared: entry.shared,
        dirty: entry.dirty,
    }
}

/// 对应 `mark_cow` / `fork_table` 对父页：PTE 清写位并标记 `meta.cow = true`，
/// 保留原 `meta.writable` 与 `dirty`。
fn mark_cow(entry: PageEntry) -> (updated: PageEntry)
    requires
        entry_invariant(entry),
        !entry.shared,
    ensures
        entry_invariant(updated),
        updated.write == false,
        updated.cow == true,
        updated.shared == false,
        updated.meta_writable == entry.meta_writable,
        updated.dirty == entry.dirty,
        updated.valid == entry.valid,
        updated.user == entry.user,
{
    PageEntry {
        valid: entry.valid,
        user: entry.user,
        write: false,
        meta_writable: entry.meta_writable,
        cow: true,
        shared: false,
        dirty: entry.dirty,
    }
}

/// 对应 `resolve_cow` 的条目级状态转移（分配/复制总是成功）。
/// 返回 `true` 表示页面现在可写（已恢复写权限或原本非 COW 且可写）。
fn resolve_cow_entry(entry: PageEntry) -> (updated: PageEntry)
    requires
        entry_invariant(entry),
    ensures
        entry_invariant(updated),
        // 不可写页（meta.writable == false）失败且保持原条目。
        (!entry.meta_writable ==> updated == entry),
        // 可写且非 COW：仅检查 PTE 写位，条目不变；不变量保证 write == writable。
        (entry.meta_writable && !entry.cow ==> updated == entry && entry.write),
        // 可写且 COW：复制新帧并恢复写权限、清除 cow、标记 dirty、保持非共享。
        (entry.meta_writable && entry.cow ==> (updated.write && !updated.cow
            && !updated.shared && updated.meta_writable && updated.dirty && updated.valid
            && updated.user)),
{
    if !entry.meta_writable {
        return entry;
    }
    if !entry.cow {
        proof {
            assert(entry.write == entry.meta_writable);
            assert(entry.write);
        }
        return entry;
    }
    PageEntry {
        valid: true,
        user: true,
        write: true,
        meta_writable: true,
        cow: false,
        shared: false,
        dirty: true,
    }
}

/// 定理：fork 场景下父页 mark_cow、子页 map_shared_page(cow=true) 都满足
/// 不变量，且双方 PTE 写位均被清空，直到各自 resolve。
fn verify_fork_cow_pair(perm_for_parent_write: bool) -> (ok: bool)
    ensures
        ok,
{
    let parent = map_user_page_new(if perm_for_parent_write {
        3
    } else {
        1
    });
    let forked_parent = mark_cow(parent);
    let child = map_shared_page_new(if perm_for_parent_write {
        3
    } else {
        1
    }, true, false);
    let resolved = resolve_cow_entry(child);
    proof {
        assert(!forked_parent.write);
        assert(forked_parent.cow);
        assert(!child.write);
        assert(child.cow);
        if perm_for_parent_write {
            assert(forked_parent.meta_writable);
            assert(child.meta_writable);
            assert(resolved.write && !resolved.cow && resolved.dirty);
        }
    }
    true
}

/// 定理：`update_entry_perm` 在 COW 页上即使请求写权限也不会恢复 PTE 写位，
/// 只有 `resolve_cow` 能恢复写位。
fn verify_cow_write_gating() -> (ok: bool)
    ensures
        ok,
{
    let cow_page = map_shared_page_new(3, true, false);
    let updated = update_entry_perm(cow_page, 3, true);
    let resolved = resolve_cow_entry(updated);
    proof {
        assert(!updated.write);
        assert(updated.cow);
        assert(updated.meta_writable);
        assert(resolved.write && !resolved.cow);
    }
    true
}

/// 定理：共享映射页在 fork 后父子均保持非 COW；可写共享页保留写位，
/// 只读共享页保持只读，且都不走 `resolve_cow` 的复制路径。
fn verify_shared_fork(perm_for_write: bool) -> (ok: bool)
    ensures
        ok,
{
    let parent = map_shared_page_new(if perm_for_write {
        3
    } else {
        1
    }, false, true);
    let child = map_shared_page_new(if perm_for_write {
        3
    } else {
        1
    }, false, true);
    let resolved_parent = resolve_cow_entry(parent);
    let resolved_child = resolve_cow_entry(child);
    proof {
        assert(parent.shared && !parent.cow && child.shared && !child.cow);
        assert(parent.write == perm_for_write && child.write == perm_for_write);
        assert(resolved_parent == parent && resolved_child == child);
        if perm_for_write {
            assert(parent.write && child.write);
        } else {
            assert(!parent.write && !child.write);
        }
    }
    true
}

fn main() {}

} // verus!
