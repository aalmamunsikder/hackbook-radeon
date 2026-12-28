//! Runs code for the card on this PC, instruction by instruction, 32 threads side by side as the card does. It reads the words of
//! LLVM's disassembler and follows AMD's published description of RDNA 3. It has no notion of time: whether the code waits where it
//! must, only a real card can show.
use crate::{half, llvm, texture, texture::Texture, translate::Code};
use std::{collections::HashMap, sync::Arc};

pub const LANES: usize = 32;
const VCC: usize = 106;
const M0: usize = 125;
const EXEC: usize = 126;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Ty {
    F16,
    F32,
    F64,
    B16,
    B32,
    B64,
}
use Ty::*;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    S(usize),
    V(usize),
    Whole(i64),
    Float(f64),
    Literal(u32),
    Scc,
    Nothing,
}
#[derive(Clone, Copy, Debug)]
struct Operand {
    place: Place,
    /// Registers in a row.
    count: usize,
    minus: bool,
    size: bool,
    /// Only its upper half, as v0.h.
    high: bool,
}

type Function = fn([u64; 3]) -> u64;
#[derive(Clone, Copy)]
enum Act {
    /// The same small calculation for each thread.
    Lanes(Ty, [Ty; 3], Function),
    /// A comparison; true: it switches threads off.
    Compare(Ty, fn(u64, u64) -> bool, bool),
    /// Two halves at once.
    Pairs(Ty, Function),
    Other,
}

struct Part {
    name: String,
    act: Act,
    args: Vec<Operand>,
    words: HashMap<String, String>,
}
struct Step {
    at: usize,
    size: usize,
    text: String,
    parts: Vec<Part>,
    seen: std::sync::atomic::AtomicBool,
}

pub struct Program {
    steps: Vec<Step>,
    index: HashMap<usize, usize>,
    flush: bool,
    tell: bool,
    /// For testing the test: an instruction that is left out.
    pub hole: std::sync::atomic::AtomicUsize,
    pub registers: HashMap<u32, u32>,
    pub base: u64,
    _bytes: Vec<u64>,
}

/// Memory that the shader may touch.
#[derive(Clone, Debug, Default)]
pub struct Memory<'a>(pub Vec<(u64, u64)>, pub Option<Watch>, pub Option<&'a dyn Far>);
/// Memory with addresses of its own, as a whole card has it: it says where in this program the bytes really stand.
pub trait Far: Sync + std::fmt::Debug {
    /// The place of a byte, and how many follow in a row. None: there is no memory.
    fn reach(&self, at: u64) -> Option<(*mut u8, usize)>;
    /// The same for a whole picture, which must then stand in a row.
    fn row(&self, at: u64, size: u64) -> Option<*mut u8>;
}
/// Changes that must not come between each other, when several threads of this PC run one shader.
static ATOMIC: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// Notices when threads get in each other's way: one writes what another reads or writes.
#[derive(Clone, Debug, Default)]
pub struct Watch {
    /// By byte: the first thread there, and whether anyone has written.
    seen: std::cell::RefCell<HashMap<u64, (u32, bool)>>,
    pub raced: std::cell::Cell<bool>,
}
/// Not a certain thread, or an access that takes care of itself.
const NOBODY: u32 = u32::MAX;
impl Memory<'_> {
    fn note(&self, at: u64, size: usize, who: u32, writes: bool) {
        let Some(watch) = self.1.as_ref().filter(|_| who != NOBODY) else { return };
        let mut seen = watch.seen.borrow_mut();
        for byte in at..at + size as u64 {
            let (first, written) = seen.entry(byte).or_insert((who, writes));
            if *first != who && (*written || writes) {
                watch.raced.set(true);
            }
            *written |= writes;
        }
    }
    pub fn add<T>(&mut self, data: &[T]) {
        self.0.push((data.as_ptr() as u64, std::mem::size_of_val(data) as u64));
    }
    fn check(&self, at: u64, size: u64) -> Result<(), String> {
        if self.0.iter().any(|&(start, length)| at >= start && at + size <= start + length) { Ok(()) } else { Err(format!("reaches memory that isn't its own, at {at:x}")) }
    }
    /// Copies between `data` and memory with addresses of its own.
    fn far(&self, far: &dyn Far, at: u64, data: *mut u8, size: usize, writes: bool) -> Result<(), String> {
        let mut done = 0;
        while done < size {
            let (place, row) = far.reach(at + done as u64).ok_or_else(|| format!("reaches for {:x}, where no memory is", at + done as u64))?;
            let step = row.min(size - done);
            // SAFETY: `reach` promises `row` bytes at the place, and `data` has `size` bytes.
            unsafe {
                if writes { std::ptr::copy_nonoverlapping(data.add(done), place, step) } else { std::ptr::copy_nonoverlapping(place, data.add(done), step) }
            }
            done += step;
        }
        Ok(())
    }
    fn read(&self, at: u64, size: usize, who: u32) -> Result<[u8; 64], String> {
        if let Some(far) = self.2 {
            let mut data = [0; 64];
            return self.far(far, at, data.as_mut_ptr(), size, false).map(|_| data);
        }
        self.check(at, size as u64)?;
        self.note(at, size, who, false);
        let mut data = [0; 64];
        // SAFETY: the range was checked, and belongs to the caller's buffers.
        unsafe { std::ptr::copy_nonoverlapping(at as *const u8, data.as_mut_ptr(), size) };
        Ok(data)
    }
    fn write(&self, at: u64, data: &[u8], who: u32) -> Result<(), String> {
        if let Some(far) = self.2 {
            return self.far(far, at, data.as_ptr().cast_mut(), data.len(), true);
        }
        self.check(at, data.len() as u64)?;
        self.note(at, data.len(), who, true);
        // SAFETY: as above.
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), at as *mut u8, data.len()) };
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct Export {
    pub target: String,
    /// Which of the four words, and for which threads.
    pub mask: u32,
    pub threads: u32,
    pub words: Vec<[u32; 4]>,
}

pub type Corners = Vec<[[u32; 3]; 4]>;
pub struct Wave {
    pub s: [u32; 128],
    pub v: Vec<[u32; LANES]>,
    pub scc: bool,
    at: usize,
    flush: bool,
    scratch: Vec<Vec<u8>>,
    pub exports: Vec<Export>,
    /// The three corners' values: number, then word. For each four pixels, or once if they are the same for all.
    pub corners: Vec<Arc<Corners>>,
    pub steps: u64,
    /// Number of its first thread among all.
    pub who: u32,
    pub messages: Vec<u32>,
}

#[derive(PartialEq, Debug)]
pub enum Stop {
    End,
    Barrier,
}

fn f(x: u64) -> f32 {
    f32::from_bits(x as u32)
}
fn d(x: u64) -> f64 {
    f64::from_bits(x)
}
fn h(x: u64) -> f32 {
    half::to(x as u16)
}
fn uf(x: f32) -> u64 {
    x.to_bits() as u64
}
fn ud(x: f64) -> u64 {
    x.to_bits()
}
fn uh(x: f32) -> u64 {
    half::from(x) as u64
}
/// A half from an exact result in double precision, rounded once.
fn uhd(x: f64) -> u64 {
    let near = x as f32;
    let mut bits = near.to_bits();
    // to the odd neighbour if something was lost, so that rounding again gives the right half
    if near as f64 != x && !x.is_nan() && bits & 1 == 0 {
        bits = if (near as f64).abs() > x.abs() { bits - 1 } else { bits + 1 };
    }
    uh(f32::from_bits(bits))
}
fn least(a: f64, b: f64) -> f64 {
    if a.is_nan() { b } else if b.is_nan() { a } else if a < b || a == b && a.is_sign_negative() { a } else { b }
}
fn most(a: f64, b: f64) -> f64 {
    -least(-a, -b)
}
fn middle(a: f64, b: f64, c: f64) -> f64 {
    if a.is_nan() || b.is_nan() || c.is_nan() { least(least(a, b), c) } else { most(least(a, b), least(most(a, b), c)) }
}
fn turn(x: f64) -> f64 {
    x * std::f64::consts::TAU
}
fn split(x: f64) -> (f64, i32) {
    if x == 0.0 || !x.is_finite() {
        return (x, 0);
    }
    let power = ((x.to_bits() >> 52) as i32 & 0x7ff) - 1022;
    if power == -1022 {
        let (y, p) = split(x * 2f64.powi(60));
        return (y, p - 60);
    }
    (f64::from_bits(x.to_bits() & !(0x7ff << 52) | 1022 << 52), power)
}
fn scaled(x: f64, n: i32) -> f64 {
    let n = n.clamp(-2200, 2200);
    x * 2f64.powi(n / 3) * 2f64.powi(n / 3) * 2f64.powi(n - n / 3 * 2)
}
/// Correct one number's kind after a division.
fn fixup(q: f64, below: f64, above: f64, small: i32, big: f64) -> f64 {
    let sign = if below.is_sign_negative() != above.is_sign_negative() { -1.0 } else { 1.0 };
    if above.is_nan() || below.is_nan() || below == 0.0 && above == 0.0 || below.is_infinite() && above.is_infinite() {
        f64::NAN
    } else if below == 0.0 || above.is_infinite() {
        sign * f64::INFINITY
    } else if below.is_infinite() || above == 0.0 || split(above).1 - split(below).1 < small {
        sign * 0.0
    } else if below.abs() < big && q.is_infinite() {
        sign * q.abs()
    } else {
        sign * q.abs()
    }
}
fn cube(a: [u64; 3]) -> (f32, f32, f32, f32) {
    let [x, y, z] = a.map(f);
    if z.abs() >= x.abs() && z.abs() >= y.abs() {
        if z < 0.0 { (5.0, -x, -y, 2.0 * z) } else { (4.0, x, -y, 2.0 * z) }
    } else if y.abs() >= x.abs() {
        if y < 0.0 { (3.0, x, -z, 2.0 * y) } else { (2.0, x, z, 2.0 * y) }
    } else if x < 0.0 {
        (1.0, z, -y, 2.0 * x)
    } else {
        (0.0, -z, -y, 2.0 * x)
    }
}
fn low24(x: u64) -> i64 {
    ((x as i32) << 8 >> 8) as i64
}

