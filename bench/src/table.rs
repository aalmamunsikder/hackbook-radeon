//! The table in which a Radeon describes its parts (`discovery.h` in AMD's Linux driver).

pub struct Part {
    pub kind: u16,
    pub instance: u8,
    pub version: [u8; 3],
    pub bases: Vec<u32>,
}

fn part(kind: u16, instance: u8, version: [u8; 3], bases: &[u32]) -> Part {
    Part { kind, instance, version, bases: bases.to_vec() }
}

/// Navi 33: versions from the firmware names and `amdgpu_discovery.c`.
pub fn navi33() -> Vec<Part> {
    let mut parts = vec![
        part(108, 0, [4, 3, 0], &[0x0, 0x14, 0xd20, 0x10400, 0x241b000, 0x4040000]),
        part(255, 0, [13, 0, 7], &[0x16000, 0xdc0000, 0xe00000, 0xe40000, 0x243fc00]),
        part(1, 0, [13, 0, 7], &[0x16200, 0xe80000, 0xec0000, 0xf00000, 0x2400400]),
        part(11, 0, [11, 0, 2], &[0x1260, 0xa000, 0x1c000, 0x2402c00]),
        part(42, 0, [6, 0, 2], &[0x1260, 0xa000, 0x1c000, 0x2402c00]),
        part(43, 0, [6, 0, 2], &[0x1260, 0xa000, 0x1c000, 0x2402c00]),
        part(91, 0, [6, 0, 2], &[0x45000]),
        part(34, 0, [3, 0, 2], &[0x1a000, 0x2408800]),
        part(35, 0, [3, 0, 2], &[0xc00, 0x2408c00]),
        part(40, 0, [6, 0, 2], &[0x10a0, 0x240a000]),
        part(41, 0, [6, 0, 0], &[0xf20, 0x240a400]),
        part(271, 0, [3, 2, 1], &[0x12, 0xc0, 0x34c0, 0x9000, 0x2403c00]),
        part(12, 0, [4, 0, 4], &[0x7800, 0x7e00, 0x2403000]),
        part(4, 0, [13, 0, 8], &[0x16800, 0x16a00, 0x440000, 0x2401000]),
        part(3, 0, [13, 0, 7], &[0x16600, 0x2400c00]),
        part(6, 0, [13, 0, 7], &[0x16c00, 0x2401800]),
        part(46, 0, [4, 3, 0], &[0x7000, 0x240b800]),
    ];
    for i in 0..4 {
        parts.push(part(150, i, [8, 10, 0], &[0x14000 + 0x40000 * i as u32, 0x2425800 + 0x400 * i as u32]));
    }
    parts
}

fn sum(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |sum, &byte| sum.wrapping_add(byte.into()))
}

/// `shape`: shader engines, arrays per engine, pairs of units per array, colour backends per engine.
pub fn build(parts: &[Part], shape: [u32; 4]) -> Vec<u8> {
    const LIST: usize = 76; // after the head with its eight entries
    let mut list = Vec::new();
    list.extend(0x5344_5049u32.to_le_bytes());
    list.extend(3u16.to_le_bytes());
    list.extend(0u16.to_le_bytes()); // the size, below
    list.extend(0u32.to_le_bytes());
    list.extend(1u16.to_le_bytes());
    list.extend(0u16.to_le_bytes());
    list.extend(((LIST + 80) as u16).to_le_bytes());
    list.resize(80, 0);
    list.extend(0u16.to_le_bytes());
    list.extend((parts.len() as u16).to_le_bytes());
    for part in parts {
        list.extend(part.kind.to_le_bytes());
        list.extend([part.instance, part.bases.len() as u8]);
        list.extend(part.version);
        list.push(0);
        part.bases.iter().for_each(|base| list.extend(base.to_le_bytes()));
    }
    let size = (list.len() as u16).to_le_bytes();
    list[6..8].copy_from_slice(&size);

    // the second half is what all cards of this family have
    let mut words = [0, 0, 0, 0, 16, 1024, 32, 32, 1792, 1024, 1, 32, 16, 32, 64, 1, 0, 2, 4, 0, 0, 0];
    (words[0], words[16], words[1], words[3]) = (shape[0], shape[1], shape[2], shape[3]);
    let mut graphics = Vec::new();
    graphics.extend(0x4347u32.to_le_bytes());
    graphics.extend([1, 0, 1, 0]);
    graphics.extend((12 + 4 * words.len() as u32).to_le_bytes());
    words.iter().for_each(|word| graphics.extend(word.to_le_bytes()));

    let mut all = Vec::new();
    all.extend(0x2821_1407u32.to_le_bytes());
    all.extend([1, 0, 0, 0, 0, 0, 0, 0]); // version 1.0, then sum and size, below
    let mut entry = |place: usize, bytes: &[u8]| {
        for value in [place as u16, sum(bytes), bytes.len() as u16, 0] {
            all.extend(value.to_le_bytes());
        }
    };
    entry(LIST, &list);
    entry(LIST + list.len(), &graphics);
    all.resize(LIST, 0);
    all.extend(&list);
    all.extend(&graphics);
    let size = (all.len() as u16).to_le_bytes();
    all[10..12].copy_from_slice(&size);
    let sum = sum(&all[10..]).to_le_bytes();
    all[8..10].copy_from_slice(&sum);
    all
}

pub fn rx7600() -> Vec<u8> {
    build(&navi33(), [2, 2, 4, 4])
}
