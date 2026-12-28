//! Reads, filters and writes pictures as the card's texture unit does, from the same descriptions in memory that the card gets.
//! Both sides of the comparison use this file, so its answers are checked by hand-made tests below. Pictures lie in memory as the
//! card has them when they are flat (all rows one after another); only those with several samples stand in an order of their own.
use crate::half;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shape {
    D1,
    D2,
    D3,
    Cube,
    D1Array,
    D2Array,
    D2Samples,
    D2ArraySamples,
}
use Shape::*;

#[derive(Clone, Debug)]
pub struct Texture {
    pub base: u64,
    pub size: [u32; 3],
    /// Smaller sizes, counting the first.
    pub levels: u32,
    pub format: u32,
    pub shape: Shape,
    pub swizzle: [u32; 4],
    /// Pixels from one row to the next, if it isn't what fits the width. Only for flat pictures with one size.
    pub row: u32,
    /// The first size that counts; `size` is that of the biggest one all the same.
    pub first: u32,
    /// How many sizes the picture has in memory, also those that this description leaves out.
    pub most: u32,
    /// The first layer that counts; `size` counts from the very first one all the same.
    pub under: u32,
}

/// The numbers are AMD's (LLVM's disassembler names them), the bits begin with the lowest.
const FORMATS: [(u32, &[u32], char); 43] = [
    (1, &[8], 'u'),
    (2, &[8], 's'),
    (5, &[8], 'U'),
    (6, &[8], 'S'),
    (7, &[16], 'u'),
    (8, &[16], 's'),
    (11, &[16], 'U'),
    (12, &[16], 'S'),
    (13, &[16], 'f'),
    (14, &[8, 8], 'u'),
    (15, &[8, 8], 's'),
    (18, &[8, 8], 'U'),
    (19, &[8, 8], 'S'),
    (20, &[32], 'U'),
    (21, &[32], 'S'),
    (22, &[32], 'f'),
    (23, &[16, 16], 'u'),
    (24, &[16, 16], 's'),
    (27, &[16, 16], 'U'),
    (28, &[16, 16], 'S'),
    (29, &[16, 16], 'f'),
    (30, &[11, 11, 10], 'f'),
    (36, &[10, 10, 10, 2], 'u'),
    (40, &[10, 10, 10, 2], 'U'),
    (42, &[8, 8, 8, 8], 'u'),
    (43, &[8, 8, 8, 8], 's'),
    (46, &[8, 8, 8, 8], 'U'),
    (47, &[8, 8, 8, 8], 'S'),
    (48, &[32, 32], 'U'),
    (49, &[32, 32], 'S'),
    (50, &[32, 32], 'f'),
    (51, &[16, 16, 16, 16], 'u'),
    (52, &[16, 16, 16, 16], 's'),
    (55, &[16, 16, 16, 16], 'U'),
    (56, &[16, 16, 16, 16], 'S'),
    (57, &[16, 16, 16, 16], 'f'),
    (58, &[32, 32, 32], 'U'),
    (59, &[32, 32, 32], 'S'),
    (60, &[32, 32, 32], 'f'),
    (61, &[32, 32, 32, 32], 'U'),
    (62, &[32, 32, 32, 32], 'S'),
    (63, &[32, 32, 32, 32], 'f'),
    (68, &[5, 6, 5], 'u'),
];
const SRGB: u32 = 66;

/// How the bits of a pixel are split, and what they are: u from 0 to 1, s from -1 to 1, U and S whole numbers, f with a point.
pub fn format(number: u32) -> Option<(&'static [u32], char)> {
    // which line of the table: asked for each pixel, so nobody searches
    static LINES: [u8; 256] = {
        let (mut lines, mut i) = ([u8::MAX; 256], 0);
        while i < FORMATS.len() {
            lines[FORMATS[i].0 as usize] = i as u8;
            i += 1;
        }
        lines[SRGB as usize] = lines[42];
        lines
    };
    FORMATS.get(*LINES.get(number as usize)? as usize).map(|&(_, bits, kind)| (bits, kind))
}

