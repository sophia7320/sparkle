//! 文件描述符表分配、cloexec、rlimit 限制与描述共享不变量的 Verus 证明模型。
//!
//! 对应源码：`kernel/src/fs/fd.rs`
//! - 新 `FdSlot { object, cloexec }` 槽位与 `FdTable::alloc_slot(min, object,
//!   cloexec, limit)`：`limit = min(limit, MAX_FDS)`，在 `[min, min(len,limit))`
//!   找最低空洞；否则 `index = max(min, len)`，越过 `limit` 返回 `EMFILE`；按需
//!   `try_reserve` 扩容（失败抽象为 `can_reserve=false` -> `ENOMEM`）；成功 fd 严格
//!   小于 `MAX_FDS` 与 `limit`。
//! - `alloc` / `alloc_from` / `alloc_with_limit` 为 `alloc_slot` 的包装。
//! - `nofile_limit_of`：`RLIMIT_NOFILE` 与 `MAX_FDS` 取小。
//! - `set_cloexec`/`cloexec`：槽位 FD_CLOEXEC 读写，缺失返回 `EBADF`。
//! - `set_slot`/`set`：`fd >= MAX_FDS` 返回 `EBADF`，按需扩容并替换槽位。
//! - `close`：清空单槽并返回旧对象。
//! - `take_cloexec`：移除所有 cloexec 槽位并返回其对象，其余槽位不变。
//! - `fork_clone`：复制槽位（含 cloexec 标志），描述编号按值共享。
//!
//! 证明目标：成功 fd `< MAX_FDS` 且 `< limit`；已有槽位保持不变；满表/超
//! rlimit 返回 `EMFILE`；空表连续分配得到 `0..MAX_FDS-1`；`take_cloexec` 只
//! 清理 cloexec 槽位；cloexec 标志随 fork 复制。

use vstd::prelude::*;

