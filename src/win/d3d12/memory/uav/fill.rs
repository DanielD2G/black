//! Bits that a typed buffer element holds after ClearUnorderedAccessView.

/// Float32 to a float with a 5-bit exponent, rounded toward zero as D3D specifies.
fn small_float(value: f32, mantissa: u32, signed: bool) -> u32 {
    let bits = value.to_bits();
    let sign = if signed {
        (bits >> 31) << (5 + mantissa)
    } else if value < 0. {
        return 0;
    } else {
        0
    };
    let infinity = 31 << mantissa;
    let magnitude = f32::from_bits(bits & 0x7fff_ffff);
    sign | if value.is_nan() {
        infinity | 1 << (mantissa - 1)
    } else if value.is_infinite() {
        infinity
    } else if magnitude >= 65536. {
        infinity - 1
    } else if magnitude >= 2f32.powi(-14) {
        (magnitude.to_bits() - (112 << 23)) >> (23 - mantissa)
    } else {
        (magnitude * 2f32.powi(14 + mantissa as i32)) as u32
    }
}

/// Packed element and its size in bytes. Integer clears keep the low bits of each value.
pub(super) fn element(format: u32, values: [u32; 4], integer: bool) -> Option<([u32; 4], u32)> {
    let width = super::layout::buffer_element_size(format)?;
    let bits = match format {
        24 | 25 => [10, 10, 10, 2],
        26 => [11, 11, 10, 0],
        10..=14 | 34..=38 | 54..=59 => [16; 4],
        28..=32 | 49..=52 | 61..=64 => [8; 4],
        _ => [32; 4],
    };
    let mut packed = [0; 4];
    let mut pos = 0;
    for (value, bits) in values.into_iter().zip(bits) {
        if pos >= 8 * width || bits == 0 {
            break;
        }
        let mask = u32::MAX >> (32 - bits);
        let float = f32::from_bits(value);
        let field = match format {
            _ if integer => value,
            10 | 34 | 54 => small_float(float, 10, true),
            26 => small_float(float, bits - 5, false),
            11 | 24 | 28 | 35 | 49 | 56 | 61 => {
                (f64::from(float.clamp(0., 1.)) * f64::from(mask)).round() as u32
            }
            13 | 31 | 37 | 51 | 58 | 63 => {
                (f64::from(float.clamp(-1., 1.)) * f64::from(mask >> 1)).round() as i32 as u32
            }
            _ => value,
        };
        packed[pos as usize / 32] |= (field & mask) << (pos % 32);
        pos += bits;
    }
    Some((packed, width))
}

#[test]
fn clears_encode_the_format_of_the_view() {
    let one = |format, values: [u32; 4], integer| element(format, values, integer).unwrap();
    let float = |format, values: [f32; 4]| one(format, values.map(f32::to_bits), false);
    let uint = |format, values| one(format, values, true);
    assert_eq!(
        uint(36, [0x1234, 0x1abcd, 9, 9]),
        ([0xabcd_1234, 0, 0, 0], 4)
    );
    assert_eq!(
        uint(12, [0x1234, 0x4567, 0x89ab, 0xcdef]),
        ([0x4567_1234, 0xcdef_89ab, 0, 0], 8)
    );
    assert_eq!(uint(30, [0x111, 0x22, 0x33, 0x44]).0[0], 0x4433_2211);
    assert_eq!(uint(26, [0x7ff, 0, 0x3ff, 7]).0[0], 0xffc0_07ff);
    assert_eq!(
        uint(25, [0x1010, 0x1020, 0x1030, 0x41]).0[0],
        0x30 << 20 | 0x20 << 10 | 0x10 | 1 << 30
    );
    assert_eq!(float(35, [0.500_007_6, 1., 0., 0.]).0[0], 0xffff_8000);
    assert_eq!(float(35, [2., -1., 0., 0.]).0[0], 0x0000_ffff);
    assert_eq!(float(28, [f32::NAN, 1., 0.2, 1.]).0[0], 0xff33_ff00);
    assert_eq!(float(31, [-1., 1., 0., -2.]).0[0], 0x8100_7f81);
    assert_eq!(float(24, [1., 0., 1., 1.]).0[0], 0xfff0_03ff);
    assert_eq!(float(34, [0.5, -1., 0., 0.]).0[0], 0xbc00_3800);
    assert_eq!(float(26, [0.5, 1., 2., 0.]).0[0], 0x801e_0380);
    assert_eq!(float(26, [0.5, 0., -1., 0.]).0[0], 0x0000_0380);
    assert_eq!(float(41, [0.25; 4]), ([0.25f32.to_bits(), 0, 0, 0], 4));
    let half = |v| float(54, [v; 4]).0[0];
    assert_eq!(half(65535.), 0x7bff);
    assert_eq!(half(1e9), 0x7bff);
    assert_eq!(half(f32::NEG_INFINITY), 0xfc00);
    assert_eq!(half(f32::NAN), 0x7e00);
    assert_eq!(half(2f32.powi(-24)), 1);
    assert_eq!(half(2f32.powi(-14)), 0x0400);
    assert_eq!(element(9, [0; 4], true), None);
}