fn linear(x: f64) -> f64 {
    if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
}
fn srgb(x: f64) -> f64 {
    if x <= 0.0031308 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 }
}

/// A pixel's bytes as four words of 32 bits.
pub fn unpack(number: u32, data: &[u8]) -> [u32; 4] {
    if let (42, &[r, g, b, a, ..]) = (number, data) {
        return [r, g, b, a].map(|x| (x as f64 / 255.0).to_bits_32());
    }
    let Some((bits, kind)) = format(number) else { return [0; 4] };
    let one = if matches!(kind, 'U' | 'S') { 1 } else { 1f32.to_bits() };
    let (mut all, mut at) = ([0, 0, 0, one], 0);
    let whole = data.iter().take(16).enumerate().fold(0u128, |sum, (i, &b)| sum | (b as u128) << (i * 8));
    for (i, &n) in bits.iter().enumerate() {
        let raw = (whole >> at) as u32 & (u32::MAX >> (32 - n));
        let signed = ((raw << (32 - n)) as i32) >> (32 - n);
        all[i] = match kind {
            'u' => {
                let x = raw as f64 / ((1u64 << n) - 1) as f64;
                (if number == SRGB && i < 3 { linear(x) } else { x } as f32).to_bits()
            }
            's' => (signed as f64 / ((1u64 << (n - 1)) - 1) as f64).max(-1.0).to_bits_32(),
            'f' if n == 16 => half::to(raw as u16).to_bits(),
            // the same without a sign, and with a shorter end
            'f' if n < 16 => half::to((raw << (15 - n)) as u16).to_bits(),
            'S' => signed as u32,
            _ => raw,
        };
        at += n;
    }
    all
}
trait Bits32 {
    fn to_bits_32(self) -> u32;
}
impl Bits32 for f64 {
    fn to_bits_32(self) -> u32 {
        (self as f32).to_bits()
    }
}

pub fn pack(number: u32, value: [u32; 4]) -> Vec<u8> {
    let Some((bits, kind)) = format(number) else { return Vec::new() };
    let (mut whole, mut at) = (0u128, 0);
    for (&n, x) in bits.iter().zip(value) {
        let float = f32::from_bits(x) as f64;
        let float = if float.is_nan() { 0.0 } else { float };
        let raw = match kind {
            'u' => {
                let x = float.clamp(0.0, 1.0);
                ((if number == SRGB && at < 24 { srgb(x) } else { x }) * ((1u64 << n) - 1) as f64).round_ties_even() as u32
            }
            's' => (float.clamp(-1.0, 1.0) * ((1u64 << (n - 1)) - 1) as f64).round_ties_even() as i32 as u32,
            'f' if n == 16 => half::from(f32::from_bits(x)) as u32,
            'f' if n < 16 => if float > 0.0 { half::toward_zero(f32::from_bits(x)) as u32 >> (15 - n) } else { 0 },
            'U' if n < 32 => x.min((1 << n) - 1),
            'S' if n < 32 => (x as i32).clamp(-(1 << (n - 1)), (1 << (n - 1)) - 1) as u32,
            _ => x,
        };
        whole |= ((raw & (u32::MAX >> (32 - n))) as u128) << at;
        at += n;
    }
    whole.to_le_bytes()[..at as usize / 8].to_vec()
}