/// The small calculations, by name: what comes out, what goes in, and how.
fn lanes(name: &str) -> Option<(Ty, [Ty; 3], Function)> {
    macro_rules! same {
        ($t:expr, $f:expr) => {
            ($t, [$t; 3], $f as Function)
        };
    }
    Some(match name {
        "v_add_f32" => same!(F32, |a| uf(f(a[0]) + f(a[1]))),
        "v_sub_f32" => same!(F32, |a| uf(f(a[0]) - f(a[1]))),
        "v_subrev_f32" => same!(F32, |a| uf(f(a[1]) - f(a[0]))),
        "v_mul_f32" => same!(F32, |a| uf(f(a[0]) * f(a[1]))),
        "v_mul_dx9_zero_f32" | "v_mul_legacy_f32" => same!(F32, |a| uf(if f(a[0]) == 0.0 || f(a[1]) == 0.0 { 0.0 } else { f(a[0]) * f(a[1]) })),
        // LLVM writes all of these as a, b, c for a x b + c
        "v_fma_f32" | "v_fmac_f32" | "v_fmaak_f32" => same!(F32, |a| uf(f(a[0]).mul_add(f(a[1]), f(a[2])))),
        "v_fmamk_f32" => same!(F32, |a| uf(f(a[0]).mul_add(f(a[1]), f(a[2])))),
        "v_max_f32" => same!(F32, |a| uf(most(f(a[0]) as f64, f(a[1]) as f64) as f32)),
        "v_min_f32" => same!(F32, |a| uf(least(f(a[0]) as f64, f(a[1]) as f64) as f32)),
        "v_max3_f32" => same!(F32, |a| uf(most(most(f(a[0]) as f64, f(a[1]) as f64), f(a[2]) as f64) as f32)),
        "v_min3_f32" => same!(F32, |a| uf(least(least(f(a[0]) as f64, f(a[1]) as f64), f(a[2]) as f64) as f32)),
        "v_med3_f32" => same!(F32, |a| uf(middle(f(a[0]) as f64, f(a[1]) as f64, f(a[2]) as f64) as f32)),
        "v_maxmin_f32" => same!(F32, |a| uf(least(most(f(a[0]) as f64, f(a[1]) as f64), f(a[2]) as f64) as f32)),
        "v_minmax_f32" => same!(F32, |a| uf(most(least(f(a[0]) as f64, f(a[1]) as f64), f(a[2]) as f64) as f32)),
        "v_floor_f32" => same!(F32, |a| uf(f(a[0]).floor())),
        "v_ceil_f32" => same!(F32, |a| uf(f(a[0]).ceil())),
        "v_trunc_f32" => same!(F32, |a| uf(f(a[0]).trunc())),
        "v_rndne_f32" => same!(F32, |a| uf(f(a[0]).round_ties_even())),
        "v_fract_f32" => same!(F32, |a| uf((f(a[0]) - f(a[0]).floor()).min(1.0 - f32::EPSILON / 2.0))),
        "v_rcp_f32" | "v_rcp_iflag_f32" => same!(F32, |a| uf(1.0 / f(a[0]))),
        "v_rsq_f32" => same!(F32, |a| uf((1.0 / (f(a[0]) as f64).sqrt()) as f32)),
        "v_sqrt_f32" => same!(F32, |a| uf(f(a[0]).sqrt())),
        "v_exp_f32" => same!(F32, |a| uf((f(a[0]) as f64).exp2() as f32)),
        "v_log_f32" => same!(F32, |a| uf((f(a[0]) as f64).log2() as f32)),
        "v_sin_f32" => same!(F32, |a| uf(turn(f(a[0]) as f64).sin() as f32)),
        "v_cos_f32" => same!(F32, |a| uf(turn(f(a[0]) as f64).cos() as f32)),
        "v_ldexp_f32" => (F32, [F32, B32, B32], |a| uf(scaled(f(a[0]) as f64, a[1] as i32) as f32)),
        "v_frexp_mant_f32" => same!(F32, |a| uf(split(f(a[0]) as f64).0 as f32)),
        "v_frexp_exp_i32_f32" => (B32, [F32; 3], |a| split(f(a[0]) as f64).1 as u32 as u64),
        "v_cubeid_f32" => same!(F32, |a| uf(cube(a).0)),
        "v_cubesc_f32" => same!(F32, |a| uf(cube(a).1)),
        "v_cubetc_f32" => same!(F32, |a| uf(cube(a).2)),
        "v_cubema_f32" => same!(F32, |a| uf(cube(a).3)),
        "v_div_fixup_f32" => same!(F32, |a| uf(fixup(f(a[0]) as f64, f(a[1]) as f64, f(a[2]) as f64, -150, f32::MAX as f64) as f32)),
        "v_div_fixup_f64" => same!(F64, |a| ud(fixup(d(a[0]), d(a[1]), d(a[2]), -1075, f64::MAX))),
        "v_div_fixup_f16" => same!(F16, |a| uh(fixup(h(a[0]) as f64, h(a[1]) as f64, h(a[2]) as f64, -40, 65504.0) as f32)),

        "v_add_f64" => same!(F64, |a| ud(d(a[0]) + d(a[1]))),
        "v_mul_f64" => same!(F64, |a| ud(d(a[0]) * d(a[1]))),
        "v_fma_f64" => same!(F64, |a| ud(d(a[0]).mul_add(d(a[1]), d(a[2])))),
        "v_max_f64" => same!(F64, |a| ud(most(d(a[0]), d(a[1])))),
        "v_min_f64" => same!(F64, |a| ud(least(d(a[0]), d(a[1])))),
        "v_floor_f64" => same!(F64, |a| ud(d(a[0]).floor())),
        "v_ceil_f64" => same!(F64, |a| ud(d(a[0]).ceil())),
        "v_trunc_f64" => same!(F64, |a| ud(d(a[0]).trunc())),
        "v_rndne_f64" => same!(F64, |a| ud(d(a[0]).round_ties_even())),
        // these two are only a first guess on the card: about 24 bits are right
        "v_rcp_f64" => same!(F64, |a| ud((1.0 / d(a[0]) * (1.0 + 2f64.powi(-25))) as f64)),
        "v_rsq_f64" => same!(F64, |a| ud(1.0 / d(a[0]).sqrt() * (1.0 + 2f64.powi(-25)))),
        "v_ldexp_f64" => (F64, [F64, B32, B32], |a| ud(scaled(d(a[0]), a[1] as i32))),
        "v_frexp_mant_f64" => same!(F64, |a| ud(split(d(a[0])).0)),
        "v_frexp_exp_i32_f64" => (B32, [F64; 3], |a| split(d(a[0])).1 as u32 as u64),

        "v_add_f16" => same!(F16, |a| uh(h(a[0]) + h(a[1]))),
        "v_sub_f16" => same!(F16, |a| uh(h(a[0]) - h(a[1]))),
        "v_subrev_f16" => same!(F16, |a| uh(h(a[1]) - h(a[0]))),
        "v_mul_f16" => same!(F16, |a| uh(h(a[0]) * h(a[1]))),
        "v_fma_f16" | "v_fmac_f16" | "v_fmaak_f16" | "v_fmamk_f16" => same!(F16, |a| uhd(h(a[0]) as f64 * h(a[1]) as f64 + h(a[2]) as f64)),
        "v_max_f16" => same!(F16, |a| uh(most(h(a[0]) as f64, h(a[1]) as f64) as f32)),
        "v_min_f16" => same!(F16, |a| uh(least(h(a[0]) as f64, h(a[1]) as f64) as f32)),
        "v_max3_f16" => same!(F16, |a| uh(most(most(h(a[0]) as f64, h(a[1]) as f64), h(a[2]) as f64) as f32)),
        "v_min3_f16" => same!(F16, |a| uh(least(least(h(a[0]) as f64, h(a[1]) as f64), h(a[2]) as f64) as f32)),
        "v_med3_f16" => same!(F16, |a| uh(middle(h(a[0]) as f64, h(a[1]) as f64, h(a[2]) as f64) as f32)),
        "v_maxmin_f16" => same!(F16, |a| uh(least(most(h(a[0]) as f64, h(a[1]) as f64), h(a[2]) as f64) as f32)),
        "v_minmax_f16" => same!(F16, |a| uh(most(least(h(a[0]) as f64, h(a[1]) as f64), h(a[2]) as f64) as f32)),
        "v_floor_f16" => same!(F16, |a| uh(h(a[0]).floor())),
        "v_ceil_f16" => same!(F16, |a| uh(h(a[0]).ceil())),
        "v_trunc_f16" => same!(F16, |a| uh(h(a[0]).trunc())),
        "v_rndne_f16" => same!(F16, |a| uh(h(a[0]).round_ties_even())),
        "v_fract_f16" => same!(F16, |a| uh((h(a[0]) - h(a[0]).floor()).min(1.0 - 1.0 / 2048.0))),
        "v_rcp_f16" => same!(F16, |a| uhd(1.0 / h(a[0]) as f64)),
        "v_rsq_f16" => same!(F16, |a| uhd(1.0 / (h(a[0]) as f64).sqrt())),
        "v_sqrt_f16" => same!(F16, |a| uhd((h(a[0]) as f64).sqrt())),
        "v_exp_f16" => same!(F16, |a| uhd((h(a[0]) as f64).exp2())),
        "v_log_f16" => same!(F16, |a| uhd((h(a[0]) as f64).log2())),
        "v_ldexp_f16" => (F16, [F16, B16, B16], |a| uhd(scaled(h(a[0]) as f64, a[1] as i16 as i32))),

        "v_cvt_f16_f32" => (F16, [F32; 3], |a| uh(f(a[0]))),
        "v_cvt_f32_f16" => (F32, [F16; 3], |a| uf(h(a[0]))),
        "v_cvt_f64_f32" => (F64, [F32; 3], |a| ud(f(a[0]) as f64)),
        "v_cvt_f32_f64" => (F32, [F64; 3], |a| uf(d(a[0]) as f32)),
        "v_cvt_f64_i32" => (F64, [B32; 3], |a| ud(a[0] as i32 as f64)),
        "v_cvt_f64_u32" => (F64, [B32; 3], |a| ud(a[0] as u32 as f64)),
        "v_cvt_i32_f64" => (B32, [F64; 3], |a| d(a[0]) as i32 as u32 as u64),
        "v_cvt_u32_f64" => (B32, [F64; 3], |a| d(a[0]) as u32 as u64),
        "v_cvt_f32_i32" => (F32, [B32; 3], |a| uf(a[0] as i32 as f32)),
        "v_cvt_f32_u32" => (F32, [B32; 3], |a| uf(a[0] as u32 as f32)),
        "v_cvt_i32_f32" => (B32, [F32; 3], |a| f(a[0]) as i32 as u32 as u64),
        "v_cvt_u32_f32" => (B32, [F32; 3], |a| f(a[0]) as u32 as u64),
        "v_cvt_floor_i32_f32" => (B32, [F32; 3], |a| f(a[0]).floor() as i32 as u32 as u64),
        "v_cvt_nearest_i32_f32" => (B32, [F32; 3], |a| (f(a[0]) + 0.5).floor() as i32 as u32 as u64),
        "v_cvt_f16_i16" => (F16, [B16; 3], |a| uh(a[0] as i16 as f32)),
        "v_cvt_f16_u16" => (F16, [B16; 3], |a| uh(a[0] as u16 as f32)),
        "v_cvt_i16_f16" => (B16, [F16; 3], |a| h(a[0]) as i16 as u16 as u64),
        "v_cvt_u16_f16" => (B16, [F16; 3], |a| h(a[0]) as u16 as u64),
        "v_cvt_f32_ubyte0" => (F32, [B32; 3], |a| uf((a[0] & 255) as f32)),
        "v_cvt_f32_ubyte1" => (F32, [B32; 3], |a| uf((a[0] >> 8 & 255) as f32)),
        "v_cvt_f32_ubyte2" => (F32, [B32; 3], |a| uf((a[0] >> 16 & 255) as f32)),
        "v_cvt_f32_ubyte3" => (F32, [B32; 3], |a| uf((a[0] >> 24 & 255) as f32)),

        "v_mov_b32" => same!(B32, |a| a[0]),
        "v_mov_b16" => same!(B16, |a| a[0]),
        "v_not_b32" => same!(B32, |a| !a[0]),
        "v_and_b32" => same!(B32, |a| a[0] & a[1]),
        "v_or_b32" => same!(B32, |a| a[0] | a[1]),
        "v_xor_b32" => same!(B32, |a| a[0] ^ a[1]),
        "v_xnor_b32" => same!(B32, |a| !(a[0] ^ a[1])),
        "v_and_b16" => same!(B16, |a| a[0] & a[1]),
        "v_or_b16" => same!(B16, |a| a[0] | a[1]),
        "v_xor_b16" => same!(B16, |a| a[0] ^ a[1]),
        "v_or3_b32" => same!(B32, |a| a[0] | a[1] | a[2]),
        "v_xor3_b32" => same!(B32, |a| a[0] ^ a[1] ^ a[2]),
        "v_and_or_b32" => same!(B32, |a| a[0] & a[1] | a[2]),
        "v_xad_u32" => same!(B32, |a| (a[0] ^ a[1]) + a[2]),
        "v_add3_u32" => same!(B32, |a| a[0] + a[1] + a[2]),
        "v_add_lshl_u32" => same!(B32, |a| (a[0] + a[1]) << (a[2] & 31)),
        "v_lshl_add_u32" => same!(B32, |a| (a[0] << (a[1] & 31)) + a[2]),
        "v_lshl_or_b32" => same!(B32, |a| a[0] << (a[1] & 31) | a[2]),
        "v_add_nc_u32" => same!(B32, |a| a[0] + a[1]),
        "v_sub_nc_u32" => same!(B32, |a| a[0].wrapping_sub(a[1])),
        "v_subrev_nc_u32" => same!(B32, |a| a[1].wrapping_sub(a[0])),
        "v_add_nc_i32" => same!(B32, |a| a[0] + a[1]),
        "v_sub_nc_i32" => same!(B32, |a| a[0].wrapping_sub(a[1])),
        "v_add_nc_u16" | "v_add_nc_i16" => same!(B16, |a| a[0] + a[1]),
        "v_sub_nc_u16" | "v_sub_nc_i16" => same!(B16, |a| a[0].wrapping_sub(a[1])),
        "v_add_nc_u32 clamp" => same!(B32, |a| (a[0] + a[1]).min(u32::MAX as u64)),
        "v_sub_nc_u32 clamp" => same!(B32, |a| a[0].saturating_sub(a[1])),
        "v_add_nc_i32 clamp" => same!(B32, |a| (a[0] as i32).saturating_add(a[1] as i32) as u32 as u64),
        "v_sub_nc_i32 clamp" => same!(B32, |a| (a[0] as i32).saturating_sub(a[1] as i32) as u32 as u64),
        "v_add_nc_u16 clamp" => same!(B16, |a| (a[0] as u16).saturating_add(a[1] as u16) as u64),
        "v_sub_nc_u16 clamp" => same!(B16, |a| (a[0] as u16).saturating_sub(a[1] as u16) as u64),
        "v_add_nc_i16 clamp" => same!(B16, |a| (a[0] as i16).saturating_add(a[1] as i16) as u16 as u64),
        "v_sub_nc_i16 clamp" => same!(B16, |a| (a[0] as i16).saturating_sub(a[1] as i16) as u16 as u64),
        "v_mul_lo_u32" => same!(B32, |a| a[0] * a[1]),
        "v_mul_lo_u16" => same!(B16, |a| a[0] * a[1]),
        "v_mad_u16" | "v_mad_i16" => same!(B16, |a| a[0] * a[1] + a[2]),
        "v_mul_hi_u32" => same!(B32, |a| a[0] * a[1] >> 32),
        "v_mul_hi_i32" => same!(B32, |a| (a[0] as i32 as i64 * a[1] as i32 as i64 >> 32) as u64),
        "v_mul_u32_u24" => same!(B32, |a| (a[0] & 0xffffff) * (a[1] & 0xffffff)),
        "v_mul_i32_i24" => same!(B32, |a| (low24(a[0]) * low24(a[1])) as u64),
        "v_mul_hi_u32_u24" => same!(B32, |a| (a[0] & 0xffffff) * (a[1] & 0xffffff) >> 32),
        "v_mul_hi_i32_i24" => same!(B32, |a| (low24(a[0]) * low24(a[1]) >> 32) as u64),
        "v_mad_u32_u24" => same!(B32, |a| (a[0] & 0xffffff) * (a[1] & 0xffffff) + a[2]),
        "v_mad_i32_i24" => same!(B32, |a| (low24(a[0]) * low24(a[1])) as u64 + a[2]),
        "v_mad_u32_u16" => (B32, [B16, B16, B32], |a| a[0] * a[1] + a[2]),
        "v_mad_i32_i16" => (B32, [B16, B16, B32], |a| (a[0] as i16 as i64 * a[1] as i16 as i64) as u64 + a[2]),
        "v_max_u32" => same!(B32, |a| a[0].max(a[1])),
        "v_min_u32" => same!(B32, |a| a[0].min(a[1])),
        "v_max_i32" => same!(B32, |a| (a[0] as i32).max(a[1] as i32) as u32 as u64),
        "v_min_i32" => same!(B32, |a| (a[0] as i32).min(a[1] as i32) as u32 as u64),
        "v_max_u16" => same!(B16, |a| a[0].max(a[1])),
        "v_min_u16" => same!(B16, |a| a[0].min(a[1])),
        "v_max_i16" => same!(B16, |a| (a[0] as i16).max(a[1] as i16) as u16 as u64),
        "v_min_i16" => same!(B16, |a| (a[0] as i16).min(a[1] as i16) as u16 as u64),
        "v_max3_u32" => same!(B32, |a| a[0].max(a[1]).max(a[2])),
        "v_min3_u32" => same!(B32, |a| a[0].min(a[1]).min(a[2])),
        "v_max3_i32" => same!(B32, |a| (a[0] as i32).max(a[1] as i32).max(a[2] as i32) as u32 as u64),
        "v_min3_i32" => same!(B32, |a| (a[0] as i32).min(a[1] as i32).min(a[2] as i32) as u32 as u64),
        "v_med3_u32" => same!(B32, |a| a[0].min(a[1]).max(a[0].max(a[1]).min(a[2]))),
        "v_med3_i32" => same!(B32, |a| {
            let [x, y, z] = a.map(|x| x as i32);
            x.min(y).max(x.max(y).min(z)) as u32 as u64
        }),
        "v_maxmin_u32" => same!(B32, |a| a[0].max(a[1]).min(a[2])),
        "v_minmax_u32" => same!(B32, |a| a[0].min(a[1]).max(a[2])),
        "v_maxmin_i32" => same!(B32, |a| (a[0] as i32).max(a[1] as i32).min(a[2] as i32) as u32 as u64),
        "v_minmax_i32" => same!(B32, |a| (a[0] as i32).min(a[1] as i32).max(a[2] as i32) as u32 as u64),
        "v_lshlrev_b32" => same!(B32, |a| a[1] << (a[0] & 31)),
        "v_lshrrev_b32" => same!(B32, |a| a[1] >> (a[0] & 31)),
        "v_ashrrev_i32" => same!(B32, |a| (a[1] as i32 >> (a[0] & 31)) as u32 as u64),
        "v_lshlrev_b16" => same!(B16, |a| a[1] << (a[0] & 15)),
        "v_lshrrev_b16" => same!(B16, |a| a[1] >> (a[0] & 15)),
        "v_ashrrev_i16" => same!(B16, |a| (a[1] as i16 >> (a[0] & 15)) as u16 as u64),
        "v_lshlrev_b64" => (B64, [B32, B64, B64], |a| a[1] << (a[0] & 63)),
        "v_lshrrev_b64" => (B64, [B32, B64, B64], |a| a[1] >> (a[0] & 63)),
        "v_ashrrev_i64" => (B64, [B32, B64, B64], |a| (a[1] as i64 >> (a[0] & 63)) as u64),
        "v_mad_u64_u32" => (B64, [B32, B32, B64], |a| (a[0] * a[1]).wrapping_add(a[2])),
        "v_mad_i64_i32" => (B64, [B32, B32, B64], |a| ((a[0] as i32 as i64 * a[1] as i32 as i64) as u64).wrapping_add(a[2])),
        "v_bfe_u32" => same!(B32, |a| a[0] >> (a[1] & 31) & ((1 << (a[2] & 31)) - 1)),
        "v_bfe_i32" => same!(B32, |a| {
            let n = a[2] & 31;
            if n == 0 { 0 } else { ((a[0] as i32 as i64 >> (a[1] & 31)) << (64 - n) >> (64 - n)) as u64 }
        }),
        "v_bfi_b32" => same!(B32, |a| a[0] & a[1] | !a[0] & a[2]),
        "v_bfm_b32" => same!(B32, |a| ((1 << (a[0] & 31)) - 1) << (a[1] & 31)),
        "v_bfrev_b32" => same!(B32, |a| (a[0] as u32).reverse_bits() as u64),
        "v_alignbit_b32" => same!(B32, |a| (a[0] << 32 | a[1]) >> (a[2] & 31)),
        "v_alignbyte_b32" => same!(B32, |a| (a[0] << 32 | a[1]) >> ((a[2] & 3) * 8)),
        "v_bcnt_u32_b32" => same!(B32, |a| a[0].count_ones() as u64 + a[1]),
        "v_clz_i32_u32" => same!(B32, |a| if a[0] == 0 { u32::MAX as u64 } else { (a[0] as u32).leading_zeros() as u64 }),
        "v_ctz_i32_b32" => same!(B32, |a| if a[0] == 0 { u32::MAX as u64 } else { a[0].trailing_zeros() as u64 }),
        "v_cls_i32" => same!(B32, |a| {
            let x = a[0] as u32;
            let x = if x >> 31 == 1 { !x } else { x };
            if x == 0 { u32::MAX as u64 } else { x.leading_zeros() as u64 }
        }),
        "v_perm_b32" => same!(B32, |a| {
            let both = a[0] << 32 | a[1];
            (0..4).fold(0, |all, i| {
                let which = a[2] >> (8 * i) & 255;
                let sign = |bit: u64| if both >> bit & 1 == 1 { 255 } else { 0 };
                let byte = match which {
                    0..=7 => both >> (8 * which) & 255,
                    8 => sign(15),
                    9 => sign(31),
                    10 => sign(47),
                    11 => sign(63),
                    12 => 0,
                    _ => 255,
                };
                all | byte << (8 * i)
            })
        }),
        "v_not_b16" => same!(B16, |a| !a[0]),
        "v_cvt_pk_rtz_f16_f32" => (B32, [F32; 3], |a| (half::toward_zero(f(a[0])) as u64) | (half::toward_zero(f(a[1])) as u64) << 16),
        "v_cvt_pk_norm_u16_f32" | "v_cvt_pknorm_u16_f32" => (B32, [F32; 3], |a| {
            let one = |x: u64| (f(x).clamp(0.0, 1.0) as f64 * 65535.0).round_ties_even() as u64;
            one(a[0]) | one(a[1]) << 16
        }),
        "v_cvt_pk_norm_i16_f32" | "v_cvt_pknorm_i16_f32" => (B32, [F32; 3], |a| {
            let one = |x: u64| (f(x).clamp(-1.0, 1.0) as f64 * 32767.0).round_ties_even() as i64 as u16 as u64;
            one(a[0]) | one(a[1]) << 16
        }),
        "v_cvt_pk_u16_u32" => (B32, [B32; 3], |a| a[0].min(0xffff) | a[1].min(0xffff) << 16),
        "v_cvt_pk_i16_i32" => (B32, [B32; 3], |a| {
            let one = |x: u64| (x as i32).clamp(-32768, 32767) as u16 as u64;
            one(a[0]) | one(a[1]) << 16
        }),
        "v_pack_b32_f16" => (B32, [B16; 3], |a| a[0] | a[1] << 16),
        _ => return None,
    })
}

