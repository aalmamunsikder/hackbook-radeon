//! The part of the made-up card that draws and calculates. It runs the shaders' real machine code with the interpreter of `shader`,
//! and does what stands around them on a real card (triangles to pixels, depth, blending) plainly, from the same registers.
//! It is a measuring tool: it shows whether orders, registers and shaders fit together, not whether a real card is fast or patient.
//! Differences that are known: depth and pictures with several samples stand in memory in an order of its own.
use crate::{reach::{Known, Reach}, registers::*};
use bench::{card::Card, wire::Pc, work};
use shader::{card::{Corners, Far, Memory, Program, Stop, Wave, LANES}, half, texture::{self, Shape, Texture}};
use std::{collections::HashMap, sync::atomic::{AtomicUsize, Ordering}, sync::{Arc, Mutex}, thread};

type Result<T> = std::result::Result<T, String>;

/// The registers at one moment: those of the shaders, of the picture, and the common ones.
struct State {
    shaders: Vec<u32>,
    picture: Vec<u32>,
    common: Vec<u32>,
}
impl State {
    fn new(card: &Card) -> State {
        let all = |from: u32, to: u32| (from..to).map(|register| card.peek(register)).collect();
        State { shaders: all(0x2c00, 0x2e80), picture: all(0xa000, 0xa3c0), common: all(0xc200, 0xc500) }
    }
    fn get(&self, register: u32) -> u32 {
        match register {
            0x2c00..0x2e80 => self.shaders[register as usize - 0x2c00],
            0xa000..0xa3c0 => self.picture[register as usize - 0xa000],
            _ => self.common[register as usize - 0xc200],
        }
    }
    fn bits(&self, register: u32, at: u32, n: u32) -> u32 {
        self.get(register) >> at & ((1u64 << n) - 1) as u32
    }
    fn float(&self, register: u32) -> f32 {
        f32::from_bits(self.get(register))
    }
    /// The address of a shader.
    fn code(&self, register: u32) -> u64 {
        ((self.get(register) as u64 | (self.get(register + 1) as u64 & 0xff) << 32) << 8) as i64 as u64
    }
    fn rect(&self, register: u32) -> [i32; 4] {
        let (a, b) = (self.get(register), self.get(register + 1));
        [a & 0x7fff, a >> 16 & 0x7fff, b & 0x7fff, b >> 16 & 0x7fff].map(|x| x as i32)
    }
}

#[derive(Default)]
pub struct Painter {
    known: Known,
    programs: HashMap<u64, (Vec<u8>, Arc<Program>)>,
    index: (u64, u32),
    instances: u32,
    indirect: u64,
    /// What went wrong already, to say each thing once.
    said: HashMap<String, u32>,
    /// How many draws, dispatches and pixels there were.
    pub done: [u64; 3],
}

#[derive(Clone, Debug, Default)]
struct Corner {
    place: [f32; 4],
    size: f32,
    layer: u32,
    port: usize,
    cuts: Vec<f32>,
    values: Vec<[u32; 4]>,
}

/// A triangle on its way to the screen.
struct Triangle {
    corners: Arc<Corners>,
    /// Each piece that is left after cutting: three places on the screen in 1/256 pixels, twice its size, and for each of them
    /// 1/w and how much of the second and third corner is in it, both divided by w.
    pieces: Vec<Piece>,
    front: bool,
    layer: u32,
    port: usize,
    limits: [i32; 4],
    /// Depth is moved by this.
    offset: f32,
}
struct Piece {
    at: [[i64; 2]; 3],
    area: i64,
    /// Per corner: z, 1/w, i/w, j/w, then i and j as they lie on the screen.
    values: [[f64; 6]; 3],
}

/// Four pixels of one triangle.
struct Four {
    triangle: usize,
    x: i32,
    y: i32,
    /// Covered samples of each pixel.
    cover: [u32; 4],
    /// Per pixel: z, 1/w, i, j, flat i, flat j.
    values: [[f32; 6]; 4],
}

/// Three corners of a rectangle that stands straight; the card finds the fourth.
const RECTANGLES: u32 = 17;

struct Target {
    picture: Texture,
    /// Where each part of a colour stands.
    order: [usize; 4],
    layer: i64,
    level: u32,
    blend: u32,
    mask: u32,
    export: u32,
}
struct Depth {
    z: Option<Texture>,
    stencil: Option<Texture>,
    layer: i64,
    level: u32,
}

fn fan(kind: u32, n: usize, last: bool) -> Vec<[usize; 3]> {
    match kind {
        1 => (0..n).map(|i| [i, i, i]).collect(),
        2 => (0..n / 2).map(|i| [2 * i, 2 * i + 1, 2 * i + 1]).collect(),
        3 => (1..n).map(|i| [i - 1, i, i]).collect(),
        5 => (2..n).map(|i| if last { [0, i - 1, i] } else { [i - 1, i, 0] }).collect(),
        6 => (2..n).map(|i| match (i % 2 == 0, last) {
            (true, _) => [i - 2, i - 1, i],
            (false, false) => [i - 2, i, i - 1],
            (false, true) => [i - 1, i - 2, i],
        }).collect(),
        _ => (0..n / 3).map(|i| [3 * i, 3 * i + 1, 3 * i + 2]).collect(),
    }
}

impl Painter {
    pub fn new() -> Painter {
        Painter { instances: 1, ..Default::default() }
    }

    fn program(&mut self, reach: &Reach, at: u64, settings: u32) -> Result<Arc<Program>> {
        if let Some((bytes, program)) = self.programs.get(&at) {
            if reach.bytes(at, bytes.len()).is_some_and(|now| now == *bytes) {
                return Ok(program.clone());
            }
        }
        let bytes = reach.some_bytes(at, 256 << 10);
        let program = Program::found(&bytes, at, settings);
        if program.is_empty() {
            return Err(format!("there is no shader at {at:x}"));
        }
        if std::env::var_os("PAINTER_CODE").is_some() {
            reach.say(&format!("CODE at {at:x}\n{}", program.told()));
        }
        let program = Arc::new(program);
        self.programs.insert(at, (bytes[..program.size().min(bytes.len())].to_vec(), program.clone()));
        Ok(program)
    }

    /// Runs `groups` groups of a kernel.
    fn dispatch(&mut self, card: &mut Card, groups: [u32; 3], how: u32, pc: &Pc) -> Result<()> {
        let state = State::new(card);
        self.known.fresh(card.life.epoch, card.life.user);
        let known = std::mem::take(&mut self.known);
        let reach = Reach::new(&known, card, pc);
        let end = self.calculate(&reach, &state, groups, how);
        drop(reach);
        self.known = known;
        end
    }

