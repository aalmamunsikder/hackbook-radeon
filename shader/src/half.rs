//! Numbers of 16 bits with a point.
pub fn from(x: f32) -> u16 {
    let bits = x.to_bits();
    let sign = (bits >> 16) as u16 & 0x8000;
    let size = bits & 0x7fff_ffff;
    if size > 0x7f80_0000 {
        return sign | 0x7e00;
    }
    if size >= 0x477f_f000 {
        return sign | 0x7c00;
    }
    // adding this number lets the PC round to the last bit that a half has
    let step = f32::from_bits(((size >> 23).max(113) + 13) << 23);
    let round = f32::from_bits(size) + step;
    let kept = round.to_bits() - step.to_bits();
    sign | ((((size >> 23).max(113) - 113) << 10) + kept) as u16
}
/// The next half that isn't larger.
pub fn toward_zero(x: f32) -> u16 {
    let near = from(x);
    if x.is_nan() || x.is_infinite() || to(near).abs() <= x.abs() { near } else { near - 1 }
}
pub fn to(x: u16) -> f32 {
    let sign = (x as u32 & 0x8000) << 16;
    let (power, rest) = (x as u32 >> 10 & 31, x as u32 & 1023);
    let size = match power {
        0 => (rest as f32 / 16777216.0).to_bits(),
        31 => 0x7f80_0000 | rest << 13,
        _ => (power + 112) << 23 | rest << 13,
    };
    f32::from_bits(sign | size)
}
#[cfg(test)]
mod tests {
    #[test]
    fn all_halves_come_back() {
        for x in 0..=u16::MAX {
            let y = super::to(x);
            assert!(super::from(y) == x || y.is_nan(), "{x:04x}");
        }
    }
    #[test]
    fn rounding() {
        for (x, half) in [(1.0 + 1.0 / 2048.0, 0x3c00), (1.0 + 3.0 / 2048.0, 0x3c02), (65519.0, 0x7bff), (65520.0, 0x7c00), (2f32.powi(-25), 0), (2f32.powi(-25) * 1.5, 1), (2f32.powi(-24) * 1.5, 2), (-0.1, 0xae66)] {
            assert_eq!(super::from(x), half, "{x}");
        }
    }
}
