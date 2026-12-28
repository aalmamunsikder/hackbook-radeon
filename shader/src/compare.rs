//! Gives a shader made-up inputs, runs it on both sides, and compares every number that comes out.
//!
//! How close is close enough? The PC runs the shader several times: exactly, with the freedom that Apple's compiler gives, and with
//! its functions a hair off, as they are on every graphics card. How far those answers lie apart is what the shader itself makes of
//! tiny differences. The card's answer must lie within a few times that.
use crate::air::{Field, Item, Kind};
use crate::card::{self, Memory, Stop, Wave, LANES};
use crate::entry::{self, Attribute, Form};
use crate::functions::vector;
use crate::texture::{Shape, Texture};
use crate::translate::{self, Code, Settings};
use crate::{half, pc};
use std::ffi::c_void;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sort {
    Float,
    Half,
    /// Room for a whole float, but only as exact as a half.
    Soft,
    /// Four bytes of a buffer without a type: a whole number or a float.
    Raw,
    /// A small part of 0 to 1 in so many bits.
    Part(u32),
    /// Whole numbers and everything else, in bytes.
    Whole(u32),
}

/// A piece of memory with nothing around it, so that a step outside is noticed.
struct Block {
    start: u64,
    size: usize,
    first: Vec<u8>,
    /// What stands where, repeated after so many bytes. Empty: whole numbers.
    form: Vec<(usize, Sort)>,
    stride: usize,
    name: String,
}
extern "C" {
    fn mmap(at: *mut c_void, size: usize, may: i32, kind: i32, file: i32, offset: i64) -> *mut c_void;
    fn mprotect(at: *mut c_void, size: usize, may: i32) -> i32;
    fn munmap(at: *mut c_void, size: usize) -> i32;
}
const GAP: usize = 1 << 25;

/// Made-up numbers; the second is how large whole ones get.
struct Chance(u64, u64);
impl Chance {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut x = self.0;
        x = (x ^ x >> 30).wrapping_mul(0xbf58476d1ce4e5b9);
        x = (x ^ x >> 27).wrapping_mul(0x94d049bb133111eb);
        x ^ x >> 31
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn part(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u32 << 24) as f32
    }
    fn float(&mut self) -> f32 {
        match self.below(12) {
            0 => 0.0,
            1 | 2 => 1.0,
            3..=8 => self.part(),
            _ => self.part() * 4.0 - 2.0,
        }
    }
    fn whole(&mut self) -> u32 {
        if self.below(3) == 0 { self.below(self.1) as u32 } else { self.below(5) as u32 }
    }
}

pub struct World {
    blocks: Vec<Block>,
    pub table: u64,
    chance: Chance,
    calm: bool,
    even: bool,
    /// Where the next piece of a group's memory begins.
    shared: usize,
}

impl Drop for World {
    fn drop(&mut self) {
        for block in &self.blocks {
            // SAFETY: exactly what mmap gave.
            unsafe { munmap((block.start as usize - GAP) as *mut c_void, block.size.next_multiple_of(4096) + 2 * GAP) };
        }
    }
}

/// Metal's name of a type: what it is made of, and how many (with gaps after each column).
fn known(name: &str) -> Option<(&'static str, usize, usize)> {
    let name = name.rsplit("::").next().unwrap();
    let (name, tight) = name.strip_prefix("packed_").map_or((name, false), |name| (name, true));
    if name == "_atomic" {
        return Some(("int", 1, 1));
    }
    for one in ["float", "half", "uint", "int", "ushort", "short", "uchar", "char", "bool", "ulong", "long"] {
        let Some(rest) = name.strip_prefix(one) else { continue };
        if rest.is_empty() {
            return Some((one, 1, 1));
        }
        let numbers = rest.split('x').map(|n| n.parse::<usize>().ok()).collect::<Option<Vec<_>>>()?;
        let _ = tight;
        return Some(match numbers.as_slice() {
            [n] => (one, *n, 1),
            [columns, n] => (one, *n, *columns),
            _ => return None,
        });
    }
    None
}
fn bytes_of(one: &str) -> usize {
    match one {
        "float" | "int" | "uint" => 4,
        "half" | "short" | "ushort" => 2,
        "ulong" | "long" => 8,
        _ => 1,
    }
}