    fn calculate(&mut self, reach: &Reach, state: &State, groups: [u32; 3], how: u32) -> Result<()> {
        if how >> 15 & 1 == 0 {
            return Err("a kernel with 64 threads side by side".into());
        }
        let (first, second) = (state.get(CS_SETTINGS), state.get(CS_SETTINGS + 1));
        let program = self.program(reach, state.code(CS_CODE), first)?;
        let start = if how >> 2 & 1 == 1 { [0; 3] } else { [0, 1, 2].map(|i| state.get(CS_START + i)) };
        let size = [0, 1, 2].map(|i| state.get(CS_THREADS + i));
        let (full, rest) = (size.map(|n| (n & 0xffff).max(1)), size.map(|n| n >> 16));
        // counted in threads: the last group may be smaller
        let (groups, short) = if how >> 5 & 1 == 1 { ([0, 1, 2].map(|i| groups[i].div_ceil(full[i])), [0, 1, 2].map(|i| (groups[i] - 1) % full[i] + 1)) } else { (groups, if how >> 1 & 1 == 1 { rest } else { full }) };
        let total = groups.iter().map(|&n| n as u64).product::<u64>();
        self.done[1] += 1;
        let users = (second >> 1 & 31) as usize;
        let one = |number: u64| -> Result<()> {
            let group = [number % groups[0] as u64, number / groups[0] as u64 % groups[1] as u64, number / groups[0] as u64 / groups[1] as u64].map(|x| x as u32);
            let size = [0, 1, 2].map(|i| if group[i] + 1 == groups[i] { short[i] } else { full[i] });
            let threads = (0..size[2]).flat_map(|z| (0..size[1]).flat_map(move |y| (0..size[0]).map(move |x| x | y << 10 | z << 20))).collect::<Vec<_>>();
            let memory = Memory(Vec::new(), None, Some(reach));
            let mut shared = vec![0; (second >> 15 & 0x1ff) as usize * 512];
            let mut waves = threads.chunks(LANES).map(|threads| {
                let mut wave = Wave::new(&program, (u64::MAX >> (64 - threads.len())) as u32);
                (0..users).for_each(|i| wave.s[i] = state.get(CS_USER + i as u32));
                let mut at = users;
                for axis in 0..3 {
                    if second >> (7 + axis) & 1 == 1 {
                        wave.s[at] = start[axis] + group[axis];
                        at += 1;
                    }
                }
                threads.iter().enumerate().for_each(|(lane, &id)| wave.v[0][lane] = id);
                wave
            }).collect::<Vec<_>>();
            let mut ended = vec![false; waves.len()];
            while ended.iter().any(|end| !end) {
                for (wave, ended) in waves.iter_mut().zip(&mut ended).filter(|(_, ended)| !**ended) {
                    *ended = wave.run(&program, &memory, &mut shared)? == Stop::End;
                }
            }
            Ok(())
        };
        side_by_side(total, one)
    }

    fn draw(&mut self, card: &mut Card, indices: Vec<u32>, pc: &Pc) -> Result<()> {
        let state = State::new(card);
        self.known.fresh(card.life.epoch, card.life.user);
        let known = std::mem::take(&mut self.known);
        let reach = Reach::new(&known, card, pc);
        let end = self.paint(&reach, &state, &indices);
        drop(reach);
        self.known = known;
        end
    }

    fn indices(&mut self, card: &mut Card, base: u64, first: u32, count: u32, pc: &Pc) -> Result<Vec<u32>> {
        let kind = card.peek(INDEX_TYPE) & 3;
        let size = [2, 4, 1, 2][kind as usize];
        self.known.fresh(card.life.epoch, card.life.user);
        let known = std::mem::take(&mut self.known);
        let reach = Reach::new(&known, card, pc);
        let bytes = reach.bytes(base + first as u64 * size as u64, count as usize * size);
        drop(reach);
        self.known = known;
        let bytes = bytes.ok_or_else(|| format!("no indices at {base:x}"))?;
        Ok(bytes.chunks_exact(size).map(|one| one.iter().rev().fold(0, |all, &byte| all << 8 | byte as u32)).collect())
    }

    fn paint(&mut self, reach: &Reach, state: &State, indices: &[u32]) -> Result<()> {
        self.done[0] += 1;
        let stages = state.get(STAGES);
        if stages >> 13 & 1 == 0 || stages >> 5 & 1 == 1 || stages & 7 != 0 {
            return Err(format!("stages {stages:x} for the corners"));
        }
        if stages >> 22 & 1 == 0 {
            return Err("a vertex shader with 64 threads side by side".into());
        }
        let vertex = self.program(reach, state.code(ES_CODE), state.get(GS_SETTINGS))?;
        let targets = targets(state)?;
        let depth = depth(state)?;
        let wants_pixels = !targets.is_empty() || state.get(DEPTH_CONTROL) & 0x7 != 0 || state.get(COLOUR_EXPORT) == 0;
        let fragment = if state.code(PS_CODE) != 0 && wants_pixels { Some(self.program(reach, state.code(PS_CODE), state.get(PS_CODE + 2))?) } else { None };
        if fragment.is_some() && state.bits(PS_CONTROL, 15, 1) == 0 {
            return Err("a pixel shader with 64 threads side by side".into());
        }

        // which corners make which triangles
        let kind = state.get(PRIMITIVE) & 63;
        let last = state.bits(CULL, 19, 1) == 1;
        let mut shapes: Vec<[u32; 3]> = Vec::new();
        let restart = (state.get(RESTART_ON) & 1 == 1).then(|| state.get(RESTART) & [0xffff, !0, 0xff, 0xffff][state.get(INDEX_TYPE) as usize & 3]);
        for run in indices.split(|&index| Some(index) == restart) {
            shapes.extend(fan(kind, run.len(), last).iter().map(|three| three.map(|i| run[i])));
        }
        let mut groups: Vec<(u32, Vec<u32>, Vec<[usize; 3]>)> = Vec::new();
        for instance in 0..self.instances {
            let (mut corners, mut inside): (Vec<u32>, Vec<[usize; 3]>) = (Vec::new(), Vec::new());
            for shape in &shapes {
                let missing = (0..3).filter(|&i| !corners.contains(&shape[i]) && !shape[..i].contains(&shape[i])).count();
                if corners.len() + missing > LANES || inside.len() == LANES {
                    groups.push((instance, std::mem::take(&mut corners), std::mem::take(&mut inside)));
                }
                inside.push(shape.map(|index| corners.iter().position(|&one| one == index).unwrap_or_else(|| {
                    corners.push(index);
                    corners.len() - 1
                })));
            }
            if !inside.is_empty() {
                groups.push((instance, corners, inside));
            }
        }

        let (width, height, limits) = area(state, &targets, &depth);
        let samples = 1usize << state.bits(SAMPLES, 0, 3);
        let places = (0..samples).map(|i| {
            let word = state.get(SAMPLE_PLACES + i as u32 / 4) >> (8 * (i % 4));
            [word << 28, word << 24 & 0xf000_0000].map(|x| (x as i32 >> 28) as i64 * 16)
        }).collect::<Vec<_>>();
        let values = state.bits(PS_CONTROL, 0, 6);
        let needed = (0..values).map(|i| state.get(PS_VALUES + i) & 0x3f).filter(|&at| at < 0x20).map(|at| at + 1).max().unwrap_or(0);
        const AT_ONCE: usize = 64;
        for (round, some) in groups.chunks(AT_ONCE).enumerate() {
            let made: Mutex<Vec<Option<Vec<Triangle>>>> = Mutex::new((0..some.len()).map(|_| None).collect());
            side_by_side(some.len() as u64, |i| {
                let (instance, corners, inside) = &some[i as usize];
                let first = (round * AT_ONCE + i as usize) * LANES;
                let shapes = corners_of(reach, state, &vertex, i as u32, first as u32, *instance, corners, inside, needed, kind)?;
                let list = shapes.into_iter().filter_map(|(corners, whole)| triangle(state, corners, whole, limits, last)).collect();
                made.lock().unwrap()[i as usize] = Some(list);
                Ok(())
            })?;
            let triangles = made.into_inner().unwrap().into_iter().flatten().flatten().collect::<Vec<_>>();
            if triangles.is_empty() {
                continue;
            }
            // the picture in stripes: each thread of this PC has some of them, so nobody gets in another's way
            const STRIPE: i32 = 8;
            let pixels = AtomicUsize::new(0);
            side_by_side((height as u64).div_ceil(STRIPE as u64), |stripe| {
                let rows = [stripe as i32 * STRIPE, (stripe as i32 + 1) * STRIPE];
                let mut brush = Brush { reach, state, fragment: fragment.as_deref(), targets: &targets, depth: &depth, triangles: &triangles, places: &places, waiting: Vec::new(), pixels: 0 };
                for (number, triangle) in triangles.iter().enumerate() {
                    brush.fill(number, triangle, rows, width)?;
                }
                brush.flush()?;
                pixels.fetch_add(brush.pixels, Ordering::Relaxed);
                Ok(())
            })?;
            self.done[2] += pixels.into_inner() as u64;
        }
        Ok(())
    }

