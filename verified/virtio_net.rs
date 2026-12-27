//! virtio-net 特性协商、MAC 解码、队列 poison 状态机与包缓冲边界的 Verus 证明模型。
//!
//! 对应源码：`virtio/src/net.rs`
//! - `negotiate_features`：现代设备必须提供 `VERSION_1`(1<<32)；协商结果只保留
//!   `MAC`(1<<5)、`STATUS`(1<<16)，现代设备再置 `VERSION_1`。
//! - `decode_mac`：两个小端 u32 配置字解出 6 字节 MAC。
//! - `NetQueue`：`poison` 置 `poisoned=true, pending_notify=false`；
//!   `check_ready` 在 poisoned 时返回 `NetError::Io`；`post` 推进 `avail_idx`
//!   并置 `pending_notify`；`take_pending` 仅在未 poisoned 时返回 true 并清除
//!   `pending_notify`；`next_used` 对 pending 跳变 (> QUEUE_SIZE) 或非法 id
//!   (`>= QUEUE_SIZE`) 执行 poison。
//! - `RxQueue`/`TxQueue` 包缓冲：`PACKET_BUFFER_SIZE = 12 + 1536`、
//!   `RX/TX_BUFFER_COUNT = 4`，receive 校验 id 与 len 后切片大小不超过
//!   `MAX_PACKET_SIZE` 且不越出对应 packet buffer。
//!
//! 模型不建模 DMA 读写、设备并发/fence、socket 队列字节内容与 transport 实现。

use vstd::prelude::*;

