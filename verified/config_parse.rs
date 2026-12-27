//! 编译期配置解析 `parse_usize` 的 Verus 证明模型。
//!
//! 对应源码：`ostd/src/config.rs::parse_usize`
//! - 空字节串返回 `default`。
//! - 任一字节不是 ASCII 数字（`is_ascii_digit` 等价于 `b'0'..=b'9'`）返回 `default`。
//! - 十进制累加前用 `value > (usize::MAX - digit) / 10` 做溢出检查，溢出返回 `default`。
//!
//! 目标平台为 64 位，模型用 `u64` 表示 `usize`（Verus 默认 usize 位宽不足 64）。
//! 证明：
//! 1. 空串、非数字、溢出三种情况返回 `default`；
//! 2. 合法数字串且十进制值不超过 `u64::MAX` 时，返回精确值且无中间溢出；
//! 3. 合法数字串的十进制值溢出 `u64::MAX` 时返回 `default`。

use vstd::prelude::*;

verus! {

const ZERO: u8 = 48;
const NINE: u8 = 57;

fn is_digit(byte: u8) -> (ok: bool)
    ensures
        ok == (48 <= byte && byte <= 57),
{
    byte >= ZERO && byte <= NINE
}

/// 前 `count` 个字节的十进制数值（调用方保证均为数字）。
spec fn prefix_value(bytes: Seq<u8>, count: int) -> int
    decreases count,
{
    if count <= 0 {
        0
    } else {
        prefix_value(bytes, count - 1) * 10 + ((bytes[count - 1] as int) - 48)
    }
}

/// 前 `count` 个字节是否全为 ASCII 数字。
spec fn all_digits(bytes: Seq<u8>, count: int) -> bool
    decreases count,
{
    if count <= 0 {
        true
    } else {
        all_digits(bytes, count - 1) && 48 <= bytes[count - 1] && bytes[count - 1] <= 57
    }
}

proof fn lemma_all_digits_prefix(bytes: Seq<u8>, count: int, k: int)
    requires
        0 <= k <= count,
        all_digits(bytes, count),
    ensures
        all_digits(bytes, k),
    decreases count - k,
{
    if k < count {
        lemma_all_digits_prefix(bytes, count - 1, k);
    }
}

proof fn lemma_prefix_value_monotone(bytes: Seq<u8>, count: int, target: int)
    requires
        0 <= count <= target,
        all_digits(bytes, target),
    ensures
        prefix_value(bytes, count) <= prefix_value(bytes, target),
    decreases target - count,
{
    if count < target {
        lemma_all_digits_prefix(bytes, target, target - 1);
        lemma_prefix_value_monotone(bytes, count, target - 1);
        assert(prefix_value(bytes, target) == prefix_value(bytes, target - 1) * 10 + (
            bytes[target - 1] as int) - 48);
        lemma_all_digits_prefix(bytes, target, target - 1);
        lemma_prefix_value_nonneg(bytes, target - 1);
        assert(prefix_value(bytes, target - 1) >= 0);
        assert(prefix_value(bytes, target - 1) <= prefix_value(bytes, target)) by(nonlinear_arith)
            requires
                prefix_value(bytes, target - 1) >= 0,
                prefix_value(bytes, target) == prefix_value(bytes, target - 1) * 10 + (
                bytes[target - 1] as int) - 48,
                bytes[target - 1] >= 48;
    }
}

proof fn lemma_prefix_value_nonneg(bytes: Seq<u8>, count: int)
    requires
        0 <= count,
        all_digits(bytes, count),
    ensures
        prefix_value(bytes, count) >= 0,
    decreases count,
{
    if count > 0 {
        lemma_all_digits_prefix(bytes, count, count - 1);
        lemma_prefix_value_nonneg(bytes, count - 1);
        assert(prefix_value(bytes, count - 1) >= 0);
        assert(48 <= bytes[count - 1] && bytes[count - 1] <= 57);
        assert(prefix_value(bytes, count) >= 0) by(nonlinear_arith)
            requires
                prefix_value(bytes, count - 1) >= 0,
                prefix_value(bytes, count) == prefix_value(bytes, count - 1) * 10 + (
                    bytes[count - 1] as int) - 48,
                bytes[count - 1] >= 48;
    }
}

/// 对应 `ostd/src/config.rs::parse_usize` 的 64 位模型。
fn parse_u64(bytes: &[u8], default: u64) -> (result: u64)
    ensures
        // 合法数字串且值可表示时返回精确值。
        ((bytes@.len() > 0 && all_digits(bytes@, bytes@.len() as int)
            && prefix_value(bytes@, bytes@.len() as int) <= u64::MAX as int) ==> (result as int)
            == prefix_value(bytes@, bytes@.len() as int)),
        // 空串、含非数字或数学值溢出时返回默认值。
        ((bytes@.len() == 0 || !all_digits(bytes@, bytes@.len() as int)
            || prefix_value(bytes@, bytes@.len() as int) > u64::MAX as int) ==> result
            == default),
{
    if bytes.is_empty() {
        return default;
    }
    let mut value: u64 = 0;
    let mut index: usize = 0;
    while index < bytes.len()
        invariant
            0 <= index <= bytes@.len(),
            bytes@.len() > 0,
            all_digits(bytes@, index as int),
            (value as int) == prefix_value(bytes@, index as int),
            (value as int) <= u64::MAX as int,
            (index == bytes@.len()) ==> (prefix_value(bytes@, index as int) <= u64::MAX as int),
        decreases bytes@.len() - index,
    {
        let byte = bytes[index];
        if !is_digit(byte) {
            proof {
                assert(!all_digits(bytes@, (index + 1) as int));
                if all_digits(bytes@, bytes@.len() as int) {
                    lemma_all_digits_prefix(bytes@, bytes@.len() as int, (index + 1) as int);
                    assert(false);
                }
            }
            return default;
        }
        proof {
            assert(byte >= 48 && byte <= 57);
        }
        let digit: u64 = (byte - ZERO) as u64;
        proof {
            assert(digit <= 9);
            assert((value as int) <= u64::MAX as int);
        }
        let threshold: u64 = (u64::MAX - digit) / 10;
        if value > threshold {
            proof {
                assert((value as int) * 10 + (digit as int) > u64::MAX as int) by(nonlinear_arith)
                    requires
                        value > threshold,
                        threshold == (u64::MAX - digit) / 10,
                        digit <= 9,
                        (u64::MAX as int) >= 0;
                assert(prefix_value(bytes@, (index + 1) as int) > u64::MAX as int);
                if all_digits(bytes@, bytes@.len() as int) {
                    lemma_prefix_value_monotone(bytes@, (index + 1) as int, bytes@.len() as int);
                    assert(prefix_value(bytes@, bytes@.len() as int) > u64::MAX as int);
                }
            }
            return default;
        }
        proof {
            assert((value as int) * 10 + (digit as int) <= u64::MAX as int) by(nonlinear_arith)
                requires
                    value <= threshold,
                    threshold == (u64::MAX - digit) / 10,
                    digit <= 9,
                    (u64::MAX as int) >= 0;
            assert(prefix_value(bytes@, (index + 1) as int) == (value as int) * 10
                + (digit as int));
        }
        value = value * 10 + digit;
        index = index + 1;
    }
    proof {
        assert(all_digits(bytes@, bytes@.len() as int));
        assert((value as int) == prefix_value(bytes@, bytes@.len() as int));
        assert(prefix_value(bytes@, bytes@.len() as int) <= u64::MAX as int);
    }
    value
}

/// 定理：空输入返回默认值。
fn verify_empty_returns_default(default: u64) -> (res: u64)
    ensures
        res == default,
{
    let bytes: &[u8] = &[];
    parse_u64(bytes, default)
}

fn main() {}

} // verus!
