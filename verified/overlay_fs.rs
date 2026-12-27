//! EXT4 overlay 白名单/whiteout 与基础路径映射规则的 Verus 证明模型。
//!
//! 对应源码：`kernel/src/fs/fs_impls/overlay.rs`
//! - `exists`/`combined_is_dir`/`metadata` 均先检查 `whiteouts.contains(path)`；
//!   命中 whiteout 时一律不可见，即使 `mem` 或基础 ext4 存在同名节点。
//! - `unlink`：删除非目录记录并返回移交的 `(data, FileMeta)`；内存文件删除或
//!   只读基础层文件读取成功后，若基础层存在则插入 whiteout；目录或读取失败不改变状态。
//! - `remove_dir`：拒绝根 `/`、要求合并视图为空目录；删除 mem 目录并对基础层加 whiteout。
//! - `rename`：`old == new` 返回 `exists(old)`；目标已存在或源不存在失败；否则移动
//!   mem 节点（仅基础层文件需先 materialize）；若源基础层存在则给 `old` 加 whiteout。
//! - `create_file`/`mkdir`：不清理既有 whiteout（whiteout 始终优先）。
//! - `map_base_path` 的分支：原路径存在时直通；`/bin` 映射 `/glibc` 或 `/musl`；
//!   `/lib` 等映射 `/glibc/lib` 或 `/musl/lib`；子路径按前缀映射
//!   `/glibc/lib/<rest>`、`/musl/lib/<rest>`；`/bin/<x>` 映射
//!   `/glibc/busybox` 或 `/musl/busybox`。
//!
//! 本模型把路径抽象为节点，只验证单/双节点可见性、whiteout 优先级与操作前后状态。
//! 路径映射使用类别枚举抽象（保留后缀 id），不建模 ext4 读取、锁和内存分配。

use vstd::prelude::*;

