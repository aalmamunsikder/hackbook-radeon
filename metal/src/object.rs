//! The things that a program made: textures, buffers, shaders, states. Apple's forwarding part (`AppleParavirtGPUMetal`) writes them down in
//! the program's own memory; how was read in its code. This only takes the words apart.
use crate::draw::{Blend, Depth, Stencil};
use shader::entry::{Attribute, Form};

pub fn byte(bytes: &[u8], at: usize) -> u32 {
    bytes.get(at).copied().unwrap_or(0) as u32
}
pub fn half(bytes: &[u8], at: usize) -> u32 {
    byte(bytes, at) | byte(bytes, at + 1) << 8
}
pub fn word(bytes: &[u8], at: usize) -> u32 {
    half(bytes, at) | half(bytes, at + 2) << 16
}
pub fn long(bytes: &[u8], at: usize) -> u64 {
    word(bytes, at) as u64 | (word(bytes, at + 4) as u64) << 32
}
pub fn float(bytes: &[u8], at: usize) -> f32 {
    f32::from_bits(word(bytes, at))
}
pub fn double(bytes: &[u8], at: usize) -> f64 {
    f64::from_bits(long(bytes, at))
}

/// One size of a texture in the program's memory.
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub at: u64,
    pub image: u64,
    pub row: u64,
    pub size: [u32; 3],
}
/// One part of a shared picture: most have only one, films have one for brightness and one for colour.
#[derive(Clone, Debug, PartialEq)]
pub struct Plane {
    pub at: u64,
    pub size: [u32; 2],
    pub row: u32,
    pub bytes: u32,
}
/// What a texture is, in Metal's numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct Kind {
    pub shape: u32,
    pub format: u32,
    pub size: [u32; 3],
    pub levels: u32,
    pub samples: u32,
    pub layers: u32,
}
#[derive(Clone, Debug)]
pub enum Object {
    Buffer { at: u64, size: u64 },
    /// A shader: where its library stands, and how long it is.
    Function { at: u64, size: u32 },
    Texture { kind: Kind, levels: Vec<Level> },
    /// A picture that programs share, among the things of task 0.
    Surface(Vec<Plane>),
    SurfaceTexture { surface: u32, kind: Kind, plane: u32 },
    BufferTexture { buffer: u32, at: u64, row: u64, kind: Kind },
    View { of: u32, format: u32, shape: Option<u32>, levels: Option<[u32; 2]>, layers: Option<[u32; 2]>, swizzle: Option<[u8; 4]> },
    Sampler([u32; 4]),
    Depth(Depth),
    Render(Render),
    Compute { function: u32 },
    Other(u32),
}
#[derive(Clone, Debug, Default)]
pub struct Render {
    pub vertex: u32,
    pub fragment: u32,
    pub attributes: Vec<Attribute>,
    pub blends: [Blend; 8],
    /// Entries of the description that nobody knows yet: number and value.
    pub unknown: Vec<(u32, u32)>,
}

fn kind(b: &[u8]) -> Kind {
    Kind { shape: byte(b, 0) & 15, format: half(b, 2), size: [word(b, 4), word(b, 8), word(b, 12)].map(|n| n.max(1)), levels: half(b, 16).max(1), samples: half(b, 18).max(1), layers: half(b, 20).max(1) }
}

/// Tables stand in tables: a count, then for each entry its number, its size and its value.
fn table(b: &[u8], at: usize) -> Vec<(u32, u32)> {
    let mut place = at + 1;
    (0..byte(b, at))
        .map(|_| {
            let (key, size) = (byte(b, place), byte(b, place + 1) as usize);
            let value = (0..size.min(4)).fold(0, |all, i| all | byte(b, place + 2 + i) << (8 * i));
            place += 2 + size;
            (key, value)
        })
        .collect()
}
fn list(b: &[u8], at: usize) -> Vec<Vec<(u32, u32)>> {
    (0..word(b, at).min(64) as usize).map(|i| table(b, at + word(b, at + 4 + 4 * i) as usize)).collect()
}
fn find(table: &[(u32, u32)], key: u32) -> Option<u32> {
    table.iter().find(|entry| entry.0 == key).map(|entry| entry.1)
}