impl Texture {
    pub fn bytes(&self) -> u64 {
        format(self.format).map_or(4, |(bits, _)| bits.iter().sum::<u32>() as u64 / 8)
    }
    pub fn whole(&self) -> bool {
        format(self.format).is_some_and(|(_, kind)| matches!(kind, 'U' | 'S'))
    }
    /// The eight words for the card.
    pub fn words(&self) -> [u32; 8] {
        let (w, h, d) = (self.size[0] - 1, self.size[1] - 1, self.size[2] - 1);
        let kind = match self.shape {
            D1 => 8,
            D2 => 9,
            D3 => 10,
            Cube => 11,
            D1Array => 12,
            D2Array => 13,
            D2Samples => 14,
            D2ArraySamples => 15,
        };
        let swizzle = self.swizzle.iter().enumerate().fold(0, |all, (i, s)| all | s << (3 * i));
        [
            (self.base >> 8) as u32,
            (self.base >> 40) as u32 & 0xff | (self.most - 1) << 16 | self.format << 20 | (w & 3) << 30,
            w >> 2 | h << 14,
            swizzle | self.first << 12 | (self.first + self.levels - 1) << 16 | kind << 28,
            if self.row > 0 { self.row - 1 } else if matches!(self.shape, D1 | D2 | D2Samples) { 0 } else { d } | self.under << 16,
            4 << 20,
            0,
            0,
        ]
    }
    pub fn read(words: &[u32; 8]) -> Option<Texture> {
        let shape = match words[3] >> 28 {
            8 => D1,
            9 => D2,
            10 => D3,
            11 => Cube,
            12 => D1Array,
            13 => D2Array,
            14 => D2Samples,
            15 => D2ArraySamples,
            _ => return None,
        };
        // a flat picture has no depth: the same bits say how long a row is
        let flat = matches!(shape, D1 | D2 | D2Samples);
        let under = if shape == D3 { 0 } else { words[4] >> 16 & 0x1fff };
        Some(Texture {
            base: ((words[1] as u64 & 0xff) << 32 | words[0] as u64) << 8,
            size: [(words[1] >> 30 | (words[2] & 0xfff) << 2) + 1, (words[2] >> 14 & 0x3fff) + 1, if flat { under + 1 } else { (words[4] & 0x1fff) + 1 }],
            levels: ((words[3] >> 16 & 15) + 1).saturating_sub(words[3] >> 12 & 15).max(1),
            format: words[1] >> 20 & 0xff,
            shape,
            swizzle: [0, 3, 6, 9].map(|at| words[3] >> at & 7),
            row: if flat && under == 0 && words[4] & 0x3fff != 0 { (words[4] & 0x3fff) + 1 } else { 0 },
            first: words[3] >> 12 & 15,
            most: (words[1] >> 16 & 15) + 1,
            under,
        })
    }
    fn samples(&self) -> bool {
        matches!(self.shape, D2Samples | D2ArraySamples)
    }
    /// Width, height, and depth or number of layers at one size.
    pub fn extent(&self, level: u32) -> [u32; 3] {
        let [w, h, d] = self.whole_extent(self.first + level);
        [w, h, d.saturating_sub(self.under).max(1)]
    }
    fn whole_extent(&self, level: u32) -> [u32; 3] {
        let small = |x: u32| (x >> level).max(1);
        [small(self.size[0]), if self.shape == D1Array { 1 } else { small(self.size[1]) }, if self.shape == D3 { small(self.size[2]) } else { self.size[2] }]
    }
    /// Bytes of a row, and how many rows there are, at one size.
    pub fn rows(&self, level: u32) -> (u64, u64) {
        let size = |i: usize| (self.size[i] as u64).div_ceil(1 << level);
        let row = size(0).max(if level == 0 { self.row as u64 } else { 0 }) * self.bytes();
        (row.next_multiple_of(256), if self.shape == D1Array { 1 } else { size(1) })
    }
    /// Where a size begins in a layer: the smallest comes first.
    pub fn start(&self, level: u32) -> u64 {
        (level + 1..self.most).map(|level| self.rows(level).0 * self.rows(level).1).sum()
    }
    /// From one layer to the next: each has all its sizes together.
    pub fn step(&self) -> u64 {
        self.start(0) + self.rows(0).0 * self.rows(0).1
    }
    pub fn total(&self) -> u64 {
        if self.samples() {
            return (self.rows(0).0 * self.rows(0).1 * self.size[2] as u64) << (self.levels - 1);
        }
        self.step() * self.size[2] as u64
    }
    /// Where a pixel stands. For pictures with several samples per pixel, `level` is the sample.
    pub fn place(&self, x: i64, y: i64, z: i64, level: u32) -> Option<u64> {
        let size = if self.samples() { 0 } else { self.first + level };
        if level >= if self.samples() { 1 << (self.levels - 1) } else { self.levels } {
            return None;
        }
        let z = z + self.under as i64;
        let [w, h, d] = self.whole_extent(size);
        if x < 0 || y < 0 || z < self.under as i64 || x >= w as i64 || y >= h as i64 || z >= d as i64 {
            return None;
        }
        let (row, rows) = self.rows(size);
        let start = if z == 0 && self.most == 1 && !self.samples() { 0 } else if self.samples() { row * rows * (self.size[2] as u64 * level as u64 + z as u64) } else { self.step() * z as u64 + self.start(size) };
        Some(self.base + start + row * y as u64 + x as u64 * self.bytes())
    }
    fn swizzled(&self, all: [u32; 4]) -> [u32; 4] {
        let one = if self.whole() { 1 } else { 1f32.to_bits() };
        self.swizzle.map(|s| match s {
            0 => 0,
            1 => one,
            s => all[s as usize & 3],
        })
    }
    /// # Safety
    /// The description must fit memory that can be read.
    unsafe fn raw(&self, x: i64, y: i64, z: i64, level: u32) -> Option<[u32; 4]> {
        let place = self.place(x, y, z, level)?;
        let mut data = [0u8; 16];
        std::ptr::copy_nonoverlapping(place as *const u8, data.as_mut_ptr(), self.bytes() as usize);
        Some(unpack(self.format, &data))
    }
    /// One pixel, or zeros outside of the picture.
    /// # Safety
    /// As for `raw`.
    pub unsafe fn load(&self, x: i64, y: i64, z: i64, level: u32) -> [u32; 4] {
        self.raw(x, y, z, level).map_or([0; 4], |all| self.swizzled(all))
    }
    /// # Safety
    /// The memory must also be writable.
    pub unsafe fn store(&self, x: i64, y: i64, z: i64, level: u32, value: [u32; 4]) {
        if let Some(place) = self.place(x, y, z, level) {
            let data = pack(self.format, value);
            std::ptr::copy_nonoverlapping(data.as_ptr(), place as *mut u8, data.len());
        }
    }
}