impl World {
    pub fn new(seed: u64) -> World {
        let mut world = World { blocks: Vec::new(), table: 0, calm: seed % 3 != 0, even: seed % 4 == 2 || seed > 4, chance: Chance(seed, [5, 5, 12, 40][seed as usize % 4]), shared: 0 };
        world.table = world.block(entry::TABLE, "table");
        world
    }
    fn block(&mut self, size: usize, name: &str) -> u64 {
        let room = size.next_multiple_of(4096);
        // SAFETY: fresh memory, taken nowhere else; given back with the world.
        let start = unsafe {
            let all = mmap(std::ptr::null_mut(), room + 2 * GAP, 0, 0x4022, -1, 0);
            assert!(all as isize != -1, "no memory");
            let start = all.add(GAP);
            assert_eq!(mprotect(start, room, 3), 0);
            start as u64
        };
        self.blocks.push(Block { start, size, first: Vec::new(), form: Vec::new(), stride: 4, name: name.to_string() });
        start
    }
    fn bytes(&self, i: usize) -> &mut [u8] {
        // SAFETY: the block's own memory; nobody holds on to this for longer than one line.
        unsafe { std::slice::from_raw_parts_mut(self.blocks[i].start as *mut u8, self.blocks[i].size) }
    }
    fn write(&self, at: u64, data: &[u8]) {
        // SAFETY: only used with places inside of blocks.
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), at as *mut u8, data.len()) }
    }
    fn slot(&self, number: u64, value: u64) {
        self.write(self.table + number * 8, &value.to_le_bytes());
    }
    pub fn fact(&self, more: u64, words: &[u32]) {
        words.iter().enumerate().for_each(|(i, word)| self.write(self.table + entry::FACTS + more + i as u64 * 4, &word.to_le_bytes()));
    }
    fn number(&mut self, at: u64, one: &str) {
        // in two of three runs most choices are 0, as in real life: a random mix of everything rarely has an answer
        if self.calm && matches!(one, "uchar" | "bool") && self.chance.below(4) > 0 {
            return self.write(at, &[0]);
        }
        let data = match one {
            "float" => self.chance.float().to_le_bytes().to_vec(),
            "half" => half::from(self.chance.float()).to_le_bytes().to_vec(),
            // often a choice between many ways
            "uchar" if self.chance.below(2) == 0 => vec![self.chance.below(60) as u8],
            // often a distance in bytes, which has to be even enough for whatever lies there
            "int" if self.even => (self.chance.whole() * 16).to_le_bytes().to_vec(),
            "bool" => vec![self.chance.below(2) as u8],
            one => (self.chance.whole() as u64).to_le_bytes()[..bytes_of(one)].to_vec(),
        };
        self.write(at, &data);
    }
    /// Fills one value of a type, and says what stands where.
    fn fill(&mut self, at: u64, metal: &str, size: usize, fields: &[Field], form: &mut Vec<(usize, Sort)>, base: u64) {
        if !fields.is_empty() {
            for field in fields {
                for i in 0..field.count.max(1) {
                    let place = at + (field.at + i * field.size) as u64;
                    match &field.item {
                        Some(item) if matches!(item.kind.as_str(), "texture" | "sampler" | "buffer" | "indirect_buffer") => {
                            let value = self.thing(item);
                            self.write(place, &value.to_le_bytes());
                        }
                        Some(item) => self.fill(place, &item.metal, item.size as usize, &[], form, base),
                        None => self.fill(place, &field.metal, field.size as usize, &field.fields, form, base),
                    }
                }
            }
            return;
        }
        let Some((one, n, columns)) = known(metal) else {
            // some other kind of number: small and whole
            if (1..=8).contains(&size) {
                let value = self.chance.below(3);
                self.write(at, &value.to_le_bytes()[..size]);
            }
            return;
        };
        let each = bytes_of(one);
        let step = if columns > 1 { n.next_power_of_two() * each } else { 0 };
        for column in 0..columns {
            for i in 0..n {
                let place = at + (column * step + i * each) as u64;
                self.number(place, one);
                match one {
                    "float" => form.push(((place - base) as usize, Sort::Float)),
                    "half" => form.push(((place - base) as usize, Sort::Half)),
                    _ => {}
                }
            }
        }
    }
    /// Something that is handed over by its address.
    fn thing(&mut self, item: &Item) -> u64 {
        match item.kind.as_str() {
            "sampler" => {
                let state = [0x807bff0000080092u64, 0x807bff0000080a49, 0x807bff0000084adb, 0x807bff0000084a49, 0x807bff0000080a92][self.chance.below(5) as usize];
                // comparing samplers belong to pictures of depth
                let words = translate::sampler(state | 0);
                let at = self.block(16, "sampler");
                self.write(at, &words.map(u32::to_le_bytes).concat());
                at
            }
            "texture" => self.picture(&item.metal),
            _ => {
                let one = if item.size > 0 { item.size as usize } else { known(&item.metal).map_or(16, |(one, n, columns)| bytes_of(one) * n * columns) };
                let bag = item.kind == "indirect_buffer" || holds_things(&item.fields);
                let count = if bag { 2 } else { (65536 / one).clamp(2, 16384) };
                let index = self.blocks.len();
                let start = self.block(one * count, &item.metal);
                let mut form = Vec::new();
                for i in 0..count {
                    let mut same = Vec::new();
                    self.fill(start + (i * one) as u64, &item.metal, one, &item.fields, &mut same, start + (i * one) as u64);
                    if i == 0 {
                        form = same;
                    }
                }
                (self.blocks[index].form, self.blocks[index].stride) = if item.metal == "uchar" && one == 1 { (vec![(0, Sort::Raw)], 4) } else { (form, one) };
                start
            }
        }
    }
    fn picture(&mut self, metal: &str) -> u64 {
        let (name, rest) = metal.split_once('<').unwrap_or((metal, "float>"));
        let one = rest.split([',', '>']).next().unwrap_or("float").trim();
        let name = name.rsplit("::").next().unwrap();
        let shape = match name.trim_start_matches("texture").trim_start_matches("depth") {
            "1d" => Shape::D1,
            "1d_array" => Shape::D1Array,
            "2d_array" => Shape::D2Array,
            "3d" => Shape::D3,
            "cube" | "cube_array" => Shape::Cube,
            "2d_ms" => Shape::D2Samples,
            "2d_ms_array" => Shape::D2ArraySamples,
            _ => Shape::D2,
        };
        let written = rest.contains("write");
        let format = match one {
            "uint" | "ushort" => 61,
            "int" | "short" => 62,
            _ if name.starts_with("depth") => 22,
            _ if written => [63, 57][self.chance.below(2) as usize],
            _ => [63, 42, 57, 66][self.chance.below(4) as usize],
        };
        let size = match shape {
            Shape::D1 => [16, 1, 1],
            Shape::D1Array => [16, 1, 4],
            Shape::D2 | Shape::D2Samples => [16, 16, 1],
            Shape::D3 => [16, 16, 16],
            Shape::Cube => [16, 16, if name.contains("array") { 24 } else { 6 }],
            _ => [16, 16, 4],
        };
        let mut picture = Texture { base: 0, size, levels: 3, format, shape, swizzle: if format == 22 { [4, 0, 0, 1] } else { [4, 5, 6, 7] }, row: 0, first: 0, most: 3, under: 0 };
        let index = self.blocks.len();
        if name == "texture_buffer" {
            let start = self.block(4096 * 16, metal);
            for i in 0..4096 * 4 {
                self.number(start + i * 4, if format > 60 && format < 63 { "int" } else { "float" });
            }
            let four = [start as u32, (start >> 32) as u32 | 16 << 16, 4096, 4 | 5 << 3 | 6 << 6 | 7 << 9 | if picture.whole() { format } else { 63 } << 12];
            (self.blocks[index].form, self.blocks[index].stride) = (if four[3] >> 12 == 63 { vec![(0, Sort::Float)] } else { vec![] }, 4);
            let at = self.block(16, "description");
            self.write(at, &four.map(u32::to_le_bytes).concat());
            return at;
        }
        picture.base = self.block(picture.total() as usize, metal);
        let start = picture.base;
        for level in 0..picture.levels {
            let [w, h, d] = picture.extent(if matches!(shape, Shape::D2Samples | Shape::D2ArraySamples) { 0 } else { level });
            for i in 0..w * h * d {
                let value = [0; 4].map(|_: u32| if picture.whole() { self.chance.whole() } else { self.chance.part().to_bits() });
                // SAFETY: the memory was made for exactly this picture.
                unsafe { picture.store((i % w) as i64, (i / w % h) as i64, (i / w / h) as i64, level, value) };
            }
        }
        let (form, stride) = match format {
            63 if one == "half" => (vec![(0, Sort::Soft)], 4),
            63 | 22 => (vec![(0, Sort::Float)], 4),
            57 => (vec![(0, Sort::Half)], 2),
            42 | 66 => (vec![(0, Sort::Part(8))], 1),
            _ => (vec![], 4),
        };
        (self.blocks[index].form, self.blocks[index].stride) = (form, stride);
        debug_assert_eq!(self.blocks[index].start, start);
        let at = self.block(32, "description");
        self.write(at, &picture.words().map(u32::to_le_bytes).concat());
        at
    }
    /// Everything that a shader is given from outside.
    fn bind(&mut self, items: &[Item]) {
        for item in items {
            let first = match item.kind.as_str() {
                "buffer" | "indirect_buffer" if item.ty == "ptr addrspace(3)" => {
                    for i in 0..item.count.max(1) as u64 {
                        self.slot(entry::SHARED + item.place as u64 + i, self.shared as u64);
                        self.shared += 8192;
                    }
                    continue;
                }
                "buffer" | "indirect_buffer" => entry::BUFFERS,
                "texture" => entry::TEXTURES,
                "sampler" => entry::SAMPLERS,
                _ => continue,
            };
            for i in 0..item.count.max(1) as u64 {
                let value = self.thing(item);
                self.slot(first + item.place as u64 + i, value);
            }
        }
    }
    fn vertices(&mut self, attributes: &[Attribute]) {
        for one in attributes {
            if self.read_slot(entry::BUFFERS + one.buffer) == 0 {
                let at = self.block(65536, "vertices");
                self.slot(entry::BUFFERS + one.buffer, at);
            }
            let start = self.read_slot(entry::BUFFERS + one.buffer);
            for i in 0..256.min(65536 / one.stride.max(1)) {
                let at = start + i * one.stride + one.offset;
                if one.form == Form::Float {
                    (0..one.count as u64).for_each(|k| self.number(at + k * one.bits as u64 / 8, if one.bits == 16 { "half" } else { "float" }));
                } else if one.bits == 10 {
                    let data = self.chance.next() as u32;
                    self.write(at, &data.to_le_bytes());
                } else {
                    for k in 0..one.count as u64 {
                        let value = if matches!(one.form, Form::Unorm | Form::Snorm) { self.chance.next() } else { self.chance.whole() as u64 };
                        self.write(at + k * one.bits as u64 / 8, &value.to_le_bytes()[..one.bits as usize / 8]);
                    }
                }
            }
        }
    }
    fn read_slot(&self, number: u64) -> u64 {
        // SAFETY: inside of the table.
        unsafe { ((self.table + number * 8) as *const u64).read() }
    }
    /// The memory of the so-manyth thing with a name (Metal's word for its type).
    #[allow(clippy::mut_from_ref)]
    pub fn find(&self, name: &str, number: usize) -> &mut [u8] {
        self.bytes((0..self.blocks.len()).filter(|&i| self.blocks[i].name == name).nth(number).expect("such a block"))
    }
    fn keep(&mut self) {
        for i in 0..self.blocks.len() {
            self.blocks[i].first = self.bytes(i).to_vec();
        }
    }
    fn back(&self) {
        (0..self.blocks.len()).for_each(|i| self.bytes(i).copy_from_slice(&self.blocks[i].first));
    }
    fn state(&self) -> Vec<Vec<u8>> {
        (0..self.blocks.len()).map(|i| self.bytes(i).to_vec()).collect()
    }
    fn memory(&self, program: &card::Program, code: &Code) -> Memory<'static> {
        let mut memory = Memory(self.blocks.iter().map(|block| (block.start, block.size as u64)).collect(), None, None);
        memory.0.push((program.base, code.bytes.len() as u64));
        memory
    }
    /// The value for one input that comes from outside, as the PC wants it.
    fn bound(&self, item: &Item, shared: &[u8]) -> Option<Vec<u8>> {
        let first = match item.kind.as_str() {
            "buffer" | "indirect_buffer" if item.ty == "ptr addrspace(3)" => return Some((shared.as_ptr() as u64 + self.read_slot(entry::SHARED + item.place as u64)).to_le_bytes().to_vec()),
            "buffer" | "indirect_buffer" => entry::BUFFERS,
            "texture" => entry::TEXTURES,
            "sampler" => entry::SAMPLERS,
            _ => return None,
        };
        Some((0..item.count.max(1) as u64).flat_map(|i| self.read_slot(first + item.place as u64 + i).to_le_bytes()).collect())
    }
}
fn holds_things(fields: &[Field]) -> bool {
    fields.iter().any(|field| field.item.is_some() || holds_things(&field.fields))
}