verus! {

const MAX_FDS: usize = 1024;

#[derive(PartialEq, Eq)]
enum Errno {
    EMFILE,
    ENOMEM,
    EBADF,
}

/// 模型槽位：`object` 是描述句柄抽象编号，`cloexec` 是 FD_CLOEXEC 标志。
#[derive(Clone, Copy, PartialEq, Eq)]
struct FdSlot {
    object: u32,
    cloexec: bool,
}

spec fn eff_limit(limit: usize) -> int {
    if limit > 1024 {
        1024
    } else {
        (limit as int)
    }
}

/// 对应 `nofile_limit_of`：`RLIMIT_NOFILE` 与 `MAX_FDS` 取较小值。
fn nofile_limit_of(soft_limit: u64) -> (limit: usize)
    ensures
        limit <= 1024,
        soft_limit >= 1024 ==> limit == 1024,
        soft_limit < 1024 ==> (limit as int) == (soft_limit as int),
{
    if soft_limit >= 1024 {
        1024
    } else {
        proof {
            assert(soft_limit < 1024);
            assert((soft_limit as int) <= (usize::MAX as int));
        }
        soft_limit as usize
    }
}

/// 对应 `FdTable::alloc_slot`。
fn alloc_slot(
    slots: &mut Vec<Option<FdSlot>>,
    min: usize,
    object: u32,
    cloexec: bool,
    limit: usize,
    can_reserve: bool,
) -> (res: Result<usize, Errno>)
    requires
        old(slots)@.len() <= 1024,
    ensures
        final(slots)@.len() <= 1024,
        match res {
            Ok(fd) => {
                fd < 1024 && (fd as int) < eff_limit(limit) && min <= fd && fd < final(slots)@.len()
                    && final(slots)@[(fd as int)] == Some(FdSlot { object, cloexec }) && ((fd as int)
                    < old(slots)@.len() ==> old(slots)@[(fd as int)] == None) && ((fd as int)
                    >= old(slots)@.len() ==> final(slots)@.len() == fd + 1 && forall|i: int|
                    0 <= i < (fd as int) && old(slots)@.len() <= i ==> final(slots)@[i] == None)
                    && (((fd as int) < old(slots)@.len() ==> final(slots)@.len()
                    == old(slots)@.len()) && ((fd as int) >= old(slots)@.len() ==> (fd as int)
                    == if ((min as int)) > ((old(slots)@.len() as int)) { (min as int) } else {
                        (old(slots)@.len() as int)
                    })) && ((fd as int) < old(slots)@.len() || (fd as int) == if ((min as int)) > (
                    (old(slots)@.len() as int)) { (min as int) } else { (old(slots)@.len() as int) })
                    && (forall|i: int| 0 <= i < old(slots)@.len() && i != (fd as int)
                    ==> final(slots)@[i] == old(slots)@[i]) && (forall|i: int|
                    0 <= i < old(slots)@.len() && old(slots)@[i] != None ==> final(slots)@[i]
                    == old(slots)@[i])
            },
            Err(Errno::EMFILE) => {
                final(slots)@ == old(slots)@ && (((min as int)) >= eff_limit(limit)
                    || ((old(slots)@.len() as int)) >= eff_limit(limit))
            },
            Err(Errno::ENOMEM) => {
                final(slots)@ == old(slots)@ && !can_reserve
            },
            Err(Errno::EBADF) => false,
        },
{
    let eff = if limit > 1024 {
        1024
    } else {
        limit
    };
    proof {
        assert((eff as int) == eff_limit(limit));
    }
    if min >= eff {
        return Err(Errno::EMFILE);
    }
    let old_len = slots.len();
    let upper = if slots.len() < eff {
        slots.len()
    } else {
        eff
    };
    proof {
        assert((eff as int) == eff_limit(limit));
        assert(upper <= eff);
    }
    let mut i = min;
    while i < upper
        invariant
            min <= i,
            (i <= upper || i == min),
            (eff as int) == eff_limit(limit),
            upper <= eff,
            upper <= slots@.len(),
            slots@ == old(slots)@,
            (old_len as int) == (slots@.len() as int),
            (old_len as int) <= 1024,
            forall|j: int| (min as int) <= j < i ==> old(slots)@[j] != None,
        decreases upper - i,
    {
        let current = slots[i];
        proof {
            assert(slots@[(i as int)] == current);
        }
        match current {
            None => {
                slots.set(i, Some(FdSlot { object, cloexec }));
                proof {
                    assert(slots@[(i as int)] == Some(FdSlot { object, cloexec }));
                    assert(old(slots)@[(i as int)] == None);
                    assert((slots@.len() as int) == (old_len as int));
                    assert(i < old_len);
                    assert((i as int) < (eff as int));
                    assert((eff as int) == eff_limit(limit));
                    assert((i as int) < eff_limit(limit));
                    assert(i < 1024);
                    assert(final(slots)@ == old(slots)@.update((i as int), Some(
                        FdSlot { object, cloexec },
                    )));
                    assert forall|j: int| 0 <= j < old(slots)@.len() && j != (i as int)
                        implies final(slots)@[j] == old(slots)@[j] by {
                    }
                    assert(final(slots)@.len() == old(slots)@.len());
                    assert((final(slots)@.len() as int) == (old_len as int));
                    assert((final(slots)@.len() as int) <= 1024);
                    assert(final(slots)@.len() <= 1024);
                }
                return Ok(i);
            }
            Some(_) => {
                proof {
                    assert(slots@[(i as int)] != None);
                    assert(old(slots)@[(i as int)] != None);
                }
            }
        }
        i = i + 1;
    }
    let index = if min > slots.len() {
        min
    } else {
        slots.len()
    };
    proof {
        assert(index >= min);
        assert(index >= old(slots)@.len());
        assert(((min as int)) < eff_limit(limit));
        if index >= eff {
            assert(old(slots)@.len() >= (eff as int)) by {
                if old(slots)@.len() < eff {
                    assert(index == min);
                    assert(false);
                }
            }
        }
    }
    if index >= eff {
        return Err(Errno::EMFILE);
    }
    if !can_reserve {
        return Err(Errno::ENOMEM);
    }
    let old_len2 = slots.len();
    while slots.len() < index + 1
        invariant
            old_len2 == old(slots)@.len(),
            old_len2 <= slots@.len() <= index + 1,
            index < 1024,
            slots@.len() <= 1024,
            forall|j: int| 0 <= j < old_len2 ==> slots@[j] == old(slots)@[j],
            forall|j: int| old_len2 <= j < slots@.len() ==> slots@[j] == None,
        decreases index + 1 - slots@.len(),
    {
        slots.push(None);
    }
    proof {
        assert(slots@.len() == index + 1);
        assert(slots@[(index as int)] == None);
        assert((index as int) == if ((min as int)) > ((old(slots)@.len() as int)) {
            (min as int)
        } else {
            (old(slots)@.len() as int)
        });
    }
    let ghost before_set = slots@;
    slots.set(index, Some(FdSlot { object, cloexec }));
    proof {
        assert(final(slots)@ == before_set.update((index as int), Some(
            FdSlot { object, cloexec },
        )));
        assert forall|j: int| 0 <= j < old(slots)@.len() && j != (index as int)
            implies final(slots)@[j] == old(slots)@[j] by {
            assert(before_set[j] == old(slots)@[j]);
        }
        assert forall|j: int| 0 <= j < old(slots)@.len() && old(slots)@[j] != None
            implies final(slots)@[j] == old(slots)@[j] by {
            assert(before_set[j] == old(slots)@[j]);
        }
        assert forall|j: int| 0 <= j < (index as int) && old(slots)@.len() <= j
            implies final(slots)@[j] == None by {
            assert(before_set[j] == None);
        }
    }
    Ok(index)
}

fn alloc(
    slots: &mut Vec<Option<FdSlot>>,
    object: u32,
    can_reserve: bool,
) -> (res: Result<usize, Errno>)
    requires
        old(slots)@.len() <= 1024,
    ensures
        final(slots)@.len() <= 1024,
        match res {
            Ok(fd) => fd < 1024 && fd < final(slots)@.len(),
            Err(Errno::EMFILE) => final(slots)@ == old(slots)@,
            Err(Errno::ENOMEM) => final(slots)@ == old(slots)@ && !can_reserve,
            Err(Errno::EBADF) => false,
        },
{
    let r = alloc_slot(slots, 0, object, false, MAX_FDS, can_reserve);
    proof {
        match r {
            Ok(fd) => {
                assert(fd < 1024 && fd < slots@.len());
            }
            Err(Errno::EMFILE) => {}
            Err(Errno::ENOMEM) => {}
            Err(Errno::EBADF) => assert(false),
        }
    }
    r
}

fn alloc_from(
    slots: &mut Vec<Option<FdSlot>>,
    min: usize,
    object: u32,
    can_reserve: bool,
) -> (res: Result<usize, Errno>)
    requires
        old(slots)@.len() <= 1024,
    ensures
        match res {
            Ok(fd) => fd < 1024 && min <= fd && fd < final(slots)@.len(),
            Err(Errno::EMFILE) => final(slots)@ == old(slots)@,
            Err(Errno::ENOMEM) => final(slots)@ == old(slots)@ && !can_reserve,
            Err(Errno::EBADF) => false,
        },
{
    let r = alloc_slot(slots, min, object, false, MAX_FDS, can_reserve);
    proof {
        match r {
            Ok(fd) => {
                assert(fd < 1024 && min <= fd && fd < slots@.len());
            }
            Err(Errno::EMFILE) => {}
            Err(Errno::ENOMEM) => {}
            Err(Errno::EBADF) => assert(false),
        }
    }
    r
}

fn alloc_with_limit(
    slots: &mut Vec<Option<FdSlot>>,
    object: u32,
    limit: usize,
    can_reserve: bool,
) -> (res: Result<usize, Errno>)
    requires
        old(slots)@.len() <= 1024,
    ensures
        match res {
            Ok(fd) => fd < 1024 && (fd as int) < eff_limit(limit) && fd < final(slots)@.len(),
            Err(Errno::EMFILE) => final(slots)@ == old(slots)@,
            Err(Errno::ENOMEM) => final(slots)@ == old(slots)@ && !can_reserve,
            Err(Errno::EBADF) => false,
        },
{
    let r = alloc_slot(slots, 0, object, false, limit, can_reserve);
    proof {
        match r {
            Ok(fd) => {
                assert(fd < 1024 && fd < slots@.len());
            }
            Err(Errno::EMFILE) => {}
            Err(Errno::ENOMEM) => {}
            Err(Errno::EBADF) => assert(false),
        }
    }
    r
}

/// 对应 `FdTable::set_cloexec`：只修改对应槽位的 cloexec 标志。
fn set_cloexec(
    slots: &mut Vec<Option<FdSlot>>,
    fd: usize,
    cloexec: bool,
) -> (res: Result<(), Errno>)
    ensures
        match res {
            Ok(()) => {
                fd < final(slots)@.len() && final(slots)@.len() == old(slots)@.len()
                    && (match old(slots)@[(fd as int)] {
                    Some(old_slot) => match final(slots)@[(fd as int)] {
                        Some(new_slot) => new_slot.object == old_slot.object
                            && new_slot.cloexec == cloexec,
                        None => false,
                    },
                    None => false,
                }) && (forall|i: int| 0 <= i < final(slots)@.len() && i != (fd as int)
                    ==> final(slots)@[i] == old(slots)@[i])
            },
            Err(Errno::EBADF) => {
                final(slots)@ == old(slots)@ && (fd >= final(slots)@.len() || final(slots)@[
                    (fd as int)] == None)
            },
            Err(Errno::EMFILE) => false,
            Err(Errno::ENOMEM) => false,
        },
        (fd < old(slots)@.len() && old(slots)@[(fd as int)] != None) ==> res == Ok(()),
        (fd >= old(slots)@.len() || old(slots)@[(fd as int)] == None) ==> res
            == Err(Errno::EBADF),
{
    if fd >= slots.len() {
        return Err(Errno::EBADF);
    }
    let Some(slot) = slots[fd] else {
        return Err(Errno::EBADF);
    };
    slots.set(
        fd,
        Some(FdSlot {
            object: slot.object,
            cloexec,
        }),
    );
    proof {
        assert(slots@[(fd as int)] == Some(FdSlot { object: slot.object, cloexec }));
        assert(old(slots)@[(fd as int)] == Some(slot));
        assert forall|i: int| 0 <= i < slots@.len() && i != (fd as int) implies slots@[i]
            == old(slots)@[i] by {
            assert(slots@ == old(slots)@.update((fd as int), Some(
                FdSlot { object: slot.object, cloexec },
            )));
        }
    }
    Ok(())
}

/// 对应 `FdTable::cloexec`。
fn cloexec(slots: &Vec<Option<FdSlot>>, fd: usize) -> (res: Result<bool, Errno>)
    ensures
        match res {
            Ok(flag) => fd < slots@.len() && match slots@[(fd as int)] {
                Some(slot) => slot.cloexec == flag,
                None => false,
            },
            Err(Errno::EBADF) => fd >= slots@.len() || slots@[(fd as int)] == None,
            Err(Errno::EMFILE) => false,
            Err(Errno::ENOMEM) => false,
        },
{
    if fd >= slots.len() {
        return Err(Errno::EBADF);
    }
    match slots[fd] {
        Some(slot) => Ok(slot.cloexec),
        None => Err(Errno::EBADF),
    }
}

/// 对应 `FdTable::set_slot`：替换指定槽位（含 cloexec），必要时按需扩容。
fn set_slot(
    slots: &mut Vec<Option<FdSlot>>,
    fd: usize,
    object: u32,
    cloexec: bool,
    can_reserve: bool,
) -> (res: Result<Option<FdSlot>, Errno>)
    requires
        old(slots)@.len() <= 1024,
    ensures
        final(slots)@.len() <= 1024,
        match res {
            Ok(prev) => {
                fd < 1024 && fd < final(slots)@.len() && final(slots)@[(fd as int)] == Some(
                    FdSlot { object, cloexec },
                ) && ((fd as int) < old(slots)@.len() ==> old(slots)@[(fd as int)] == prev) && (fd
                    as int >= old(slots)@.len() ==> prev == None && final(slots)@.len() == fd + 1)
                    && (forall|i: int| 0 <= i < old(slots)@.len() && i != (fd as int)
                    ==> final(slots)@[i] == old(slots)@[i])
            },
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
    slots.set(fd, Some(FdSlot { object, cloexec }));
    proof {
        assert(final(slots)@ == before_set.update((fd as int), Some(FdSlot { object, cloexec })));
        assert forall|i: int| 0 <= i < old(slots)@.len() && i != (fd as int)
            implies final(slots)@[i] == old(slots)@[i] by {
            assert(before_set[i] == old(slots)@[i]);
        }
        if (fd as int) < old(slots)@.len() {
            assert(prev == old(slots)@[(fd as int)]);
        } else {
            assert(prev == None);
            assert(final(slots)@.len() == fd + 1);
        }
    }
    Ok(prev)
}

fn set(
    slots: &mut Vec<Option<FdSlot>>,
    fd: usize,
    object: u32,
    can_reserve: bool,
) -> (res: Result<Option<FdSlot>, Errno>)
    requires
        old(slots)@.len() <= 1024,
    ensures
        final(slots)@.len() <= 1024,
        match res {
            Ok(prev) => {
                fd < 1024 && fd < final(slots)@.len() && final(slots)@[(fd as int)] == Some(
                    FdSlot { object, cloexec: false },
                ) && ((fd as int) < old(slots)@.len() ==> old(slots)@[(fd as int)] == prev) && (fd
                    as int >= old(slots)@.len() ==> prev == None)
                    && (forall|i: int| 0 <= i < old(slots)@.len() && i != (fd as int)
                    ==> final(slots)@[i] == old(slots)@[i])
            },
            Err(Errno::EBADF) => fd >= 1024 && final(slots)@ == old(slots)@,
            Err(Errno::ENOMEM) => final(slots)@ == old(slots)@ && !can_reserve,
            Err(Errno::EMFILE) => false,
        },
{
    let r = set_slot(slots, fd, object, false, can_reserve);
    proof {
        match r {
            Ok(prev) => {
                assert(prev == old(slots)@[(fd as int)] || (fd as int) >= old(slots)@.len());
            }
            Err(Errno::EBADF) => {}
            Err(Errno::ENOMEM) => {}
            Err(Errno::EMFILE) => assert(false),
        }
    }
    r
}

/// 对应 `FdTable::close`：清空单槽并返回旧槽位（源码返回 slot.object）。
fn close(slots: &mut Vec<Option<FdSlot>>, fd: usize) -> (res: Option<FdSlot>)
    requires
        old(slots)@.len() <= 1024,
    ensures
        final(slots)@.len() == old(slots)@.len(),
        match res {
            Some(prev) => {
                fd < old(slots)@.len() && old(slots)@[(fd as int)] == Some(prev)
                    && final(slots)@[(fd as int)] == None && (forall|i: int|
                    0 <= i < old(slots)@.len() && i != (fd as int) ==> final(slots)@[i]
                    == old(slots)@[i])
            },
            None => {
                (fd >= old(slots)@.len() || old(slots)@[(fd as int)] == None)
                    && final(slots)@ == old(slots)@
            },
        },
{
    let len = slots.len();
    if fd >= len {
        proof {
            assert(fd >= old(slots)@.len());
            assert(final(slots)@ == old(slots)@);
        }
        return None;
    }
    let prev = slots[fd];
    match prev {
        Some(slot) => {
            slots.set(fd, None);
            proof {
                assert(old(slots)@[(fd as int)] == Some(slot));
                assert(final(slots)@[(fd as int)] == None);
                assert forall|i: int| 0 <= i < old(slots)@.len() && i != (fd as int)
                    implies final(slots)@[i] == old(slots)@[i] by {
                    assert(final(slots)@ == old(slots)@.update((fd as int), None));
                }
            }
            Some(slot)
        }
        None => {
            proof {
                assert(old(slots)@[(fd as int)] == None);
                assert(final(slots)@ == old(slots)@);
            }
            None
        }
    }
}

/// 对应 `FdTable::take_cloexec`：取走所有 cloexec 槽位对象并清空这些槽位，
/// 非 cloexec 槽位保持不变。
fn take_cloexec(slots: &mut Vec<Option<FdSlot>>) -> (closed: Vec<FdSlot>)
    requires
        old(slots)@.len() <= 1024,
    ensures
        final(slots)@.len() == old(slots)@.len(),
        forall|i: int| 0 <= i < old(slots)@.len() ==> (match #[trigger] old(slots)@[i] {
            Some(slot) => slot.cloexec ==> final(slots)@[i] == None,
            None => final(slots)@[i] == None,
        }) && (match #[trigger] old(slots)@[i] {
            Some(slot) => !slot.cloexec ==> final(slots)@[i] == Some(slot),
            None => true,
        }),
        (closed@.len() as int) <= (old(slots)@.len() as int),
        forall|k: int| 0 <= k < closed@.len() ==> closed@[k].cloexec,
{
    let mut closed: Vec<FdSlot> = Vec::new();
    let mut i: usize = 0;
    while i < slots.len()
        invariant
            0 <= i <= slots@.len(),
            slots@.len() == old(slots)@.len(),
            (closed@.len() as int) <= (i as int),
            forall|k: int| 0 <= k < closed@.len() ==> closed@[k].cloexec,
            forall|j: int| 0 <= j < i ==> match #[trigger] old(slots)@[j] {
                Some(slot) => slot.cloexec ==> slots@[j] == None,
                None => slots@[j] == None,
            },
            forall|j: int| 0 <= j < i ==> match #[trigger] old(slots)@[j] {
                Some(slot) => !slot.cloexec ==> slots@[j] == Some(slot),
                None => true,
            },
            forall|j: int| i <= j < slots@.len() ==> slots@[j] == old(slots)@[j],
        decreases slots@.len() - i,
    {
        let current = slots[i];
        proof {
            assert(old(slots)@[i as int] == current);
        }
        match current {
            Some(slot) => {
                if slot.cloexec {
                    slots.set(i, None);
                    closed.push(slot);
                    proof {
                        assert(slots@[i as int] == None);
                    }
                }
            }
            None => {}
        }
        proof {
            assert forall|j: int| 0 <= j < i + 1 implies match #[trigger] old(slots)@[j] {
                Some(slot) => slot.cloexec ==> slots@[j] == None,
                None => slots@[j] == None,
            } by {
                if j < i as int {
                } else {
                    assert(j == i as int);
                }
            }
            assert forall|j: int| 0 <= j < i + 1 implies match #[trigger] old(slots)@[j] {
                Some(slot) => !slot.cloexec ==> slots@[j] == Some(slot),
                None => true,
            } by {
                if j < i as int {
                } else {
                    assert(j == i as int);
                }
            }
            assert forall|j: int| i + 1 <= j < slots@.len() implies slots@[j]
                == old(slots)@[j] by {
            }
        }
        i = i + 1;
    }
    proof {
        assert forall|j: int| 0 <= j < i as int implies match #[trigger] old(slots)@[j] {
            Some(slot) => slot.cloexec ==> slots@[j] == None,
            None => slots@[j] == None,
        } by {
            assert(0 <= j < i as int);
        }
        assert forall|j: int| 0 <= j < i as int implies match #[trigger] old(slots)@[j] {
            Some(slot) => !slot.cloexec ==> slots@[j] == Some(slot),
            None => true,
        } by {
            assert(0 <= j < i as int);
        }
    }
    closed
}