#[derive(Clone, Debug)]
pub struct Sampler([u32; 4]);
impl Sampler {
    pub fn read(words: &[u32; 4]) -> Sampler {
        Sampler(*words)
    }
    fn bits(&self, word: usize, at: u32, n: u32) -> u32 {
        self.0[word] >> at & ((1 << n) - 1)
    }
    /// The pixel for a place outside of the picture; None: the border.
    fn wrap(&self, axis: u32, at: i64, size: i64) -> Option<i64> {
        match self.bits(0, axis * 3, 3) {
            0 => Some(at.rem_euclid(size)),
            1 => {
                let x = at.rem_euclid(size * 2);
                Some(if x < size { x } else { size * 2 - 1 - x })
            }
            2 => Some(at.clamp(0, size - 1)),
            _ => (0..size).contains(&at).then_some(at),
        }
    }
    fn border(&self) -> [u32; 4] {
        let (one, zero) = (1f32.to_bits(), 0);
        match self.bits(3, 30, 2) {
            1 => [zero, zero, zero, one],
            2 => [one; 4],
            _ => [zero; 4],
        }
    }
    fn compare(&self, given: f32, there: f32) -> f32 {
        (match self.bits(0, 12, 3) {
            0 => false,
            1 => given < there,
            2 => given == there,
            3 => given <= there,
            4 => given > there,
            5 => given != there,
            6 => given >= there,
            _ => true,
        }) as u32 as f32
    }
}

/// Which size to take: how it was said.
#[derive(Clone, Copy, Debug)]
pub enum Level {
    /// Exactly this one.
    Given(f32),
    /// From the slopes across and down, moved by a number, and at least another.
    Slopes([f32; 3], [f32; 3], f32, f32),
}