/// All numbers of one run, and what they are.
type Numbers = Vec<(Sort, u64)>;

#[derive(Default, Debug, Clone)]
pub struct Result_ {
    pub numbers: usize,
    /// Changed by the shader at all.
    pub written: usize,
    /// Of these, the ones that say something: not 0, not 1, and a number at all.
    pub telling: usize,
    pub same: usize,
    pub close: usize,
    /// The PC itself has no answer (not a number, or pixels that went apart).
    pub skipped: usize,
    /// The last bit of some step decides, and with one rounding or the other the PC gets the card's number too.
    pub edge: usize,
    pub off: usize,
    /// Several threads together have no one answer; this is the result of one alone.
    pub alone: bool,
    pub first: String,
    /// Largest distance among the close ones, in last bits of a single-precision number.
    pub far: f64,
    pub steps: u64,
}

fn as_float(sort: Sort, raw: u64) -> f64 {
    match sort {
        Sort::Float | Sort::Soft | Sort::Raw => f32::from_bits(raw as u32) as f64,
        Sort::Half => half::to(raw as u16) as f64,
        Sort::Part(bits) => raw as f64 / ((1u64 << bits) - 1) as f64,
        Sort::Whole(_) => raw as f64,
    }
}

/// `card` against the PC's answers, the first of which is the exact one.
/// How often a difference is tried again with every step a hair off.
const MORE: u64 = 60;

pub fn judge(card: &Numbers, pc: &[Numbers], before: Option<&Numbers>, names: &dyn Fn(usize) -> String) -> Result_ {
    let mut result = Result_ { numbers: card.len(), ..Result_::default() };
    let exact = &pc[0];
    if card.len() != exact.len() {
        result.off = 1;
        result.first = format!("{} numbers instead of {}", card.len(), exact.len());
        return result;
    }
    for i in 0..card.len() {
        let (sort, a, b) = (card[i].0, card[i].1, exact[i].1);
        if before.is_none_or(|before| before[i].1 != a || before[i].1 != b) {
            result.written += 1;
            let y = as_float(sort, b);
            result.telling += (y.is_finite() && y != 0.0 && y != 1.0) as usize;
        }
        if a == b {
            result.same += 1;
            continue;
        }
        if pc[1][i].1 != b {
            // nobody has set it
            result.skipped += 1;
            continue;
        }
        let sort = if exact[i].0 == Sort::Soft { Sort::Soft } else { sort };
        let others = pc[2..pc.len().min(6)].iter().map(|one| one[i].1);
        let mut rest = pc[pc.len().min(6)..].iter().map(|one| one[i].1);
        let number = |raw: u64| (1e-30..1e30).contains(&as_float(sort, raw).abs());
        if matches!(sort, Sort::Whole(_)) || sort == Sort::Raw && !(number(a) && number(b)) {
            // a whole number that already changes when a function is a hair off
            if others.clone().any(|x| x != b) {
                result.close += 1;
            } else if rest.any(|x| x == a) {
                result.edge += 1;
            } else {
                result.off += 1;
                if result.first.is_empty() {
                    result.first = format!("{}: card {a:x}, PC {b:x}", names(i));
                }
            }
            continue;
        }
        let (x, y) = (as_float(sort, a), as_float(sort, b));
        if !y.is_finite() || others.clone().any(|o| !as_float(sort, o).is_finite()) {
            result.skipped += 1;
            continue;
        }
        let spread = others.map(|o| (as_float(sort, o) - y).abs()).fold(0.0, f64::max);
        let step = match sort {
            // two last bits
            Sort::Half | Sort::Soft => 2e-3,
            Sort::Part(bits) => 1.01 / ((1u64 << bits) - 1) as f64,
            _ => 5e-7,
        };
        let step = step * match sort {
            Sort::Part(_) => 1.0,
            Sort::Raw => y.abs(),
            _ => y.abs().max(0.1),
        };
        let allowed = 6.0 * spread + step;
        if !matches!(sort, Sort::Part(_)) && spread > 0.5 * y.abs().max(0.1) {
            // not one digit of it is certain
            result.skipped += 1;
            continue;
        }
        if (x - y).abs() <= allowed {
            result.close += 1;
            if sort == Sort::Float && y.abs() > 0.1 && spread < 1e-6 * y.abs() {
                result.far = result.far.max((x - y).abs() / (y.abs() * 1.2e-7));
            }
        } else if rest.any(|o| (as_float(sort, o) - x).abs() <= 2.0 * step) {
            result.edge += 1;
        } else {
            result.off += 1;
            if result.first.is_empty() {
                result.first = format!("{}: card {x}, PC {y}, allowed {allowed:.2e}", names(i));
            }
        }
    }
    result
}