fn comparison(name: &str) -> Option<(Ty, fn(u64, u64) -> bool, bool)> {
    let (rest, off) = name.strip_prefix("v_cmpx_").map_or_else(|| name.strip_prefix("v_cmp_").map(|rest| (rest, false)), |rest| Some((rest, true)))?;
    let (how, ty) = rest.rsplit_once('_')?;
    macro_rules! floats {
        ($t:ident, $ty:expr) => {
            ($ty, match how {
                "lt" => |a, b| $t(a) < $t(b),
                "eq" => |a, b| $t(a) == $t(b),
                "le" => |a, b| $t(a) <= $t(b),
                "gt" => |a, b| $t(a) > $t(b),
                "lg" => |a, b| $t(a) < $t(b) || $t(a) > $t(b),
                "ge" => |a, b| $t(a) >= $t(b),
                "o" => |a, b| !$t(a).is_nan() && !$t(b).is_nan(),
                "u" => |a, b| $t(a).is_nan() || $t(b).is_nan(),
                "nge" => |a, b| !($t(a) >= $t(b)),
                "nlg" => |a, b| !($t(a) < $t(b) || $t(a) > $t(b)),
                "ngt" => |a, b| !($t(a) > $t(b)),
                "nle" => |a, b| !($t(a) <= $t(b)),
                "neq" => |a, b| $t(a) != $t(b),
                "nlt" => |a, b| !($t(a) < $t(b)),
                "class" => |a, b| class($t(a) as f64, $t(a).is_subnormal(), b as u32),
                _ => return None,
            })
        };
    }
    macro_rules! wholes {
        ($t:ty, $ty:expr) => {
            ($ty, match how {
                "lt" => |a, b| (a as $t) < b as $t,
                "eq" => |a, b| a as $t == b as $t,
                "le" => |a, b| a as $t <= b as $t,
                "gt" => |a, b| a as $t > b as $t,
                "ne" => |a, b| a as $t != b as $t,
                "ge" => |a, b| a as $t >= b as $t,
                _ => return None,
            })
        };
    }
    let (ty, test): (Ty, fn(u64, u64) -> bool) = match ty {
        "f32" => floats!(f, F32),
        "f64" => floats!(d, F64),
        "f16" => floats!(h, F16),
        "u16" => wholes!(u16, B16),
        "i16" => wholes!(i16, B16),
        "u32" => wholes!(u32, B32),
        "i32" => wholes!(i32, B32),
        "u64" => wholes!(u64, B64),
        "i64" => wholes!(i64, B64),
        _ => return None,
    };
    Some((ty, test, off))
}
fn class(x: f64, tiny: bool, mask: u32) -> bool {
    let bit = match (x.is_nan(), x.is_infinite(), x == 0.0, tiny, x.is_sign_negative()) {
        (true, ..) => 1,
        (_, true, _, _, minus) => if minus { 2 } else { 9 },
        (_, _, true, _, minus) => if minus { 5 } else { 6 },
        (_, _, _, true, minus) => if minus { 4 } else { 7 },
        (.., minus) => if minus { 3 } else { 8 },
    };
    mask >> bit & 1 == 1
}
fn pairs(name: &str) -> Option<(Ty, Function)> {
    let one = name.strip_prefix("v_pk_")?;
    let one = match one {
        "add_u16" | "add_i16" => "v_add_nc_u16".to_string(),
        "sub_u16" | "sub_i16" => "v_sub_nc_u16".to_string(),
        _ => format!("v_{one}"),
    };
    lanes(&one).map(|(ty, _, function)| (ty, function))
}