pub struct Ask {
    /// Across, down, deep (or the side of a cube), from 0 to 1 unless the sampler counts in pixels.
    pub at: [f32; 3],
    pub layer: f32,
    pub level: Level,
    pub offset: [i32; 3],
    pub compare: Option<f32>,
}

impl Texture {
    fn flat_axes(&self) -> usize {
        match self.shape {
            D1 | D1Array => 1,
            D3 => 3,
            _ => 2,
        }
    }
    fn layer(&self, ask: &Ask) -> i64 {
        if matches!(self.shape, D1Array | D2Array | Cube) { (ask.layer.round_ties_even() as i64).clamp(0, (self.size[2] as i64 - 1 - self.under as i64).max(0)) } else { 0 }
    }
    unsafe fn pixel(&self, sampler: &Sampler, at: [i64; 3], layer: i64, level: u32, compare: Option<f32>) -> [f32; 4] {
        let size = self.extent(level);
        let mut place = [0i64; 3];
        for axis in 0..self.flat_axes() {
            match sampler.wrap(axis as u32, at[axis], size[axis] as i64) {
                Some(x) => place[axis] = x,
                None => {
                    let all = self.swizzled(sampler.border()).map(f32::from_bits);
                    return compare.map_or(all, |given| [sampler.compare(given, all[0]), 0.0, 0.0, 1.0]);
                }
            }
        }
        if self.flat_axes() < 3 {
            place[2] = layer;
        }
        let all = self.load(place[0], place[1], place[2], level).map(f32::from_bits);
        compare.map_or(all, |given| [sampler.compare(given, all[0]), 0.0, 0.0, 1.0])
    }
    fn corner(&self, sampler: &Sampler, ask: &Ask, level: u32, smooth: bool) -> ([i64; 3], [f64; 3]) {
        let size = self.extent(level);
        let (mut first, mut part) = ([0; 3], [0.0; 3]);
        for axis in 0..self.flat_axes() {
            let x = ask.at[axis] as f64 * if sampler.bits(0, 15, 1) == 1 { 1.0 } else { size[axis] as f64 };
            let x = if x.is_finite() { x.clamp(-1e9, 1e9) } else { 0.0 } + ask.offset[axis] as f64;
            // the card keeps 8 bits between two pixels
            let x = if smooth { ((x - 0.5) * 256.0).round() / 256.0 } else { x };
            (first[axis], part[axis]) = (x.floor() as i64, x - x.floor());
        }
        (first, part)
    }
    unsafe fn at_level(&self, sampler: &Sampler, ask: &Ask, level: u32, smooth: bool) -> [f32; 4] {
        let (first, part) = self.corner(sampler, ask, level, smooth);
        let layer = self.layer(ask);
        if !smooth {
            return self.pixel(sampler, first, layer, level, ask.compare);
        }
        let mut sum = [0f64; 4];
        for i in 0..1 << self.flat_axes() {
            let step = [0, 1, 2].map(|axis| i >> axis & 1);
            let weight: f64 = (0..self.flat_axes()).map(|axis| if step[axis] == 1 { part[axis] } else { 1.0 - part[axis] }).product();
            if weight > 0.0 {
                let pixel = self.pixel(sampler, [0, 1, 2].map(|axis| first[axis] + step[axis]), layer, level, ask.compare);
                (0..4).for_each(|c| sum[c] += weight * pixel[c] as f64);
            }
        }
        sum.map(|x| x as f32)
    }
    /// The size that fits the slopes, before the sampler's limits.
    fn fitting(&self, across: [f32; 3], down: [f32; 3], sampler: &Sampler) -> f32 {
        let far = |slope: [f32; 3]| (0..self.flat_axes()).map(|axis| (slope[axis] as f64 * if sampler.bits(0, 15, 1) == 1 { 1.0 } else { self.size[axis] as f64 }).powi(2)).sum::<f64>();
        (far(across).max(far(down)).log2() / 2.0) as f32
    }
    /// # Safety
    /// As for `raw`.
    pub unsafe fn sample(&self, sampler: &Sampler, ask: &Ask) -> [f32; 4] {
        let level = match ask.level {
            Level::Given(level) => level,
            Level::Slopes(across, down, more, least) => (self.fitting(across, down, sampler) + more).max(least),
        };
        let level = if level.is_nan() { 0.0 } else { level };
        let level = level.clamp(sampler.bits(1, 0, 12) as f32 / 256.0, sampler.bits(1, 12, 12) as f32 / 256.0);
        let last = (self.levels - 1) as f32;
        let smooth = sampler.bits(2, if level <= 0.0 { 20 } else { 22 }, 2) & 1 == 1;
        match sampler.bits(2, 26, 2) {
            0 => self.at_level(sampler, ask, 0, smooth),
            1 => self.at_level(sampler, ask, (level.clamp(0.0, last) + 0.5).floor().min(last) as u32, smooth),
            _ => {
                let level = (level.clamp(0.0, last) * 256.0).round() / 256.0;
                let (low, part) = (level.floor(), level.fract());
                let x = self.at_level(sampler, ask, low as u32, smooth);
                if part == 0.0 {
                    return x;
                }
                let y = self.at_level(sampler, ask, low as u32 + 1, smooth);
                [0, 1, 2, 3].map(|c| x[c] + (y[c] - x[c]) * part)
            }
        }
    }
    /// One colour of the four pixels around a place.
    /// # Safety
    /// As for `raw`.
    pub unsafe fn gather(&self, sampler: &Sampler, ask: &Ask, colour: usize) -> [f32; 4] {
        let (first, _) = self.corner(sampler, ask, 0, true);
        let layer = self.layer(ask);
        let one = |x: i64, y: i64| self.pixel(sampler, [first[0] + x, first[1] + y, 0], layer, 0, ask.compare)[colour];
        [one(0, 1), one(1, 1), one(1, 0), one(0, 0)]
    }
}