/// Only blocks that a run has changed; the others can't be wrong.
fn numbers(world: &World, states: &[Vec<u8>], which: &[bool]) -> Numbers {
    let mut all = Vec::new();
    for ((block, data), _) in world.blocks.iter().zip(states).zip(which).filter(|(_, which)| **which) {
        let pieces = pieces(block);
        let mut at = 0;
        for (sort, step) in pieces.iter().cycle() {
            if at >= data.len() {
                break;
            }
            let end = (at + step).min(data.len());
            all.push((*sort, data[at..end].iter().rev().fold(0u64, |sum, &b| sum << 8 | b as u64)));
            at = end;
        }
    }
    all
}
/// What stands in one stretch of a block.
fn pieces(block: &Block) -> Vec<(Sort, usize)> {
    let mut form = block.form.clone();
    form.sort_by_key(|(place, _)| *place);
    form.dedup_by_key(|(place, _)| *place);
    let (mut all, mut at) = (Vec::new(), 0);
    let mut next = form.into_iter().peekable();
    while at < block.stride {
        while next.next_if(|(place, _)| *place < at).is_some() {}
        if let Some((_, sort)) = next.next_if(|(place, _)| *place == at) {
            let size = match sort {
                Sort::Float | Sort::Soft | Sort::Raw => 4,
                Sort::Half => 2,
                _ => 1,
            };
            all.push((sort, size));
            at += size;
            continue;
        }
        // whole numbers up to the next known one, at most 4 bytes
        let size = (next.peek().map_or(block.stride, |(place, _)| *place) - at).min(4 - at % 4);
        all.push((Sort::Whole(size as u32 * 8), size));
        at += size;
    }
    all
}
fn name_of(world: &World, which: &[bool], number: usize) -> String {
    let mut left = number;
    for (block, _) in world.blocks.iter().zip(which).filter(|(_, which)| **which) {
        let pieces = pieces(block);
        let mut at = 0;
        for (_, step) in pieces.iter().cycle() {
            if at >= block.size {
                break;
            }
            if left == 0 {
                return format!("{} at byte {at}", block.name);
            }
            left -= 1;
            at += step;
        }
    }
    String::new()
}
/// The memory after each run: in numbers, for the blocks that any run changed.
struct Memories {
    which: Vec<bool>,
    card: Numbers,
    pc: Vec<Numbers>,
    before: Numbers,
}
fn memories(world: &World, card: &[Vec<u8>], pc: &[Vec<Vec<u8>>]) -> Memories {
    let first = world.blocks.iter().map(|block| block.first.clone()).collect::<Vec<_>>();
    let which = (0..first.len()).map(|i| card[i] != first[i] || pc.iter().any(|one| one[i] != first[i])).collect::<Vec<_>>();
    Memories { card: numbers(world, card, &which), pc: pc.iter().map(|one| numbers(world, one, &which)).collect(), before: numbers(world, &first, &which), which }
}