/// 对应 `FdTable::fork_clone`：槽位（含 cloexec）按值复制，描述编号共享。
fn fork_clone(slots: &Vec<Option<FdSlot>>) -> (child: Vec<Option<FdSlot>>)
    requires
        slots@.len() <= 1024,
    ensures
        child@ == slots@,
{
    slots.clone()
}

/// 定理：从空表连续 `alloc` 得到 `0..MAX_FDS-1`，满表后返回 `EMFILE`。
fn verify_fill_table(slots: &mut Vec<Option<FdSlot>>) -> (res: Result<usize, Errno>)
    requires
        old(slots)@.len() == 0,
    ensures
        final(slots)@.len() == 1024,
        res == Err(Errno::EMFILE),
        forall|i: int| 0 <= i < 1024 ==> final(slots)@[i] != None,
{
    let mut count: usize = 0;
    while count < 1024
        invariant
            0 <= count <= 1024,
            slots@.len() == count,
            slots@.len() <= 1024,
            forall|i: int| 0 <= i < count ==> slots@[i] == Some(
                FdSlot { object: (i + 1) as u32, cloexec: false },
            ),
        decreases 1024 - count,
    {
        let ghost pre = slots@;
        let r = alloc_slot(slots, 0, (count + 1) as u32, false, MAX_FDS, true);
        match r {
            Ok(fd) => {
                proof {
                    assert(fd < 1024);
                    if (fd as int) < (pre.len() as int) {
                        assert(pre[(fd as int)] == Some(
                            FdSlot { object: (fd + 1) as u32, cloexec: false },
                        ));
                        assert(pre[(fd as int)] == None);
                        assert(false);
                    }
                    assert((fd as int) >= (pre.len() as int));
                    assert((fd as int) == (pre.len() as int));
                    assert(slots@.len() == count + 1);
                    assert(slots@[count as int] == Some(
                        FdSlot { object: (count + 1) as u32, cloexec: false },
                    ));
                }
                count = count + 1;
            }
            Err(Errno::EMFILE) => {
                proof {
                    assert(count < 1024);
                    assert((pre.len() as int) == (count as int));
                    assert(false);
                }
            }
            Err(Errno::ENOMEM) => {
                proof {
                    assert(false);
                }
            }
            Err(Errno::EBADF) => {
                proof {
                    assert(false);
                }
            }
        }
    }
    let ghost before_full = slots@;
    let full = alloc_slot(slots, 0, 0, false, MAX_FDS, true);
    proof {
        match full {
            Ok(fd) => {
                assert(fd < 1024);
                assert((before_full.len() as int) == 1024);
                assert((fd as int) < (before_full.len() as int));
                assert(before_full[(fd as int)] == None);
                assert(before_full[(fd as int)] != None);
                assert(false);
            }
            Err(Errno::EMFILE) => {}
            Err(Errno::ENOMEM) => assert(false),
            Err(Errno::EBADF) => assert(false),
        }
    }
    full
}

