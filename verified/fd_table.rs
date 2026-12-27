//! 文件描述符表分配与描述共享不变量的 Verus 证明模型。
//!
//! 对应源码：`kernel/src/fs/fd.rs`
//! - `MAX_FDS = 1024` 对应同文件常量。
//! - `alloc` 对应 `FdTable::alloc`：先找最低空洞，再在 `len < MAX_FDS` 时追加；
//!   `try_reserve` 的分配失败抽象为参数 `can_reserve`（`false` 返回 `ENOMEM`）。
//! - `alloc_from` 对应 `FdTable::alloc_from`：仅从 `min` 起找空洞，否则
//!   `index = max(min, len)`，需越过 `MAX_FDS` 时返回 `EMFILE`。
//! - `set` 对应 `FdTable::set`：`fd >= MAX_FDS` 返回 `EBADF`，否则按需扩容并替换。
//! - `close` 对应 `FdTable::close`：仅清空槽位，不影响其他槽位。
//! - 描述共享部分用 `Map<usize, u32>` 抽象 `Arc<FileDescription>` 的共享
//!   描述编号，对应 `fork_clone`/`dup`/`dup3`/`CLONE_FILES` 的语义。
//!
//! 证明目标：
//! 1. `alloc`/`alloc_from`/`set` 成功返回的 fd 严格小于 `MAX_FDS`；
//! 2. 分配/替换只改动目标槽位，已有槽位保持不变；
//! 3. 从空表连续分配恰好能拿到 `0..MAX_FDS-1`，满表后返回 `EMFILE`；
//! 4. `dup`/`fork` 共享同一描述编号，关闭其中一个 fd 不影响另一槽位。

use vstd::prelude::*;

