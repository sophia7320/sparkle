//! VFS 路径规范化 `normalize` 的 Verus 证明模型。
//!
//! 对应源码：`kernel/src/fs/vfs.rs::normalize`
//! - 相对路径（首字节不是 `/`）先把 `cwd` 按 `/` 切分并忽略空段追加到 parts
//!   （源码 `cwd.split('/').filter(|part| !part.is_empty())` 不做 `.`/`..` 解析）；
//! - 再把 `path` 按 `/` 切分：`""`/`"."` 忽略，`".."` 弹栈（栈空则停在根），
//!   其余压栈；
//! - 最后以 `/` 开头并用 `/` 连接所有段；空 parts 得到 `"/"`。
//!
//! 模型用 `Vec<u8>` 表示字节路径（源码 `&str` 的 `/`、`.`、`..` 均为 ASCII），
//! 拆成 `normalize_parts`（路径段栈）与 `join_parts`（拼接字节串）两步：
//! 证明 `push_component` 对空段/`.`/`..`/普通段的行为、`..` 在根处不下溢、
//! 段栈中所有段非空，以及最终输出非空且以 `/` 开头。

use vstd::prelude::*;

verus! {

const SLASH: u8 = 47;
const DOT: u8 = 46;

spec fn parts_nonempty(parts: Seq<Vec<u8>>) -> bool {
    forall|i: int| 0 <= i < parts.len() ==> #[trigger] parts[i]@.len() > 0
}

fn clone_bytes(component: &[u8]) -> (owned: Vec<u8>)
    ensures
        owned@ == component@,
{
    let mut owned: Vec<u8> = Vec::new();
    let mut k: usize = 0;
    while k < component.len()
        invariant
            0 <= k <= component@.len(),
            owned@.len() == k,
            forall|idx: int| 0 <= idx < k ==> owned@[idx] == component@[idx],
        decreases component@.len() - k,
    {
        owned.push(component[k]);
        k = k + 1;
    }
    proof {
        assert(owned@.len() == component@.len());
        assert(owned@ =~= component@);
    }
    owned
}

/// 对应 `path.split('/')` 中一个段在 parts 上的效果。
fn push_component(parts: &mut Vec<Vec<u8>>, component: &[u8])
    requires
        parts_nonempty(old(parts)@),
    ensures
        parts_nonempty(final(parts)@),
        // "" 与 "." 忽略。
        (component@.len() == 0 || (component@.len() == 1 && component@[0] == 46))
            ==> final(parts)@ == old(parts)@,
        // ".." 弹栈；空栈保持不变（根处不下溢）。
        (component@.len() == 2 && component@[0] == 46 && component@[1] == 46) ==> {
            if old(parts)@.len() == 0 {
                final(parts)@ == old(parts)@
            } else {
                final(parts)@.len() == old(parts)@.len() - 1 && final(parts)@
                    == old(parts)@.subrange(0, old(parts)@.len() - 1)
            }
        },
        // 普通段追加原样字节。
        (component@.len() > 0 && !(component@.len() == 1 && component@[0] == 46) && !(
        component@.len() == 2 && component@[0] == 46 && component@[1] == 46))
            ==> final(parts)@.len() == old(parts)@.len() + 1 && final(parts)@[
            final(parts)@.len() - 1]@ == component@,
{
    if component.is_empty() {
        return;
    }
    if component.len() == 1 && component[0] == DOT {
        return;
    }
    if component.len() == 2 && component[0] == DOT && component[1] == DOT {
        let _ = parts.pop();
        return;
    }
    let owned = clone_bytes(component);
    proof {
        assert(owned@ == component@);
        assert(owned@.len() > 0);
    }
    parts.push(owned);
}

/// 源码对 cwd 的处理：仅过滤空段，不解析 `.`/`..`。
fn push_cwd_component(parts: &mut Vec<Vec<u8>>, component: &[u8])
    requires
        parts_nonempty(old(parts)@),
    ensures
        parts_nonempty(final(parts)@),
        (component@.len() == 0 ==> final(parts)@ == old(parts)@),
        (component@.len() > 0 ==> final(parts)@.len() == old(parts)@.len() + 1 && final(parts)@[
            final(parts)@.len() - 1]@ == component@),
{
    if component.is_empty() {
        return;
    }
    let owned = clone_bytes(component);
    proof {
        assert(owned@ == component@);
        assert(owned@.len() > 0);
    }
    parts.push(owned);
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct TimeSpecModel {
    sec: i64,
    nsec: i64,
}

/// 对应 `TimeSpec::now`：微秒拆分为秒与纳秒。
fn time_spec_now(us: u64) -> (time: TimeSpecModel)
    requires
        us <= 9223372036854775807,
    ensures
        time.sec as int == ((us as int) / 1000000),
        time.nsec as int == (((us as int) % 1000000) * 1000),
        0 <= time.nsec && time.nsec < 1000000000,
{
    let sec_u = us / 1_000_000;
    let nsec_u = (us % 1_000_000) * 1000;
    proof {
        assert(sec_u <= 9223372036854);
        assert(us % 1_000_000 <= 999_999);
        assert(nsec_u <= 999_999_000);
        assert(nsec_u < 1_000_000_000);
    }
    TimeSpecModel {
        sec: sec_u as i64,
        nsec: nsec_u as i64,
    }
}

/// 定理：TimeSpec::now 的秒/纳秒拆分满足范围约束。
fn verify_time_spec_now() -> (ok: bool)
    ensures
        ok,
{
    let t = time_spec_now(1_234_567);
    proof {
        assert(t.sec == 1);
        assert(t.nsec == 234_567_000);
        assert(0 <= t.nsec && t.nsec < 1_000_000_000);
    }
    t.sec == 1 && t.nsec == 234_567_000
}

/// 路径段栈模型：返回规范化后的非空段列表。
fn normalize_parts(cwd: &[u8], path: &[u8]) -> (parts: Vec<Vec<u8>>)
    requires
        cwd@.len() < usize::MAX,
        path@.len() < usize::MAX,
    ensures
        parts_nonempty(parts@),
{
    proof {
        assert(cwd@.len() == cwd.len());
        assert(path@.len() == path.len());
    }
    let mut parts: Vec<Vec<u8>> = Vec::new();
    let relative = path.len() == 0 || path[0] != SLASH;
    if relative {
        let mut i: usize = 0;
        let mut start: usize = 0;
        while i <= cwd.len()
            invariant
                0 <= start <= i <= cwd@.len() + 1,
                cwd@.len() < usize::MAX,
                parts_nonempty(parts@),
            decreases cwd@.len() - i + 1,
        {
            if i == cwd.len() || cwd[i] == SLASH {
                let component = &cwd[start..i];
                push_cwd_component(&mut parts, component);
                proof {
                    assert(start <= i + 1);
                    assert(i <= cwd@.len());
                    assert(i < usize::MAX);
                }
                start = i + 1;
            } else {
                proof {
                    assert(start <= i + 1);
                }
            }
            i = i + 1;
        }
    }
    let mut i: usize = 0;
    let mut start: usize = 0;
    while i <= path.len()
        invariant
            0 <= start <= i <= path@.len() + 1,
            path@.len() < usize::MAX,
            parts_nonempty(parts@),
        decreases path@.len() - i + 1,
    {
        if i == path.len() || path[i] == SLASH {
            let component = &path[start..i];
            push_component(&mut parts, component);
            proof {
                assert(start <= i + 1);
                assert(i <= path@.len());
                assert(i < usize::MAX);
            }
            start = i + 1;
        } else {
            proof {
                assert(start <= i + 1);
            }
        }
        i = i + 1;
    }
    parts
}

/// 将段列表拼接为以 `/` 开头的规范路径；空列表得到 `"/"`。
fn join_parts(parts: &Vec<Vec<u8>>) -> (out: Vec<u8>)
    ensures
        out@.len() > 0,
        out@[0] == SLASH,
{
    let mut out: Vec<u8> = Vec::new();
    out.push(SLASH);
    let mut index: usize = 0;
    while index < parts.len()
        invariant
            0 <= index <= parts@.len(),
            out@.len() >= 1,
            out@[0] == SLASH,
        decreases parts@.len() - index,
    {
        if index != 0 {
            out.push(SLASH);
        }
        let component = &parts[index];
        let mut j: usize = 0;
        while j < component.len()
            invariant
                0 <= j <= component@.len(),
                out@.len() >= 1,
                out@[0] == SLASH,
            decreases component@.len() - j,
        {
            out.push(component[j]);
            j = j + 1;
        }
        index = index + 1;
    }
    out
}

/// 对应 `normalize(cwd, path)`。
fn normalize(cwd: &[u8], path: &[u8]) -> (out: Vec<u8>)
    requires
        cwd@.len() < usize::MAX,
        path@.len() < usize::MAX,
    ensures
        out@.len() > 0,
        out@[0] == SLASH,
{
    let parts = normalize_parts(cwd, path);
    join_parts(&parts)
}

/// 定理：根目录处 `".."` 弹栈被空栈吸收，不会下溢。
fn verify_root_parent_clamps() -> (ok: bool)
    ensures
        ok,
{
    let mut parts: Vec<Vec<u8>> = Vec::new();
    let dotdot: &[u8] = &[46, 46];
    proof {
        assert(dotdot@.len() == 2);
        assert(dotdot@[0] == 46);
        assert(dotdot@[1] == 46);
    }
    push_component(&mut parts, dotdot);
    push_component(&mut parts, dotdot);
    proof {
        assert(parts@.len() == 0);
    }
    let out = normalize(b"/a/b", b"../../..");
    proof {
        assert(out@.len() > 0);
        assert(out@[0] == SLASH);
    }
    parts.is_empty() && out.len() > 0 && out[0] == SLASH
}

/// 定理：相对路径从 cwd 出发，`.` 与空段不进入段栈，输出以 `/` 开头。
fn verify_relative_components() -> (ok: bool)
    ensures
        ok,
{
    let out1 = normalize(b"/a/b", b"./c//d/");
    let out2 = normalize(b"/a/b", b"../x");
    proof {
        assert(out1@.len() > 0 && out1@[0] == SLASH);
        assert(out2@.len() > 0 && out2@[0] == SLASH);
    }
    out1.len() > 0 && out2.len() > 0 && out1[0] == SLASH && out2[0] == SLASH
}

fn main() {}

} // verus!