/// Metal's MTLVertexFormat: meaning, bits, how many.
fn form(number: u32) -> Option<(Form, u32, usize)> {
    use Form::*;
    Some(match number {
        1..=12 => ([Uint, Sint, Unorm, Snorm][(number as usize - 1) / 3], 8, (number as usize - 1) % 3 + 2),
        13..=24 => ([Uint, Sint, Unorm, Snorm][(number as usize - 13) / 3], 16, (number as usize - 13) % 3 + 2),
        25..=27 => (Float, 16, number as usize - 23),
        28..=31 => (Float, 32, number as usize - 27),
        32..=35 => (Sint, 32, number as usize - 31),
        36..=39 => (Uint, 32, number as usize - 35),
        45..=48 => ([Uint, Sint, Unorm, Snorm][number as usize - 45], 8, 1),
        49..=52 => ([Uint, Sint, Unorm, Snorm][number as usize - 49], 16, 1),
        53 => (Float, 16, 1),
        _ => return None,
    })
}

fn render(b: &[u8]) -> Result<Render, String> {
    let whole = table(b, 0);
    let mut done = Render { vertex: find(&whole, 1).unwrap_or(0), fragment: find(&whole, 2).unwrap_or(0), ..Render::default() };
    if let Some(start) = find(&whole, 3) {
        let start = start as usize;
        let two = table(b, start);
        let part = |key| find(&two, key).map_or(Vec::new(), |at| list(b, start + at as usize));
        let layouts = part(1);
        for (i, one) in part(0).iter().enumerate() {
            let number = find(one, 1).unwrap_or(0);
            if number == 0 {
                continue;
            }
            let (form, bits, count) = form(number).ok_or(format!("values of a vertex in form {number}"))?;
            let buffer = find(one, 3).unwrap_or(0);
            let layout = layouts.iter().enumerate().find(|(i, layout)| find(layout, 0).unwrap_or(*i as u32) == buffer).map(|(_, layout)| layout.as_slice()).unwrap_or_default();
            done.attributes.push(Attribute {
                place: find(one, 0).unwrap_or(i as u32) as i64,
                buffer: buffer as u64,
                offset: find(one, 2).unwrap_or(0) as u64,
                stride: find(layout, 3).unwrap_or(0) as u64,
                each_instance: find(layout, 1) == Some(2),
                form,
                bits,
                count,
            });
        }
    }
    for (i, one) in find(&whole, 8).map_or(Vec::new(), |at| list(b, at as usize)).iter().enumerate() {
        let get = |key, usual| find(one, key).unwrap_or(usual);
        if let Some(blend) = done.blends.get_mut(get(0, i as u32) as usize) {
            *blend = Blend { on: get(2, 0) != 0, colour: [get(3, 1), get(4, 0), get(5, 0)], alpha: [get(6, 1), get(7, 0), get(8, 0)], write: get(9, 15) };
        }
    }
    done.unknown = whole.into_iter().filter(|(key, _)| !matches!(key, 0..=4 | 8..=11)).collect(); // 4: samples; 9 and 10: the kinds of depth and stencil; 11: points, lines or triangles. The pass and the draws say these too
    Ok(done)
}

fn sampler(b: &[u8]) -> [u32; 4] {
    let state = long(b, 0);
    let bits = |at: u32, n: u32| (state >> at) as u32 & ((1 << n) - 1);
    // Metal: the last pixel, mirrored once, over again, mirrored, nothing, a border's colour
    let side = |at| [2, 3, 0, 1, 6, 6][bits(at, 3).min(5) as usize];
    let zero = [8, 12, 16].iter().any(|&at| bits(at, 3) == 4);
    let most = bits(26, 5).max(1);
    let step = most.ilog2().min(4);
    let level = |at| (float(b, at).clamp(0.0, 15.99) * 256.0) as u32;
    let filter = |at| bits(at, 2).min(1) | if step > 0 { 2 } else { 0 };
    let mip = bits(24, 2).min(2);
    [
        side(8) | side(12) << 3 | side(16) << 6 | step << 9 | bits(5, 3) << 12 | (1 - bits(31, 1)) << 15,
        level(8) | level(12) << 12,
        filter(2) << 20 | filter(0) << 22 | (bits(2, 2).min(1) + 1) << 24 | mip << 26,
        if zero { 0 } else { bits(20, 2) << 30 },
    ]
}