    fn act(&mut self, card: &mut Card, order: u32, head: u32, w: &[u32], pc: &Pc) -> Result<bool> {
        let long = |i: usize| w[i] as u64 | (w[i + 1] as u64) << 32;
        match order {
            // two registers' places in one word, then their values
            0xb9 | 0xbb | 0xbd | 0xb8 | 0xba => {
                let base = if matches!(order, 0xb8 | 0xb9) { 0xa000 } else { 0x2c00 };
                if matches!(order, 0xb8 | 0xba) {
                    w.chunks_exact(2).for_each(|two| card.set_register(base + (two[0] & 0xffff), two[1], pc));
                } else {
                    for three in w[1..].chunks_exact(3) {
                        card.set_register(base + (three[0] & 0xffff), three[1], pc);
                        card.set_register(base + (three[0] >> 16), three[2], pc);
                    }
                }
            }
            0x9b | 0x7a => {
                let base = if order == 0x9b { 0x2c00 } else { 0xc000 };
                w[1..].iter().enumerate().for_each(|(i, &value)| card.set_register(base + (w[0] & 0xffff) + i as u32, value, pc));
            }
            0x2f => self.instances = w[0],
            0x2a => card.set_register(INDEX_TYPE, w[0], pc),
            0x26 => self.index.0 = long(0),
            0x13 => self.index.1 = w[0],
            0x11 => self.indirect = long(1),
            0x2d => {
                let indices = (0..w[0]).collect();
                self.draw(card, indices, pc)?;
            }
            0x27 => {
                let indices = self.indices(card, long(1), 0, w[3], pc)?;
                self.draw(card, indices, pc)?;
            }
            0x35 => {
                let indices = self.indices(card, self.index.0, w[1], w[2], pc)?;
                self.draw(card, indices, pc)?;
            }
            0x15 => self.dispatch(card, [w[0], w[1], w[2]], w[3], pc)?,
            0x16 => {
                let bytes = card.fetch(&bench::life::GRAPHICS, self.indirect + w[0] as u64, 12, pc).ok_or("no sizes for a kernel")?;
                let size = [0, 4, 8].map(|at| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()));
                self.dispatch(card, size, w[1], pc)?;
            }
            0x50 => {
                let size = w[5] as usize & 0x3ff_ffff;
                let (from, to) = (w[0] >> 29 & 3, w[0] >> 20 & 3);
                let data = match from {
                    2 => Some(w[1].to_le_bytes().repeat(size.div_ceil(4))),
                    _ if to == 2 => None, // only warms the cache
                    _ => card.fetch(&bench::life::GRAPHICS, long(1), size, pc),
                };
                if let Some(data) = data.filter(|_| to != 2 && size > 0) {
                    card.store(&bench::life::GRAPHICS, long(3), &data[..size], pc);
                }
            }
            _ => return Ok(false),
        }
        let _ = head;
        Ok(true)
    }
}

impl work::Painter for Painter {
    fn order(&mut self, card: &mut Card, order: u32, head: u32, words: &[u32], pc: &Pc) -> bool {
        match self.act(card, order, head, words, pc) {
            Ok(known) => known,
            Err(why) => {
                let times = self.said.entry(why.clone()).or_default();
                *times += 1;
                if *times <= 3 {
                    card.say(&format!("PAINTER: {why}"));
                    card.trouble.push(why);
                }
                true
            }
        }
    }
}

/// Does `one` for each number below `count`, on all processors. The first mistake ends it.
fn side_by_side(count: u64, one: impl Fn(u64) -> Result<()> + Sync) -> Result<()> {
    let workers = thread::available_parallelism().map_or(1, |n| n.get()).min(count as usize);
    if workers <= 1 {
        return (0..count).try_for_each(one);
    }
    let (next, wrong) = (AtomicUsize::new(0), Mutex::new(None));
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let number = next.fetch_add(1, Ordering::Relaxed) as u64;
                if number >= count {
                    break;
                }
                if let Err(why) = one(number) {
                    next.store(count as usize, Ordering::Relaxed);
                    *wrong.lock().unwrap() = Some(why);
                    break;
                }
            });
        }
    });
    wrong.into_inner().unwrap().map_or(Ok(()), Err)
}

/// The pictures that get colours.
fn targets(state: &State) -> Result<Vec<Option<Target>>> {
    let mut all = Vec::new();
    if state.bits(COLOUR_CONTROL, 4, 3) == 0 {
        return Ok(all);
    }
    for i in 0..8 {
        let r = COLOUR + 15 * i;
        let mask = state.bits(TARGET_MASK, 4 * i, 4) & state.bits(SHADER_MASK, 4 * i, 4);
        let (info, export) = (state.get(r + 4), state.bits(COLOUR_EXPORT, 4 * i, 4));
        if mask == 0 || info & 31 == 0 || export == 0 {
            all.push(None);
            continue;
        }
        let (size, kind, view) = (state.get(COLOUR_SIZE + i), state.get(COLOUR_KIND + i), state.get(r + 3));
        let format = colour_format(info & 31, info >> 8 & 7).ok_or_else(|| format!("a picture with colours of kind {:x}, {}", info & 31, info >> 8 & 7))?;
        let samples = state.bits(r + 5, 0, 2);
        let picture = Texture {
            base: (state.get(r) as u64 | (state.get(COLOUR_HIGH + i) as u64 & 0xff) << 32) << 8,
            size: [(size >> 14 & 0x3fff) + 1, (size & 0x3fff) + 1, (kind & 0x1fff) + 1],
            levels: if samples > 0 { samples + 1 } else { (size >> 28) + 1 },
            format,
            shape: if samples > 0 { Shape::D2ArraySamples } else if kind >> 24 & 3 == 2 { Shape::D3 } else { Shape::D2Array },
            swizzle: [4, 5, 6, 7],
            row: 0,
            first: 0,
            most: if samples > 0 { samples + 1 } else { (size >> 28) + 1 },
            under: 0,
        };
        let order = match (info >> 11 & 3, texture::format(format).map_or(4, |(bits, _)| bits.len())) {
            (0, _) => [0, 1, 2, 3],
            (1, 4) => [2, 1, 0, 3],
            (2, 4) => [3, 2, 1, 0],
            (3, 4) => [3, 0, 1, 2],
            (1, 2) => [0, 3, 1, 2],
            (2, 2) => [1, 0, 2, 3],
            (3, 2) => [3, 0, 1, 2],
            (3, 1) => [3, 0, 1, 2],
            (1, 1) => [1, 0, 2, 3],
            (2, 1) => [2, 0, 1, 3],
            other => return Err(format!("colours in the order {other:?}")),
        };
        all.push(Some(Target { picture, order, layer: (view & 0x1fff) as i64, level: view >> 26 & 15, blend: state.get(BLEND + i), mask, export }));
    }
    while all.last().is_some_and(Option::is_none) {
        all.pop();
    }
    Ok(all)
}

