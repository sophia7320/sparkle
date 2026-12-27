//! 网络循环回环栈的 token/端口分配与地址转换的 Verus 证明模型。
//!
//! 对应源码：`kernel/src/net/mod.rs`
//! - `TOKEN_BASE = 0x4000_0000`、`TOKEN_COUNT = 0x0400_0000`
//!   （`is_token` 范围、`NetState::alloc_token` 取模回绕）。
//! - `NetState::alloc_port`：端口范围 `[40000, 60000)`，最多轮询 20000 次，
//!   遇未占用端口返回，否则回退 `40000`。
//! - `SockAddr::any` / `loopback` / `is_any` / `converted` 与 `v4_from_v6`
//!   的 IPv4/IPv6 映射规则。
//!
//! 模型不建模 socket 表/锁、队列字节、阻塞唤醒与 syscall 参数解析。

use vstd::prelude::*;

verus! {

const TOKEN_BASE: usize = 0x4000_0000;
const TOKEN_COUNT: usize = 0x0400_0000;
const WAKE_ID: usize = 0x3000_0000;
const AF_INET: u16 = 2;
const AF_INET6: u16 = 10;
const PORT_MIN: u16 = 40000;
const PORT_MAX: u16 = 60000;
const PORT_TRIES: u32 = 20000;

/// 对应 `is_token`。
fn is_token(value: usize) -> (ok: bool)
    ensures
        ok == (1073741824 <= value && value < 1073741824 + 67108864),
{
    (TOKEN_BASE..TOKEN_BASE + TOKEN_COUNT).contains(&value)
}

/// 对应 `NetState::alloc_token`：返回 token 与下一个 `next_token`。
fn alloc_token(next_token: usize) -> (res: (usize, usize))
    requires
        next_token < 67108864,
    ensures
        res.0 == 1073741824 + next_token,
        1073741824 <= res.0 && res.0 < 1073741824 + 67108864,
        res.1 == if next_token + 1 < 67108864 { (next_token + 1) as usize } else { 0 },
        res.1 < 67108864,
{
    let token = TOKEN_BASE + next_token;
    let next = (next_token + 1) % TOKEN_COUNT;
    (token, next)
}

/// 端口轮询单步：`next_port` 在 `[40000,60000)` 内，返回当前端口与下一
/// 候选（`>=60000` 时回到 `40000`）。
fn port_step(next_port: u16) -> (res: (u16, u16))
    requires
        40000 <= next_port && next_port < 60000,
    ensures
        res.0 == next_port,
        40000 <= res.0 && res.0 < 60000,
        res.1 == if next_port >= 59999 { 40000 } else { (next_port + 1) as u16 },
        40000 <= res.1 && res.1 < 60000,
{
    let port = next_port;
    let next = if next_port >= PORT_MAX - 1 {
        PORT_MIN
    } else {
        next_port + 1
    };
    (port, next)
}

/// 对应 `NetState::alloc_port`：最多 20000 次尝试，未占用即返回；
/// 全部占用时回退 40000（仍满足端口范围）。
fn alloc_port_model(next_port: u16, is_used: impl Fn(u16) -> bool) -> (res: (u16, u16))
    requires
        40000 <= next_port && next_port < 60000,
        forall|p: u16| #[trigger] is_used.requires((p,)),
    ensures
        40000 <= res.0 && res.0 < 60000,
        40000 <= res.1 && res.1 < 60000,
{
    let mut current = next_port;
    let mut tries: u32 = 0;
    while tries < PORT_TRIES
        invariant
            tries <= PORT_TRIES,
            40000 <= current && current < 60000,
            forall|p: u16| #[trigger] is_used.requires((p,)),
        decreases PORT_TRIES - tries,
    {
        let (port, next) = port_step(current);
        proof {
            assert(is_used.requires((port,)));
        }
        let used = is_used(port);
        if !used {
            return (port, next);
        }
        current = next;
        tries = tries + 1;
    }
    (PORT_MIN, current)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct SockAddr {
    family: u16,
    port: u16,
    addr: [u8; 16],
}

spec fn all_zero_prefix(addr: [u8; 16], n: int) -> bool {
    forall|i: int| 0 <= i < n ==> addr[i] == 0
}

/// 对应 `SockAddr::any`。
fn sock_any(family: u16) -> (out: SockAddr)
    ensures
        out.family == family,
        out.port == 0,
        all_zero_prefix(out.addr, 16),
{
    SockAddr {
        family,
        port: 0,
        addr: [0u8; 16],
    }
}

/// 对应 `SockAddr::loopback`。
fn sock_loopback(family: u16, port: u16) -> (out: SockAddr)
    ensures
        out.family == family,
        out.port == port,
        family == 2 ==> (out.addr[0] == 127 && out.addr[1] == 0 && out.addr[2] == 0
            && out.addr[3] == 1 && all_zero_prefix(out.addr, 16) == false),
        family != 2 ==> (out.addr[10] == 0xff && out.addr[11] == 0xff && out.addr[12] == 127
            && out.addr[13] == 0 && out.addr[14] == 0 && out.addr[15] == 1 && all_zero_prefix(
            out.addr,
            10,
        )),
{
    let mut addr = [0u8; 16];
    if family == AF_INET {
        addr[0] = 127;
        addr[3] = 1;
        proof {
            assert(addr[0] == 127);
            assert(!all_zero_prefix(addr, 16));
        }
    } else {
        addr[10] = 0xff;
        addr[11] = 0xff;
        addr[12] = 127;
        addr[15] = 1;
        proof {
            assert forall|i: int| 0 <= i < 10 implies addr[i] == 0 by {
                assert(0 <= i < 10);
            }
            assert(all_zero_prefix(addr, 10));
        }
    }
    SockAddr { family, port, addr }
}

/// 对应 `SockAddr::is_any`：`addr.iter().all(|&byte| byte == 0)`。
fn addr_is_any(addr: [u8; 16]) -> (res: bool)
    ensures
        res == all_zero_prefix(addr, 16),
{
    let mut i: usize = 0;
    while i < 16
        invariant
            0 <= i <= 16,
            forall|k: int| 0 <= k < i ==> addr[k] == 0,
        decreases 16 - i,
    {
        if addr[i] != 0 {
            proof {
                assert(0 <= i < 16);
                assert(!all_zero_prefix(addr, 16));
            }
            return false;
        }
        i = i + 1;
    }
    proof {
        assert(all_zero_prefix(addr, 16));
    }
    true
}

fn sock_is_any(addr: SockAddr) -> (res: bool)
    ensures
        res == all_zero_prefix(addr.addr, 16),
{
    addr_is_any(addr.addr)
}

/// 对应 `v4_from_v6`：检查 IPv4-mapped (`::ffff:a.b.c.d`) 与 `::1`。
fn v4_from_v6(addr: [u8; 16]) -> (v4: [u8; 4])
    ensures
        (all_zero_prefix(addr, 10) && addr[10] == 0xff && addr[11] == 0xff) ==> (v4[0]
            == addr[12] && v4[1] == addr[13] && v4[2] == addr[14] && v4[3] == addr[15]),
        (all_zero_prefix(addr, 12) && addr[12] == 0 && addr[13] == 0 && addr[14] == 0
            && addr[15] == 1) ==> (v4[0] == 127 && v4[1] == 0 && v4[2] == 0 && v4[3] == 1),
        (!all_zero_prefix(addr, 10) || addr[10] != 0xff || addr[11] != 0xff) && (
        !all_zero_prefix(addr, 12) || addr[12] != 0 || addr[13] != 0 || addr[14] != 0
            || addr[15] != 1) ==> (v4[0] == 0 && v4[1] == 0 && v4[2] == 0 && v4[3] == 0),
{
    let mut i: usize = 0;
    while i < 10 && addr[i] == 0
        invariant
            0 <= i <= 10,
            forall|k: int| 0 <= k < i ==> addr[k] == 0,
        decreases 10 - i,
    {
        i = i + 1;
    }
    let zero10 = i == 10;
    proof {
        if zero10 {
            assert(all_zero_prefix(addr, 10));
        } else {
            assert(i < 10 && addr[i as int] != 0);
            assert(!all_zero_prefix(addr, 10));
        }
    }
    if zero10 && addr[10] == 0xff && addr[11] == 0xff {
        return [addr[12], addr[13], addr[14], addr[15]];
    }
    let zero12 = zero10 && addr[10] == 0 && addr[11] == 0;
    proof {
        if zero12 {
            assert(all_zero_prefix(addr, 12)) by {
                assert forall|k: int| 0 <= k < 12 implies addr[k] == 0 by {
                    if k < 10 {
                        assert(addr[k] == 0);
                    } else if k == 10 {
                        assert(addr[10] == 0);
                    } else {
                        assert(addr[11] == 0);
                    }
                }
            }
        }
    }
    if zero12 && addr[12] == 0 && addr[13] == 0 && addr[14] == 0 && addr[15] == 1 {
        return [127, 0, 0, 1];
    }
    proof {
        assert(!all_zero_prefix(addr, 10) || addr[10] != 0xff || addr[11] != 0xff);
        assert(!all_zero_prefix(addr, 12) || addr[12] != 0 || addr[13] != 0 || addr[14] != 0
            || addr[15] != 1);
    }
    [0, 0, 0, 0]
}

/// 对应 `SockAddr::converted`：同族恒等；IPv4 <-> IPv6 映射；端口保持。
fn converted(addr: SockAddr, family: u16) -> (out: SockAddr)
    ensures
        out.port == addr.port,
        addr.family == family ==> out == addr,
        (addr.family == 2 && family == 10) ==> (out.family == 10 && out.addr[0] == 0
            && out.addr[1] == 0 && out.addr[2] == 0 && out.addr[3] == 0 && out.addr[10]
            == 0xff && out.addr[11] == 0xff && out.addr[12] == addr.addr[0] && out.addr[13]
            == addr.addr[1] && out.addr[14] == addr.addr[2] && out.addr[15] == addr.addr[3]
            && all_zero_prefix(out.addr, 10)),
        (addr.family == 10 && family == 2) ==> (out.family == 2 && ((all_zero_prefix(
            addr.addr,
            10,
        ) && addr.addr[10] == 0xff && addr.addr[11] == 0xff) ==> (out.addr[0]
            == addr.addr[12] && out.addr[1] == addr.addr[13] && out.addr[2] == addr.addr[14]
            && out.addr[3] == addr.addr[15]))),
        (addr.family != 2 && addr.family != 10) ==> out == addr,
{
    if addr.family == family {
        return addr;
    }
    match (addr.family, family) {
        (AF_INET, AF_INET6) => {
            let mut bytes = [0u8; 16];
            bytes[10] = 0xff;
            bytes[11] = 0xff;
            bytes[12] = addr.addr[0];
            bytes[13] = addr.addr[1];
            bytes[14] = addr.addr[2];
            bytes[15] = addr.addr[3];
            proof {
                assert forall|i: int| 0 <= i < 10 implies bytes[i] == 0 by {
                    assert(0 <= i < 10);
                }
                assert(all_zero_prefix(bytes, 10));
            }
            SockAddr {
                family,
                port: addr.port,
                addr: bytes,
            }
        }
        (AF_INET6, AF_INET) => {
            let v4 = v4_from_v6(addr.addr);
            let mut bytes = [0u8; 16];
            bytes[0] = v4[0];
            bytes[1] = v4[1];
            bytes[2] = v4[2];
            bytes[3] = v4[3];
            proof {
                if all_zero_prefix(addr.addr, 10) && addr.addr[10] == 0xff
                    && addr.addr[11] == 0xff
                {
                    assert(bytes[0] == addr.addr[12] && bytes[1] == addr.addr[13]
                        && bytes[2] == addr.addr[14] && bytes[3] == addr.addr[15]);
                }
            }
            SockAddr {
                family,
                port: addr.port,
                addr: bytes,
            }
        }
        _ => addr,
    }
}

/// 定理：token 范围、端口范围与 loopback 地址转换性质。
fn verify_net_invariants() -> (ok: bool)
    ensures
        ok,
{
    let tok = alloc_token(67108863);
    let tok_in_range = is_token(tok.0);
    let any4 = sock_any(AF_INET);
    let any4_any = sock_is_any(any4);
    let lo4 = sock_loopback(AF_INET, 5555);
    let lo6 = sock_loopback(AF_INET6, 5555);
    let lo4_any = sock_is_any(lo4);
    let lo6_any = sock_is_any(lo6);
    let mapped = converted(lo4, AF_INET6);
    let back = converted(mapped, AF_INET);
    proof {
        assert(tok.0 == 1073741824 + 67108863);
        assert(tok.1 == 0);
        assert(tok_in_range);
        assert(any4.port == 0);
        assert(any4_any);
        assert(!lo4_any);
        assert(!lo6_any);
        assert(mapped.family == 10);
        assert(mapped.addr[10] == 0xff && mapped.addr[11] == 0xff);
        assert(mapped.addr[12] == 127 && mapped.addr[15] == 1);
        assert(back.family == 2);
        assert(back.addr[0] == 127 && back.addr[1] == 0 && back.addr[2] == 0
            && back.addr[3] == 1);
        assert(back.port == 5555);
    }
    let fallback = alloc_port_model(59999, |_port: u16| true);
    let free = alloc_port_model(40000, |port: u16| port < 50000);
    proof {
        assert(40000 <= fallback.0 && fallback.0 < 60000);
        assert(40000 <= fallback.1 && fallback.1 < 60000);
        assert(40000 <= free.0 && free.0 < 60000);
        assert(40000 <= free.1 && free.1 < 60000);
    }
    true
}

fn main() {}

} // verus!