fn operand(text: &str) -> Option<Operand> {
    let mut text = text.trim();
    let (mut minus, mut size) = (false, false);
    let number = text.starts_with(|c: char| c.is_ascii_digit()) || text.starts_with('-') && text[1..].starts_with(|c: char| c.is_ascii_digit());
    if !number {
        if let Some(rest) = text.strip_prefix('-') {
            (minus, text) = (true, rest);
        }
        if let Some(rest) = text.strip_prefix('|') {
            (size, text) = (true, rest.trim_end_matches('|'));
        }
        if let Some(rest) = text.strip_prefix("abs(").or(text.strip_prefix("neg(")) {
            (size, minus) = (size || text.starts_with("abs"), minus || text.starts_with("neg"));
            text = rest.trim_end_matches(')');
        }
    }
    let (half, high) = (text.strip_suffix(".l").or(text.strip_suffix(".h")).filter(|_| text.starts_with('v') || text.starts_with('s')), text.ends_with(".h"));
    let text = half.unwrap_or(text);
    let make = |place, count| Some(Operand { place, count, minus, size, high: high && half.is_some() });
    let row = |rest: &str| -> Option<(usize, usize)> {
        match rest.strip_prefix('[') {
            Some(row) => {
                let (a, b) = row.trim_end_matches(']').split_once(':')?;
                let (a, b) = (a.parse::<usize>().ok()?, b.parse::<usize>().ok()?);
                Some((a, b + 1 - a))
            }
            None => Some((rest.parse().ok()?, 1)),
        }
    };
    match text {
        "vcc_lo" => return make(Place::S(VCC), 1),
        "vcc" => return make(Place::S(VCC), 2),
        "vcc_hi" => return make(Place::S(VCC + 1), 1),
        "exec_lo" => return make(Place::S(EXEC), 1),
        "exec" => return make(Place::S(EXEC), 2),
        "m0" => return make(Place::S(M0), 1),
        "src_scc" | "scc" => return make(Place::Scc, 1),
        "null" | "off" | "src_private_base" | "src_shared_base" => return make(Place::Nothing, 1),
        _ => {}
    }
    if let Some((first, count)) = text.strip_prefix('v').and_then(row) {
        return make(Place::V(first), count);
    }
    if let Some((first, count)) = text.strip_prefix('s').and_then(row) {
        return make(Place::S(first), count);
    }
    if let Some(literal) = text.strip_prefix("0x") {
        return make(Place::Literal(u32::from_str_radix(literal, 16).ok()?), 1);
    }
    if text.contains('.') {
        return make(Place::Float(text.parse().ok()?), 1);
    }
    make(Place::Whole(text.parse().ok()?), 1)
}

/// Takes away the brackets around a list of registers, and leaves those of v[0:3].
fn loosen(text: &str) -> String {
    let (mut done, mut list, mut before, mut inner) = (String::new(), false, ' ', false);
    for c in text.chars() {
        match c {
            '[' if !before.is_ascii_alphanumeric() && before != ':' => list = true,
            ']' if list && !inner => list = false,
            _ => {
                inner = c == '[' || inner && c != ']';
                done.push(c);
            }
        }
        before = c;
    }
    done
}

fn part(text: &str) -> Result<Part, String> {
    let bad = || format!("can't read \"{text}\"");
    let (name, rest) = text.trim().split_once(' ').unwrap_or((text.trim(), ""));
    let mut name = name.trim_end_matches("_e32").trim_end_matches("_e64").trim_end_matches("_dpp").replace("v_dual_", "v_");
    // [v1, v2, v[3:4]] is one address in several pieces
    let (mut args, mut words) = (Vec::new(), HashMap::new());
    let rest = loosen(rest.trim());
    if name.starts_with("s_waitcnt") || matches!(name.as_str(), "s_delay_alu" | "s_sendmsg") {
        words.insert("text".into(), rest);
    } else {
        for piece in crate::air::split(&rest) {
            for (j, word) in piece.split_whitespace().enumerate() {
                let value = if j == 0 { operand(word) } else { None };
                match value {
                    Some(value) => args.push(value),
                    None => {
                        let (key, value) = word.split_once(':').unwrap_or((word, "1"));
                        words.insert(key.to_string(), value.trim_matches(['[', ']']).to_string());
                    }
                }
            }
        }
    }
    if words.contains_key("clamp") && (name.contains("_nc_u") || name.contains("_nc_i")) {
        name += " clamp";
        words.remove("clamp");
    }
    let act = if let Some((out, into, function)) = lanes(&name) {
        Act::Lanes(out, into, function)
    } else if let Some((ty, test, off)) = comparison(&name) {
        Act::Compare(ty, test, off)
    } else if let Some((ty, function)) = pairs(&name) {
        Act::Pairs(ty, function)
    } else {
        Act::Other
    };
    if args.is_empty() && name.starts_with("v_") {
        return Err(bad());
    }
    Ok(Part { name, act, args, words })
}

impl Program {
    /// Reads all instructions, and puts the code where its own addresses are right.
    pub fn new(code: &Code) -> Result<Program, String> {
        let mut bytes = vec![0u64; code.bytes.len().div_ceil(8) + 64];
        let skip = (256 - bytes.as_ptr() as usize % 256) % 256;
        // SAFETY: there are 512 bytes more than the code needs.
        let place = unsafe { std::slice::from_raw_parts_mut(bytes.as_mut_ptr().cast::<u8>().add(skip), code.bytes.len()) };
        place.copy_from_slice(&code.bytes);
        let base = place.as_ptr() as u64;
        for &(at, far, high) in &code.addresses {
            let address = base + far;
            place[at..at + 4].copy_from_slice(&((if high { address >> 32 } else { address }) as u32).to_le_bytes());
        }
        let reader = llvm::Reader::new();
        let (mut at, mut steps, mut index) = (0, Vec::new(), HashMap::new());
        while at < code.text {
            let (text, size) = reader.read(&place[at..code.text]).ok_or_else(|| format!("no instruction at {at:x}"))?;
            let text = text.replace('\t', " ");
            let parts = text.split(" :: ").map(part).collect::<Result<Vec<_>, _>>()?;
            index.insert(at, steps.len());
            steps.push(Step { at, size, text, parts, seen: false.into() });
            at += size;
        }
        let registers = code.registers.iter().copied().collect::<HashMap<_, _>>();
        // the first register of each kind of shader says how it treats very small numbers
        let mode = [0xb848, 0xb028, 0xb228].iter().find_map(|r| registers.get(r)).map_or(0xc0, |value| value >> 12 & 0xff);
        Ok(Program { steps, index, hole: usize::MAX.into(), flush: mode >> 4 & 3 == 0, tell: std::env::var_os("SHADER_STEPS").is_some(), registers, base, _bytes: bytes })
    }
    /// Reads a shader out of the card's memory, where nobody says how long it is. `settings`: the first register that describes it.
    pub fn found(bytes: &[u8], base: u64, settings: u32) -> Program {
        let reader = llvm::Reader::halves();
        let (mut at, mut steps, mut index, mut ends) = (0, Vec::new(), HashMap::new(), 0);
        while let Some((text, size)) = bytes.get(at..).filter(|rest| rest.len() >= 4 && ends < 5).and_then(|rest| reader.read(rest)) {
            let text = text.replace('\t', " ");
            ends = if text.starts_with("s_code_end") { ends + 1 } else { 0 };
            let Ok(parts) = text.split(" :: ").map(part).collect::<Result<Vec<_>, _>>() else {
                // stays unknown until somebody runs into it
                index.insert(at, steps.len());
                steps.push(Step { at, size, parts: vec![Part { name: text.clone(), act: Act::Other, args: Vec::new(), words: HashMap::new() }], text, seen: false.into() });
                at += size;
                continue;
            };
            index.insert(at, steps.len());
            steps.push(Step { at, size, text, parts, seen: false.into() });
            at += size;
        }
        if ends < 5 {
            let words = bytes[at..].chunks_exact(4).take(5).map(|word| format!("{:08x}", u32::from_le_bytes(word.try_into().unwrap()))).collect::<Vec<_>>().join(" ");
            steps.push(Step { at, size: 4, text: format!("nothing that LLVM can read: {words}"), parts: vec![Part { name: "?".into(), act: Act::Other, args: Vec::new(), words: HashMap::new() }], seen: false.into() });
        }
        Program { steps, index, hole: usize::MAX.into(), flush: settings >> 16 & 3 == 0, tell: std::env::var_os("SHADER_STEPS").is_some(), registers: HashMap::new(), base, _bytes: Vec::new() }
    }
    /// For each instruction a 1 if it has done something. Hints and waits don't count, nor what stands behind the end.
    pub fn reached(&self) -> String {
        let real = self.steps.iter().filter(|step| !["s_code_end", "s_delay", "s_wait", "s_nop", "s_clause"].iter().any(|word| step.text.starts_with(word)));
        real.map(|step| if step.seen.load(std::sync::atomic::Ordering::Relaxed) { '1' } else { '0' }).collect()
    }
    /// The places of instructions that calculate or fetch something and have run.
    pub fn working(&self) -> Vec<usize> {
        let idle = ["s_code_end", "s_delay", "s_wait", "s_nop", "s_clause", "s_branch", "s_cbranch", "s_endpgm", "s_barrier", "s_sendmsg", "s_inst_prefetch", "s_set"];
        (0..self.steps.len()).filter(|&i| self.steps[i].seen.load(std::sync::atomic::Ordering::Relaxed) && !idle.iter().any(|word| self.steps[i].text.starts_with(word))).collect()
    }
    pub fn text(&self, at: usize) -> &str {
        &self.steps[at].text
    }
    /// The code with a sign at each instruction that has run.
    pub fn told(&self) -> String {
        self.steps.iter().map(|step| format!("{} {:5x} {}\n", if step.seen.load(std::sync::atomic::Ordering::Relaxed) { '+' } else { ' ' }, step.at, step.text)).collect()
    }
    pub fn len(&self) -> usize {
        self.steps.len()
    }
    /// Bytes from the first instruction to the last.
    pub fn size(&self) -> usize {
        self.steps.last().map_or(0, |step| step.at + step.size)
    }
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
}

impl Wave {
    pub fn new(program: &Program, threads: u32) -> Wave {
        let mut wave = Wave { s: [0x7fc0dead; 128], v: vec![[0x7fc0beef; LANES]; 256], scc: false, at: 0, flush: program.flush, scratch: vec![Vec::new(); LANES], exports: Vec::new(), corners: Vec::new(), steps: 0, messages: Vec::new(), who: 0 };
        wave.s[EXEC] = threads;
        wave.s[EXEC + 1] = 0;
        wave
    }

