//! Compile-time configuration helpers.

pub(crate) const fn parse_usize(bytes: &[u8], default: usize) -> usize {
    if bytes.is_empty() {
        return default;
    }
    let mut value = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii_digit() {
            return default;
        }
        let digit = (byte - b'0') as usize;
        if value > (usize::MAX - digit) / 10 {
            return default;
        }
        value = value * 10 + digit;
        index += 1;
    }
    value
}
