use super::*;
use iced_x86::{DecoderError, Instruction};

const MAX_LENGTH: usize = 15;

// iced may request a ModRM byte for removed, operandless legacy opcodes in long mode.
fn invalid_legacy(bytes: &[u8]) -> bool {
    let Some((&opcode, prefixes)) = bytes.split_last() else {
        return false;
    };
    const REMOVED: &[u8] = &[
        0x06, 0x07, 0x0e, 0x16, 0x17, 0x1e, 0x1f, 0x27, 0x2f, 0x37, 0x3f, 0x60, 0x61, 0xce, 0xd6,
    ];
    REMOVED.contains(&opcode) && prefixes.iter().all(|byte| {
        matches!(byte, 0x26 | 0x2e | 0x36 | 0x3e | 0x40..=0x4f | 0x64..=0x67 | 0xf0 | 0xf2 | 0xf3)
    })
}

// Neighboring executable regions need not be contiguous in the backing arena.
#[cold]
pub(super) fn complete(
    image: &Image,
    ip: u64,
    first: &[u8],
) -> std::result::Result<([u8; MAX_LENGTH], Instruction), u64> {
    let mut buffer = [0; MAX_LENGTH];
    let mut len = first.len().min(MAX_LENGTH);
    if len == 0 {
        return Err(ip);
    }
    buffer[..len].copy_from_slice(&first[..len]);
    loop {
        let mut decoder = Decoder::with_ip(64, &buffer[..len], ip, DecoderOptions::NONE);
        let instruction = decoder.decode();
        if len == MAX_LENGTH
            || decoder.last_error() != DecoderError::NoMoreBytes
            || invalid_legacy(&buffer[..len])
        {
            return Ok((buffer, instruction));
        }
        let address = ip.wrapping_add(len as u64);
        let next = image.code(address).map_err(|_| address)?;
        let count = next.len().min(MAX_LENGTH - len);
        if count == 0 {
            return Err(address);
        }
        buffer[len..len + count].copy_from_slice(&next[..count]);
        len += count;
    }
}

#[cold]
pub(super) fn spans_match(image: &Image, ip: u64, first: &[u8], expected: &[u8]) -> bool {
    if first.is_empty()
        || expected.len() > MAX_LENGTH
        || first.len() >= expected.len()
        || !expected.starts_with(first)
    {
        return false;
    }
    let mut pos = first.len();
    while pos < expected.len() {
        let Ok(next) = image.code(ip.wrapping_add(pos as u64)) else {
            return false;
        };
        let count = next.len().min(expected.len() - pos);
        if count == 0 || expected[pos..pos + count] != next[..count] {
            return false;
        }
        pos += count;
    }
    true
}

#[cfg(test)]
mod tests;