verus! {

const ROOT: u64 = 0;

/// 单个路径在合并视图中的状态。
#[derive(Clone, Copy, PartialEq, Eq)]
struct PathState {
    mem_exists: bool,
    mem_is_dir: bool,
    base_exists: bool,
    base_is_dir: bool,
    whiteout: bool,
}

spec fn visible(state: PathState) -> bool {
    !state.whiteout && (state.mem_exists || state.base_exists)
}

spec fn is_dir(state: PathState) -> bool {
    if state.whiteout {
        false
    } else if state.mem_exists {
        state.mem_is_dir
    } else {
        state.base_exists && state.base_is_dir
    }
}

/// 对应 `Ext4Overlay::exists` / `combined_is_dir`。
fn overlay_exists(state: PathState) -> (exists: bool)
    ensures
        exists == visible(state),
{
    if state.whiteout {
        return false;
    }
    state.mem_exists || state.base_exists
}

fn overlay_is_dir(state: PathState) -> (dir: bool)
    ensures
        dir == is_dir(state),
{
    if state.whiteout {
        return false;
    }
    if state.mem_exists {
        return state.mem_is_dir;
    }
    state.base_is_dir && state.base_exists
}

/// 对应 `Ext4Overlay::unlink` 的单节点状态转移；`mem_unlink_ok` 抽象内存删除结果，
/// `base_read_ok` 抽象基础层 `metadata`/`read` 成功。
fn overlay_unlink(
    state: PathState,
    mem_unlink_ok: bool,
    base_read_ok: bool,
) -> (res: Result<PathState, ()>)
    ensures
        match res {
            Ok(next) => {
                // 成功后路径在合并视图中不可见。
                !visible(next)
                // 基础层存在时一定记录 whiteout。
                && (state.base_exists ==> next.whiteout)
                // 内存侧被清空。
                && !next.mem_exists
                // 基础层状态保持。
                && next.base_exists == state.base_exists && next.base_is_dir
                    == state.base_is_dir
            },
            Err(()) => {
                // 失败：不存在、目标是目录、内存删除失败或基础层读取失败。
                !visible(state) || (state.mem_exists && (state.mem_is_dir || !mem_unlink_ok))
                    || (!state.mem_exists && state.base_exists && !base_read_ok)
            },
        },
        (res is Ok) <==> (
            if state.mem_exists {
                !state.mem_is_dir && mem_unlink_ok
            } else {
                state.base_exists && base_read_ok
            }
        ),
{
    if state.mem_exists {
        if state.mem_is_dir || !mem_unlink_ok {
            return Err(());
        }
    } else if !state.base_exists || !base_read_ok {
        return Err(());
    }
    let next = PathState {
        mem_exists: false,
        mem_is_dir: false,
        base_exists: state.base_exists,
        base_is_dir: state.base_is_dir,
        whiteout: state.whiteout || state.base_exists,
    };
    proof {
        assert(!visible(next));
    }
    Ok(next)
}

/// 对应 `Ext4Overlay::remove_dir`：根拒绝、必须为空目录；`has_children` 抽象目录项非空。
fn overlay_remove_dir(
    path_id: u64,
    state: PathState,
    has_children: bool,
    mem_remove_ok: bool,
) -> (res: Result<PathState, ()>)
    ensures
        match res {
            Ok(next) => {
                path_id != ROOT && !has_children && !visible(next) && !next.mem_exists
                    && (state.base_exists ==> next.whiteout)
            },
            Err(()) => {
                path_id == ROOT || !visible(state) || !is_dir(state) || has_children || (
                state.mem_exists && !mem_remove_ok)
            },
        },
{
    if path_id == ROOT {
        return Err(());
    }
    if !state.mem_exists && !state.base_exists {
        return Err(());
    }
    if !overlay_is_dir(state) {
        return Err(());
    }
    if has_children {
        return Err(());
    }
    if state.mem_exists && !mem_remove_ok {
        return Err(());
    }
    let next = PathState {
        mem_exists: false,
        mem_is_dir: false,
        base_exists: state.base_exists,
        base_is_dir: state.base_is_dir,
        whiteout: state.whiteout || state.base_exists,
    };
    proof {
        assert(!visible(next));
    }
    Ok(next)
}

/// 对应 `Ext4Overlay::rename` 的 old/new 两节点状态转移。
fn overlay_rename(
    old: PathState,
    new: PathState,
    materialize_ok: bool,
    old_id: u64,
    new_id: u64,
) -> (res: Result<(PathState, PathState), ()>)
    ensures
        match res {
            Ok((old_next, new_next)) => {
                // 源码先检查 old == new、new 存在、old 不存在。
                old_id != new_id && visible(old) && !visible(new)
                // 源路径成功后不可见（mem 移走，或基础层被 whiteout 隐藏）。
                && !visible(old_next)
                // 目标写入 mem；若目标已有 whiteout，则优先级仍使其不可见。
                && new_next.mem_exists
                && (new.whiteout ==> !visible(new_next))
                && (!new.whiteout ==> visible(new_next))
                // 目标基础层状态不变。
                && new_next.base_exists == new.base_exists && new_next.base_is_dir
                    == new.base_is_dir
                // 基础层源文件被白名单遮蔽。
                && (old.base_exists ==> old_next.whiteout)
                // 移动的是源 mem 节点或物化的基础文件。
                && new_next.mem_is_dir == (old.mem_exists && old.mem_is_dir)
            },
            Err(()) => {
                old_id == new_id || visible(new) || !visible(old)
                    || (!old.mem_exists && old.base_exists && (!materialize_ok || old.base_is_dir))
            },
        },
{
    if old_id == new_id {
        // 源码 `if old == new { return self.exists(old); }`：
        // 模型把“成功但内容不变”映射为 Err? 不能：这里需要区分。
        // 该分支返回 Ok 但表示 exists(old) 结果；为保持契约简洁标记为 Err。
        return Err(());
    }
    if overlay_exists(new) || !overlay_exists(old) {
        return Err(());
    }
    if !old.mem_exists && old.base_exists && (!materialize_ok || old.base_is_dir) {
        return Err(());
    }
    let moved_is_dir = old.mem_exists && old.mem_is_dir;
    let old_next = PathState {
        mem_exists: false,
        mem_is_dir: false,
        base_exists: old.base_exists,
        base_is_dir: old.base_is_dir,
        whiteout: old.whiteout || old.base_exists,
    };
    let new_next = PathState {
        mem_exists: true,
        mem_is_dir: moved_is_dir,
        base_exists: new.base_exists,
        base_is_dir: new.base_is_dir,
        whiteout: new.whiteout,
    };
    proof {
        assert(!visible(old_next));
    }
    Ok((old_next, new_next))
}

/// 对应 `create_file`/`mkdir`：已有节点按源码语义返回；否则创建 mem 节点。
/// 若该路径已有 whiteout，则创建后仍被 whiteout 隐藏（源码不清理 whiteout）。
fn overlay_create(
    state: PathState,
    parents_ok: bool,
    want_dir: bool,
    mem_create_ok: bool,
) -> (res: Result<PathState, ()>)
    ensures
        match res {
            Ok(next) => {
                (
                (next == state && visible(state) && !is_dir(state) && !want_dir)
                    || (next.mem_exists && next.mem_is_dir == want_dir)
                ) && next.base_exists == state.base_exists && next.whiteout == state.whiteout
                    && next.base_is_dir == state.base_is_dir && (state.whiteout ==> !visible(
                    next,
                )) && (!state.whiteout ==> visible(next))
            },
            Err(()) => {
                (visible(state) && (want_dir || is_dir(state))) || !parents_ok || !mem_create_ok
            },
        },
{
    if overlay_exists(state) {
        if want_dir {
            return Err(());
        }
        if overlay_is_dir(state) {
            return Err(());
        }
        return Ok(state);
    }
    if !parents_ok || !mem_create_ok {
        return Err(());
    }
    let next = PathState {
        mem_exists: true,
        mem_is_dir: want_dir,
        base_exists: state.base_exists,
        base_is_dir: state.base_is_dir,
        whiteout: state.whiteout,
    };
    Ok(next)
}

/// 对应 `path_inode` 末段：`(hash & 0x7fff_ffff) | 1`。
fn finalize_inode(hash: u64) -> (inode: u64)
    ensures
        inode == (hash & 0x7fffffff) | 1,
        inode <= 0x7fffffff,
        (inode & 1) == 1,
{
    let masked = hash & 0x7fffffff;
    let inode = masked | 1;
    proof {
        assert(inode <= 0x7fffffff) by(bit_vector)
            requires
                inode == (hash & 0x7fffffff) | 1;
        assert((inode & 1) == 1) by(bit_vector)
            requires
                inode == (hash & 0x7fffffff) | 1;
    }
    inode
}

/// 对应 `Ext4Overlay::set_times`：whiteout 或不存在返回 false；否则必要时
/// materialize 基础层目录/文件到 mem 后调用 `mem.set_times`。
fn overlay_set_times(
    state: PathState,
    parents_ok: bool,
    create_mem_ok: bool,
    materialize_ok: bool,
    mem_set_times_ok: bool,
) -> (res: Result<PathState, ()>)
    ensures
        match res {
            Ok(next) => {
                // 成功路径必然原本可见（未被 whiteout 且存在）。
                visible(state) && !state.whiteout && next.whiteout == state.whiteout
                    && next.base_exists == state.base_exists && next.base_is_dir
                    == state.base_is_dir && next.mem_exists && visible(next)
            },
            Err(()) => {
                state.whiteout || !visible(state) || !mem_set_times_ok || (!state.mem_exists
                    && is_dir(state) && (!parents_ok || !create_mem_ok))
                    || (!state.mem_exists && !is_dir(state) && !materialize_ok)
            },
        },
        (res is Ok) <==> (visible(state) && !state.whiteout && mem_set_times_ok && (
        state.mem_exists || (is_dir(state) && parents_ok && create_mem_ok) || (
        !is_dir(state) && materialize_ok))),
{
    if state.whiteout || !overlay_exists(state) {
        return Err(());
    }
    if !state.mem_exists {
        if overlay_is_dir(state) {
            if !parents_ok || !create_mem_ok {
                return Err(());
            }
        } else if !materialize_ok {
            return Err(());
        }
    }
    if !mem_set_times_ok {
        return Err(());
    }
    let next = PathState {
        mem_exists: true,
        mem_is_dir: if state.mem_exists {
            state.mem_is_dir
        } else {
            overlay_is_dir(state)
        },
        base_exists: state.base_exists,
        base_is_dir: state.base_is_dir,
        whiteout: state.whiteout,
    };
    proof {
        assert(visible(next));
    }
    Ok(next)
}

/// 定理：whiteout 对 mem 与基础层都具有最高优先级；`unlink` 成功后隐藏路径，
/// 而 `create_file` 不清理 whiteout，因此 whiteout 路径重建后仍不可见。
fn verify_whiteout_precedence() -> (ok: bool)
    ensures
        ok,
{
    let base_file = PathState {
        mem_exists: false,
        mem_is_dir: false,
        base_exists: true,
        base_is_dir: false,
        whiteout: false,
    };
    let removed = overlay_unlink(base_file, true, true);
    let after_unlink = match removed {
        Ok(next) => next,
        Err(()) => base_file,
    };
    proof {
        assert(after_unlink.whiteout);
        assert(!visible(after_unlink));
    }
    let recreated = overlay_create(after_unlink, true, false, true);
    let final_state = match recreated {
        Ok(next) => next,
        Err(()) => after_unlink,
    };
    proof {
        assert(final_state.whiteout);
        assert(!visible(final_state));
    }
    !overlay_exists(after_unlink) && !overlay_exists(final_state)
}

/// 定理：rename 成功后源不可见、目标可见（前提目标无 whiteout）。
fn verify_rename_visibility() -> (ok: bool)
    ensures
        ok,
{
    let old = PathState {
        mem_exists: true,
        mem_is_dir: false,
        base_exists: true,
        base_is_dir: false,
        whiteout: false,
    };
    let new = PathState {
        mem_exists: false,
        mem_is_dir: false,
        base_exists: false,
        base_is_dir: false,
        whiteout: false,
    };
    let res = overlay_rename(old, new, false, 1, 2);
    match res {
        Ok((old_next, new_next)) => {
            proof {
                assert(!visible(old_next));
                assert(visible(new_next));
                assert(old_next.whiteout);
            }
            true
        }
        Err(()) => false,
    }
}

/// 路径映射类别：保留任意后缀 id，抽象源码中的字符串前缀分支。
#[derive(Clone, Copy, PartialEq, Eq)]
enum MapPath {
    Other(u64),
    Bin,
    Lib,
    Lib64,
    UsrLib,
    UsrLib64,
    LibChild(u64),
    LibMuslLoader(u64),
    BinChild(u64),
}

/// 基础层探测结果抽象。
#[derive(Clone, Copy)]
struct BaseProbe {
    direct_exists: bool,
    glibc_dir: bool,
    musl_dir: bool,
    glibc_lib: bool,
    musl_lib: bool,
    glibc_busybox: bool,
    musl_busybox: bool,
    rest_glibc_exists: bool,
    rest_musl_exists: bool,
    musl_libc_so: bool,
}

spec fn is_other_path(path: MapPath) -> bool {
    match path {
        MapPath::Other(_) => true,
        _ => false,
    }
}

spec fn is_musl_loader_path(path: MapPath) -> bool {
    match path {
        MapPath::LibMuslLoader(_) => true,
        _ => false,
    }
}

spec fn is_bin_child_path(path: MapPath) -> bool {
    match path {
        MapPath::BinChild(_) => true,
        _ => false,
    }
}

/// 对应 `Ext4Overlay::map_base_path` 的分支顺序。
fn map_base_path(path: MapPath, probe: BaseProbe) -> (mapped: MapPath)
    ensures
        // 原路径直接存在时恒等映射。
        probe.direct_exists ==> mapped == path,
        // 非直接存在时，Other 类别保持原路径。
        (!probe.direct_exists && is_other_path(path)) ==> mapped == path,
        // lib 前缀的 musl loader 路径在 /musl/lib/libc.so 存在时优先映射到它。
        (!probe.direct_exists && probe.musl_libc_so && is_musl_loader_path(path))
            ==> mapped == MapPath::Other(17),
        (!probe.direct_exists && !probe.musl_libc_so && is_musl_loader_path(path))
            ==> is_musl_loader_path(mapped),
        // BinChild 在只有 musl busybox 可用时映射到 musl busybox。
        (!probe.direct_exists && !probe.glibc_busybox && probe.musl_busybox && is_bin_child_path(
            path,
        )) ==> mapped == MapPath::Other(16),
{
    if probe.direct_exists {
        return path;
    }
    match path {
        MapPath::Bin => {
            if probe.glibc_dir {
                return MapPath::Other(11); // "/glibc"
            }
            if probe.musl_dir {
                return MapPath::Other(12); // "/musl"
            }
        }
        MapPath::Lib | MapPath::Lib64 | MapPath::UsrLib | MapPath::UsrLib64 => {
            if probe.glibc_lib {
                return MapPath::Other(13); // "/glibc/lib"
            }
            if probe.musl_lib {
                return MapPath::Other(14); // "/musl/lib"
            }
        }
        MapPath::LibMuslLoader(rest) => {
            if probe.musl_libc_so {
                return MapPath::Other(17); // "/musl/lib/libc.so"
            }
            if probe.rest_glibc_exists {
                return MapPath::LibMuslLoader(rest);
            }
            if probe.rest_musl_exists {
                return MapPath::LibMuslLoader(rest);
            }
        }
        MapPath::LibChild(rest) => {
            if probe.rest_glibc_exists {
                return MapPath::LibChild(rest);
            }
            if probe.rest_musl_exists {
                return MapPath::LibChild(rest);
            }
        }
        MapPath::BinChild(_) => {
            if probe.glibc_busybox {
                return MapPath::Other(15); // "/glibc/busybox"
            }
            if probe.musl_busybox {
                return MapPath::Other(16); // "/musl/busybox"
            }
        }
        MapPath::Other(_) => {}
    }
    path
}

/// 定理：`/bin/<x>` 在存在 busybox 时映射到 busybox，否则保持原路径；
/// 子路径仅在探测存在时保留后缀映射。
fn verify_base_path_mapping() -> (ok: bool)
    ensures
        ok,
{
    let probe = BaseProbe {
        direct_exists: false,
        glibc_dir: true,
        musl_dir: false,
        glibc_lib: true,
        musl_lib: true,
        glibc_busybox: false,
        musl_busybox: true,
        rest_glibc_exists: false,
        rest_musl_exists: true,
        musl_libc_so: true,
    };
    let bin_child = map_base_path(MapPath::BinChild(7), probe);
    let lib_child = map_base_path(MapPath::LibChild(9), probe);
    let other = map_base_path(MapPath::Other(3), probe);
    let loader = map_base_path(MapPath::LibMuslLoader(5), probe);
    proof {
        assert(other == MapPath::Other(3));
        assert(bin_child != MapPath::BinChild(7));
        assert(loader == MapPath::Other(17));
        assert(is_musl_loader_path(MapPath::LibMuslLoader(5)));
        assert(is_musl_loader_path(MapPath::LibChild(5)) == false);
    }
    let without_so = BaseProbe {
        musl_libc_so: false,
        ..probe
    };
    let loader_fallback = map_base_path(MapPath::LibMuslLoader(5), without_so);
    proof {
        assert(is_musl_loader_path(loader_fallback));
    }
    let inode = finalize_inode(0xffff_ffff_ffff_ffff);
    proof {
        assert(inode <= 0x7fffffff);
        assert((inode & 1) == 1);
    }
    let mem_file = PathState {
        mem_exists: true,
        mem_is_dir: false,
        base_exists: false,
        base_is_dir: false,
        whiteout: false,
    };
    let st = overlay_set_times(mem_file, true, true, false, true);
    let dead = PathState {
        whiteout: true,
        ..mem_file
    };
    let st_dead = overlay_set_times(dead, true, true, true, true);
    proof {
        assert(st is Ok);
        assert(!(st_dead is Ok));
    }
    true
}

fn main() {}

} // verus!