/// The number that a picture for shaders has for the same bits.
fn colour_format(bits: u32, kind: u32) -> Option<u32> {
    Some(match (bits, kind) {
        (1, 0) => 1,
        (1, 4) => 5,
        (2, 0) => 7,
        (2, 4) => 11,
        (2, 7) => 13,
        (3, 0) => 14,
        (3, 1) => 15,
        (3, 4) => 18,
        (4, 4) => 20,
        (4, 5) => 21,
        (4, 7) => 22,
        (1, 1) => 2,
        (1, 5) => 6,
        (2, 1) => 8,
        (2, 5) => 12,
        (3, 5) => 19,
        (5, 0) => 23,
        (5, 1) => 24,
        (5, 4) => 27,
        (5, 5) => 28,
        (5, 7) => 29,
        (6, 7) => 30,
        (8 | 9, 0) => 36,
        (8 | 9, 4) => 40,
        (10, 0) => 42,
        (10, 1) => 43,
        (10, 4) => 46,
        (10, 5) => 47,
        (10, 6) => 66,
        (11, 4) => 48,
        (11, 5) => 49,
        (11, 7) => 50,
        (12, 0) => 51,
        (12, 1) => 52,
        (12, 4) => 55,
        (12, 5) => 56,
        (12, 7) => 57,
        (14, 4) => 61,
        (14, 5) => 62,
        (14, 7) => 63,
        (16, 0) => 68,
        _ => return None,
    })
}

fn depth(state: &State) -> Result<Depth> {
    let (info, view, size) = (state.get(Z_INFO), state.get(DEPTH_VIEW), state.get(DEPTH_SIZE));
    let samples = info >> 2 & 3;
    let make = |low: u32, high: u32, format: u32| Texture {
        base: (state.get(low) as u64 | (state.get(high) as u64 & 0xff) << 32) << 8,
        size: [(size & 0x3fff) + 1, (size >> 16 & 0x3fff) + 1, (view >> 13 & 0x7ff) + 1],
        levels: if samples > 0 { samples + 1 } else { (info >> 16 & 15) + 1 },
        format,
        shape: if samples > 0 { Shape::D2ArraySamples } else { Shape::D2Array },
        swizzle: [4, 5, 6, 7],
        row: 0,
        first: 0,
        most: if samples > 0 { samples + 1 } else { (info >> 16 & 15) + 1 },
        under: 0,
    };
    let z = match info & 3 {
        0 => None,
        1 => Some(make(Z_BASE, Z_BASE_HIGH, 7)),
        3 => Some(make(Z_BASE, Z_BASE_HIGH, 22)),
        _ => return Err("depth with 24 bits".into()),
    };
    let stencil = (state.get(STENCIL_INFO) & 1 == 1).then(|| make(STENCIL_BASE, STENCIL_BASE_HIGH, 5));
    Ok(Depth { z, stencil, layer: (view & 0x7ff) as i64, level: view >> 26 & 15 })
}

/// How far drawing can reach: the size of the pictures, and the limits that hold for everything.
fn area(state: &State, targets: &[Option<Target>], depth: &Depth) -> (i32, i32, [i32; 4]) {
    let mut limits = [0, 0, 16384, 16384];
    let sizes = targets.iter().flatten().map(|t| t.picture.extent(t.level)).chain(depth.z.iter().chain(&depth.stencil).map(|t| t.extent(depth.level)));
    let clip = |limits: &mut [i32; 4], other: [i32; 4]| {
        *limits = [limits[0].max(other[0]), limits[1].max(other[1]), limits[2].min(other[2]), limits[3].min(other[3])];
    };
    sizes.for_each(|size| clip(&mut limits, [0, 0, size[0] as i32, size[1] as i32]));
    for register in [SCREEN_SCISSOR, WINDOW_SCISSOR, GENERIC_SCISSOR] {
        clip(&mut limits, state.rect(register));
    }
    (limits[2].max(0), limits[3].max(0), limits)
}

/// Runs the vertex shader for up to 32 corners, and collects what it hands over.
#[allow(clippy::too_many_arguments)]
fn corners_of(reach: &Reach, state: &State, program: &Program, slot: u32, first: u32, instance: u32, corners: &[u32], inside: &[[usize; 3]], needed: u32, kind: u32) -> Result<Vec<([Corner; 3], u32)>> {
    let mut wave = Wave::new(program, !0);
    let far = slot * 32; // in pieces of 512 bytes: room for 32 values
    wave.s[2] = (corners.len() as u32) << 12 | (inside.len() as u32) << 22;
    wave.s[3] = corners.len() as u32 | (inside.len() as u32) << 8;
    wave.s[5] = far;
    let second = state.get(GS_SETTINGS + 1);
    let users = (second >> 1 & 31 | (second >> 27 & 1) << 5) as usize;
    (0..users).for_each(|i| wave.s[8 + i] = state.get(GS_USER + i as u32));
    let ready = state.bits(STAGES, 25, 1) == 1;
    for (lane, three) in inside.iter().enumerate() {
        let [a, b, c] = three.map(|i| i as u32);
        (wave.v[0][lane], wave.v[1][lane]) = if ready { (a | b << 10 | c << 20, 0) } else { (a | b << 16, c) };
        wave.v[2][lane] = first + lane as u32;
        wave.v[3][lane] = 0;
    }
    for (lane, &corner) in corners.iter().enumerate() {
        wave.v[5][lane] = corner.wrapping_add(state.get(FIRST_INDEX));
        wave.v[8][lane] = instance;
    }
    let memory = Memory(Vec::new(), None, Some(reach));
    let mut shared = vec![0; (second >> 19 & 0xff) as usize * 512 + 8192];
    if wave.run(program, &memory, &mut shared)? != Stop::End {
        return Err("a vertex shader that waits for others".into());
    }
    let (count, count_shapes) = wave.messages.first().map_or((0, 0), |&m| ((m & 0x1ff) as usize, (m >> 12 & 0x1ff) as usize));
    let mut all = vec![Corner::default(); count.min(LANES)];
    let controls = state.get(VS_OUT);
    let mut shapes = Vec::new();
    // the further positions come in a fixed order, without gaps
    let extra = [controls >> 21 & 1 == 1, controls >> 22 & 1 == 1, controls >> 23 & 1 == 1];
    let extra = (0..3).filter(|&i| extra[i]).collect::<Vec<_>>();
    for export in &wave.exports {
        let lanes = (0..LANES).filter(|lane| export.threads >> lane & 1 == 1);
        if export.target == "prim" {
            for lane in lanes.filter(|&lane| lane < count_shapes) {
                let word = export.words[lane][0];
                if word >> 31 == 0 {
                    shapes.push([word & 0x1ff, word >> 10 & 0x1ff, word >> 20 & 0x1ff].map(|i| i as usize));
                }
            }
            continue;
        }
        let Some(number) = export.target.strip_prefix("pos").and_then(|n| n.parse::<usize>().ok()) else { return Err(format!("a vertex shader that hands over {}", export.target)) };
        let there = all.len();
        for lane in lanes.filter(|&lane| lane < there) {
            let four = export.words[lane];
            let corner = &mut all[lane];
            match number.checked_sub(1).map(|i| extra.get(i).copied()) {
                None => corner.place = four.map(f32::from_bits),
                Some(Some(0)) => {
                    corner.size = f32::from_bits(four[0]);
                    if controls >> 18 & 1 == 1 { corner.layer = four[2] & 0x1fff }
                    if controls >> 19 & 1 == 1 { corner.port = (four[2] >> 16 & 15) as usize }
                }
                Some(Some(i)) => {
                    corner.cuts.resize(8, 0.0);
                    (0..4).for_each(|j| corner.cuts[(i - 1) * 4 + j] = f32::from_bits(four[j]));
                }
                Some(None) => {}
            }
        }
    }
    // the values for the pixel shader stand in memory: 16 bytes of each of 32 corners side by side
    let base = (state.get(VALUES_BASE) as u64) << 16 | (far as u64) << 9;
    if needed > 0 {
        let bytes = reach.bytes(base, needed as usize * 16 * LANES).ok_or("no memory for the corners' values")?;
        for (lane, corner) in all.iter_mut().enumerate() {
            corner.values = (0..needed as usize).map(|i| {
                let at = (i * LANES + lane) * 16;
                [0, 4, 8, 12].map(|j| u32::from_le_bytes(bytes[at + j..at + j + 4].try_into().unwrap()))
            }).collect();
        }
    }
    for shape in &shapes {
        if shape.iter().any(|&i| i >= all.len()) {
            return Err("a triangle with a corner that isn't there".into());
        }
    }
    Ok(shapes.into_iter().map(|three| (three.map(|i| all[i].clone()), kind)).collect())
}