/// 定理：rlimit NOFILE 转换限制在 `MAX_FDS` 内。
fn verify_nofile_limit() -> (ok: bool)
    ensures
        ok,
{
    let a = nofile_limit_of(0);
    let b = nofile_limit_of(7);
    let c = nofile_limit_of(1024);
    let d = nofile_limit_of(9999);
    proof {
        assert(a == 0);
        assert(b == 7);
        assert(c == 1024);
        assert(d == 1024);
    }
    true
}

/// 定理：cloexec 设置/读取与 take_cloexec 清理；限流 alloc 不放宽 MAX_FDS。
fn verify_cloexec_and_limit() -> (ok: bool)
    ensures
        ok,
{
    let mut slots: Vec<Option<FdSlot>> = Vec::new();
    let r0 = alloc_slot(&mut slots, 0, 1, false, 2, true);
    let r1 = alloc_slot(&mut slots, 0, 2, true, 2, true);
    proof {
        assert(r0 == Ok(0));
        assert(r1 == Ok(1));
        assert(slots@.len() == 2);
    }
    let r2 = alloc_slot(&mut slots, 0, 3, false, 2, true);
    proof {
        assert(r2 == Err(Errno::EMFILE));
        assert(slots@.len() == 2);
        assert(slots@[0] == Some(FdSlot { object: 1, cloexec: false }));
        assert(slots@[1] == Some(FdSlot { object: 2, cloexec: true }));
        assert(slots@.len() <= 1024);
    }
    let c0 = cloexec(&slots, 0);
    let c1 = cloexec(&slots, 1);
    let sc = set_cloexec(&mut slots, 0, true);
    proof {
        assert(c0 == Ok(false));
        assert(c1 == Ok(true));
        assert(sc == Ok(()));
        assert(slots@.len() == 2);
        assert(slots@.len() <= 1024);
    }
    let closed = take_cloexec(&mut slots);
    proof {
        assert(slots@[0] == None);
        assert(slots@[1] == None);
        assert(forall|k: int| 0 <= k < closed@.len() ==> closed@[k].cloexec);
    }
    let mut two: Vec<Option<FdSlot>> = Vec::new();
    let _ = alloc_slot(&mut two, 0, 1, false, MAX_FDS, true);
    let _ = alloc_slot(&mut two, 0, 2, false, MAX_FDS, true);
    let child = fork_clone(&two);
    proof {
        assert(child@ == two@);
    }
    let _ = set(&mut two, 0, 9, true);
    proof {
        assert(two@[0] == Some(FdSlot { object: 9, cloexec: false }));
        assert(child@[0] == Some(FdSlot { object: 1, cloexec: false }));
    }
    let closed_slot = close(&mut two, 0);
    proof {
        assert(closed_slot == Some(FdSlot { object: 9, cloexec: false }));
    }
    true
}

fn main() {}

} // verus!