    fn word(&self, place: Place, more: usize, lane: usize) -> u32 {
        match place {
            Place::S(i) => self.s[i + more],
            Place::V(i) => self.v[i + more][lane],
            Place::Whole(x) => (x >> (32 * more)) as u32,
            Place::Float(x) => (x as f32).to_bits(),
            Place::Literal(x) => if more == 0 { x } else { 0 },
            Place::Scc => self.scc as u32,
            Place::Nothing => 0,
        }
    }
    /// The bits of an operand, as its kind of number.
    fn value(&self, operand: &Operand, ty: Ty, lane: usize, high: bool) -> u64 {
        let high = high || operand.high;
        let raw = match (operand.place, ty) {
            (Place::Float(x), F64 | B64) => x.to_bits(),
            (Place::Float(x), F16 | B16) => half::from(x as f32) as u64,
            (Place::Whole(x), F64 | B64) => x as u64,
            (Place::Whole(x), F16 | B16) => (x as u64 >> if high { 16 } else { 0 }) & 0xffff,
            (Place::Literal(x), F64) => (x as u64) << 32,
            (Place::Literal(x), B64) => x as u64,
            (place, F64 | B64) => self.word(place, 0, lane) as u64 | (self.word(place, 1, lane) as u64) << 32,
            (place, F16 | B16) => (self.word(place, 0, lane) >> if high { 16 } else { 0 }) as u64 & 0xffff,
            (place, _) => self.word(place, 0, lane) as u64,
        };
        let sign = 1u64 << match ty {
            F16 | B16 => 15,
            F32 | B32 => 31,
            _ => 63,
        };
        let raw = if operand.size { raw & !sign } else { raw };
        let raw = if operand.minus { raw ^ sign } else { raw };
        if ty == F32 { self.tiny(raw) } else { raw }
    }
    fn tiny(&self, raw: u64) -> u64 {
        if self.flush && raw & 0x7f800000 == 0 { raw & 0x80000000 } else { raw }
    }
    /// The changes that an instruction can make to its result.
    fn finish(&self, raw: u64, ty: Ty, words: &HashMap<String, String>) -> u64 {
        if !matches!(ty, F16 | F32 | F64) {
            return raw;
        }
        let mut raw = raw;
        if !words.is_empty() && (words.contains_key("mul") || words.contains_key("div") || words.contains_key("clamp")) {
            let mut x = match ty {
                F16 => h(raw) as f64,
                F32 => f(raw) as f64,
                _ => d(raw),
            };
            x *= words.get("mul").and_then(|n| n.parse().ok()).unwrap_or(1.0) / words.get("div").and_then(|n| n.parse::<f64>().ok()).unwrap_or(1.0);
            if words.contains_key("clamp") {
                x = if x.is_nan() { 0.0 } else { x.clamp(0.0, 1.0) };
            }
            raw = match ty {
                F16 => uhd(x),
                F32 => uf(x as f32),
                _ => ud(x),
            };
        }
        if ty == F32 { self.tiny(raw) } else { raw }
    }
    fn threads(&self) -> impl Iterator<Item = usize> {
        let exec = self.s[EXEC];
        (0..LANES).filter(move |lane| exec >> lane & 1 == 1)
    }
    fn set_s(&mut self, place: Place, more: usize, value: u32) {
        if let Place::S(i) = place {
            self.s[i + more] = value;
        }
    }
    fn set_v(&mut self, place: Place, ty: Ty, lane: usize, value: u64, high: bool) {
        let Place::V(i) = place else { return };
        match ty {
            F16 | B16 if high => self.v[i][lane] = self.v[i][lane] & 0xffff | (value as u32) << 16,
            F16 | B16 => self.v[i][lane] = self.v[i][lane] & 0xffff0000 | value as u32 & 0xffff,
            F32 | B32 => self.v[i][lane] = value as u32,
            F64 | B64 => (self.v[i][lane], self.v[i + 1][lane]) = (value as u32, (value >> 32) as u32),
        }
    }