pub struct Both {
    pub code: Code,
    card: card::Program,
    exact: pc::Program,
    filled: pc::Program,
    loose: pc::Program,
    shaky: pc::Program,
    /// A vertex shader that makes a table of its own, for the three corners of one triangle.
    table: bool,
    /// Shaky runs on top of the usual three.
    more: std::cell::Cell<u64>,
}
impl Both {
    pub fn new(bitcode: &[u8], settings: &Settings) -> Result<Both, String> {
        let code = translate::card(bitcode, settings)?;
        let card = card::Program::new(&code)?;
        let [exact, filled, loose, shaky] = [pc::Way::Exact, pc::Way::Filled, pc::Way::Loose, pc::Way::Shaky].map(|way| pc::Program::new(bitcode, settings.constant, way));
        let table = !code.shader.inputs.iter().any(|item| item.kind == "vertex_input") && crate::llvm::text(bitcode)?.contains(" = alloca ");
        Ok(Both { table, code, card, exact: exact?, filled: filled?, loose: loose?, shaky: shaky?, more: Default::default() })
    }
    /// Which of the card's instructions have run so far.
    pub fn reached(&self) -> String {
        self.card.reached()
    }
    /// Leaves out one instruction after the other (at most `most` of them, spread evenly) and says which ones
    /// the comparison did not notice. Those can be needless ones, or ones that matter only with other inputs.
    pub fn weak(&self, seeds: u64, most: usize) -> (usize, Vec<String>) {
        (1..=seeds).for_each(|seed| drop(self.compare(seed)));
        let all = self.card.working();
        let few = all.iter().step_by(all.len().div_ceil(most).max(1)).copied().collect::<Vec<_>>();
        let missed = few.iter().filter(|&&hole| {
            self.card.hole.store(hole, std::sync::atomic::Ordering::Relaxed);
            // SAFETY of odd addresses: the interpreter refuses places outside of its blocks
            !(1..=seeds).any(|seed| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.compare(seed).map_or(true, |result| result.off > 0))).unwrap_or(true))
        });
        let missed = missed.map(|&hole| self.card.text(hole).to_string()).collect();
        self.card.hole.store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
        (few.len(), missed)
    }
    pub fn told(&self) -> String {
        self.card.told()
    }
    /// Runs both sides with inputs made from `seed`.
    pub fn compare(&self, seed: u64) -> Result<Result_, String> {
        let go = || self.with(World::new(seed), &mut |_| {}).map(|(result, _)| result);
        let result = go()?;
        if result.off == 0 {
            return Ok(result);
        }
        // Is it a mistake, or does the last bit of some step decide, as at the edge between two entries of a table?
        // Then the card's number also comes out on the PC, if each step may round to either side
        self.more.set(if result.steps < 5000 { 8 * MORE } else { MORE });
        let again = go();
        self.more.set(0);
        again
    }
    /// `prepare` may change the inputs before they are used.
    pub fn with(&self, mut world: World, prepare: &mut dyn FnMut(&mut World)) -> Result<(Result_, World), String> {
        world.bind(&self.code.shader.inputs);
        if self.code.shader.inputs.iter().any(|item| matches!(item.kind.as_str(), "vertex_input" | "stage_in")) {
            world.vertices(&self.code.attributes);
        }
        prepare(&mut world);
        let result = match self.code.shader.kind {
            Kind::Kernel => self.kernel(&mut world),
            Kind::Fragment => self.fragment(&mut world),
            Kind::Vertex => self.vertex(&mut world),
        }?;
        Ok((result, world))
    }
    /// The PC's answers: exact, with open places filled differently, loose, and three times or more with every step a hair off.
    fn runs(&self) -> Vec<(&pc::Program, u64)> {
        let shaky = (1..=3 + self.more.get()).map(|run| (&self.shaky, run));
        [(&self.exact, 0), (&self.filled, 0), (&self.loose, 0)].into_iter().chain(shaky).collect()
    }

    /// All threads; and where the answer depends on which thread comes first, one thread alone.
    fn kernel(&self, world: &mut World) -> Result<Result_, String> {
        let (result, fixed) = self.threads(world, false)?;
        if result.off == 0 || fixed {
            return Ok(result);
        }
        let (result, _) = self.threads(world, true)?;
        Ok(Result_ { alone: true, ..result })
    }
    /// Also says whether the order of the threads makes no difference (looked at only if there are differences).
    fn threads(&self, world: &mut World, alone: bool) -> Result<(Result_, bool), String> {
        // as many directions as the shader asks for: otherwise several threads would write to one place
        let ways = self.code.shader.inputs.iter().filter(|item| item.kind.contains("position_in_grid") || item.kind == "stage_in").map(|item| if item.kind == "stage_in" { 1 } else { vector(&item.ty).0 }).max().unwrap_or(1);
        let (size, groups) = match ways {
            1 => ([64u32, 1, 1], [4u32, 1, 1]),
            2 => ([8, 8, 1], [2, 2, 1]),
            _ => ([4, 4, 4], [2, 1, 2]),
        };
        // what the first time left there
        let (size, groups) = if alone { ([1; 3], [1; 3]) } else { (size, groups) };
        let all = size.iter().product::<u32>();
        let spread = |index: u32, size: [u32; 3]| [index % size[0], index / size[0] % size[1], index / size[0] / size[1]];
        let every = groups.iter().product::<u32>();
        world.fact(0, &size);
        world.fact(16, &groups);
        world.fact(32, &[0, 1, 2].map(|i| size[i] * groups[i]));
        world.keep();
        // room for the group's memory that the shader itself asks for comes first
        let own = (self.card.registers.get(&0xb84c).copied().unwrap_or(0) >> 15 & 0x1ff) as usize * 512;
        for item in self.code.shader.inputs.iter().filter(|item| !alone && item.ty == "ptr addrspace(3)") {
            for i in 0..item.count.max(1) as u64 {
                let at = entry::SHARED + item.place as u64 + i;
                world.slot(at, world.read_slot(at) + own as u64);
            }
        }
        world.keep();
        let mut memory = world.memory(&self.card, &self.code);
        let run = |world: &mut World, memory: &Memory| -> Result<(Vec<Vec<u8>>, u64), String> {
            let mut steps = 0;
            world.back();
            for group in 0..every {
                let mut shared = vec![0u8; own + world.shared + 16384];
                let mut waves = (0..all.div_ceil(LANES as u32))
                    .map(|number| {
                        let mut wave = Wave::new(&self.card, if alone { 1 } else { u32::MAX });
                        (wave.s[0], wave.s[1]) = (world.table as u32, (world.table >> 32) as u32);
                        wave.who = group * all + number * LANES as u32;
                        wave.s[2..5].copy_from_slice(&spread(group, groups));
                        for lane in 0..LANES as u32 {
                            let [x, y, z] = spread(number * LANES as u32 + lane, size);
                            wave.v[0][lane as usize] = x | y << 10 | z << 20;
                        }
                        wave
                    })
                    .collect::<Vec<_>>();
                let mut left = vec![true; waves.len()];
                while left.contains(&true) {
                    for (wave, left) in waves.iter_mut().zip(&mut left).filter(|(_, left)| **left) {
                        *left = wave.run(&self.card, memory, &mut shared)? == Stop::Barrier;
                    }
                }
                steps += waves.iter().map(|wave| wave.steps).sum::<u64>();
            }
            Ok((world.state(), steps))
        };
        let (card, steps) = run(world, &memory)?;
        let go = |world: &mut World, program: &pc::Program, rough: u64, order: u32| -> Result<Vec<Vec<u8>>, String> {
            world.back();
            let turned = |i: u32, n: u32| match order {
                0 => i,
                1 => n - 1 - i,
                // all numbers of threads here are powers of two
                _ => (i * 5 + 3) % n,
            };
            for group in 0..every {
                let group = turned(group, every);
                let shared = vec![0u8; own + world.shared + 16384];
                let threads = (0..all)
                    .map(|index| {
                        let index = turned(index, all);
                        let (local, group) = (spread(index, size), spread(group, groups));
                        let at = [0, 1, 2].map(|i| group[i] * size[i] + local[i]);
                        self.inputs(world, &shared, &|item| {
                            let three = match item.kind.as_str() {
                                "thread_position_in_grid" => at,
                                "thread_position_in_threadgroup" => local,
                                "threadgroup_position_in_grid" => group,
                                "thread_index_in_threadgroup" => [index; 3],
                                "threads_per_threadgroup" | "dispatch_threads_per_threadgroup" => size,
                                "threadgroups_per_grid" => groups,
                                "threads_per_grid" => [0, 1, 2].map(|i| size[i] * groups[i]),
                                "thread_execution_width" | "threads_per_simdgroup" => [32; 3],
                                "thread_index_in_simdgroup" => [index % 32; 3],
                                "simdgroup_index_in_threadgroup" => [index / 32; 3],
                                "stage_in" => return Some(self.fetch(world, item, at[0], 0)),
                                "nothing" => [0; 3],
                                _ => return None,
                            };
                            Some(wholes(&item.ty, &three))
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                program.run(&threads, rough, 0);
            }
            Ok(world.state())
        };
        let pc = self.runs().into_iter().map(|(program, rough)| go(world, program, rough, 0)).collect::<Result<Vec<_>, _>>()?;
        let m = memories(world, &card, &pc);
        let result = judge(&m.card, &m.pc, Some(&m.before), &|i| name_of(world, &m.which, i));
        let mut fixed = result.off == 0 || go(world, &self.exact, 0, 1)? == pc[0] && go(world, &self.exact, 0, 2)? == pc[0];
        if fixed && result.off > 0 && !alone {
            memory.1 = Some(Default::default());
            run(world, &memory)?;
            fixed = !memory.1.unwrap().raced.get();
        }
        if !fixed {
            world.back();
            return Ok((result, false));
        }
        // leave the card's results for whoever wants to look
        for (i, data) in card.iter().enumerate() {
            world.bytes(i).copy_from_slice(data);
        }
        Ok((Result_ { steps, ..result }, fixed))
    }

    fn inputs(&self, world: &World, shared: &[u8], other: &dyn Fn(&Item) -> Option<Vec<u8>>) -> Result<Vec<u8>, String> {
        let mut all = vec![0u8; pc::ROOM * self.code.shader.inputs.len().max(1) + 1024];
        for (i, item) in self.code.shader.inputs.iter().enumerate() {
            if item.kind == "nothing" && item.ty.starts_with("ptr") && !["texture", "depth", "sampler"].iter().any(|word| item.metal.starts_with(word)) {
                // Switched off. The PC may still read from it for a number that nobody uses
                all[i * pc::ROOM..i * pc::ROOM + 8].copy_from_slice(&nowhere().to_le_bytes());
                continue;
            }
            let data = world.bound(item, shared).or_else(|| other(item)).ok_or_else(|| format!("no value for {}", item.kind))?;
            if data.len() > pc::ROOM {
                return Err(format!("{} is too long to compare", item.kind));
            }
            all[i * pc::ROOM..i * pc::ROOM + data.len()].copy_from_slice(&data);
        }
        Ok(all)
    }
    /// One value of a vertex, read the PC's way.
    fn fetch(&self, world: &World, item: &Item, vertex: u32, instance: u32) -> Vec<u8> {
        let one = self.code.attributes.iter().find(|a| a.place == item.place).unwrap();
        let at = world.read_slot(entry::BUFFERS + one.buffer) + one.stride * if one.each_instance { instance } else { vertex } as u64 + one.offset;
        let (n, ty) = vector(&item.ty);
        let mut data = Vec::new();
        for i in 0..n {
            let missing = (i == 3) as u32;
            let size = one.bits as usize / 8;
            let raw = if i >= one.count {
                0
            } else {
                let mut raw = [0u8; 8];
                let (from, size) = if one.bits == 10 { (at, 4) } else { (at + (i * size) as u64, size) };
                // SAFETY: the buffers were made for 256 vertices.
                unsafe { std::ptr::copy_nonoverlapping(from as *const u8, raw.as_mut_ptr(), size) };
                u64::from_le_bytes(raw)
            };
            let (raw, bits) = if one.bits == 10 { (raw >> (10 * i) & if i == 3 { 3 } else { 1023 }, if i == 3 { 2 } else { 10 }) } else { (raw, one.bits) };
            let signed = (raw << (64 - bits)) as i64 >> (64 - bits);
            let float = match one.form {
                _ if i >= one.count => missing as f64,
                Form::Float => if bits == 16 { half::to(raw as u16) as f64 } else { f32::from_bits(raw as u32) as f64 },
                Form::Unorm => raw as f64 / ((1u64 << bits) - 1) as f64,
                Form::Snorm => (signed as f64 / ((1u64 << (bits - 1)) - 1) as f64).max(-1.0),
                Form::Uint => raw as f64,
                Form::Sint => signed as f64,
            };
            match ty {
                "float" => data.extend((float as f32).to_le_bytes()),
                "half" => data.extend(half::from(float as f32).to_le_bytes()),
                ty => data.extend_from_slice(&(float as i64).to_le_bytes()[..ty[1..].parse::<usize>().unwrap_or(32) / 8]),
            }
        }
        data
    }

    /// What a shader returned on the PC, in words of 32 bits as the card hands them on.
    fn results(&self, out: &[u8]) -> Vec<(usize, Vec<(Sort, u32)>)> {
        let mut all = Vec::new();
        for (i, item) in self.code.shader.outputs.iter().enumerate().filter(|(_, item)| item.kind != "nothing") {
            let (count, inner) = match item.ty.strip_prefix('[').and_then(|ty| ty.trim_end_matches(']').split_once(" x ")) {
                Some((n, inner)) => (n.parse().unwrap_or(1), inner),
                None => (1, item.ty.as_str()),
            };
            let (n, one) = vector(inner);
            let signed = item.metal.starts_with("short") || item.metal.starts_with("char");
            let size = match one {
                "float" | "i32" => 4,
                "half" | "i16" => 2,
                _ => 1,
            };
            let words = (0..n * count)
                .map(|k| {
                    let at = i * pc::ROOM + k * size;
                    let raw = out[at..at + size].iter().rev().fold(0u32, |all, &b| all << 8 | b as u32);
                    match one {
                        "float" => (Sort::Float, raw),
                        "half" => (Sort::Soft, half::to(raw as u16).to_bits()),
                        "i16" if signed => (Sort::Whole(32), raw as u16 as i16 as i32 as u32),
                        "i8" if signed => (Sort::Whole(32), raw as u8 as i8 as i32 as u32),
                        _ => (Sort::Whole(32), raw),
                    }
                })
                .collect();
            all.push((i, words));
        }
        all
    }

    fn fragment(&self, world: &mut World) -> Result<Result_, String> {
        // values at the three corners of one triangle that covers all 32 pixels
        let mut corners = Vec::new();
        let inputs = &self.code.shader.inputs;
        let passed = inputs.iter().filter(|item| matches!(item.kind.as_str(), "fragment_input" | "point_coord" | "primitive_id" | "clip_distance" | "viewport_array_index")).collect::<Vec<_>>();
        for item in &passed {
            let whole = vector(&item.ty).1.starts_with('i');
            corners.push([0; 4].map(|_: u32| [0; 3].map(|_: u32| if whole { world.chance.whole() } else { world.chance.float().to_bits() })));
        }
        world.keep();
        let (step_i, step_j) = ([0.021f32, 0.004], [-0.006f32, 0.017]);
        // eight squares of four pixels in a row
        let place = |lane: usize| ((lane / 4 * 2 + lane % 2) as f32, (lane % 4 / 2) as f32);
        let weights = |lane: usize, more: f32| {
            let (x, y) = place(lane);
            (0.1 + more + x * step_i[0] + y * step_i[1], 0.6 - more + x * step_j[0] + y * step_j[1])
        };
        let at = |lane: usize| {
            let (x, y) = place(lane);
            [x + 0.5, y + 0.5, 0.25 + 0.01 * x, 2.0]
        };
        let front = world.chance.below(2) as u32;
        let covered = 0xffff_7ffeu32;
        let memory = world.memory(&self.card, &self.code);
        let mut wave = Wave::new(&self.card, covered);
        (wave.s[0], wave.s[1], wave.s[2]) = (world.table as u32, (world.table >> 32) as u32, 0);
        wave.corners = vec![std::sync::Arc::new(corners.clone())];
        // which of its starting values the shader takes is in a register; they lie in this order
        let asked = self.card.registers.get(&0x286cc).copied().unwrap_or(0) | self.card.registers.get(&0x286d0).copied().unwrap_or(0);
        for lane in 0..LANES {
            let mut next = 0;
            let mut put = |wave: &mut Wave, bit: u32, values: &[u32]| {
                if asked >> bit & 1 == 1 {
                    values.iter().enumerate().for_each(|(i, value)| wave.v[next + i][lane] = *value);
                    next += values.len();
                }
            };
            let two = |more: f32| {
                let (i, j) = weights(lane, more);
                [i.to_bits(), j.to_bits()]
            };
            put(&mut wave, 0, &two(0.02));
            put(&mut wave, 1, &two(0.0));
            put(&mut wave, 2, &two(0.01));
            put(&mut wave, 3, &[0; 3]);
            put(&mut wave, 4, &two(0.05));
            put(&mut wave, 5, &two(0.03));
            put(&mut wave, 6, &two(0.04));
            put(&mut wave, 7, &[0]);
            at(lane).iter().enumerate().for_each(|(i, x)| put(&mut wave, 8 + i as u32, &[x.to_bits()]));
            put(&mut wave, 12, &[front]);
            put(&mut wave, 13, &[1 << 8 | 2 << 16]);
            put(&mut wave, 14, &[1]);
            put(&mut wave, 15, &[0]);
        }
        wave.run(&self.card, &memory, &mut Vec::new())?;
        let card_state = world.state();
        let shown = wave.exports.iter().map(|export| export.threads).last().unwrap_or(0) & covered;

        let (mut pc, mut states) = (Vec::new(), Vec::new());
        let (mut gone, mut apart, mut unsure) = (0u32, 0u32, 0u32);
        for (run, (program, rough)) in self.runs().into_iter().enumerate() {
            world.back();
            let mut all = Numbers::new();
            for square in 0..8 {
                let threads = (0..4)
                    .map(|k| {
                        let lane = square * 4 + k;
                        let mut number = 0;
                        let number = std::cell::RefCell::new(&mut number);
                        self.inputs(world, &[], &|item| {
                            let has = |word: &str| item.words.iter().any(|w| w == word);
                            Some(match item.kind.as_str() {
                                "position" => {
                                    let [x, y, z, w] = at(lane);
                                    [x, y, z, 1.0 / w].map(f32::to_le_bytes).concat()
                                }
                                "front_facing" => wholes(&item.ty, &[front; 3]),
                                "sample_id" => wholes(&item.ty, &[1; 3]),
                                "render_target_array_index" => wholes(&item.ty, &[2; 3]),
                                "sample_mask_in" | "sample_mask" => wholes(&item.ty, &[1; 3]),
                                "amplification_id" | "nothing" => wholes(&item.ty, &[0; 3]),
                                "amplification_count" => wholes(&item.ty, &[1; 3]),
                                "fragment_input" | "point_coord" | "primitive_id" | "clip_distance" | "viewport_array_index" => {
                                    let mut number = number.borrow_mut();
                                    let four = corners[**number];
                                    **number += 1;
                                    let (n, one) = vector(&item.ty);
                                    let straight = has("no_perspective") || item.kind == "point_coord";
                                    let more = if has("sample") { 0.02 } else if has("centroid") { 0.01 } else { 0.0 };
                                    let more = more + if straight { 0.03 } else { 0.0 };
                                    let more = if straight && has("centroid") { 0.04 } else if straight && has("sample") { 0.05 } else { more };
                                    let (i, j) = weights(lane, more);
                                    let mut data = Vec::new();
                                    for word in four.iter().take(n) {
                                        let x = if has("flat") || one.starts_with('i') {
                                            word[0]
                                        } else {
                                            let [a, b, c] = word.map(f32::from_bits);
                                            (c - a).mul_add(j, (b - a).mul_add(i, a)).to_bits()
                                        };
                                        match one {
                                            "half" => data.extend(half::from(f32::from_bits(x)).to_le_bytes()),
                                            "float" => data.extend(x.to_le_bytes()),
                                            one => data.extend_from_slice(&x.to_le_bytes()[..one[1..].parse::<usize>().unwrap_or(32) / 8]),
                                        }
                                    }
                                    data
                                }
                                _ => return None,
                            })
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                for (k, (out, said)) in program.run(&threads, rough, !covered >> (square * 4) & 15).into_iter().enumerate() {
                    let lane = square * 4 + k;
                    if said.apart {
                        apart |= 1 << lane;
                    }
                    if run == 0 && said.gone {
                        gone |= 1 << lane;
                    }
                    if said.gone != (gone >> lane & 1 == 1) {
                        // it hangs by a hair, or on something that nobody has set
                        unsure |= 1 << lane;
                    }
                    for (_, words) in self.results(&out) {
                        all.extend(words.into_iter().map(|(sort, word)| (sort, if shown >> lane & 1 == 1 { word as u64 } else { 0 })));
                    }
                }
            }
            states.push(world.state());
            pc.push(all);
        }
        world.back();
        // the card's pixels in the same order
        let mut card = Numbers::new();
        for lane in 0..LANES {
            for item in self.code.shader.outputs.iter().filter(|item| item.kind != "nothing") {
                let (target, first) = match item.kind.as_str() {
                    "depth" => ("mrtz".to_string(), 0),
                    "stencil" => ("mrtz".to_string(), 1),
                    "sample_mask" => ("mrtz".to_string(), 2),
                    _ => (format!("mrt{}", item.place), 0),
                };
                let export = wave.exports.iter().rev().find(|export| export.target == target);
                let (n, one) = vector(&item.ty);
                for i in 0..n {
                    let word = export.map_or(0, |export| export.words[lane][first + i]);
                    let sort = if matches!(one, "float" | "half") { Sort::Float } else { Sort::Whole(32) };
                    card.push((sort, if shown >> lane & 1 == 1 { word as u64 } else { 0 }));
                }
            }
        }
        let per = card.len() / LANES;
        let m = memories(world, &card_state, &states);
        card.extend(m.card);
        pc.iter_mut().zip(m.pc).for_each(|(all, memory)| all.extend(memory));
        let mut before = vec![(Sort::Whole(32), u64::MAX); per * LANES];
        before.extend(m.before);
        let mut result = judge(&card, &pc, Some(&before), &|i| if i < per * LANES { format!("pixel {}, word {}", i / per, i % per) } else { name_of(world, &m.which, i - per * LANES) });
        if (shown ^ covered & !gone) & !unsure != 0 && apart == 0 {
            result.off += 1;
            result.first = format!("pixels shown {shown:08x} instead of {:08x}", covered & !gone);
        }
        if apart != 0 && result.off > 0 {
            result.skipped += result.off;
            result.off = 0;
        }
        result.steps = wave.steps;
        Ok(result)
    }

    fn vertex(&self, world: &mut World) -> Result<Result_, String> {
        let (first_vertex, first_instance, instance, far) = if world.chance.below(2) == 0 && !self.table && self.code.shader.inputs.iter().any(|item| item.kind.contains("buffer") || item.kind == "vertex_input") { (3u32, 1u32, 2u32, 5u32) } else { (0, 0, 0, 0) };
        // some shaders carry their own three corners
        let number = |vertex: u32| if first_vertex == 0 { vertex % 3 } else { vertex };
        world.fact(48, &[first_vertex, first_instance]);
        let ring = world.block(1 << 16, "ring");
        world.write(world.table + entry::RING, &[ring as u32, (ring >> 32) as u32 | 3 << 30, 1 << 16, 4 | 5 << 3 | 6 << 6 | 7 << 9 | 63 << 12 | 2 << 21].map(u32::to_le_bytes).concat());
        world.keep();
        let memory = world.memory(&self.card, &self.code);
        let count = 30u32;
        let mut wave = Wave::new(&self.card, 0);
        wave.s[2] = count << 12 | 10 << 22;
        wave.s[3] = count | 10 << 8;
        wave.s[5] = far;
        (wave.s[8], wave.s[9]) = (world.table as u32, (world.table >> 32) as u32);
        for lane in 0..LANES as u32 {
            let i = lane as usize;
            wave.v[0][i] = 3 * lane | (3 * lane + 1) << 10 | (3 * lane + 2) << 20;
            wave.v[5][i] = number(lane);
            wave.v[8][i] = instance;
        }
        wave.run(&self.card, &memory, &mut Vec::new())?;
        let mut card_state = world.state();
        let index = world.blocks.iter().position(|block| block.start == ring).unwrap();
        let handed = std::mem::replace(&mut card_state[index], world.blocks[index].first.clone());
        if wave.messages != [10 << 12 | count] {
            return Err(format!("asks for the wrong room: {:x?}", wave.messages));
        }
        let ready = wave.exports.iter().find(|export| export.target == "prim").ok_or("no triangles")?;
        if ready.threads != 0x3ff || (0..10).any(|i| ready.words[i][0] != wave.v[0][i]) && ready.words[0][0] != (1 << 10 | 2 << 20) {
            return Err("the triangles are wrong".into());
        }
        let (mut pc, mut states) = (Vec::new(), Vec::new());
        for (program, rough) in self.runs() {
            world.back();
            let mut all = Numbers::new();
            for vertex in 0..count {
                let values = self.inputs(world, &[], &|item| {
                    Some(match item.kind.as_str() {
                        "vertex_input" => self.fetch(world, item, number(vertex) + first_vertex, instance + first_instance),
                        "vertex_id" => wholes(&item.ty, &[number(vertex) + first_vertex; 3]),
                        "instance_id" => wholes(&item.ty, &[instance + first_instance; 3]),
                        "base_vertex" => wholes(&item.ty, &[first_vertex; 3]),
                        "base_instance" => wholes(&item.ty, &[first_instance; 3]),
                        "amplification_count" => wholes(&item.ty, &[1; 3]),
                        "amplification_id" | "nothing" => wholes(&item.ty, &[0; 3]),
                        _ => return None,
                    })
                })?;
                let (out, _) = program.run(&[values], rough, 0).remove(0);
                all.extend(self.results(&out).into_iter().flat_map(|(_, words)| words).map(|(sort, word)| (sort, word as u64)));
            }
            states.push(world.state());
            pc.push(all);
        }
        world.back();
        let mut card = Numbers::new();
        for lane in 0..count as usize {
            let export = |number: usize| wave.exports.iter().find(|export| export.target == format!("pos{number}")).map(|export| export.words[lane]);
            let (mut value, mut cut) = (0, 0);
            let extra = self.code.shader.outputs.iter().any(|item| matches!(item.kind.as_str(), "point_size" | "render_target_array_index" | "viewport_array_index"));
            for item in self.code.shader.outputs.iter().filter(|item| item.kind != "nothing") {
                let floats = matches!(vector(item.ty.trim_start_matches(|c: char| c == '[' || c.is_ascii_digit() || c == ' ' || c == 'x').trim_end_matches(']')).1, "float" | "half");
                let sort = if floats { Sort::Float } else { Sort::Whole(32) };
                match item.kind.as_str() {
                    "position" => card.extend(export(0).ok_or("no position")?.map(|word| (sort, word as u64))),
                    "point_size" => card.push((sort, export(1).ok_or("no size")?[0] as u64)),
                    "render_target_array_index" => card.push((sort, export(1).ok_or("no layer")?[2] as u64 & 0xffff)),
                    "viewport_array_index" => {
                        value += 1;
                        card.push((sort, export(1).ok_or("no viewport")?[2] as u64 >> 16));
                    }
                    "clip_distance" => {
                        let n = item.ty.strip_prefix('[').and_then(|ty| ty.split_once(" x ")).map_or(1, |(n, _)| n.parse().unwrap_or(1));
                        for _ in 0..n {
                            card.push((sort, export(1 + extra as usize + cut / 4).ok_or("no distance")?[cut % 4] as u64));
                            cut += 1;
                        }
                    }
                    _ => {
                        for i in 0..vector(&item.ty).0 {
                            let at = ((far as usize) << 9) + value * 16 * 32 + lane * 16 + i * 4;
                            card.push((sort, u32::from_le_bytes(handed[at..at + 4].try_into().unwrap()) as u64));
                        }
                        value += 1;
                    }
                }
            }
        }
        let per = card.len() / count as usize;
        let m = memories(world, &card_state, &states);
        card.extend(m.card);
        pc.iter_mut().zip(m.pc).for_each(|(all, memory)| all.extend(memory));
        let mut before = vec![(Sort::Whole(32), u64::MAX); per * count as usize];
        before.extend(m.before);
        let result = judge(&card, &pc, Some(&before), &|i| if i < per * count as usize { format!("vertex {}, word {}", i / per, i % per) } else { name_of(world, &m.which, i - per * count as usize) });
        Ok(Result_ { steps: wave.steps, ..result })
    }
}

/// Memory with nothing in it.
fn nowhere() -> u64 {
    static START: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    // SAFETY: fresh memory that stays until the program ends.
    *START.get_or_init(|| unsafe { mmap(std::ptr::null_mut(), GAP, 3, 0x4022, -1, 0) as u64 })
}

fn wholes(ty: &str, values: &[u32; 3]) -> Vec<u8> {
    let (n, one) = vector(ty);
    let size = match one {
        "float" => 4,
        "half" => 2,
        one => one.trim_start_matches('i').parse::<usize>().unwrap_or(64).div_ceil(8),
    };
    (0..n).flat_map(|i| (values[i.min(2)] as u64).to_le_bytes()[..size].to_vec()).collect()
}