verus! {

const QUEUE_SIZE: u64 = 16;
const MAX_PACKET_SIZE: u64 = 1536;
const RX_BUFFER_COUNT: u64 = 4;
const TX_BUFFER_COUNT: u64 = 4;
const NET_HEADER_LEN_LEGACY: u64 = 10;
const NET_HEADER_LEN_MODERN: u64 = 12;
const PACKET_BUFFER_SIZE: u64 = 1548;
const PACKET_BUFFER_ALIGN: u64 = 16;

const MAC_BIT: u64 = 32;
const STATUS_BIT: u64 = 65536;
const VERSION_1_BIT: u64 = 4294967296;
const KNOWN_FEATURES: u64 = 4295032864; // MAC | STATUS | VERSION_1

#[derive(Clone, Copy, PartialEq, Eq)]
enum NetError {
    InvalidArgument,
    QueueFull,
    Io,
}

/// 对应 `negotiate_features`。
fn negotiate_features(device_features: u64, modern: bool) -> (res: Option<u64>)
    ensures
        (modern && (device_features & 4294967296) == 0) <==> res == None,
        modern ==> match res {
            Some(driver) => (driver & 4294967296) != 0 && driver == ((device_features & 65568)
                | 4294967296),
            None => true,
        },
        !modern ==> match res {
            Some(driver) => (driver & 4294967296) == 0 && driver == (device_features & 65568),
            None => false,
        },
        match res {
            Some(driver) => {
                (driver & !4295032864) == 0 && ((driver & 32) != 0) == ((device_features & 32)
                    != 0) && ((driver & 65536) != 0) == ((device_features & 65536) != 0)
            },
            None => true,
        },
{
    let device = device_features & KNOWN_FEATURES;
    proof {
        assert((device & 4294967296) == (device_features & 4294967296)) by(bit_vector)
            requires
                device == device_features & 4295032864;
    }
    if modern && (device & VERSION_1_BIT) == 0 {
        return None;
    }
    let mut driver = device & 65568;
    if modern {
        driver = driver | VERSION_1_BIT;
    }
    proof {
        assert((device & 65568) == (device_features & 65568)) by(bit_vector)
            requires
                device == device_features & 4295032864;
        if modern {
            assert(driver == ((device_features & 65568) | 4294967296));
            assert((driver & !4295032864) == 0) by(bit_vector)
                requires
                    driver == ((device_features & 65568) | 4294967296);
            assert(((driver & 32) != 0) == ((device_features & 32) != 0)) by(bit_vector)
                requires
                    driver == ((device_features & 65568) | 4294967296);
            assert(((driver & 65536) != 0) == ((device_features & 65536) != 0))
                by(bit_vector)
                requires
                    driver == ((device_features & 65568) | 4294967296);
            assert((driver & 4294967296) != 0) by(bit_vector)
                requires
                    driver == ((device_features & 65568) | 4294967296);
        } else {
            assert(driver == (device_features & 65568));
            assert((driver & !4295032864) == 0) by(bit_vector)
                requires
                    driver == (device_features & 65568);
            assert(((driver & 32) != 0) == ((device_features & 32) != 0)) by(bit_vector)
                requires
                    driver == (device_features & 65568);
            assert(((driver & 65536) != 0) == ((device_features & 65536) != 0))
                by(bit_vector)
                requires
                    driver == (device_features & 65568);
            assert((driver & 4294967296) == 0) by(bit_vector)
                requires
                    driver == (device_features & 65568);
        }
    }
    Some(driver)
}

fn low8(value: u32) -> (byte: u8)
    ensures
        byte as int == (value & 255) as int,
{
    let masked = value & 255;
    proof {
        assert(0 <= masked <= 255) by(bit_vector)
            requires
                masked == value & 255;
    }
    masked as u8
}

/// 对应 `decode_mac`：`[lo LE bytes 0..4, hi LE bytes 0..2]`。
fn decode_mac(lo: u32, hi: u32) -> (mac: [u8; 6])
    ensures
        mac[0] as int == (lo & 255) as int,
        mac[1] as int == ((lo >> 8) & 255) as int,
        mac[2] as int == ((lo >> 16) & 255) as int,
        mac[3] as int == ((lo >> 24) & 255) as int,
        mac[4] as int == (hi & 255) as int,
        mac[5] as int == ((hi >> 8) & 255) as int,
{
    let b0 = low8(lo);
    let b1 = low8(lo >> 8);
    let b2 = low8(lo >> 16);
    let b3 = low8(lo >> 24);
    let b4 = low8(hi);
    let b5 = low8(hi >> 8);
    [b0, b1, b2, b3, b4, b5]
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct NetQueueState {
    avail_idx: u16,
    last_used_idx: u16,
    pending_notify: bool,
    poisoned: bool,
}

impl NetQueueState {
    fn new() -> (state: Self)
        ensures
            state.avail_idx == 0,
            state.last_used_idx == 0,
            !state.pending_notify,
            !state.poisoned,
    {
        Self {
            avail_idx: 0,
            last_used_idx: 0,
            pending_notify: false,
            poisoned: false,
        }
    }

    fn check_ready(&self) -> (res: Result<(), NetError>)
        ensures
            self.poisoned ==> res == Err(NetError::Io),
            !self.poisoned ==> res == Ok(()),
    {
        if self.poisoned {
            Err(NetError::Io)
        } else {
            Ok(())
        }
    }

    fn poison(&mut self)
        ensures
            final(self).poisoned,
            !final(self).pending_notify,
            final(self).avail_idx == old(self).avail_idx,
            final(self).last_used_idx == old(self).last_used_idx,
    {
        self.poisoned = true;
        self.pending_notify = false;
    }

    /// 对应 `NetQueue::post`：发布 avail 项并推进 `avail_idx`。
    fn post(&mut self)
        ensures
            final(self).avail_idx == old(self).avail_idx.wrapping_add(1),
            final(self).pending_notify,
            final(self).poisoned == old(self).poisoned,
            final(self).last_used_idx == old(self).last_used_idx,
    {
        let next = self.avail_idx.wrapping_add(1);
        self.avail_idx = next;
        self.pending_notify = true;
    }

    /// 对应 `NetQueue::take_pending`：仅未 poisoned 且有待通知时返回 true，
    /// 无论结果都清除 `pending_notify`。
    fn take_pending(&mut self) -> (res: bool)
        ensures
            res == (old(self).pending_notify && !old(self).poisoned),
            !final(self).pending_notify,
            final(self).poisoned == old(self).poisoned,
            final(self).avail_idx == old(self).avail_idx,
            final(self).last_used_idx == old(self).last_used_idx,
    {
        let pending = self.pending_notify && !self.poisoned;
        self.pending_notify = false;
        pending
    }

    /// 对应 `NetQueue::next_used`：读取 used_idx/raw_id 后的完整状态机转移。
    fn next_used(&mut self, used_idx: u16, raw_id: u32) -> (res: Result<Option<u16>, NetError>)
        ensures
            old(self).poisoned ==> (res == Err(NetError::Io)
                && final(self).avail_idx == old(self).avail_idx
                && final(self).last_used_idx == old(self).last_used_idx
                && final(self).pending_notify == old(self).pending_notify
                && final(self).poisoned == old(self).poisoned),
            (!old(self).poisoned && used_idx == old(self).last_used_idx)
                ==> (res == Ok(None) && final(self).avail_idx == old(self).avail_idx
                && final(self).last_used_idx == old(self).last_used_idx
                && final(self).pending_notify == old(self).pending_notify
                && final(self).poisoned == old(self).poisoned),
            (!old(self).poisoned && used_idx != old(self).last_used_idx && ((used_idx
                .wrapping_sub(old(self).last_used_idx)) > 16)) ==> (res == Err(NetError::Io)
                && final(self).poisoned && !final(self).pending_notify
                && final(self).last_used_idx == old(self).last_used_idx
                && final(self).avail_idx == old(self).avail_idx),
            (!old(self).poisoned && used_idx != old(self).last_used_idx && ((used_idx
                .wrapping_sub(old(self).last_used_idx)) <= 16) && raw_id >= 16)
                ==> (res == Err(NetError::Io) && final(self).poisoned
                && !final(self).pending_notify && final(self).last_used_idx
                == old(self).last_used_idx.wrapping_add(1)
                && final(self).avail_idx == old(self).avail_idx),
            (!old(self).poisoned && used_idx != old(self).last_used_idx && ((used_idx
                .wrapping_sub(old(self).last_used_idx)) <= 16) && raw_id < 16)
                ==> (res == Ok(Some(raw_id as u16)) && !final(self).poisoned
                && final(self).last_used_idx == old(self).last_used_idx.wrapping_add(1)
                && final(self).avail_idx == old(self).avail_idx
                && final(self).pending_notify == old(self).pending_notify),
{
        self.check_ready()?;
        let pending = used_idx.wrapping_sub(self.last_used_idx);
        if pending == 0 {
            return Ok(None);
        }
        if pending > QUEUE_SIZE as u16 {
            self.poison();
            return Err(NetError::Io);
        }
        self.last_used_idx = self.last_used_idx.wrapping_add(1);
        if raw_id >= QUEUE_SIZE as u32 {
            self.poison();
            return Err(NetError::Io);
        }
        Ok(Some(raw_id as u16))
    }
}

/// 对应 `RxQueue::receive` 的单包合法性检查与切片偏移计算。
fn validate_rx_packet(hdr_len: u64, id: u64, len: u64) -> (res: Option<(u64, u64)>)
    requires
        hdr_len == 10 || hdr_len == 12,
        id < 4,
    ensures
        match res {
            Some((packet_len, offset)) => {
                packet_len <= 1536 && packet_len as int == (len as int) - (hdr_len as int)
                    && offset == id * 1548 + hdr_len && (offset as int) + (packet_len as int)
                    <= ((id as int) + 1) * 1548 && (offset as int) + (packet_len as int) <= 4 * 1548
            },
            None => len < hdr_len || len > hdr_len + 1536,
        },
{
    let desc_len = hdr_len + MAX_PACKET_SIZE;
    if len < hdr_len || len > desc_len {
        return None;
    }
    let packet_len = len - hdr_len;
    let offset = id * PACKET_BUFFER_SIZE + hdr_len;
    proof {
        assert(packet_len <= 1536);
        assert(offset + packet_len <= (id + 1) * 1548) by(nonlinear_arith)
            requires
                id < 4,
                hdr_len == 10 || hdr_len == 12,
                len <= hdr_len + 1536,
                packet_len == len - hdr_len,
                offset == id * 1548 + hdr_len;
        assert(offset + packet_len <= 4 * 1548) by(nonlinear_arith)
            requires
                id < 4,
                offset + packet_len <= (id + 1) * 1548;
    }
    Some((packet_len, offset))
}

/// 对应 `TxQueue::submit` 的包缓冲偏移/长度合法性。
fn validate_tx_packet(hdr_len: u64, slot: u64, packet_len: u64) -> (res: (u64, u64))
    requires
        hdr_len == 10 || hdr_len == 12,
        slot < 4,
        packet_len <= 1536,
    ensures
        res.0 == slot * 1548,
        res.1 == hdr_len + packet_len,
        res.1 <= 1548,
        res.0 as int + res.1 as int <= ((slot as int) + 1) * 1548,
        res.0 as int + res.1 as int <= 4 * 1548,
{
    let offset = slot * PACKET_BUFFER_SIZE;
    let len = hdr_len + packet_len;
    proof {
        assert(len <= 1548);
        assert(offset + len <= (slot + 1) * 1548) by(nonlinear_arith)
            requires
                slot < 4,
                hdr_len <= 12,
                packet_len <= 1536,
                offset == slot * 1548,
                len == hdr_len + packet_len;
        assert(offset + len <= 4 * 1548) by(nonlinear_arith)
            requires
                slot < 4,
                offset + len <= (slot + 1) * 1548;
    }
    (offset, len)
}

/// 定理：现代协商必须要求 VERSION_1；协商结果只包含已知特性且保留 MAC/STATUS。
fn verify_negotiation_cases() -> (ok: bool)
    ensures
        ok,
{
    let no_ver = negotiate_features(32, true);
    let legacy = negotiate_features(65568 | 4294967296, false);
    let modern = negotiate_features(65568 | 4294967296, true);
    proof {
        assert((32u64 & 4294967296u64) == 0) by(bit_vector);
        assert(((65568u64 | 4294967296u64) & 65568) == 65568) by(bit_vector);
        assert((((65568u64 | 4294967296u64) & 4294967296u64) != 0)) by(bit_vector);
        assert((((65568u64 | 4294967296u64) & 32u64) != 0)) by(bit_vector);
        assert((((65568u64 | 4294967296u64) & 65536u64) != 0)) by(bit_vector);
        assert(no_ver == None);
        assert(legacy == Some(65568));
        match modern {
            Some(driver) => {
                assert((driver & 4294967296) != 0);
                assert((driver & 32) != 0);
                assert((driver & 65536) != 0);
                assert((driver & !4295032864) == 0);
            }
            None => {
                assert(false);
            }
        }
    }
    true
}

/// 定理：MAC 解码字节映射与包缓冲边界。
fn verify_mac_and_packets() -> (ok: bool)
    ensures
        ok,
{
    let mac = decode_mac(0x0403_0201, 0x0605);
    proof {
        assert((0x0403_0201u32 & 255) == 1) by(bit_vector);
        assert(((0x0403_0201u32 >> 8) & 255) == 2) by(bit_vector);
        assert(((0x0403_0201u32 >> 16) & 255) == 3) by(bit_vector);
        assert(((0x0403_0201u32 >> 24) & 255) == 4) by(bit_vector);
        assert((0x0605u32 & 255) == 5) by(bit_vector);
        assert(((0x0605u32 >> 8) & 255) == 6) by(bit_vector);
        assert(mac[0] as int == 1);
        assert(mac[1] as int == 2);
        assert(mac[2] as int == 3);
        assert(mac[3] as int == 4);
        assert(mac[4] as int == 5);
        assert(mac[5] as int == 6);
        assert(mac[0] == 1);
        assert(mac[1] == 2);
        assert(mac[2] == 3);
        assert(mac[3] == 4);
        assert(mac[4] == 5);
        assert(mac[5] == 6);
    }
    let rx = validate_rx_packet(12, 3, 12 + 1536);
    let tx = validate_tx_packet(12, 3, 1536);
    proof {
        match rx {
            Some((packet_len, offset)) => {
                assert(packet_len == 1536);
                assert(offset == 3 * 1548 + 12);
            }
            None => {
                assert(false);
            }
        }
        assert(tx.0 == 3 * 1548);
        assert(tx.1 == 1548);
    }
    true
}

/// 定理：poison 后 `check_ready` 拒绝、`take_pending` 抑制通知，`post` 不改变
/// 其他队列索引，`next_used` 对非法 used 项进入 poison。
fn verify_net_queue_state_machine() -> (ok: bool)
    ensures
        ok,
{
    let mut q = NetQueueState::new();
    q.post();
    proof {
        assert(q.avail_idx == 1);
        assert(q.pending_notify);
    }
    let pending = q.take_pending();
    proof {
        assert(pending);
        assert(!q.pending_notify);
    }
    let ok_used = q.next_used(1, 3);
    proof {
        assert(ok_used == Ok(Some(3)));
        assert(q.last_used_idx == 1);
    }
    let jump = q.next_used(1u16 + 17, 0);
    proof {
        assert(jump == Err(NetError::Io));
        assert(q.poisoned);
        assert(!q.pending_notify);
        assert(q.last_used_idx == 1);
    }
    let blocked = q.check_ready();
    let suppress = q.take_pending();
    proof {
        assert(blocked == Err(NetError::Io));
        assert(!suppress);
    }
    true
}

fn main() {}

} // verus!