    /// Goes on until the end or the next barrier. `shared`: the group's memory.
    pub fn run(&mut self, program: &Program, memory: &Memory, shared: &mut Vec<u8>) -> Result<Stop, String> {
        loop {
            let step = program.steps.get(self.at).ok_or("ran past the end")?;
            self.steps += 1;
            if self.steps > 40_000_000 {
                return Err("does not come to an end".into());
            }
            self.at += 1;
            if program.hole.load(std::sync::atomic::Ordering::Relaxed) == self.at - 1 {
                continue;
            }
            if self.s[EXEC] != 0 || step.text.starts_with("s_") {
                step.seen.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            if program.tell {
                eprintln!("{:5x} exec {:08x} {}", step.at, self.s[EXEC], step.text);
            }
            if step.parts.len() == 2 {
                // both read before either writes
                let mut done = Vec::new();
                for part in &step.parts {
                    let Act::Lanes(out, into, function) = part.act else {
                        if part.name == "v_cndmask_b32" {
                            done.extend(self.threads().map(|lane| (part.args[0].place, B32, lane, self.value(&part.args[if self.s[VCC] >> lane & 1 == 1 { 2 } else { 1 }], B32, lane, false))));
                            continue;
                        }
                        return Err(format!("{} in a pair", part.name));
                    };
                    done.extend(self.threads().map(|lane| (part.args[0].place, out, lane, self.finish(function(self.sources(part, into, lane)), out, &part.words))));
                }
                done.into_iter().for_each(|(place, ty, lane, value)| self.set_v(place, ty, lane, value, false));
                continue;
            }
            let part = &step.parts[0];
            let result = match part.act {
                Act::Lanes(out, into, function) => self.lanes(part, out, into, function),
                Act::Compare(ty, test, off) => self.compare(part, ty, test, off),
                Act::Pairs(ty, function) => self.pairs(part, ty, function),
                Act::Other => match self.other(part, step, program, memory, shared) {
                    Ok(Some(stop)) => return Ok(stop),
                    Ok(None) => Ok(()),
                    Err(why) => Err(why),
                },
            };
            result.map_err(|why| format!("{why}; at {:x}: {}", step.at, step.text))?;
        }
    }

    fn sources(&self, part: &Part, into: [Ty; 3], lane: usize) -> [u64; 3] {
        // "null" stands where a carry could go
        let first = 1 + (part.name.starts_with("v_mad_u64") || part.name.starts_with("v_mad_i64")) as usize;
        let select = |i: usize| part.words.get("op_sel").is_some_and(|bits| bits.split(',').nth(i) == Some("1"));
        let mut all = [0; 3];
        for (i, x) in all.iter_mut().enumerate() {
            if let Some(operand) = part.args.get(first + i) {
                *x = self.value(operand, into[i], lane, select(i));
            } else if i == 2 && part.name.starts_with("v_fmac") {
                *x = self.value(&part.args[0], into[2], lane, false);
            }
        }
        all
    }
    fn lanes(&mut self, part: &Part, out: Ty, into: [Ty; 3], function: Function) -> Result<(), String> {
        let high = part.args[0].high || matches!(out, F16 | B16) && part.words.get("op_sel").is_some_and(|bits| bits.split(',').nth(part.args.len() - 1) == Some("1"));
        let mut done = [0u64; LANES];
        let turn = part.words.get("quad_perm").map(|list| list.split(',').filter_map(|n| n.parse::<usize>().ok()).collect::<Vec<_>>());
        for lane in self.threads() {
            let mut from = self.sources(part, into, lane);
            if let Some(turn) = &turn {
                // the first number comes from another pixel of the four
                let other = lane & !3 | turn[lane & 3];
                from[0] = if self.s[EXEC] >> other & 1 == 1 || part.words.contains_key("fi") { self.value(&part.args[1], into[0], other, false) } else { 0 };
            }
            done[lane] = self.finish(function(from), out, &part.words);
        }
        for lane in self.threads() {
            self.set_v(part.args[0].place, out, lane, done[lane], high);
        }
        Ok(())
    }
    fn compare(&mut self, part: &Part, ty: Ty, test: fn(u64, u64) -> bool, off: bool) -> Result<(), String> {
        let first = !off as usize;
        let class = part.name.contains("_class_");
        let select = |i: usize| part.words.get("op_sel").is_some_and(|bits| bits.split(',').nth(i) == Some("1"));
        let mut mask = 0;
        for lane in self.threads() {
            let (a, b) = (&part.args[first], &part.args[first + 1]);
            // a question about the kind of number sees very small ones as they are
            let x = if class && ty == F32 { self.value(a, B32, lane, false) } else { self.value(a, ty, lane, select(0)) };
            let y = self.value(b, if class { B32 } else { ty }, lane, select(1));
            mask |= (test(x, y) as u32) << lane;
        }
        if off { self.s[EXEC] = mask } else { self.set_s(part.args[0].place, 0, mask) }
        Ok(())
    }
    fn pairs(&mut self, part: &Part, ty: Ty, function: Function) -> Result<(), String> {
        let bit = |word: &str, i: usize, usual: bool| part.words.get(word).map_or(usual, |bits| bits.split(',').nth(i) == Some("1"));
        for lane in self.threads() {
            let half = |upper: bool| {
                let mut from = [0; 3];
                for (i, operand) in part.args[1..].iter().enumerate() {
                    let high = if upper { bit("op_sel_hi", i, true) } else { bit("op_sel", i, false) };
                    // a constant with a point has nothing in its upper half
                    let x = if high && matches!(operand.place, Place::Float(_)) { 0 } else { self.value(operand, ty, lane, high) };
                    from[i] = x ^ if bit(if upper { "neg_hi" } else { "neg_lo" }, i, false) { 0x8000 } else { 0 };
                }
                self.finish(function(from), ty, &part.words) & 0xffff
            };
            let both = half(false) | half(true) << 16;
            self.set_v(part.args[0].place, B32, lane, both, false);
        }
        Ok(())
    }

    fn other(&mut self, part: &Part, step: &Step, program: &Program, memory: &Memory, shared: &mut Vec<u8>) -> Result<Option<Stop>, String> {
        let name = part.name.as_str();
        if name.starts_with("s_") {
            return self.scalar(part, step, program, memory);
        }
        if name.starts_with("global_") || name.starts_with("scratch_") || name.starts_with("ds_") {
            return self.memory(part, memory, shared).map(|_| None);
        }
        if name.starts_with("image_") {
            return self.image(part, memory).map(|_| None);
        }
        let args = &part.args;
        let raw = |wave: &Wave, i: usize, lane: usize| wave.value(&args[i], B32, lane, false) as u32;
        if name.starts_with("buffer_") && !name.contains("_format_") && !name.ends_with("_inv") {
            return self.buffer(part, memory).map(|_| None);
        }
        match name {
            "buffer_gl0_inv" | "buffer_gl1_inv" => {}
            "buffer_load_format_xyzw" | "buffer_load_format_xyz" | "buffer_load_format_xy" | "buffer_load_format_x" | "buffer_store_format_xyzw" => {
                let four = self.described(&args[2])?;
                let (base, stride, count) = ((four[1] as u64 & 0xffff) << 32 | four[0] as u64, four[1] >> 16 & 0x3fff, four[2]);
                let number = four[3] >> 12 & 63;
                let size = texture::format(number).ok_or("a buffer with an unknown format")?.0.iter().sum::<u32>() as usize / 8;
                for lane in self.threads() {
                    let index = raw(self, 1, lane);
                    let at = base + index as u64 * stride as u64;
                    if name.contains("store") {
                        if index < count {
                            memory.write(at, &texture::pack(number, [0, 1, 2, 3].map(|i| self.word(args[0].place, i, lane))), self.who + lane as u32)?;
                        }
                        continue;
                    }
                    let all = if index < count { texture::unpack(number, &memory.read(at, size, self.who + lane as u32)?) } else { [0; 4] };
                    for i in 0..args[0].count {
                        let value = match four[3] >> (3 * i) & 7 {
                            0 => 0,
                            1 => 1f32.to_bits(),
                            s => all[s as usize & 3],
                        };
                        self.set_v(shift(args[0].place, i), B32, lane, value as u64, false);
                    }
                }
            }
            "exp" => {
                let text = step.text.trim_start_matches("exp ").trim();
                let target = text.split(' ').next().unwrap_or("").to_string();
                let list = text[target.len()..].split(',').map(|word| word.trim().split(' ').next().unwrap_or("")).collect::<Vec<_>>();
                let places = list.iter().map(|word| operand(word).filter(|o| matches!(o.place, Place::V(_)))).collect::<Vec<_>>();
                let mask = places.iter().enumerate().fold(0, |all, (i, place)| all | (place.is_some() as u32) << i);
                let words = (0..LANES).map(|lane| [0, 1, 2, 3].map(|i| places.get(i).copied().flatten().map_or(0, |o| self.word(o.place, 0, lane)))).collect();
                self.exports.push(Export { target, mask, threads: self.s[EXEC], words });
            }
            "lds_param_load" => {
                let text = step.text.split("attr").nth(1).ok_or("no value")?;
                let (number, word) = text.split_once('.').ok_or("no value")?;
                let word = "xyzw".find(&word[..1]).ok_or("no value")?;
                let number = number.parse::<usize>().map_err(|e| e.to_string())?;
                let Place::V(to) = args[0].place else { return Err("no register".into()) };
                for four in (0..LANES).step_by(4).filter(|four| self.s[EXEC] >> four & 15 != 0) {
                    let corners = self.corners.get(four / 4).or(self.corners.first()).and_then(|corners| corners.get(number)).ok_or("a value that the vertex shader doesn't give")?[word];
                    let [a, b, c] = corners.map(f32::from_bits);
                    let words = [corners[0], (b - a).to_bits(), (c - a).to_bits(), 0];
                    for lane in (four..four + 4).filter(|lane| self.s[EXEC] >> lane & 1 == 1) {
                        self.v[to][lane] = words[lane & 3];
                    }
                }
            }
            "v_interp_p10_f32" | "v_interp_p2_f32" => {
                let which = if name.contains("p10") { 1 } else { 2 };
                let mut done = [0; LANES];
                for lane in self.threads() {
                    let x = f(self.value(&args[1], F32, lane & !3 | which, false));
                    // the first of the two steps takes the first corner's value, the second the first step's
                    let more = f(self.value(&args[3], F32, if which == 1 { lane & !3 } else { lane }, false));
                    done[lane] = uf(x.mul_add(f(self.value(&args[2], F32, lane, false)), more));
                }
                for lane in self.threads() {
                    self.set_v(args[0].place, F32, lane, done[lane], false);
                }
            }
            "v_cndmask_b32" | "v_cndmask_b16" => {
                let mask = args.get(3).map_or(self.s[VCC], |mask| self.word(mask.place, 0, 0));
                let ty = if name.ends_with("16") { B16 } else { B32 };
                for lane in self.threads() {
                    let value = self.value(&args[if mask >> lane & 1 == 1 { 2 } else { 1 }], ty, lane, false);
                    self.set_v(args[0].place, ty, lane, value, args[0].high);
                }
            }
            "v_mbcnt_lo_u32_b32" | "v_mbcnt_hi_u32_b32" => {
                for lane in self.threads() {
                    let below = if name.contains("lo") { raw(self, 1, lane) & ((1u64 << lane) - 1) as u32 } else { 0 };
                    let value = below.count_ones() + raw(self, 2, lane);
                    self.set_v(args[0].place, B32, lane, value as u64, false);
                }
            }
            "v_readfirstlane_b32" | "v_readlane_b32" => {
                let lane = if name.contains("first") { self.s[EXEC].trailing_zeros() as usize & 31 } else { self.word(args[2].place, 0, 0) as usize & 31 };
                let value = self.word(args[1].place, 0, lane);
                self.set_s(args[0].place, 0, value);
            }
            "v_writelane_b32" => {
                let (value, lane) = (self.word(args[1].place, 0, 0), self.word(args[2].place, 0, 0) as usize & 31);
                self.set_v(args[0].place, B32, lane, value as u64, false);
            }
            "v_add_co_u32" | "v_sub_co_u32" | "v_subrev_co_u32" | "v_add_co_ci_u32" | "v_sub_co_ci_u32" | "v_subrev_co_ci_u32" => {
                let into = if name.contains("_ci_") { args.get(4).map_or(self.s[VCC], |c| self.word(c.place, 0, 0)) } else { 0 };
                let mut out = 0;
                for lane in self.threads() {
                    let (a, b, c) = (raw(self, 2, lane) as i64, raw(self, 3, lane) as i64, (into >> lane & 1) as i64);
                    let x = if name.contains("add") { a + b + c } else if name.contains("subrev") { b - a - c } else { a - b - c };
                    out |= (!(0..1 << 32).contains(&x) as u32) << lane;
                    self.set_v(args[0].place, B32, lane, x as u64 & 0xffffffff, false);
                }
                self.set_s(args[1].place, 0, out);
            }
            "v_div_scale_f32" | "v_div_scale_f64" => {
                let (ty, bias, far, up, small) = if name.ends_with("32") { (F32, 126, 96, 64, 23) } else { (F64, 1022, 768, 128, 53) };
                let number = |x: u64| if ty == F32 { f(x) as f64 } else { d(x) };
                let tiny = |x: f64| x != 0.0 && x.abs() < if ty == F32 { f32::MIN_POSITIVE as f64 } else { f64::MIN_POSITIVE };
                let mut out = 0;
                for lane in self.threads() {
                    let [this, below, above] = [2, 3, 4].map(|i| number(self.value(&args[i], ty, lane, false)));
                    let power = |x: f64| split(x).1 + bias;
                    let (mut more, mut scale) = (false, 0);
                    if above == 0.0 || below == 0.0 {
                        let nan = if ty == F32 { uf(f32::NAN) } else { ud(f64::NAN) };
                        self.set_v(args[0].place, ty, lane, nan, false);
                        continue;
                    } else if power(above) - power(below) >= far {
                        more = true;
                        scale = if this == below { up } else { 0 };
                    } else if tiny(below) {
                        scale = up;
                    } else if tiny(1.0 / below) && tiny(above / below) {
                        more = true;
                        scale = if this == below { up } else { 0 };
                    } else if tiny(1.0 / below) {
                        scale = -up;
                    } else if tiny(above / below) {
                        more = true;
                        scale = if this == above { up } else { 0 };
                    } else if power(above) <= small {
                        scale = up;
                    }
                    let x = scaled(this, scale);
                    self.set_v(args[0].place, ty, lane, if ty == F32 { uf(x as f32) } else { ud(x) }, false);
                    out |= (more as u32) << lane;
                }
                self.set_s(args[1].place, 0, out);
            }
            "v_div_fmas_f32" | "v_div_fmas_f64" => {
                let ty = if name.ends_with("32") { F32 } else { F64 };
                for lane in self.threads() {
                    let from = [1, 2, 3].map(|i| self.value(&args[i], ty, lane, false));
                    let scaled_back = self.s[VCC] >> lane & 1 == 1;
                    // Back the way v_div_scale came: a large quotient had its divisor moved up, a tiny one its dividend.
                    // AMD's manual says 2^32 here, which doesn't fit its own 2^64 there: to be confirmed on a real card
                    let x = if ty == F32 {
                        let x = f(from[0]).mul_add(f(from[1]), f(from[2]));
                        let power = if f(from[2]).abs() >= 1.0 { 64 } else { -64 };
                        uf(if scaled_back { scaled(x as f64, power) as f32 } else { x })
                    } else {
                        let x = d(from[0]).mul_add(d(from[1]), d(from[2]));
                        let power = if d(from[2]).abs() >= 1.0 { 128 } else { -128 };
                        ud(if scaled_back { scaled(x, power) } else { x })
                    };
                    let x = self.finish(x, ty, &part.words);
                    self.set_v(args[0].place, ty, lane, x, false);
                }
            }
            "v_fma_mix_f32" | "v_fma_mixlo_f16" | "v_fma_mixhi_f16" => {
                let bit = |word: &str, i: usize| part.words.get(word).is_some_and(|bits| bits.split(',').nth(i) == Some("1"));
                let out = if name.ends_with("32") { F32 } else { F16 };
                for lane in self.threads() {
                    let [a, b, c] = [0, 1, 2].map(|i| {
                        if bit("op_sel_hi", i) { h(self.value(&args[1 + i], F16, lane, bit("op_sel", i))) as f64 } else { f(self.value(&args[1 + i], F32, lane, false)) as f64 }
                    });
                    let x = if out == F32 { uf((a as f32).mul_add(b as f32, c as f32)) } else { uh((a as f32).mul_add(b as f32, c as f32)) };
                    let x = self.finish(x, out, &part.words);
                    self.set_v(args[0].place, out, lane, x, name.contains("hi"));
                }
            }
            _ => return Err("an instruction that the checker doesn't know".into()),
        }
        Ok(None)
    }

    /// Memory behind a description of four words.
    fn buffer(&mut self, part: &Part, memory: &Memory) -> Result<(), String> {
        let args = &part.args;
        let four = self.described(&args[2])?;
        let (base, stride, count) = ((four[1] as u64 & 0xffff) << 32 | four[0] as u64, (four[1] >> 16 & 0x3fff) as u64, four[2] as u64);
        let (indexed, moved) = (part.words.contains_key("idxen"), part.words.contains_key("offen"));
        let fixed = part.words.get("offset").map_or(0, |n| n.parse::<u64>().unwrap_or(0));
        let start = args.get(3).map_or(0, |o| self.word(o.place, 0, 0)) as u64;
        let rest = part.name.trim_start_matches("buffer_");
        let (load, atomic) = (rest.starts_with("load_"), rest.starts_with("atomic_"));
        let kind = rest.trim_start_matches("load_").trim_start_matches("store_").trim_start_matches("d16_").trim_start_matches("hi_");
        let (words, bytes) = match kind {
            "u8" | "i8" | "b8" => (1, 1),
            "u16" | "i16" | "b16" => (1, 2),
            one => (one.strip_prefix('b').and_then(|n| n.parse::<usize>().ok()).map_or(1, |n| n / 32), 4),
        };
        let (short, high) = (rest.contains("d16_"), rest.contains("d16_hi_"));
        for lane in self.threads() {
            let index = if indexed { self.word(args[1].place, 0, lane) as u64 } else { 0 };
            let far = fixed + if moved { self.word(args[1].place, indexed as usize, lane) as u64 } else { 0 };
            let size = (words * bytes) as u64;
            let there = match four[3] >> 28 & 3 {
                0 => index < count && (stride == 0 || far + size <= stride),
                1 => index < count,
                2 => count != 0,
                _ => far + size + index * stride <= count,
            };
            let who = self.who + lane as u32;
            let place = |i: u64| {
                let far = far + i;
                base + start + if four[1] >> 30 != 0 {
                    // the values of several threads stand side by side, some bytes of each
                    let (piece, beside) = ([4, 4, 8, 16][(four[1] >> 30) as usize], 8 << (four[3] >> 21 & 3));
                    ((index / beside) * stride + far / piece * piece) * beside + index % beside * piece + far % piece
                } else {
                    index * stride + far
                }
            };
            if atomic {
                let _alone = ATOMIC.lock();
                let old = if there { u32::from_le_bytes(memory.read(place(0), 4, NOBODY)?[..4].try_into().unwrap()) } else { 0 };
                let what = rest.trim_start_matches("atomic_");
                let value = changed(what, old, self.word(args[0].place, 0, lane), if what.starts_with("cmpswap") { self.word(args[0].place, 1, lane) } else { 0 })?;
                if there {
                    memory.write(place(0), &value.to_le_bytes(), NOBODY)?;
                }
                if part.words.contains_key("glc") {
                    self.set_v(args[0].place, B32, lane, old as u64, false);
                }
                continue;
            }
            for i in 0..words {
                let at = place((i * 4) as u64);
                if load {
                    let word = if there { u32::from_le_bytes(memory.read(at, bytes, who)?[..4].try_into().unwrap()) } else { 0 };
                    let word = match kind { "i8" => word as i8 as i32 as u32, "i16" => word as i16 as i32 as u32, _ => word };
                    self.set_v(shift(args[0].place, i), if short { B16 } else { B32 }, lane, word as u64, high);
                } else if there {
                    let word = self.word(args[0].place, i, lane) >> if high { 16 } else { 0 };
                    memory.write(at, &word.to_le_bytes()[..bytes], who)?;
                }
            }
        }
        Ok(())
    }

    fn described(&self, operand: &Operand) -> Result<[u32; 4], String> {
        match operand.place {
            Place::S(i) => Ok([self.s[i], self.s[i + 1], self.s[i + 2], self.s[i + 3]]),
            _ => Err("a description that isn't in registers".into()),
        }
    }

    fn scalar(&mut self, part: &Part, step: &Step, program: &Program, memory: &Memory) -> Result<Option<Stop>, String> {
        let name = part.name.as_str();
        let args = &part.args;
        let x = |wave: &Wave, i: usize| args.get(i).map_or(0, |o| wave.word(o.place, 0, 0));
        let wide = |wave: &Wave, i: usize| args.get(i).map_or(0, |o| wave.value(o, B64, 0, false));
        // short constants inside the instruction have a sign
        let short = |wave: &Wave, i: usize| match args[i].place {
            Place::Literal(n) => n as u16 as i16 as i32,
            _ => x(wave, i) as i32,
        };
        let jump = |wave: &mut Wave, yes: bool| -> Result<(), String> {
            if yes {
                let far = match args[0].place {
                    Place::Whole(n) => n as u16 as i16,
                    Place::Literal(n) => n as u16 as i16,
                    _ => return Err("no place to go to".into()),
                };
                let to = step.at + step.size;
                wave.at = *program.index.get(&((to as i64 + far as i64 * 4) as usize)).ok_or("goes to the middle of an instruction")?;
            }
            Ok(())
        };
        if name.starts_with("s_waitcnt") {
            return Ok(None);
        }
        if name == "s_getpc_b64" {
            let here = program.base + (step.at + step.size) as u64;
            self.set_s(args[0].place, 0, here as u32);
            self.set_s(args[0].place, 1, (here >> 32) as u32);
            return Ok(None);
        }
        if let Some(size) = name.strip_prefix("s_load_b") {
            let count = size.parse::<usize>().map_err(|e| e.to_string())? / 32;
            let more = match args[2].place {
                Place::Nothing => 0,
                _ => x(self, 2) as i32 as i64,
            } + part.words.get("offset").map_or(0, |n| i64::from_str_radix(n.trim_start_matches("0x"), 16).unwrap_or(0));
            let at = (wide(self, 1) as i64 + more) as u64;
            if at & 3 != 0 {
                // the card would leave the last two bits out; the shader had promised that they are 0
                return Err("an address that isn't a multiple of 4".into());
            }
            let data = memory.read(at, count * 4, NOBODY)?;
            for i in 0..count {
                self.set_s(args[0].place, i, u32::from_le_bytes(data[i * 4..i * 4 + 4].try_into().unwrap()));
            }
            return Ok(None);
        }
        if let Some(size) = name.strip_prefix("s_buffer_load_b") {
            let count = size.parse::<usize>().map_err(|e| e.to_string())? / 32;
            let four = self.described(&args[1])?;
            let (base, stride) = ((four[1] as u64 & 0xffff) << 32 | four[0] as u64, (four[1] >> 16 & 0x3fff) as u64);
            let far = x(self, 2) as u64 + part.words.get("offset").map_or(0, |n| u64::from_str_radix(n.trim_start_matches("0x"), 16).unwrap_or(0));
            let end = if stride == 0 { four[2] as u64 } else { stride * four[2] as u64 };
            for i in 0..count {
                let at = (far & !3) + i as u64 * 4;
                // outside of the buffer there are zeros
                let word = if at + 4 <= end { u32::from_le_bytes(memory.read(base + at, 4, NOBODY)?[..4].try_into().unwrap()) } else { 0 };
                self.set_s(args[0].place, i, word);
            }
            return Ok(None);
        }
        if let Some(rest) = name.strip_prefix("s_cmp") {
            let (rest, k) = rest.strip_prefix('k').map_or((rest, false), |rest| (rest, true));
            let (how, ty) = rest[1..].split_once('_').ok_or("no comparison")?;
            let (a, b) = match ty {
                "u64" => (wide(self, 0) as i128, wide(self, 1) as i128),
                "i32" => (x(self, 0) as i32 as i128, if k { short(self, 1) as i128 } else { x(self, 1) as i32 as i128 }),
                _ => (x(self, 0) as i128, if k { x(self, 1) as u16 as i128 } else { x(self, 1) as i128 }),
            };
            self.scc = match how {
                "eq" => a == b,
                "lg" => a != b,
                "gt" => a > b,
                "ge" => a >= b,
                "lt" => a < b,
                _ => a <= b,
            };
            return Ok(None);
        }
        let (a, b) = (x(self, 1), x(self, 2));
        let logic = |name: &str, a: u32, b: u32| {
            Some(match name {
                "and" => a & b,
                "or" => a | b,
                "xor" => a ^ b,
                "nand" => !(a & b),
                "nor" => !(a | b),
                "xnor" => !(a ^ b),
                "and_not1" => a & !b,
                "or_not1" => a | !b,
                _ => return None,
            })
        };
        if let Some(value) = name.strip_prefix("s_").and_then(|rest| rest.strip_suffix("_saveexec_b32")).and_then(|how| logic(how, a, self.s[EXEC])) {
            let before = self.s[EXEC];
            self.s[EXEC] = value;
            self.set_s(args[0].place, 0, before);
            self.scc = value != 0;
            return Ok(None);
        }
        if let Some(value) = name.strip_prefix("s_").and_then(|rest| rest.strip_suffix("_b32")).and_then(|how| logic(how, a, b)) {
            self.set_s(args[0].place, 0, value);
            self.scc = value != 0;
            return Ok(None);
        }
        let set = |wave: &mut Wave, value: u32, scc: Option<bool>| {
            wave.set_s(args[0].place, 0, value);
            wave.scc = scc.unwrap_or(wave.scc);
        };
        let (sa, sb) = (a as i32, b as i32);
        match name {
            "s_nop" | "s_setprio" | "s_clause" | "s_delay_alu" | "s_set_inst_prefetch_distance" | "s_code_end" => {}
            "s_sendmsg" => {
                if part.words["text"].contains("GS_ALLOC_REQ") {
                    self.messages.push(self.s[M0]);
                }
            }
            "s_endpgm" => return Ok(Some(Stop::End)),
            "s_barrier" => return Ok(Some(Stop::Barrier)),
            "s_denorm_mode" => self.flush = x(self, 0) & 3 == 0,
            "s_branch" => jump(self, true)?,
            "s_cbranch_scc0" => jump(self, !self.scc)?,
            "s_cbranch_scc1" => jump(self, self.scc)?,
            "s_cbranch_vccz" => jump(self, self.s[VCC] == 0)?,
            "s_cbranch_vccnz" => jump(self, self.s[VCC] != 0)?,
            "s_cbranch_execz" => jump(self, self.s[EXEC] == 0)?,
            "s_cbranch_execnz" => jump(self, self.s[EXEC] != 0)?,
            "s_mov_b32" => set(self, a, None),
            "s_movk_i32" => set(self, short(self, 1) as u32, None),
            "s_mov_b64" => {
                let value = wide(self, 1);
                self.set_s(args[0].place, 0, value as u32);
                self.set_s(args[0].place, 1, (value >> 32) as u32);
            }
            "s_not_b32" => set(self, !a, Some(!a != 0)),
            "s_wqm_b32" => {
                let all = (0..8).fold(0, |all, i| all | if a >> (4 * i) & 15 != 0 { 15 << (4 * i) } else { 0 });
                set(self, all, Some(all != 0));
            }
            "s_brev_b32" => set(self, a.reverse_bits(), None),
            "s_bcnt1_i32_b32" => set(self, a.count_ones(), Some(a != 0)),
            "s_ctz_i32_b32" => set(self, if a == 0 { u32::MAX } else { a.trailing_zeros() }, None),
            "s_clz_i32_u32" => set(self, if a == 0 { u32::MAX } else { a.leading_zeros() }, None),
            "s_sext_i32_i16" => set(self, a as i16 as i32 as u32, None),
            "s_sext_i32_i8" => set(self, a as i8 as i32 as u32, None),
            "s_abs_i32" => set(self, sa.unsigned_abs(), Some(a != 0)),
            "s_cselect_b32" => set(self, if self.scc { a } else { b }, None),
            "s_cselect_b64" => {
                let value = if self.scc { wide(self, 1) } else { wide(self, 2) };
                self.set_s(args[0].place, 0, value as u32);
                self.set_s(args[0].place, 1, (value >> 32) as u32);
            }
            "s_cmov_b32" => {
                if self.scc {
                    set(self, a, None);
                }
            }
            "s_add_u32" => set(self, a.wrapping_add(b), Some(a.checked_add(b).is_none())),
            "s_sub_u32" => set(self, a.wrapping_sub(b), Some(a < b)),
            "s_addc_u32" => {
                let all = a as u64 + b as u64 + self.scc as u64;
                set(self, all as u32, Some(all >> 32 != 0));
            }
            "s_subb_u32" => {
                let all = a as i64 - b as i64 - self.scc as i64;
                set(self, all as u32, Some(all < 0));
            }
            "s_add_i32" => set(self, a.wrapping_add(b), Some(sa.checked_add(sb).is_none())),
            "s_sub_i32" => set(self, a.wrapping_sub(b), Some(sa.checked_sub(sb).is_none())),
            "s_addk_i32" => {
                let (old, k) = (x(self, 0) as i32, short(self, 1));
                set(self, old.wrapping_add(k) as u32, Some(old.checked_add(k).is_none()));
            }
            "s_mulk_i32" => {
                let value = (x(self, 0) as i32).wrapping_mul(short(self, 1));
                set(self, value as u32, None);
            }
            "s_mul_i32" => set(self, a.wrapping_mul(b), None),
            "s_mul_hi_u32" => set(self, (a as u64 * b as u64 >> 32) as u32, None),
            "s_mul_hi_i32" => set(self, (sa as i64 * sb as i64 >> 32) as u32, None),
            "s_min_i32" => set(self, sa.min(sb) as u32, Some(sa < sb)),
            "s_max_i32" => set(self, sa.max(sb) as u32, Some(sa > sb)),
            "s_min_u32" => set(self, a.min(b), Some(a < b)),
            "s_max_u32" => set(self, a.max(b), Some(a > b)),
            "s_lshl_b32" => set(self, a << (b & 31), Some(a << (b & 31) != 0)),
            "s_lshr_b32" => set(self, a >> (b & 31), Some(a >> (b & 31) != 0)),
            "s_ashr_i32" => set(self, (sa >> (b & 31)) as u32, Some(sa >> (b & 31) != 0)),
            "s_lshl1_add_u32" | "s_lshl2_add_u32" | "s_lshl3_add_u32" | "s_lshl4_add_u32" => {
                let all = ((a as u64) << name[6..7].parse::<u32>().unwrap()) + b as u64;
                set(self, all as u32, Some(all >> 32 != 0));
            }
            "s_lshl_b64" | "s_lshr_b64" | "s_ashr_i64" => {
                let (value, n) = (wide(self, 1), b & 63);
                let value = match name {
                    "s_lshl_b64" => value << n,
                    "s_lshr_b64" => value >> n,
                    _ => (value as i64 >> n) as u64,
                };
                self.set_s(args[0].place, 0, value as u32);
                self.set_s(args[0].place, 1, (value >> 32) as u32);
                self.scc = value != 0;
            }
            "s_bfe_u32" | "s_bfe_i32" => {
                let (at, n) = (b & 31, b >> 16 & 127);
                let value = if n == 0 { 0 } else if n >= 32 { a >> at } else { a >> at & ((1 << n) - 1) };
                let value = if name.ends_with("i32") && n > 0 && n < 32 { ((value << (32 - n)) as i32 >> (32 - n)) as u32 } else { value };
                set(self, value, Some(value != 0));
            }
            "s_bfm_b32" => set(self, (((1u64 << (a & 31)) - 1) as u32) << (b & 31), None),
            "s_bfm_b64" => {
                let value = ((1u64 << (a & 63)) - 1) << (b & 63);
                self.set_s(args[0].place, 0, value as u32);
                self.set_s(args[0].place, 1, (value >> 32) as u32);
            }
            "s_bitcmp0_b32" => self.scc = x(self, 0) >> (a & 31) & 1 == 0,
            "s_bitcmp1_b32" => self.scc = x(self, 0) >> (a & 31) & 1 == 1,
            "s_bitset0_b32" => set(self, x(self, 0) & !(1 << (a & 31)), None),
            "s_bitset1_b32" => set(self, x(self, 0) | 1 << (a & 31), None),
            "s_pack_ll_b32_b16" => set(self, a & 0xffff | b << 16, None),
            "s_pack_lh_b32_b16" => set(self, a & 0xffff | b & 0xffff0000, None),
            "s_pack_hh_b32_b16" => set(self, a >> 16 | b & 0xffff0000, None),
            _ => return Err("an instruction that the checker doesn't know".into()),
        }
        Ok(None)
    }

    fn memory(&mut self, part: &Part, memory: &Memory, shared: &mut Vec<u8>) -> Result<(), String> {
        let name = part.name.as_str();
        let (space, rest) = name.split_once('_').unwrap();
        let args = &part.args;
        let offset = |word: &str| part.words.get(word).map_or(0, |n| n.parse::<i64>().unwrap_or(0));
        let two = rest.contains("2addr_");
        let rest = rest.replace("2addr_", "");
        let load = rest.starts_with("load");
        let atomic = !load && !rest.starts_with("store_");
        let kind = rest.trim_start_matches("load_").trim_start_matches("store_");
        let (count, bytes) = match kind.trim_start_matches("d16_").trim_start_matches("hi_") {
            "u8" | "i8" | "b8" => (1, 1),
            "u16" | "i16" | "b16" => (1, 2),
            one => (one.strip_prefix('b').and_then(|n| n.parse::<usize>().ok()).map_or(1, |n| n / 32), 4),
        };
        // where the address and the data stand among the operands
        let back = if space == "ds" { rest.contains("_rtn_") } else { atomic && part.words.contains_key("glc") };
        let (address, data) = if load { (1, 0) } else if back { (1, 2) } else { (0, 1) };
        for lane in self.threads() {
            let mut at = match space {
                "ds" => self.word(args[address].place, 0, lane) as i64 + offset("offset"),
                "scratch" => {
                    let base = args.get(if load { 2 } else { 2 }).map_or(0, |o| self.word(o.place, 0, lane));
                    self.word(args[address].place, 0, lane) as i64 + base as i64 + offset("offset")
                }
                _ => {
                    let from = args.get(if load { 2 } else { data + 1 }).filter(|o| o.place != Place::Nothing);
                    offset("offset")
                        + match from {
                            Some(base) => self.value(base, B64, lane, false) as i64 + self.word(args[address].place, 0, lane) as i64,
                            None => self.value(&args[address], B64, lane, false) as i64,
                        }
                }
            };
            let who = if atomic { NOBODY } else { self.who + lane as u32 };
            let get = |wave: &mut Wave, at: i64, size: usize, shared: &mut Vec<u8>| -> Result<[u8; 64], String> {
                let place = match space {
                    "ds" => &*shared,
                    "scratch" => {
                        if wave.scratch[lane].len() < 1 << 16 {
                            wave.scratch[lane].resize(1 << 16, 0);
                        }
                        &wave.scratch[lane]
                    }
                    _ => return memory.read(at as u64, size, who),
                };
                let mut data = [0; 64];
                // outside of the group's memory the card gives 0
                match place.get(at as usize..at as usize + size) {
                    Some(from) => data[..size].copy_from_slice(from),
                    None if space == "ds" => {}
                    None => return Err("reaches out of its private memory".into()),
                }
                Ok(data)
            };
            let put = |wave: &mut Wave, at: i64, bytes: &[u8], shared: &mut Vec<u8>| -> Result<(), String> {
                let place = match space {
                    "ds" => shared,
                    "scratch" => {
                        if wave.scratch[lane].len() < 1 << 16 {
                            wave.scratch[lane].resize(1 << 16, 0);
                        }
                        &mut wave.scratch[lane]
                    }
                    _ => return memory.write(at as u64, bytes, who),
                };
                match place.get_mut(at as usize..at as usize + bytes.len()) {
                    Some(to) => to.copy_from_slice(bytes),
                    None if space == "ds" => {}
                    None => return Err("reaches out of its private memory".into()),
                }
                Ok(())
            };
            if atomic {
                let _alone = ATOMIC.lock();
                let old = u32::from_le_bytes(get(self, at, 4, shared)?[..4].try_into().unwrap());
                let new = self.word(args[data].place, 0, lane);
                let what = rest.trim_start_matches("atomic_").replace("_rtn", "");
                let value = changed(&what, old, new, if what.starts_with("cmpswap") { self.word(args[data].place, 1, lane) } else if what.starts_with("cmpstore") { self.word(args[data + 1].place, 0, lane) } else { 0 })?;
                put(self, at, &value.to_le_bytes(), shared)?;
                if back {
                    self.set_v(args[0].place, B32, lane, old as u64, false);
                }
                continue;
            }
            for half in 0..1 + two as usize {
                if two {
                    at = self.word(args[address].place, 0, lane) as i64 + offset(if half == 0 { "offset0" } else { "offset1" }) * 4 * count as i64;
                }
                let high = kind.starts_with("d16_hi");
                if load {
                    let got = get(self, at, count * bytes, shared)?;
                    let Place::V(to) = args[0].place else { return Err("no register".into()) };
                    for i in 0..count {
                        let word = u32::from_le_bytes(got[i * 4..i * 4 + 4].try_into().unwrap());
                        let value = match (kind.trim_start_matches("d16_").trim_start_matches("hi_"), bytes) {
                            ("i8", _) => word as i8 as i32 as u32,
                            ("i16", _) => word as i16 as i32 as u32,
                            (_, 1) => word & 0xff,
                            (_, 2) => word & 0xffff,
                            _ => word,
                        };
                        let to = to + half * count + i;
                        if kind.starts_with("d16_") { self.set_v(Place::V(to), B16, lane, value as u64, high) } else { self.v[to][lane] = value }
                    }
                } else {
                    let from = args[data + half].place;
                    let mut all = Vec::new();
                    for i in 0..count {
                        let word = self.word(from, i, lane) >> if high { 16 } else { 0 };
                        all.extend_from_slice(&word.to_le_bytes()[..bytes]);
                    }
                    put(self, at, &all, shared)?;
                }
            }
        }
        Ok(())
    }

    fn image(&mut self, part: &Part, memory: &Memory) -> Result<(), String> {
        let name = part.name.as_str();
        let args = &part.args;
        // the address may lie in several pieces; the descriptions begin at the first constant registers
        let first = args.iter().position(|o| matches!(o.place, Place::S(_)) && o.count == 8).ok_or("no picture")?;
        let address = args[1..first].iter().flat_map(|o| (0..o.count).map(move |i| (o.place, i))).collect::<Vec<_>>();
        let Place::S(at) = args[first].place else { unreachable!() };
        let words: [u32; 8] = self.s[at..at + 8].try_into().unwrap();
        // no picture at all: it reads as zeros, and nothing can be written
        static NOTHING: [u32; 64] = [0; 64];
        let none = words == [0; 8];
        if none && !name.starts_with("image_load") && !name.starts_with("image_sample") && !name.starts_with("image_gather") && name != "image_get_resinfo" {
            return Ok(());
        }
        let nothing = Texture { base: NOTHING.as_ptr() as u64, size: [1; 3], levels: 1, format: 42, shape: texture::Shape::D2, swizzle: [0; 4], row: 0, first: 0, most: 1, under: 0 };
        let mut picture = if none { nothing } else { Texture::read(&words).ok_or("the words for the picture make no sense")? };
        match memory.2 {
            _ if none => {}
            Some(far) => picture.base = far.row(picture.base, picture.total()).ok_or_else(|| format!("a picture at {:x}, where no memory is", picture.base))? as u64,
            None => memory.check(picture.base, picture.total())?,
        }
        let sampler = args.get(first + 1).map(|o| self.described(o)).transpose()?.map(|four| texture::Sampler::read(&four));
        let mask = u32::from_str_radix(part.words.get("dmask").map_or("f", |m| m.trim_start_matches("0x")), 16).unwrap_or(15);
        let dim = part.words.get("dim").map_or("", |d| d.trim_start_matches("SQ_RSRC_IMG_"));
        let short = part.words.contains_key("d16");
        let axes = match dim {
            "1D" | "1D_ARRAY" => 1,
            "3D" => 3,
            _ => 2,
        };
        let layered = matches!(dim, "1D_ARRAY" | "2D_ARRAY" | "CUBE" | "2D_MSAA_ARRAY");
        // two short parts of the address can share a register
        let packed = part.words.contains_key("a16");
        if packed && !["image_load", "image_store", "image_get_resinfo"].iter().any(|one| name.starts_with(one)) {
            return Err("short places in a picture".into());
        }
        let word = |wave: &Wave, i: usize, lane: usize| if packed {
            address.get(i / 2).map_or(0, |&(place, more)| wave.word(place, more, lane) >> (16 * (i % 2)) & 0xffff)
        } else {
            address.get(i).map_or(0, |&(place, more)| wave.word(place, more, lane))
        };
        let float = |wave: &Wave, i: usize, lane: usize| f32::from_bits(word(wave, i, lane));
        let write = |wave: &mut Wave, lane: usize, all: [u32; 4]| {
            let mut to = 0;
            let mut half_words = Vec::new();
            for (i, value) in all.into_iter().enumerate() {
                if mask >> i & 1 == 1 || name.contains("gather4") {
                    if short {
                        half_words.push(if picture.whole() { value & 0xffff } else { half::from(f32::from_bits(value)) as u32 });
                    } else {
                        wave.set_v(shift(args[0].place, to), B32, lane, value as u64, false);
                        to += 1;
                    }
                }
            }
            for (i, two) in half_words.chunks(2).enumerate() {
                let to = shift(args[0].place, i);
                wave.set_v(to, B16, lane, two[0] as u64, false);
                if let Some(&high) = two.get(1) {
                    wave.set_v(to, B16, lane, high as u64, true);
                }
            }
        };
        if name == "image_get_resinfo" {
            for lane in self.threads() {
                let level = word(self, 0, lane) & 0xffff;
                let size = picture.extent(level);
                write(self, lane, [size[0], size[1], size[2], picture.levels]);
            }
            return Ok(());
        }
        if name.starts_with("image_load") || name.starts_with("image_store") {
            let many = dim.contains("MSAA");
            let count = axes + layered as usize;
            for lane in self.threads() {
                let at = [0, 1, 2].map(|i| if i < count { word(self, i, lane) as i32 as i64 } else { 0 });
                let at = if axes == 1 { [at[0], 0, at[1]] } else { at };
                let level = if name.contains("mip") || many { word(self, count, lane) } else { 0 };
                // SAFETY: the whole picture was checked above.
                if name.starts_with("image_load") {
                    write(self, lane, unsafe { picture.load(at[0], at[1], at[2], level) });
                } else {
                    let mut value = [0; 4];
                    let mut from = 0;
                    for (i, one) in value.iter_mut().enumerate() {
                        if mask >> i & 1 == 1 {
                            *one = if short {
                                let both = self.word(args[0].place, from / 2, lane) >> (16 * (from & 1)) & 0xffff;
                                if picture.whole() { both } else { half::to(both as u16).to_bits() }
                            } else {
                                self.word(args[0].place, from, lane)
                            };
                            from += 1;
                        }
                    }
                    unsafe { picture.store(at[0], at[1], at[2], level, value) };
                }
            }
            return Ok(());
        }
        // sample and gather: offset, bias, reference, slopes, place, level or least level
        let sampler = sampler.ok_or("no sampler")?;
        let words = name.split('_').skip(2).collect::<Vec<_>>();
        let has = |word: &str| words.contains(&word);
        let mut asks: Vec<Option<texture::Ask>> = (0..LANES).map(|_| None).collect();
        let mut places = [[0f32; 3]; LANES];
        for lane in 0..LANES {
            let mut i = 0;
            let mut next = || {
                i += 1;
                i - 1
            };
            let offset = if has("o") {
                let packed = word(self, next(), lane);
                [0, 8, 16].map(|at| ((packed >> at) as i32) << 26 >> 26)
            } else {
                [0; 3]
            };
            let more = if has("b") { float(self, next(), lane) } else { 0.0 };
            let compare = has("c").then(|| float(self, next(), lane));
            let slopes = has("d").then(|| {
                let mut slope = || [0, 1, 2].map(|axis| if axis < axes { float(self, next(), lane) } else { 0.0 });
                (slope(), slope())
            });
            let mut at = [0, 1, 2].map(|axis| if axis < axes { float(self, next(), lane) } else { 0.0 });
            let layer = if layered { float(self, next(), lane) } else { 0.0 };
            if dim == "CUBE" {
                at = [at[0] - 1.0, at[1] - 1.0, 0.0];
            }
            let layer = if dim == "CUBE" { (layer / 8.0).floor() * 6.0 + layer.rem_euclid(8.0) } else { layer };
            places[lane] = at;
            let level = if has("lz") {
                texture::Level::Given(0.0)
            } else if has("l") {
                texture::Level::Given(float(self, next(), lane))
            } else {
                let least = if has("cl") { float(self, next(), lane) } else { 0.0 };
                let (across, down) = slopes.unwrap_or_default();
                texture::Level::Slopes(across, down, more, least)
            };
            asks[lane] = Some(texture::Ask { at, layer, level, offset, compare });
        }
        let own = !has("lz") && !has("l") && !has("d") && !name.contains("gather4");
        // the card looks at the places of all four pixels, also of those that are switched off
        let mut done = Vec::new();
        for lane in self.threads() {
            let ask = asks[lane].as_mut().unwrap();
            if let (true, texture::Level::Slopes(across, down, ..)) = (own, &mut ask.level) {
                let four = lane & !3;
                let way = |to: usize| [0, 1, 2].map(|i| places[four + to][i] - places[four][i]);
                (*across, *down) = (way(1), way(2));
            }
            // SAFETY: the whole picture was checked above.
            let all = unsafe {
                if name.contains("gather4") { picture.gather(&sampler, ask, mask.trailing_zeros() as usize & 3) } else { picture.sample(&sampler, ask) }
            };
            done.push((lane, all.map(f32::to_bits)));
        }
        done.into_iter().for_each(|(lane, all)| write(self, lane, all));
        Ok(())
    }
}
/// What an atomic instruction makes of the old value.
fn changed(what: &str, old: u32, new: u32, wanted: u32) -> Result<u32, String> {
    Ok(match what {
        "add_u32" => old.wrapping_add(new),
        "sub_u32" => old.wrapping_sub(new),
        "min_i32" => (old as i32).min(new as i32) as u32,
        "max_i32" => (old as i32).max(new as i32) as u32,
        "min_u32" => old.min(new),
        "max_u32" => old.max(new),
        "and_b32" => old & new,
        "or_b32" => old | new,
        "xor_b32" => old ^ new,
        "swap_b32" | "storexchg_b32" => new,
        "add_f32" => (f32::from_bits(old) + f32::from_bits(new)).to_bits(),
        "min_f32" => (least(f32::from_bits(old) as f64, f32::from_bits(new) as f64) as f32).to_bits(),
        "max_f32" => (most(f32::from_bits(old) as f64, f32::from_bits(new) as f64) as f32).to_bits(),
        "cmpswap_b32" | "cmpstore_b32" => if old == wanted { new } else { old },
        _ => return Err("an atomic instruction that the checker doesn't know".into()),
    })
}
fn shift(place: Place, more: usize) -> Place {
    match place {
        Place::V(i) => Place::V(i + more),
        place => place,
    }
}