/// Puts a triangle on the screen: cut at the edges of what can be seen, and turned into pixels. None: nothing of it is left.
fn triangle(state: &State, corners: [Corner; 3], kind: u32, limits: [i32; 4], last: bool) -> Option<Triangle> {
    let from = if last { 2 } else { 0 };
    let (layer, port) = (corners[from].layer, corners[from].port);
    let at = PORT + 6 * port as u32;
    let [xs, xo, ys, yo, zs, zo] = [0, 1, 2, 3, 4, 5].map(|i| state.float(at + i) as f64);
    let clip = state.get(CLIP);
    let out = state.get(VS_OUT);
    let place = |c: &Corner| c.place.map(|x| x as f64);
    // distances from the planes that cut: positive is inside
    let mut planes: Vec<[f64; 3]> = Vec::new();
    let how = state.get(TRANSFORM);
    // a shader can also say where on the screen a corner is, already divided
    let ready = how >> 8 & 1 == 1;
    let all = [place(&corners[0]), place(&corners[1]), place(&corners[2])];
    let (xs, xo, ys, yo) = if ready || how & 15 == 0 { (1.0, 0.0, 1.0, 0.0) } else { (xs, xo, ys, yo) };
    let (zs, zo) = if how >> 4 & 3 == 0 { (1.0, 0.0) } else { (zs, zo) };
    if all.iter().flatten().any(|x| x.is_nan()) {
        return None;
    }
    let mut plane = |distance: &dyn Fn(usize) -> f64| planes.push([0, 1, 2].map(distance));
    if clip >> 16 & 1 == 0 && !ready {
        if clip >> 26 & 1 == 0 {
            plane(&|i| if clip >> 19 & 1 == 1 { all[i][2] } else { all[i][2] + all[i][3] });
        }
        if clip >> 27 & 1 == 0 {
            plane(&|i| all[i][3] - all[i][2]);
        }
        plane(&|i| all[i][3] - 1e-6);
        // far outside of the picture the whole numbers would run over
        for (axis, scale, offset) in [(0, xs, xo), (1, ys, yo)] {
            let far = (30000.0 + offset.abs()) / scale.abs().max(1e-6);
            plane(&|i| all[i][3] * far - all[i][axis]);
            plane(&|i| all[i][3] * far + all[i][axis]);
        }
    }
    for i in 0..8 {
        if out >> i & 1 == 1 {
            plane(&|c| corners[c].cuts.get(i).copied().unwrap_or(0.0) as f64);
        }
        if out >> (8 + i) & 1 == 1 && corners.iter().all(|c| c.cuts.get(i).copied().unwrap_or(0.0) < 0.0) {
            return None;
        }
    }
    // a polygon in shares of the three corners
    let mut polygon: Vec<[f64; 3]> = if kind == 1 || kind == 2 || kind == 3 { Vec::new() } else { vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] };
    let screen = |share: &[f64; 3]| -> ([f64; 2], [f64; 6]) {
        let p = [0, 1, 2, 3].map(|k| share[0] * all[0][k] + share[1] * all[1][k] + share[2] * all[2][k]);
        let w = if ready { 1.0 } else { 1.0 / p[3] };
        ([p[0] * w * xs + xo, p[1] * w * ys + yo], [p[2] * w * zs + zo, w, share[1] * w, share[2] * w, 0.0, 0.0])
    };
    let mut quads: Vec<[([f64; 2], [f64; 6]); 3]> = Vec::new();
    if polygon.is_empty() {
        // points and lines become two triangles
        if planes.iter().any(|d| d[0] < 0.0 && d[1] < 0.0) || kind == 1 && planes.iter().any(|d| d[0] < 0.0) {
            return None;
        }
        let (mut a, mut b) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        for d in &planes {
            let (x, y) = (a[0] * d[0] + a[1] * d[1], b[0] * d[0] + b[1] * d[1]);
            if x < 0.0 && y < 0.0 { return None; }
            let t = x / (x - y);
            let middle = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, 0.0];
            if x < 0.0 { a = middle } else if y < 0.0 { b = middle }
        }
        let (p, q) = (screen(&a), screen(&b));
        let (dx, dy, wide) = if kind == 1 {
            let size = if out >> 16 & 1 == 1 { corners[0].size as f64 } else { state.bits(POINT_SIZE, 0, 16) as f64 / 8.0 };
            (size / 2.0, 0.0, size / 2.0)
        } else {
            let wide = (state.bits(LINE_WIDTH, 0, 16) as f64 / 8.0).max(1.0) / 2.0;
            if (q.0[0] - p.0[0]).abs() >= (q.0[1] - p.0[1]).abs() { (0.0, wide, 0.0) } else { (wide, 0.0, 0.0) }
        };
        let moved = |p: &([f64; 2], [f64; 6]), x: f64, y: f64| ([p.0[0] + x, p.0[1] + y], p.1);
        let four = if kind == 1 { [moved(&p, -dx, -wide), moved(&p, dx, -wide), moved(&p, dx, wide), moved(&p, -dx, wide)] } else { [moved(&p, -dx, -dy), moved(&q, -dx, -dy), moved(&q, dx, dy), moved(&p, dx, dy)] };
        quads.push([four[0], four[1], four[2]]);
        quads.push([four[0], four[2], four[3]]);
    } else {
        for d in &planes {
            if d.iter().all(|&x| x >= 0.0) {
                continue;
            }
            let distance = |share: &[f64; 3]| share[0] * d[0] + share[1] * d[1] + share[2] * d[2];
            let mut next = Vec::new();
            for (i, one) in polygon.iter().enumerate() {
                let other = &polygon[(i + 1) % polygon.len()];
                let (a, b) = (distance(one), distance(other));
                if a >= 0.0 {
                    next.push(*one);
                }
                if (a >= 0.0) != (b >= 0.0) {
                    let t = a / (a - b);
                    next.push([0, 1, 2].map(|k| one[k] + (other[k] - one[k]) * t));
                }
            }
            polygon = next;
            if polygon.len() < 3 {
                return None;
            }
        }
        let points = polygon.iter().map(screen).collect::<Vec<_>>();
        (2..points.len()).for_each(|i| quads.push([points[0], points[i - 1], points[i]]));
        if kind == RECTANGLES {
            quads.push([points[1], screen(&[-1.0, 1.0, 1.0]), points[2]]);
        }
    }
    let mut pieces = Vec::new();
    let mut turn = 0i64;
    let mut steep = 0.0f64;
    for three in quads {
        let at = three.map(|p| p.0.map(|x| (x * 256.0).round_ties_even() as i64));
        let area = (at[1][0] - at[0][0]) * (at[2][1] - at[0][1]) - (at[2][0] - at[0][0]) * (at[1][1] - at[0][1]);
        if area == 0 {
            continue;
        }
        turn += area.signum();
        let mut values = three.map(|p| p.1);
        values.iter_mut().for_each(|v| (v[4], v[5]) = (v[2] / v[1], v[3] / v[1]));
        // how fast depth changes from pixel to pixel
        let z = |i: usize| values[i][0] - values[0][0];
        let d = |i: usize, k: usize| (at[i][k] - at[0][k]) as f64 / 256.0;
        let whole = area as f64 / 65536.0;
        steep = steep.max(((z(1) * d(2, 1) - z(2) * d(1, 1)) / whole).abs()).max(((z(2) * d(1, 0) - z(1) * d(2, 0)) / whole).abs());
        pieces.push(Piece { at, area, values });
    }
    if pieces.is_empty() {
        return None;
    }
    // y goes down: a positive area is clockwise
    let how = state.get(CULL);
    let front = kind < 4 || (turn > 0) == (how >> 2 & 1 == 1);
    if kind >= 4 && kind != RECTANGLES && (front && how & 1 == 1 || !front && how >> 1 & 1 == 1) {
        return None;
    }
    let mut offset = 0.0;
    if how >> if front { 11 } else { 12 } & 1 == 1 {
        let r = OFFSET_CLAMP + 1 + if front { 0 } else { 2 };
        // the slope counts in 1/16 pixels; the fixed part in the smallest steps of the depth
        let far = pieces.iter().flat_map(|p| p.values.iter().map(|v| v[0].abs())).fold(0.0, f64::max);
        let unit = if state.get(Z_INFO) & 3 == 1 { 1.0 / 65536.0 } else { 2f64.powi(((far as f32).to_bits() >> 23) as i32 - 127 - 23) };
        offset = steep * state.float(r) as f64 / 16.0 + state.float(r + 1) as f64 * unit;
        let limit = state.float(OFFSET_CLAMP) as f64;
        offset = if limit > 0.0 { offset.min(limit) } else if limit < 0.0 { offset.max(limit) } else { offset };
    }
    // what the pixel shader gets, in its own order
    let values = (0..state.bits(PS_CONTROL, 0, 6)).map(|i| {
        let how = state.get(PS_VALUES + i);
        let number = (how & 0x3f) as usize;
        let three = if number >= 0x20 {
            let (rest, last) = [(0f32, 0f32), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0)][(how >> 8 & 3) as usize];
            [[rest, rest, rest, last].map(f32::to_bits); 3]
        } else if how >> 10 & 1 == 1 {
            [corners[from].values[number]; 3]
        } else {
            [0, 1, 2].map(|c| corners[c].values[number])
        };
        [0, 1, 2, 3].map(|word| [0, 1, 2].map(|c: usize| three[c][word]))
    }).collect::<Vec<_>>();
    let own = state.rect(PORT_SCISSOR + 2 * port as u32);
    let limits = [limits[0].max(own[0]), limits[1].max(own[1]), limits[2].min(own[2]), limits[3].min(own[3])];
    Some(Triangle { corners: Arc::new(values), pieces, front, layer, port, limits, offset: offset as f32 })
}

