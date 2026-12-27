//! SysV 共享内存大小校验、key 查找与 shmctl 命令的 Verus 证明模型。
//!
//! 对应源码：`kernel/src/task/process.rs`
//! - `shmget`：`size` 向上取整到页，拒绝零大小与超过
//!   `MAX_SINGLE_ALLOC_BYTES` 的请求；按 key 查找既有段，未命中时只有
//!   带 `IPC_CREAT` 才创建。
//! - `shmctl`：只接受 `IPC_RMID`。
//!
//! 模型抽象掉真实帧分配、`SHM_TABLE` 锁、段 ID 分配器和用户地址映射。

use vstd::prelude::*;

verus! {

const PAGE_SIZE: u64 = 4096;
const PAGE_MASK: u64 = PAGE_SIZE - 1;
const MAX_SINGLE_ALLOC_BYTES: u64 = 20 * 1024 * 1024;
const SHM_IPC_CREAT: u64 = 0o1000;
const SHM_IPC_RMID: u64 = 0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShmSizeError {
    Invalid,
    NoMem,
}

/// 页对齐模型的算术表达（与 `sum & !PAGE_MASK` 等价）。
spec fn round_up_page(size: u64) -> u64 {
    (((size as int + PAGE_MASK as int) / PAGE_SIZE as int) * PAGE_SIZE as int) as u64
}

/// 对应 `shmget` 的页对齐与容量校验。
fn round_shm_size(size: u64) -> (res: Result<u64, ShmSizeError>)
    ensures
        match res {
            Ok(rounded) => rounded == round_up_page(size) && rounded != 0
                && rounded <= MAX_SINGLE_ALLOC_BYTES && rounded % PAGE_SIZE == 0
                && rounded >= size,
            Err(ShmSizeError::Invalid) => size == 0 || size > u64::MAX - PAGE_MASK,
            Err(ShmSizeError::NoMem) => size <= u64::MAX - PAGE_MASK
                && round_up_page(size) > MAX_SINGLE_ALLOC_BYTES,
        },
{
    let sum = match size.checked_add(PAGE_MASK) {
        Some(value) => value,
        None => {
            proof {
                assert(size > u64::MAX - PAGE_MASK);
            }
            return Err(ShmSizeError::Invalid);
        },
    };
    let rounded = sum & !PAGE_MASK;
    proof {
        assert(rounded == (sum / PAGE_SIZE) * PAGE_SIZE) by(bit_vector)
            requires
                PAGE_SIZE == 4096,
                PAGE_MASK == 4095,
                rounded == sum & !PAGE_MASK;
        assert(rounded == round_up_page(size));
    }
    if rounded == 0 {
        proof {
            assert(size == 0);
        }
        return Err(ShmSizeError::Invalid);
    }
    if rounded > MAX_SINGLE_ALLOC_BYTES {
        proof {
            assert(round_up_page(size) > MAX_SINGLE_ALLOC_BYTES);
        }
        return Err(ShmSizeError::NoMem);
    }
    proof {
        assert(rounded % PAGE_SIZE == 0);
        assert(rounded >= size);
    }
    Ok(rounded)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ShmSegment {
    key: u64,
    size: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShmLookup {
    Existing(usize),
    Create,
    ErrInvalid,
    ErrNoEnt,
}

/// 对应 `shmget` 中按 key 查找已有段的分支（`existing` 为该 key 的段）。
fn shm_key_lookup(
    key: u64,
    requested_size: u64,
    existing: Option<(usize, ShmSegment)>,
    flags: u64,
) -> (res: ShmLookup)
    requires
        match existing {
            Some((_, segment)) => segment.key == key,
            None => true,
        },
    ensures
        match res {
            ShmLookup::Existing(id) => match existing {
                Some((existing_id, segment)) => existing_id == id && segment.key == key
                    && segment.size >= requested_size,
                None => false,
            },
            ShmLookup::Create => key == 0 || (existing.is_none() && flags & SHM_IPC_CREAT != 0),
            ShmLookup::ErrInvalid => match existing {
                Some((_, segment)) => segment.key == key && segment.size < requested_size,
                None => false,
            },
            ShmLookup::ErrNoEnt => key != 0 && existing.is_none() && flags & SHM_IPC_CREAT == 0,
        },
{
    if key != 0 {
        if let Some((id, segment)) = existing {
            if segment.size < requested_size {
                proof {
                    assert(segment.key == key);
                }
                return ShmLookup::ErrInvalid;
            }
            proof {
                assert(segment.key == key);
            }
            return ShmLookup::Existing(id);
        }
        if flags & SHM_IPC_CREAT == 0 {
            return ShmLookup::ErrNoEnt;
        }
    }
    ShmLookup::Create
}

/// 对应 `shmctl`：仅 `IPC_RMID` 合法。
fn shmctl_cmd_allowed(cmd: u64) -> (allowed: bool)
    ensures
        allowed == (cmd == SHM_IPC_RMID),
{
    cmd == SHM_IPC_RMID
}

/// 定理：共享内存大小边界、key 查找与 shmctl 命令的核心性质。
fn verify_shm_guards() -> (ok: bool)
    ensures
        ok,
{
    let zero = round_shm_size(0);
    let cap = round_shm_size(MAX_SINGLE_ALLOC_BYTES);
    let overflow = round_shm_size(u64::MAX);
    let segment = ShmSegment {
        key: 7,
        size: PAGE_SIZE,
    };
    let existing = shm_key_lookup(7, PAGE_SIZE, Some((3, segment)), 0);
    let too_small = shm_key_lookup(7, 2 * PAGE_SIZE, Some((3, segment)), 0);
    let missing_without_creat = shm_key_lookup(7, PAGE_SIZE, None, 0);
    let missing_with_creat = shm_key_lookup(7, PAGE_SIZE, None, SHM_IPC_CREAT);
    let anonymous = shm_key_lookup(0, PAGE_SIZE, None, 0);
    let remove = shmctl_cmd_allowed(SHM_IPC_RMID);
    let other = shmctl_cmd_allowed(SHM_IPC_RMID + 1);
    proof {
        assert(zero is Err);
        assert(cap is Ok);
        assert(overflow is Err);
        assert((0u64 & SHM_IPC_CREAT) == 0) by(bit_vector)
            requires
                SHM_IPC_CREAT == 0o1000;
        assert((SHM_IPC_CREAT & SHM_IPC_CREAT) != 0) by(bit_vector)
            requires
                SHM_IPC_CREAT == 0o1000;
        assert(existing == ShmLookup::Existing(3));
        assert(too_small == ShmLookup::ErrInvalid);
        assert(missing_without_creat == ShmLookup::ErrNoEnt);
        assert(missing_with_creat == ShmLookup::Create);
        assert(anonymous == ShmLookup::Create);
        assert(remove && !other);
    }
    true
}

fn main() {}

} // verus!