fn state(b: &[u8]) -> Depth {
    let first = word(b, 0);
    let side = |at: usize| {
        let bits = word(b, at);
        Stencil { compare: bits & 7, act: [bits >> 3 & 7, bits >> 6 & 7, bits >> 9 & 7], read: word(b, at + 4), write: word(b, at + 8) }
    };
    Depth { compare: first & 7, write: first >> 3 & 1 == 1, sides: [(first >> 4 & 1 == 1).then(|| side(4)), (first >> 5 & 1 == 1).then(|| side(16))] }
}

/// `kind`: from the list of objects; `b`: the description itself.
pub fn read(number: u32, b: &[u8]) -> Result<Object, String> {
    let page = |at| (word(b, at) as u64) << 12;
    Ok(match number {
        1 => Object::Buffer { at: page(8), size: long(b, 0) },
        2 | 3 => {
            let (levels, start) = (half(b, 12) as usize, page(8) + long(b, 16));
            let record = &b.get(0x24 + 36 * levels + 12..).ok_or("a texture's description is too short")?;
            let one = |i: usize| {
                let at = 0x24 + 36 * i;
                Level { at: start + long(b, at), image: long(b, at + 8), row: long(b, at + 16), size: [word(b, at + 24), word(b, at + 28), word(b, at + 32)].map(|n| n.max(1)) }
            };
            Object::Texture { kind: kind(record), levels: (0..levels).map(one).collect() }
        }
        4 => { let start = page(8); Object::Surface(
            (0..word(b, 16).min(4) as usize)
                .map(|i| b.get(20 + 16 * i..).unwrap_or_default())
                .map(|b| Plane { at: start + word(b, 0) as u64, size: [word(b, 4), word(b, 8)], row: word(b, 12) & 0xff_ffff, bytes: byte(b, 15) })
                .collect(),
        ) }
        5 => Object::SurfaceTexture { surface: word(b, 0), kind: kind(b.get(20..).ok_or("a shared picture's description is too short")?), plane: word(b, 8 + 0x2c) },
        6 => Object::Function { at: long(b, 0), size: word(b, 8) },
        7 => match word(b, 0) {
            3 => Object::Sampler(sampler(&b[12..])),
            4 => Object::Depth(state(&b[12..])),
            7 => Object::View { of: word(b, 12), format: half(b, 16), shape: None, levels: None, layers: None, swizzle: None },
            8 | 0x1b => Object::View {
                of: word(b, 12),
                format: half(b, 16),
                shape: Some(half(b, 18)),
                levels: Some([long(b, 20) as u32, long(b, 28) as u32]),
                layers: Some([long(b, 36) as u32, long(b, 44) as u32]),
                swizzle: (word(b, 0) == 0x1b).then(|| [byte(b, 52) as u8, byte(b, 53) as u8, byte(b, 54) as u8, byte(b, 55) as u8]),
            },
            9 => Object::BufferTexture { buffer: word(b, 12), at: long(b, 16), row: long(b, 24), kind: kind(&b[32..]) },
            0xb => Object::Compute { function: find(&table(&b[16..], 0), 0).unwrap_or(0) },
            0xe => Object::Render(render(&b[16..])?),
            other => Object::Other(other),
        },
        other => Object::Other(other << 16),
    })
}

/// Takes the bitcode out of a Metal library with one function.
pub fn bitcode(library: &[u8]) -> Option<Vec<u8>> {
    if library.get(..4)? != b"MTLB" {
        return None;
    }
    let (list, codes) = (long(library, 24) as usize, long(library, 72) as usize);
    let (mut at, mut place, mut size) = (list + 8, 0, 0);
    while library.get(at..at + 4)? != b"ENDT" {
        match &library[at..at + 4] {
            b"OFFT" => place = codes + long(library, at + 6 + 16) as usize,
            b"MDSZ" => size = long(library, at + 6) as usize,
            _ => {}
        }
        at += 6 + half(library, at + 4) as usize;
    }
    let code = library.get(place..place + size)?;
    // there can be a frame around it, with the true size before it
    match code.windows(4).position(|four| four == b"BC\xc0\xde") {
        Some(start) if start >= 20 => code.get(start..start + word(code, start - 8) as usize).map(<[u8]>::to_vec),
        _ => Some(code.to_vec()),
    }
}
