//! What the drawing side has of the card's memory, and the address tables of each program that draws.
use bench::{card::Card, life::GRAPHICS, wire::Pc};
use std::{collections::{BTreeMap, HashMap}, os::unix::fs::FileExt};

pub const PAGE: u64 = 4096;
/// Here a program sees the card's memory.
pub const CARD: u64 = 0x4000_0000_0000;
/// Here it sees the memory that all programs share.
pub const ALL: u64 = 0x2000_0000_0000;

/// Hands out pieces of the card's memory.
pub struct Heap {
    free: BTreeMap<u64, u64>,
    taken: HashMap<u64, u64>,
}
impl Heap {
    pub fn new(from: u64, to: u64) -> Heap {
        Heap { free: BTreeMap::from([(from, to - from)]), taken: HashMap::new() }
    }
    /// `even`: a power of two, at least a page.
    pub fn take(&mut self, size: u64, even: u64) -> Option<u64> {
        let (size, even) = (size.max(1).next_multiple_of(PAGE), even.max(PAGE));
        let (&start, &long) = self.free.iter().find(|&(&start, &long)| start.next_multiple_of(even) + size <= start + long)?;
        let at = start.next_multiple_of(even);
        self.free.remove(&start);
        if at > start {
            self.free.insert(start, at - start);
        }
        if at + size < start + long {
            self.free.insert(at + size, start + long - at - size);
        }
        self.taken.insert(at, size);
        Some(at)
    }
    pub fn give(&mut self, at: u64) {
        let Some(mut size) = self.taken.remove(&at) else { return };
        let mut at = at;
        if let Some(next) = self.free.remove(&(at + size)) {
            size += next;
        }
        if let Some((&before, &long)) = self.free.range(..at).next_back().filter(|&(&before, &long)| before + long == at) {
            self.free.remove(&before);
            (at, size) = (before, size + long);
        }
        self.free.insert(at, size);
    }
}

const THERE: u64 = 1;
const IN_PC: u64 = 2;
const KEPT_IN_STEP: u64 = 4;
const RUN: u64 = 1 << 4;
const READ: u64 = 1 << 5;
const WRITE: u64 = 1 << 6;
/// The entry stands for the whole stretch, there is no table below it.
const LAST: u64 = 1 << 54;

/// The address tables of one program: four levels with 512 entries each.
pub struct Space {
    root: u64,
    /// The tables there are, by level and what they stand for.
    tables: HashMap<(u32, u64), u64>,
}
impl Space {
    pub fn new(card: &mut Card, heap: &mut Heap) -> Option<Space> {
        let root = table(card, heap)?;
        let mut space = Space { root, tables: HashMap::new() };
        // the card's memory as a whole, 2 MB with each entry
        for at in (0..(bench::card::MEMORY_MB as u64) << 20).step_by(2 << 20) {
            space.put(card, heap, CARD + at, 1, at | THERE | RUN | READ | WRITE | LAST)?;
        }
        Some(space)
    }
    /// Tells the card that a user has these tables.
    pub fn give_to(&self, card: &mut Card, user: u32) {
        let mut two = |register: u32, value: u64| {
            card.poke(register + 2 * user, value as u32);
            card.poke(register + 2 * user + 1, (value >> 32) as u32);
        };
        two(GRAPHICS.table, self.root | THERE);
        two(GRAPHICS.start, 0);
        two(GRAPHICS.end, (1 << 36) - 1);
        card.poke(GRAPHICS.control + user, 1 | 3 << 1); // on, three levels of tables above the last one
        card.life.epoch += 1;
    }
    /// The entry for an address at a level: 0 is a page, 1 stands for 2 MB.
    fn put(&mut self, card: &mut Card, heap: &mut Heap, address: u64, level: u32, value: u64) -> Option<()> {
        let mut at = self.root;
        for above in (level + 1..=3).rev() {
            let key = (above, address >> (12 + 9 * above));
            let below = match self.tables.get(&key) {
                Some(&below) => below,
                None if value == 0 => return Some(()),
                None => {
                    let below = table(card, heap)?;
                    write(card, at + (key.1 & 511) * 8, below | THERE)?;
                    self.tables.insert(key, below);
                    below
                }
            };
            at = below;
        }
        write(card, at + (address >> (12 + 9 * level) & 511) * 8, value)
    }
    /// Lets a page of the PC's memory appear at an address, or nothing.
    pub fn lay(&mut self, card: &mut Card, heap: &mut Heap, address: u64, page: Option<u64>) -> Option<()> {
        self.put(card, heap, address, 0, page.map_or(0, |page| page | THERE | IN_PC | KEPT_IN_STEP | RUN | READ | WRITE))
    }
    pub fn end(self, heap: &mut Heap) {
        self.tables.into_values().for_each(|table| heap.give(table));
        heap.give(self.root);
    }
}
fn table(card: &mut Card, heap: &mut Heap) -> Option<u64> {
    let at = heap.take(PAGE, PAGE)?;
    card.memory.write_all_at(&[0; PAGE as usize], at).ok()?;
    Some(at)
}
fn write(card: &mut Card, at: u64, value: u64) -> Option<()> {
    card.memory.write_all_at(&value.to_le_bytes(), at).ok()
}

/// Reads a program's own list of pages as Apple's driver writes it: up to four levels with 1024 entries each.
pub fn apple_page(pc: &Pc, root: u64, address: u64) -> Option<u64> {
    let word = |at: u64| {
        let mut bytes = [0; 4];
        pc.read(at, &mut bytes).then(|| u32::from_le_bytes(bytes))
    };
    let page = |number: u32| (number as u64 & 0x7fff_ffff) << 12;
    let (mut entry, levels) = (word(root)?, word(root + 4)?);
    for level in (0..levels.min(4)).rev() {
        entry = word(page(entry) + (address >> (12 + 10 * level) & 0x3ff) * 4)?;
        if entry == 0 {
            return None;
        }
    }
    Some(page(entry))
}