verus! {

const MAX_FDS: usize = 1024;

#[derive(PartialEq, Eq)]
enum Errno {
    EMFILE,
    ENOMEM,
    EBADF,
}

/// 对应 `FdTable::alloc`。
///
/// `slots` 元素 `Some(id)` 表示槽位指向编号为 `id` 的描述句柄（`FileObject`）。
fn alloc(
    slots: &mut Vec<Option<u32>>,
    object: u32,
    can_reserve: bool,
) -> (res: Result<usize, Errno>)
    requires
        old(slots)@.len() <= 1024,
    ensures
        final(slots)@.len() <= 1024,
        match res {
            Ok(fd) => fd < 1024 && ((fd as int)) < final(slots)@.len() && final(slots)@[(fd as int)]
                == Some(object) && ((fd as int)) <= old(slots)@.len() && (((fd as int))
                < old(slots)@.len() ==> old(slots)@[(fd as int)] == None) && (((fd as int)
                < old(slots)@.len() ==> final(slots)@.len() == old(slots)@.len())) && ((fd as int)
                == old(slots)@.len() ==> final(slots)@.len() == old(slots)@.len() + 1)
                && (forall|i: int|
                0 <= i < old(slots)@.len() && i != (fd as int) ==> final(slots)@[i]
                    == old(slots)@[i]) && (forall|i: int|
                0 <= i < old(slots)@.len() && old(slots)@[i] != None ==> final(slots)@[i]
                    == old(slots)@[i]),
            Err(Errno::EMFILE) => final(slots)@ == old(slots)@ && old(slots)@.len() == 1024,
            Err(Errno::ENOMEM) => final(slots)@ == old(slots)@ && !can_reserve,
            Err(Errno::EBADF) => false,
        },
{
    let mut i: usize = 0;
    while i < slots.len()
        invariant
            0 <= i <= slots@.len(),
            slots@.len() <= 1024,
            slots@ == old(slots)@,
            forall|j: int| 0 <= j < i ==> slots@[j] != None,
        decreases slots@.len() - i,
    {
        if slots[i] == None {
            slots.set(i, Some(object));
            proof {
                assert forall|j: int| 0 <= j < old(slots)@.len() && j != (i as int)
                    implies final(slots)@[j] == old(slots)@[j] by {
                    assert(final(slots)@ == old(slots)@.update((i as int), Some(object)));
                }
            }
            return Ok(i);
        }
        i = i + 1;
    }
    proof {
        assert forall|j: int| 0 <= j < slots@.len() implies slots@[j] != None by {
            assert(0 <= j < i);
        }
    }
    if slots.len() >= 1024 {
        return Err(Errno::EMFILE);
    }
    if !can_reserve {
        return Err(Errno::ENOMEM);
    }
    let index = slots.len();
    proof {
        assert(index < 1024);
    }
    slots.push(Some(object));
    Ok(index)
}

/// 对应 `FdTable::alloc_from`。
fn alloc_from(
    slots: &mut Vec<Option<u32>>,
    min: usize,
    object: u32,
    can_reserve: bool,
) -> (res: Result<usize, Errno>)
    requires
        old(slots)@.len() <= 1024,
    ensures
        final(slots)@.len() <= 1024,
        match res {
            Ok(fd) => fd < 1024 && min <= fd && ((fd as int)) < final(slots)@.len()
                && final(slots)@[(fd as int)] == Some(object) && (forall|i: int|
                0 <= i < old(slots)@.len() && i != (fd as int) ==> final(slots)@[i]
                    == old(slots)@[i]) && (forall|i: int|
                0 <= i < old(slots)@.len() && old(slots)@[i] != None ==> final(slots)@[i]
                    == old(slots)@[i]),
            Err(Errno::EMFILE) => final(slots)@ == old(slots)@ && (min >= 1024
                || old(slots)@.len() == 1024),
            Err(Errno::ENOMEM) => final(slots)@ == old(slots)@ && !can_reserve,
            Err(Errno::EBADF) => false,
        },
{
    if min >= 1024 {
        return Err(Errno::EMFILE);
    }
    let mut i = min;
    while i < slots.len()
        invariant
            i >= min && (i <= slots@.len() || i == min),
            min < 1024,
            slots@.len() <= 1024,
            slots@ == old(slots)@,
            forall|j: int| (min as int) <= j < i ==> slots@[j] != None,
        decreases slots@.len() - i,
    {
        if slots[i] == None {
            slots.set(i, Some(object));
            proof {
                assert forall|j: int| 0 <= j < old(slots)@.len() && j != (i as int)
                    implies final(slots)@[j] == old(slots)@[j] by {
                    assert(final(slots)@ == old(slots)@.update((i as int), Some(object)));
                }
            }
            return Ok(i);
        }
        i = i + 1;
    }
    let index = if min > slots.len() { min } else { slots.len() };
    proof {
        assert(index >= min);
        assert(index >= slots@.len());
    }
    if index >= 1024 {
        proof {
            assert(slots@.len() == 1024);
        }
        return Err(Errno::EMFILE);
    }
    if !can_reserve {
        return Err(Errno::ENOMEM);
    }
    let old_len = slots.len();
    while slots.len() < index + 1
        invariant
            old_len == old(slots)@.len(),
            old_len <= slots@.len() <= index + 1,
            index < 1024,
            slots@.len() <= 1024,
            forall|j: int| 0 <= j < old_len ==> slots@[j] == old(slots)@[j],
            forall|j: int| old_len <= j < slots@.len() ==> slots@[j] == None,
        decreases index + 1 - slots@.len(),
    {
        slots.push(None);
    }
    proof {
        assert(slots@.len() == index + 1);
        assert(slots@[(index as int)] == None);
        assert(old_len <= index);
    }
    let ghost before_set = slots@;
    slots.set(index, Some(object));
    proof {
        assert(final(slots)@ == before_set.update((index as int), Some(object)));
        assert forall|j: int| 0 <= j < old(slots)@.len() && j != (index as int)
            implies final(slots)@[j] == old(slots)@[j] by {
            assert(before_set[j] == old(slots)@[j]);
        }
    }
    Ok(index)
}

/// 对应 `FdTable::set`：在 `fd` 安装 `object` 并返回被替换的旧对象。
fn set(
    slots: &mut Vec<Option<u32>>,
    fd: usize,
    object: u32,
    can_reserve: bool,
) -> (res: Result<Option<u32>, Errno>)
    requires
        old(slots)@.len() <= 1024,
    ensures
        final(slots)@.len() <= 1024,
        match res {
            Ok(prev) => fd < 1024 && ((fd as int)) < final(slots)@.len() && final(slots)@[(fd as int)]
                == Some(object) && (((fd as int)) < old(slots)@.len() ==> old(slots)@[(fd as int)]
                == prev) && (((fd as int)) >= old(slots)@.len() ==> prev == None) && (forall|i: int|
                0 <= i < old(slots)@.len() && i != (fd as int) ==> final(slots)@[i]
                    == old(slots)@[i]),
            Err(Errno::EBADF) => fd >= 1024 && final(slots)@ == old(slots)@,
            Err(Errno::ENOMEM) => final(slots)@ == old(slots)@ && !can_reserve,
            Err(Errno::EMFILE) => false,
        },
{
    if fd >= 1024 {
        return Err(Errno::EBADF);
    }
    let old_len = slots.len();
    if slots.len() <= fd {
        if !can_reserve {
            return Err(Errno::ENOMEM);
        }
        while slots.len() < fd + 1
            invariant
                old_len == old(slots)@.len(),
                old_len <= slots@.len() <= fd + 1,
                fd < 1024,
                slots@.len() <= 1024,
                forall|j: int| 0 <= j < old_len ==> slots@[j] == old(slots)@[j],
                forall|j: int| old_len <= j < slots@.len() ==> slots@[j] == None,
            decreases fd + 1 - slots@.len(),
        {
            slots.push(None);
        }
        proof {
            assert(slots@.len() == fd + 1);
            assert(slots@[(fd as int)] == None);
        }
    }
    let prev = slots[fd];
    let ghost before_set = slots@;
    slots.set(fd, Some(object));
    proof {
        assert(final(slots)@ == before_set.update((fd as int), Some(object)));
        assert forall|i: int| 0 <= i < old(slots)@.len() && i != (fd as int)
            implies final(slots)@[i] == old(slots)@[i] by {
            assert(before_set[i] == old(slots)@[i]);
        }
        if ((fd as int)) < old(slots)@.len() {
            assert(prev == old(slots)@[(fd as int)]);
        } else {
            assert(prev == None);
        }
    }
    Ok(prev)
}

/// 对应 `FdTable::close`：移除单个槽位并返回被移除对象。
fn close(slots: &mut Vec<Option<u32>>, fd: usize) -> (res: Option<u32>)
    requires
        old(slots)@.len() <= 1024,
    ensures
        final(slots)@.len() == old(slots)@.len(),
        final(slots)@.len() <= 1024,
        match res {
            Some(v) => ((fd as int)) < old(slots)@.len() && old(slots)@[(fd as int)] == Some(v)
                && final(slots)@[(fd as int)] == None && (forall|i: int|
                0 <= i < old(slots)@.len() && i != (fd as int) ==> final(slots)@[i]
                    == old(slots)@[i]),
            None => (((fd as int) >= old(slots)@.len()) || old(slots)@[(fd as int)] == None)
                && (forall|i: int| 0 <= i < old(slots)@.len() ==> final(slots)@[i]
                    == old(slots)@[i]),
        },
{
    if fd < slots.len() {
        let current = slots[fd];
        proof {
            assert(current == old(slots)@[(fd as int)]);
        }
        if current != None {
            slots.set(fd, None);
            proof {
                assert forall|i: int| 0 <= i < old(slots)@.len() && i != (fd as int)
                    implies final(slots)@[i] == old(slots)@[i] by {
                    assert(final(slots)@ == old(slots)@.update((fd as int), None));
                }
            }
            return current;
        }
    }
    None
}

/// 对应 `FdTable::fork_clone`：复制槽位数组，描述编号（共享的 `Arc` 句柄）
/// 原样保留；子表与父表是独立槽位表。
fn fork_clone(slots: &Vec<Option<u32>>) -> (child: Vec<Option<u32>>)
    requires
        slots@.len() <= 1024,
    ensures
        child@ == slots@,
        child@.len() == slots@.len(),
{
    slots.clone()
}

/// 定理：从空表连续 `alloc` 恰好得到 fd `0..MAX_FDS-1`，之后返回 `EMFILE`；
/// 同时证明 `fork_clone` 后关闭子表 fd 不会改动父表槽位。
fn verify_fill_table_and_fork_independence(
    slots: &mut Vec<Option<u32>>,
    fd_to_close: usize,
) -> (full: Result<usize, Errno>)
    requires
        old(slots)@.len() == 0,
        fd_to_close < 1024,
    ensures
        final(slots)@.len() == 1024,
        full == Err(Errno::EMFILE),
        forall|i: int| 0 <= i < 1024 ==> final(slots)@[i] != None,
{
    // 先构造一个满表，再验证下一次 alloc 返回 EMFILE。
    let mut count: usize = 0;
    while count < 1024
        invariant
            0 <= count <= 1024,
            slots@.len() == count,
            forall|i: int| 0 <= i < count ==> slots@[i] == Some((i + 1) as u32),
        decreases 1024 - count,
    {
        let ghost pre = slots@;
        let res = alloc(slots, (count + 1) as u32, true);
        match res {
            Ok(fd) => {
                proof {
                    assert(fd == count) by {
                        if fd < count {
                            assert(pre[(fd as int)] == Some((fd + 1) as u32));
                            assert(pre[(fd as int)] == None);
                        }
                    }
                    assert(fd as int == pre.len());
                    assert(slots@.len() == count + 1);
                    assert(slots@[count as int] == Some((count + 1) as u32));
                }
                count = count + 1;
            }
            Err(_) => {
                proof {
                    assert(false);
                }
            }
        }
    }
    // 满表后 alloc 必须返回 EMFILE（对象值不影响已满事实）。
    let ghost before_full = slots@;
    let full_res = alloc(slots, 0, true);
    proof {
        match full_res {
            Ok(fd) => {
                assert(fd < 1024);
                assert((fd as int) < before_full.len());
                assert(before_full[(fd as int)] == None);
                assert(before_full[(fd as int)] != None);
            }
            Err(Errno::EMFILE) => {}
            Err(Errno::ENOMEM) => {
                assert(false);
            }
            Err(Errno::EBADF) => {
                assert(false);
            }
        }
    }

    // fork_clone 得到的子表与父表槽位独立，但描述编号共享。
    let ghost parent_before = slots@;
    let child = fork_clone(slots);
    proof {
        assert(child@ == parent_before);
    }
    let mut child = child;
    let ghost child_before = child@;
    let closed = close(&mut child, fd_to_close);
    proof {
        assert(slots@ == parent_before);
        assert(child@.len() == 1024);
        if parent_before[(fd_to_close as int)] != None {
            assert(child_before[(fd_to_close as int)] != None);
            assert(closed.is_some());
            assert(child@[(fd_to_close as int)] == None);
        }
    }
    full_res
}

/// `dup` / `dup3` / `fork` 共享描述编号的抽象模型：
/// 槽位表是 `fd -> desc_id` 的映射；`dup` 让新旧 fd 指向同一描述编号，
/// 关闭旧 fd 只删除旧键，新 fd 仍指向同一描述。
proof fn lemma_dup_shares_description(
    table: Map<usize, u32>,
    old_fd: usize,
    new_fd: usize,
)
    requires
        table.contains_key(old_fd),
        new_fd != old_fd,
    ensures
        table.contains_key(old_fd),
        ({
            let after = table.insert(new_fd, table[old_fd]);
            after.contains_key(new_fd) && after[new_fd] == table[old_fd] && after.contains_key(
                old_fd,
            ) && after[old_fd] == table[old_fd]
        }),
        ({
            let after = table.insert(new_fd, table[old_fd]);
            let closed_old = after.remove(old_fd);
            closed_old.contains_key(new_fd) && closed_old[new_fd] == table[old_fd]
                && !closed_old.contains_key(old_fd)
        }),
{
}

/// `fork_clone` 的抽象模型：子表获得与父表相同的 `fd -> desc_id` 映射，
/// 父表随后 `close` 某个 fd 不影响子表仍持有同一描述。
proof fn lemma_fork_clone_shares_descriptions(
    parent: Map<usize, u32>,
    fd: usize,
)
    requires
        parent.contains_key(fd),
    ensures
        ({
            let child = parent;
            let parent_after_close = parent.remove(fd);
            child.contains_key(fd) && child[fd] == parent[fd]
                && !parent_after_close.contains_key(fd)
        }),
{
}

/// `CLONE_FILES` 的抽象模型：两张表共享同一映射，一张表关闭 fd 后另一张表
/// 观察到同样的删除结果。
proof fn lemma_clone_files_shares_table(
    shared: Map<usize, u32>,
    fd: usize,
)
    requires
        shared.contains_key(fd),
    ensures
        ({
            let after = shared.remove(fd);
            !after.contains_key(fd) && after == shared.remove(fd)
        }),
{
}

fn main() {}

} // verus!