/// One of this PC's threads at work on some rows of the picture.
struct Brush<'a> {
    reach: &'a dyn Far,
    state: &'a State,
    fragment: Option<&'a Program>,
    targets: &'a [Option<Target>],
    depth: &'a Depth,
    triangles: &'a [Triangle],
    /// Where the samples stand in a pixel, in 1/256 of it from its middle.
    places: &'a [[i64; 2]],
    waiting: Vec<Four>,
    pixels: usize,
}

impl Brush<'_> {
    /// Finds a triangle's pixels in some rows, four by four.
    fn fill(&mut self, number: usize, triangle: &Triangle, rows: [i32; 2], _width: i32) -> Result<()> {
        let [left, top, right, bottom] = triangle.limits;
        for piece in &triangle.pieces {
            // turned so that the inside is on the positive side
            let (at, values, area) = if piece.area > 0 { (piece.at, [0, 1, 2], piece.area) } else { ([piece.at[0], piece.at[2], piece.at[1]], [0, 2, 1], -piece.area) };
            let small = |k: usize| at.iter().map(|p| p[k]).min().unwrap();
            let large = |k: usize| at.iter().map(|p| p[k]).max().unwrap();
            let (x0, x1) = (((small(0) >> 8) as i32 - 1).max(left), ((large(0) >> 8) as i32 + 2).min(right));
            let (y0, y1) = (((small(1) >> 8) as i32 - 1).max(top).max(rows[0]), ((large(1) >> 8) as i32 + 2).min(bottom).min(rows[1]));
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            // edge i lies across from corner i
            let edges = [0, 1, 2].map(|i| {
                let (p, q) = (at[(i + 1) % 3], at[(i + 2) % 3]);
                let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
                // pixels exactly on an edge belong to the triangle whose left or upper edge it is
                (dx, dy, p, if dy < 0 || dy == 0 && dx > 0 { 0 } else { 1 })
            });
            let edge = |i: usize, x: i64, y: i64| {
                let (dx, dy, p, _) = edges[i];
                dx * (y - p[1]) - dy * (x - p[0])
            };
            let whole = 1.0 / area as f64;
            for y in (y0 & !1..y1).step_by(2) {
                let mut x = x0 & !1;
                while x < x1 {
                    let mut cover = [0u32; 4];
                    for (i, cover) in cover.iter_mut().enumerate() {
                        let (px, py) = (x + (i as i32 & 1), y + (i as i32 >> 1));
                        if px < left || px >= right || py < top || py >= bottom {
                            continue;
                        }
                        let middle = [(px as i64) * 256 + 128, (py as i64) * 256 + 128];
                        for (s, place) in self.places.iter().enumerate() {
                            let (sx, sy) = (middle[0] + place[0], middle[1] + place[1]);
                            if (0..3).all(|e| edge(e, sx, sy) >= edges[e].3) {
                                *cover |= 1 << s;
                            }
                        }
                    }
                    if cover.iter().any(|&c| c != 0) {
                        let all = [0, 1, 2, 3].map(|i: i64| {
                            let (sx, sy) = ((x as i64 + (i & 1)) * 256 + 128, (y as i64 + (i >> 1)) * 256 + 128);
                            self.values(piece, values, whole, [edge(0, sx, sy), edge(1, sx, sy), edge(2, sx, sy)])
                        });
                        self.add(Four { triangle: number, x, y, cover, values: all }, triangle)?;
                    }
                    x += 2;
                }
            }
        }
        Ok(())
    }

    fn values(&self, piece: &Piece, order: [usize; 3], whole: f64, edges: [i64; 3]) -> [f32; 6] {
        let mut all = [0f64; 6];
        for k in 0..3 {
            let share = edges[k] as f64 * whole;
            (0..6).for_each(|i| all[i] += share * piece.values[order[k]][i]);
        }
        let w = 1.0 / all[1];
        [all[0] as f32, all[1] as f32, (all[2] * w) as f32, (all[3] * w) as f32, all[4] as f32, all[5] as f32]
    }

    /// Whether depth can be looked at before the pixel shader runs.
    fn early(&self) -> bool {
        let how = self.state.get(DB_SHADER);
        how >> 12 & 1 == 1 || how & 1 == 0 && how >> 6 & 1 == 0 && how >> 8 & 1 == 0 && how >> 10 & 1 == 0
    }

    fn add(&mut self, mut four: Four, triangle: &Triangle) -> Result<()> {
        let mask = self.state.get(SAMPLE_MASK) & 0xffff;
        four.cover = four.cover.map(|cover| cover & mask);
        if self.early() {
            for i in 0..4 {
                four.cover[i] = self.test(&four, triangle, i, four.cover[i], None, None);
            }
        }
        if four.cover.iter().all(|&c| c == 0) {
            return Ok(());
        }
        self.pixels += four.cover.iter().filter(|&&c| c != 0).count();
        self.waiting.push(four);
        if self.waiting.len() == LANES / 4 { self.flush() } else { Ok(()) }
    }

    fn read(&self, picture: &Texture, x: i32, y: i32, layer: i64, level: u32) -> Option<*mut u8> {
        let far = picture.place(x as i64, y as i64, layer, level)?;
        self.reach.reach(far).map(|(place, _)| place)
    }

    /// Depth and stencil for one pixel: which of its samples stay.
    fn test(&self, four: &Four, triangle: &Triangle, i: usize, cover: u32, given: Option<f32>, reference: Option<u32>) -> u32 {
        let how = self.state.get(DEPTH_CONTROL);
        let (x, y) = (four.x + (i as i32 & 1), four.y + (i as i32 >> 1));
        let (tests_z, tests_stencil) = (how >> 1 & 1 == 1 && self.depth.z.is_some(), how & 1 == 1 && self.depth.stencil.is_some());
        if !tests_z && !tests_stencil || cover == 0 {
            return cover;
        }
        let layer = self.depth.layer + triangle.layer as i64;
        let compare = |kind: u32, a: f32, b: f32| match kind & 7 { 0 => false, 1 => a < b, 2 => a == b, 3 => a <= b, 4 => a > b, 5 => a != b, 6 => a >= b, _ => true };
        let mut stays = 0;
        let v = &four.values;
        let slope = [v[1][0] - v[0][0], v[2][0] - v[0][0]];
        for s in (0..self.places.len()).filter(|s| cover >> s & 1 == 1) {
            let level = if self.places.len() > 1 { s as u32 } else { self.depth.level };
            let place = self.places[s];
            let limits = PORT_DEPTH + 2 * triangle.port as u32;
            let z = given.unwrap_or_else(|| v[i][0] + slope[0] * place[0] as f32 / 256.0 + slope[1] * place[1] as f32 / 256.0 + triangle.offset).clamp(self.state.float(limits), self.state.float(limits + 1));
            let there = self.depth.z.as_ref().filter(|_| tests_z).and_then(|picture| self.read(picture, x, y, layer, level));
            let small = self.depth.z.as_ref().is_some_and(|z| z.format == 7);
            // SAFETY: `read` gave the place of a whole pixel, and only this thread works on this row.
            let good = there.is_none_or(|there| unsafe {
                if small { compare(how >> 4, (z.clamp(0.0, 1.0) * 65535.0).round_ties_even(), (there as *const u16).read_unaligned() as f32) } else { compare(how >> 4, z, (there as *const f32).read_unaligned()) }
            });
            let mut held = true;
            if let Some(place) = self.depth.stencil.as_ref().filter(|_| tests_stencil).and_then(|picture| self.read(picture, x, y, layer, level)) {
                let back = !triangle.front && how >> 7 & 1 == 1;
                let words = self.state.get(STENCIL_REF + back as u32);
                let (value, mask, write) = (reference.unwrap_or(words) & 0xff, words >> 8 & 0xff, words >> 16 & 0xff);
                let step = words >> 24;
                let old = unsafe { place.read() } as u32;
                held = compare(how >> if back { 20 } else { 8 }, (value & mask) as f32, (old & mask) as f32);
                let act = self.state.get(STENCIL_CONTROL) >> if back { 12 } else { 0 } >> if !held { 0 } else if good { 4 } else { 8 } & 15;
                let new = match act {
                    0 => old,
                    1 => 0,
                    2 => 0xff,
                    3 => value,
                    4 => step,
                    5 => (old + step).min(255),
                    6 => old.saturating_sub(step),
                    7 => !old,
                    8 => old + step,
                    9 => old.wrapping_sub(step),
                    10 => old & step,
                    11 => old | step,
                    12 => old ^ step,
                    13 => !(old & step),
                    14 => !(old | step),
                    _ => !(old ^ step),
                };
                unsafe { place.write((old & !write | new & write) as u8) };
            }
            if good && held {
                stays |= 1 << s;
                if let Some(there) = there.filter(|_| how >> 2 & 1 == 1) {
                    unsafe {
                        if small { (there as *mut u16).write_unaligned((z.clamp(0.0, 1.0) * 65535.0).round_ties_even() as u16) } else { (there as *mut f32).write_unaligned(z) }
                    }
                }
            }
        }
        stays
    }

    /// Runs the pixel shader for all that wait, and mixes their colours in.
    fn flush(&mut self) -> Result<()> {
        let waiting = std::mem::take(&mut self.waiting);
        if waiting.is_empty() {
            return Ok(());
        }
        let Some(program) = self.fragment else {
            if !self.early() {
                for four in &waiting {
                    (0..4).for_each(|i| { self.test(four, &self.triangles[four.triangle], i, four.cover[i], None, None); });
                }
            }
            return Ok(());
        };
        let state = self.state;
        let each = self.places.len() > 1 && state.bits(PS_LAYOUT, 0, 1) == 1 && state.bits(PS_ENABLED, 0, 1) | state.bits(PS_ENABLED, 4, 1) == 1;
        // a shader that looks at each sample runs once for each
        for sample in 0..if each { self.places.len() } else { 1 } {
            let covers = waiting.iter().map(|four| four.cover.map(|c| if each { c & 1 << sample } else { c })).collect::<Vec<_>>();
            let exec = covers.iter().flatten().enumerate().fold(0u32, |all, (lane, &c)| all | ((c != 0) as u32) << lane);
            if exec == 0 {
                continue;
            }
            let mut wave = Wave::new(program, exec);
            let users = (state.get(PS_CODE + 3) >> 1 & 31) as usize;
            (0..users).for_each(|i| wave.s[i] = state.get(PS_USER + i as u32));
            wave.s[users] = 0;
            wave.corners = waiting.iter().map(|four| self.triangles[four.triangle].corners.clone()).collect();
            wave.corners.resize(LANES / 4, wave.corners[0].clone());
            let layout = state.get(PS_LAYOUT);
            for (lane, (four, i)) in waiting.iter().flat_map(|four| (0..4).map(move |i| (four, i))).enumerate() {
                let v = &four.values;
                let triangle = &self.triangles[four.triangle];
                let place = if each { self.places[sample] } else { [0, 0] };
                // the values at a sample next to the middle of the pixel
                let moved = |k: usize| v[i][k] + (v[1][k] - v[0][k]) * place[0] as f32 / 256.0 + (v[2][k] - v[0][k]) * place[1] as f32 / 256.0;
                let (x, y) = ((four.x + (i as i32 & 1)) as f32 + 0.5, (four.y + (i as i32 >> 1)) as f32 + 0.5);
                let mut at = 0;
                let mut give = |wave: &mut Wave, bit: u32, words: &[f32]| {
                    if layout >> bit & 1 == 1 {
                        words.iter().enumerate().for_each(|(n, word)| wave.v[at + n][lane] = word.to_bits());
                        at += words.len();
                    }
                };
                give(&mut wave, 0, &[moved(2), moved(3)]);
                give(&mut wave, 1, &[v[i][2], v[i][3]]);
                give(&mut wave, 2, &[v[i][2], v[i][3]]);
                give(&mut wave, 3, &[v[i][4] * v[i][1], v[i][5] * v[i][1], v[i][1]]);
                give(&mut wave, 4, &[moved(4), moved(5)]);
                give(&mut wave, 5, &[v[i][4], v[i][5]]);
                give(&mut wave, 6, &[v[i][4], v[i][5]]);
                give(&mut wave, 7, &[0.0]);
                give(&mut wave, 8, &[x]);
                give(&mut wave, 9, &[y]);
                give(&mut wave, 10, &[v[i][0] + triangle.offset]);
                give(&mut wave, 11, &[1.0 / v[i][1]]);
                give(&mut wave, 12, &[f32::from_bits(if triangle.front { !0 } else { 0 })]);
                give(&mut wave, 13, &[f32::from_bits((sample as u32) << 8 | triangle.layer << 16)]);
                give(&mut wave, 14, &[f32::from_bits(four.cover[i])]);
                give(&mut wave, 15, &[f32::from_bits((four.x + (i as i32 & 1)) as u32 | ((four.y + (i as i32 >> 1)) as u32) << 16)]);
            }
            let memory = Memory(Vec::new(), None, Some(self.reach));
            if wave.run(program, &memory, &mut Vec::new())? != Stop::End {
                return Err("a pixel shader that waits for others".into());
            }
            self.mix(&waiting, &covers, exec, &wave)?;
        }
        Ok(())
    }

    fn mix(&self, waiting: &[Four], covers: &[[u32; 4]], exec: u32, wave: &Wave) -> Result<()> {
        let kills = self.state.bits(DB_SHADER, 6, 1) == 1;
        let find = |name: &str| wave.exports.iter().find(|export| export.target == name);
        let own = find("mrtz");
        let left = if kills { exec & wave.exports.last().map_or(0, |export| export.threads) } else { exec };
        let how = self.state.get(DB_SHADER);
        let colours = self.targets.iter().enumerate().filter_map(|(i, target)| target.as_ref().map(|t| (t, find(&format!("mrt{i}")), i))).collect::<Vec<_>>();
        let second = find("mrt1");
        for (n, four) in waiting.iter().enumerate() {
            let triangle = &self.triangles[four.triangle];
            for i in 0..4 {
                let lane = n * 4 + i;
                if left >> lane & 1 == 0 {
                    continue;
                }
                let mut cover = covers[n][i];
                let words = own.map(|export| export.words[lane]);
                if let Some(words) = words.filter(|_| how >> 8 & 1 == 1) {
                    cover &= words[2];
                }
                if !self.early() {
                    let z = words.filter(|_| how & 1 == 1).map(|words| f32::from_bits(words[0]));
                    let reference = words.filter(|_| how >> 1 & 1 == 1).map(|words| words[1]);
                    cover = self.test(four, triangle, i, cover, z, reference);
                }
                if cover == 0 {
                    continue;
                }
                let (x, y) = (four.x + (i as i32 & 1), four.y + (i as i32 >> 1));
                for (target, export, _) in &colours {
                    let Some(export) = export else { continue };
                    let new = opened(target.export, export.words[lane]);
                    let other = second.map(|export| opened(target.export, export.words[lane]));
                    for s in (0..self.places.len()).filter(|s| cover >> s & 1 == 1) {
                        let level = if matches!(target.picture.shape, Shape::D2ArraySamples) { s as u32 } else { target.level };
                        if let Some(place) = self.read(&target.picture, x, y, target.layer + triangle.layer as i64, level) {
                            self.colour(target, new, other, place);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// One colour into one place.
    fn colour(&self, target: &Target, new: [u32; 4], other: Option<[u32; 4]>, place: *mut u8) {
        let size = target.picture.bytes() as usize;
        // SAFETY: the place of a whole pixel; only this thread works on this row.
        let bytes = unsafe { std::slice::from_raw_parts_mut(place, size) };
        let (blends, all) = (target.blend >> 30 & 1 == 1 && !target.picture.whole(), target.mask == 15);
        let mut result = new;
        if blends || !all {
            let raw = texture::unpack(target.picture.format, bytes);
            let mut old = [0; 4];
            (0..4).for_each(|c| old[target.order[c]] = raw[c]);
            if blends {
                let float = |x: [u32; 4]| x.map(f32::from_bits);
                let limit = matches!(texture::format(target.picture.format), Some((_, 'u')));
                let source = if limit { float(new).map(|x| x.clamp(0.0, 1.0)) } else { float(new) };
                let second = other.map_or([0.0; 4], |x| if limit { float(x).map(|x| x.clamp(0.0, 1.0)) } else { float(x) });
                let constant = [0, 1, 2, 3].map(|c| self.state.float(BLEND_COLOUR + c));
                result = blend(target.blend, source, float(old), second, constant).map(f32::to_bits);
            }
            (0..4).filter(|c| target.mask >> c & 1 == 0).for_each(|c| result[c] = old[c]);
        }
        let ordered = target.order.map(|c| result[c]);
        if target.picture.format == 42 {
            for c in 0..4 {
                bytes[c] = (f32::from_bits(ordered[c]).clamp(0.0, 1.0) * 255.0).round_ties_even() as u8;
            }
        } else {
            bytes.copy_from_slice(&texture::pack(target.picture.format, ordered));
        }
    }
}

/// A colour as the shader handed it over, as four words.
fn opened(kind: u32, words: [u32; 4]) -> [u32; 4] {
    let short = [words[0] & 0xffff, words[0] >> 16, words[1] & 0xffff, words[1] >> 16];
    match kind {
        1 => [words[0], 0, 0, 0],
        2 => [words[0], words[1], 0, 0],
        3 => [words[0], 0, 0, words[3]],
        4 => short.map(|x| half::to(x as u16).to_bits()),
        5 => short.map(|x| (x as f32 / 65535.0).to_bits()),
        6 => short.map(|x| (x as u16 as i16 as f32 / 32767.0).max(-1.0).to_bits()),
        7 => short,
        8 => short.map(|x| x as u16 as i16 as i32 as u32),
        _ => words,
    }
}

fn blend(how: u32, new: [f32; 4], old: [f32; 4], other: [f32; 4], constant: [f32; 4]) -> [f32; 4] {
    let factor = |kind: u32, c: usize| match kind {
        0 => 0.0,
        1 => 1.0,
        2 => new[c],
        3 => 1.0 - new[c],
        4 => new[3],
        5 => 1.0 - new[3],
        6 => old[3],
        7 => 1.0 - old[3],
        8 => old[c],
        9 => 1.0 - old[c],
        10 => if c == 3 { 1.0 } else { new[3].min(1.0 - old[3]) },
        11 => constant[c],
        12 => 1.0 - constant[c],
        13 => other[c],
        14 => 1.0 - other[c],
        15 => other[3],
        16 => 1.0 - other[3],
        17 => constant[3],
        _ => 1.0 - constant[3],
    };
    let part = |c: usize| {
        let at = if c == 3 && how >> 29 & 1 == 1 { 16 } else { 0 };
        let (a, b) = (new[c] * factor(how >> at & 31, c), old[c] * factor(how >> (at + 8) & 31, c));
        match how >> (at + 5) & 7 {
            0 => a + b,
            1 => a - b,
            2 => new[c].min(old[c]),
            3 => new[c].max(old[c]),
            _ => b - a,
        }
    };
    [part(0), part(1), part(2), part(3)]
}