/// For a direction: which side of a cube, and where on it (from 0 to 1).
pub fn cube(d: [f32; 3]) -> (u32, f32, f32) {
    let [x, y, z] = d.map(|x| x as f64);
    let (side, s, t, far) = if z.abs() >= x.abs() && z.abs() >= y.abs() {
        if z < 0.0 { (5, -x, -y, -z) } else { (4, x, -y, z) }
    } else if y.abs() >= x.abs() {
        if y < 0.0 { (3, x, -z, -y) } else { (2, x, z, y) }
    } else if x < 0.0 {
        (1, z, -y, -x)
    } else {
        (0, -z, -y, x)
    };
    (side, (s / far / 2.0 + 0.5) as f32, (t / far / 2.0 + 0.5) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::translate::sampler;

    /// 4 x 2 pixels, then 2 x 1, then 1 x 1; red is 10 x across + down, + 100 for each smaller size.
    fn picture(data: &mut Vec<u64>) -> Texture {
        data.resize(256, 0);
        let base = (data.as_ptr() as u64).next_multiple_of(256);
        let t = Texture { base, size: [4, 2, 1], levels: 3, format: 22, shape: D2, swizzle: [4, 0, 0, 1], row: 0, first: 0, most: 3, under: 0 };
        for level in 0..3 {
            for y in 0..t.extent(level)[1] as i64 {
                for x in 0..t.extent(level)[0] as i64 {
                    unsafe { t.store(x, y, 0, level, [((10 * x + y) as f32 + 100.0 * level as f32).to_bits(), 0, 0, 0]) };
                }
            }
        }
        t
    }
    fn ask(x: f32, y: f32, level: f32) -> Ask {
        Ask { at: [x, y, 0.0], layer: 0.0, level: Level::Given(level), offset: [0; 3], compare: None }
    }
    const NEAR: u64 = 0x807bff0000080092;
    const SMOOTH: u64 = 0x807bff0000080a49;
    const LEVELS: u64 = 0x807bff0000084adb;
    const PIXELS: u64 = 0x807bff0000088a00;
    const COMPARE: u64 = 0x807bff0000010049;

    #[test]
    fn known_colours() {
        let mut data = Vec::new();
        let t = picture(&mut data);
        let t = Texture::read(&t.words()).unwrap();
        let red = |state: u64, ask: Ask| unsafe { t.sample(&Sampler::read(&sampler(state)), &ask)[0] };
        assert_eq!(red(NEAR, ask(0.3, 0.75, 0.0)), 11.0);
        assert_eq!(red(NEAR, ask(1.3, -0.25, 0.0)), 11.0, "over again");
        assert_eq!(red(SMOOTH, ask(0.375, 0.25, 0.0)), 10.0, "middle of a pixel");
        assert_eq!(red(SMOOTH, ask(0.5, 0.5, 0.0)), 15.5, "between four");
        assert_eq!(red(SMOOTH, ask(-3.0, 5.0, 0.0)), 1.0, "the edge goes on");
        assert_eq!(red(LEVELS, ask(0.25, 0.5, 1.0)), 100.0);
        assert_eq!(red(LEVELS, ask(0.5, 0.5, 1.5)), 152.5, "between two sizes");
        assert_eq!(red(LEVELS, ask(1.125, 0.25, 0.0)), 30.0, "mirrored");
        assert_eq!(red(PIXELS, ask(2.5, 0.5, 0.0)), 20.0, "counted in pixels");
        assert_eq!(red(PIXELS, ask(0.0, 0.5, 0.0)), 0.0);
        assert_eq!(red(PIXELS, ask(4.0, 0.5, 0.0)), 15.0, "half of it is the border");
        let slopes = Ask { level: Level::Slopes([0.5, 0.0, 0.0], [0.0; 3], 0.0, 0.0), ..ask(0.25, 0.5, 0.0) };
        assert_eq!(red(LEVELS, slopes), 100.0, "two pixels per step: the next size");
        let moved = Ask { offset: [1, 0, 0], ..ask(0.375, 0.25, 0.0) };
        assert_eq!(red(SMOOTH, moved), 20.0);
        assert_eq!(red(COMPARE, Ask { compare: Some(9.0), ..ask(0.375, 0.25, 0.0) }), 1.0, "9 < 10");
        assert_eq!(red(COMPARE, Ask { compare: Some(10.0), ..ask(0.375, 0.25, 0.0) }), 0.0);
        let four = unsafe { t.gather(&Sampler::read(&sampler(SMOOTH)), &ask(0.5, 0.5, 0.0), 0) };
        assert_eq!(four, [11.0, 21.0, 20.0, 10.0]);
        assert_eq!(unsafe { t.load(9, 0, 0, 0) }, [0; 4]);
        assert_eq!(unsafe { t.load(3, 1, 0, 0) }, [31f32.to_bits(), 0, 0, 1f32.to_bits()]);
    }
    #[test]
    fn colours_in_bits() {
        let f = |x: [f32; 4]| x.map(f32::to_bits);
        assert_eq!(pack(42, f([0.0, 0.5, 1.0, 2.0])), [0, 128, 255, 255]);
        assert_eq!(pack(SRGB, f([0.5, 0.0, 1.0, 0.5])), [188, 0, 255, 128]);
        assert_eq!(pack(36, f([1.0, 0.0, 0.0, 1.0])), [0xff, 3, 0, 0xc0]);
        assert_eq!(unpack(42, &[0, 255, 51, 0]), f([0.0, 1.0, 0.2, 0.0]));
        assert_eq!(unpack(57, &[0, 0x3c, 0, 0xc0, 0, 0, 0, 0x38]), f([1.0, -2.0, 0.0, 0.5]));
    }
    #[test]
    fn sides_of_a_cube() {
        assert_eq!(cube([1.0, 0.0, 0.0]), (0, 0.5, 0.5));
        assert_eq!(cube([-2.0, 0.0, 1.0]), (1, 0.75, 0.5));
        assert_eq!(cube([0.0, 1.0, 0.5]), (2, 0.5, 0.75));
        assert_eq!(cube([0.5, 0.25, -1.0]), (5, 0.25, 0.375));
    }
}
