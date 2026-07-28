//! Pane output (`%output` / `%extended-output`): octal-escaped text decoded to
//! the raw bytes the pane application wrote.

/// One `%output` notification, decoded. The bytes are exactly what the pane
/// application wrote — interpreting terminal escape sequences is
/// terminal-emulation and out of scope for this crate.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct PaneOutput {
    pub pane_id: String,
    pub data: Vec<u8>,
}

/// Decode tmux's `%output` octal escaping: any byte `< 32` or `\` (0x5c) is
/// sent on the wire as `\nnn` (three octal digits). Other bytes — including
/// UTF-8 multibyte sequences — pass through verbatim.
pub(crate) fn decode_octal(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'\\' && i + 3 < input.len() {
            if let Some(b) = read_octal(&input[i + 1..i + 4]) {
                out.push(b);
                i += 4;
                continue;
            }
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

/// Read exactly three octal digits into a byte. Returns `None` if any digit is
/// not an octal digit or the value overflows a byte.
fn read_octal(digits: &[u8]) -> Option<u8> {
    let mut value = 0u8;
    for &c in digits {
        let n = (c as char).to_digit(8)?;
        value = value.checked_mul(8)?.checked_add(n as u8)?;
    }
    Some(value)
}
