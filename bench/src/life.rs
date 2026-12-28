//! The insides of the made-up card, as far as a driver can notice them: how it finds memory, and its small processors for security
//! and power. It is as strict as it can be: what a real card would not find, it doesn't find either, and says so in the log.
use crate::card::Card;
use crate::rom;
use crate::work::Queue;
use crate::wire::Pc;
use std::os::unix::fs::FileExt;
use std::time::{Duration, Instant};

/// Where the card's memory lies in the card's own addresses, in steps of 16 MB.
pub const FIRST: u32 = 0x8000;
pub const LAST: u32 = 0x81ff;

/// The memory unit of the 3D part, and the one of everything else: the same registers at two places.
pub struct Hub {
    pub name: &'static str,
    pub control: u32,
    pub table: u32,
    pub start: u32,
    pub end: u32,
    pub ask: u32,
    pub done: u32,
    pub busy: u32,
}
pub const GRAPHICS: Hub = Hub { name: "graphics", control: 0x28e8, table: 0x2953, start: 0x2973, end: 0x2993, ask: 0x290b, done: 0x291d, busy: 0x28f9 };
pub const OTHERS: Hub = Hub { name: "memory hub", control: 0x1a6c0, table: 0x1a72b, start: 0x1a74b, end: 0x1a76b, ask: 0x1a6e3, done: 0x1a6f5, busy: 0x1a6d1 };

pub enum Place {
    Card(u64),
    Pc(u64),
}

/// What the security processor and the others have been told so far.
#[derive(Default)]
pub struct Life {
    pub loaded: Vec<u32>,
    pub secure: bool,
    pub ring: Option<(u64, u32)>,
    pub ring_at: u32,
    pub trusted: u32,
    pub tables: u64,
    pub features: u64,
    pub autoload: bool,
    /// Registers that change by themselves at some time.
    pub later: Vec<(Instant, u32, u32)>,
    pub queues: Vec<Queue>,
    pub working: bool,
    /// Whose list of orders is being carried out: 0 is the driver itself, the others are programs with address tables of their own.
    pub user: u32,
    /// Grows when an address may lead to another place than before.
    pub epoch: u64,
    /// The kinds of entries that were used in the address tables.
    pub entries: Vec<(&'static str, u64)>,
}

/// A short fingerprint of a piece of memory (FNV-1a).
pub fn print(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |sum, &byte| (sum ^ byte as u64).wrapping_mul(0x100_0000_01b3))
}
pub fn word(bytes: &[u8], at: usize) -> u32 {
    bytes.get(at..at + 4).map_or(0, |word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
}
pub fn long(bytes: &[u8], at: usize) -> u64 {
    word(bytes, at) as u64 | (word(bytes, at + 4) as u64) << 32
}

impl Card {
    fn pair(&self, register: u32) -> u64 {
        self.peek(register) as u64 | (self.peek(register + 1) as u64) << 32
    }

    /// Where an address of the card leads for the card's own use (context 0).
    /// `right`: 0x20 to read, 0x40 to write.
    pub fn find(&mut self, hub: &Hub, address: u64, right: u64) -> Option<Place> {
        if self.life.user != 0 && hub.control == GRAPHICS.control {
            return self.find_of(self.life.user, address, right);
        }
        let window = (FIRST as u64) << 24..(LAST as u64 + 1) << 24;
        if window.contains(&address) {
            return Some(Place::Card(address - window.start));
        }
        let page = address >> 12;
        let (first, last) = (self.pair(hub.start), self.pair(hub.end));
        if self.peek(hub.control) & 1 == 0 || page < first || page > last {
            return None;
        }
        // one flat list: eight bytes for each page
        let table = self.pair(hub.table);
        let mut entry = [0; 8];
        if table & 1 == 0 || table & 2 != 0 || self.memory.read_exact_at(&mut entry, (table & 0xffff_ffff_f000) + (page - first) * 8).is_err() {
            return None;
        }
        let entry = u64::from_le_bytes(entry);
        let kind = (hub.name, entry & !0xffff_ffff_f000);
        if !self.life.entries.contains(&kind) {
            self.life.entries.push(kind);
            self.say(&format!("ENTRY {}: {:x} without the address", kind.0, kind.1));
        }
        let place = (entry & 0xffff_ffff_f000) + (address & 0xfff);
        (entry & (1 | right) == 1 | right).then_some(if entry & 2 != 0 { Place::Pc(place) } else { Place::Card(place) })
    }

    /// The same for a program: its tables have up to four levels, and an entry can stand for a whole stretch.
    fn find_of(&mut self, user: u32, address: u64, right: u64) -> Option<Place> {
        let hub = &GRAPHICS;
        let (control, page) = (self.peek(hub.control + user), (address & 0xffff_ffff_ffff) >> 12);
        let (first, last) = (self.pair(hub.start + 2 * user), self.pair(hub.end + 2 * user));
        if control & 1 == 0 || page < first || page > last {
            return None;
        }
        let bits = 9 + (control >> 3 & 0xf);
        let mut entry = self.pair(hub.table + 2 * user);
        for level in (0..=(control >> 1 & 3)).rev() {
            if entry & 3 != 1 {
                return None; // no table, or one in the PC's memory
            }
            let index = (page - first) >> (level * bits) & ((1 << bits) - 1);
            let mut bytes = [0; 8];
            self.memory.read_exact_at(&mut bytes, (entry & 0xffff_ffff_f000) + index * 8).ok()?;
            entry = u64::from_le_bytes(bytes);
            if level == 0 || entry >> 54 & 1 != 0 {
                let place = (entry & 0xffff_ffff_f000) + (address & ((0x1000u64 << (level * bits)) - 1));
                return (entry & (1 | right) == 1 | right).then_some(if entry & 2 != 0 { Place::Pc(place) } else { Place::Card(place) });
            }
        }
        None
    }

    /// Reads from the card's addresses, page by page.
    pub fn fetch(&mut self, hub: &Hub, address: u64, size: usize, pc: &Pc) -> Option<Vec<u8>> {
        let mut all = vec![0; size];
        let mut at = 0;
        while at < size {
            let step = (0x1000 - ((address + at as u64) & 0xfff) as usize).min(size - at);
            let good = match self.find(hub, address + at as u64, 0x20) {
                Some(Place::Card(place)) => self.memory.read_exact_at(&mut all[at..at + step], place).is_ok(),
                Some(Place::Pc(place)) => pc.read(place, &mut all[at..at + step]),
                None => false,
            };
            if !good {
                self.say(&format!("LOST {}: nothing can be read at {:x}", hub.name, address + at as u64));
                return None;
            }
            at += step;
        }
        Some(all)
    }

    pub fn store(&mut self, hub: &Hub, address: u64, bytes: &[u8], pc: &Pc) -> bool {
        let mut at = 0;
        while at < bytes.len() {
            let step = (0x1000 - ((address + at as u64) & 0xfff) as usize).min(bytes.len() - at);
            let good = match self.find(hub, address + at as u64, 0x40) {
                Some(Place::Card(place)) => self.memory.write_all_at(&bytes[at..at + step], place).is_ok(),
                Some(Place::Pc(place)) => pc.write(place, &bytes[at..at + step]),
                None => false,
            };
            if !good {
                self.say(&format!("LOST {}: nothing can be written at {:x}", hub.name, address + at as u64));
                return false;
            }
            at += step;
        }
        true
    }

    pub fn catch_up(&mut self) {
        while let Some(i) = self.life.later.iter().position(|one| one.0 <= Instant::now()) {
            let (_, register, value) = self.life.later.remove(i);
            self.poke(register, value);
        }
    }

    /// Something that happens when a register is written.
    pub fn react(&mut self, register: u32, value: u32, pc: &Pc) {
        match register {
            0x16063 => self.first_loader(value, pc),
            0x16080 => self.rings(value),
            0x16083 => self.orders(value, pc),
            0x16482 => self.power(value, pc),
            0x1628a => self.power_for_pictures(value),
            0x320b => self.queue_by_registers(value),
            0x3221 => {
                self.poke(0x320b, 0);
                self.queue_by_registers(0);
            }
            0x12e0 | 0x18e0 => self.copy_queue(register, value),
            0xc807 => self.work(pc),
            0xe26 => self.poke(0xe27, value), // everything the PC wrote has arrived
            _ => {
                for hub in [&GRAPHICS, &OTHERS] {
                    if (hub.ask..hub.ask + 18).contains(&register) {
                        self.poke(register - hub.ask + hub.done, value & 0xffff); // forgets old addresses at once
                        self.life.epoch += 1;
                    }
                }
            }
        }
    }

    /// The security processor before its own system runs: it takes one piece after another from the card's memory.
    fn first_loader(&mut self, order: u32, pc: &Pc) {
        const NAMES: [(u32, &str); 9] = [(0x8_0000, "keys"), (0x1000_0000, "table of versions"), (0x1_0000, "system driver"), (0xb_0000, "chip driver"), (0xd_0000, "interface driver"),
            (0xc_0000, "debug driver"), (0xe_0000, "error driver"), (0xf_0000, "key manager"), (0x2_0000, "system")];
        let address = (self.peek(0x16064) as u64) << 20;
        let name = NAMES.iter().find(|name| name.0 == order).map_or("?", |name| name.1);
        let Some(data) = self.fetch(&OTHERS, address, 1 << 20, pc) else {
            self.poke(0x16063, 0x8000_00ff);
            return;
        };
        let size = data.iter().rposition(|&byte| byte != 0).map_or(0, |last| last + 1);
        self.say(&format!("SECURITY takes {name}: {:016x}, about {size:x} bytes", print(&data)));
        self.life.loaded.push(order);
        self.poke(0x16063, 0x8000_0000);
        if order == 0x2_0000 {
            if [0x8_0000, 0x1_0000].iter().any(|need| !self.life.loaded.contains(need)) {
                self.say("SECURITY: the system can't start, something before it is missing");
                return;
            }
            self.life.secure = true;
            let soon = Instant::now() + Duration::from_millis(60); // Linux relies on it taking more than 20
            self.life.later.extend([(soon, 0x16091, 1), (soon, 0x1607a, 0x0034_0062), (soon, 0x16080, 0x8000_0000)]);
        }
    }

    fn rings(&mut self, order: u32) {
        if !self.life.secure {
            return self.say("SECURITY: asked for a ring, but its system isn't running");
        }
        match order >> 16 {
            1 | 2 => {
                let ring = (self.peek(0x16085) as u64 | (self.peek(0x16086) as u64) << 32, self.peek(0x16087));
                self.say(&format!("SECURITY has a ring of {:x} bytes", ring.1));
                self.life.ring = Some(ring);
                self.life.ring_at = 0;
                self.poke(0x16083, 0);
            }
            3 => self.life.ring = None,
            _ => self.say(&format!("SECURITY: unknown order {order:x}")),
        }
        self.poke(0x16080, 0x8000_0000);
    }

    /// The security processor's own ring: 64 bytes for each order.
    fn orders(&mut self, until: u32, pc: &Pc) {
        let Some((ring, size)) = self.life.ring else { return self.say("SECURITY: an order without a ring") };
        while self.life.ring_at != until && size >= 64 {
            let frame = self.fetch(&OTHERS, ring + self.life.ring_at as u64 * 4, 64, pc);
            self.life.ring_at = (self.life.ring_at + 16) % (size / 4);
            let Some(frame) = frame else { return };
            let (at, fence, number) = (long(&frame, 0), long(&frame, 12), word(&frame, 20));
            let Some(order) = self.fetch(&OTHERS, at, 1024, pc) else { return };
            let answer = self.order(&order, pc);
            self.store(&OTHERS, at + 864, &answer, pc);
            self.store(&OTHERS, fence, &number.to_le_bytes(), pc);
        }
    }

    fn order(&mut self, order: &[u8], pc: &Pc) -> Vec<u8> {
        let mut answer = [0u32; 24];
        let (kind, address, size) = (word(order, 8), long(order, 28), word(order, 36) as usize);
        match kind {
            1 | 4 => {
                // a program for the security processor: lies in system memory or the card's
                let data = self.fetch(&OTHERS, address, size.min(4 << 20), pc);
                self.life.trusted += 1;
                answer[1] = self.life.trusted;
                match data {
                    Some(data) => self.say(&format!("SECURITY program {kind}: {:016x}, {size:x} bytes", print(&data))),
                    None => answer[0] = 0xffff_0009,
                }
            }
            2 | 3 => self.say(&format!("SECURITY program {}: order {kind}, {:x}", word(order, 28), word(order, 32))),
            5 => self.say(&format!("SECURITY gets {size:x} bytes of its own, flags {:x}", word(order, 40))),
            7 => self.say("SECURITY gives its memory back"),
            6 => {
                let kind = word(order, 40);
                match self.fetch(&OTHERS, address, size.min(4 << 20), pc) {
                    Some(data) => {
                        self.say(&format!("SECURITY firmware {kind}: {:016x}, {size:x} bytes", print(&data)));
                        self.life.loaded.push(kind);
                        if kind == 18 {
                            self.poke(0xec400a, 1); // the power processor runs
                        }
                    }
                    None => answer[0] = 0xffff_0009,
                }
            }
            0x20 => {
                let list = self.fetch(&OTHERS, address, size.min(1 << 20), pc).map_or(0, |data| print(&data));
                self.say(&format!("SECURITY list: {list:016x}"));
                answer[4] = 0x130_0000; // how much it wants for itself
            }
            0x21 => {
                self.say("SECURITY starts the 3D part's firmware");
                self.life.autoload = true;
                self.poke(0xee82, 0x8000_0000); // everything is in its place
            }
            _ => self.say(&format!("SECURITY: order {kind:x}: {:x} {:x} {:x} {:x}", word(order, 28), word(order, 32), word(order, 36), word(order, 40))),
        }
        answer.iter().flat_map(|word| word.to_le_bytes()).collect()
    }

    /// The power processor: a number for the order, one value to it, one back.
    fn power(&mut self, order: u32, pc: &Pc) {
        if self.peek(0xec400a) & 1 == 0 {
            return self.say("POWER: asked, but its firmware isn't running");
        }
        let value = self.peek(0x16492);
        let mut back = value;
        match order {
            2 => back = 0x0050_5a00,
            3 => back = 0x35,
            6 => self.life.features = !0,
            7 => self.life.features = 0,
            0xc => back = self.life.features as u32,
            0xd => back = (self.life.features >> 32) as u32,
            0xe => self.life.tables = self.life.tables & 0xffff_ffff | (value as u64) << 32,
            0xf => self.life.tables = self.life.tables & !0xffff_ffff | value as u64,
            0x12 => {
                self.store(&OTHERS, self.life.tables, &if value & 0xffff == 1 { rom::power() } else { vec![0; 4096] }, pc);
            }
            0x13 => {
                let data = self.fetch(&OTHERS, self.life.tables, 3972, pc).unwrap_or_default();
                self.say(&format!("POWER takes table {value:x}: {:016x}", print(&data)));
            }
            0x1d => back = 500, // the slowest and the fastest clock, in MHz
            0x1e | 0x27 => back = 2000,
            0x1f => back = match value & 0xff { 0xff => 2, 0 => 500, _ => 2000 },
            0x33 => back = 165,
            _ => {}
        }
        self.say(&format!("POWER order {order:x}, {value:x} -> {back:x}"));
        self.poke(0x16492, back);
        self.poke(0x1649a, 1);
    }

    /// The same for the picture part, which has a letterbox of its own.
    fn power_for_pictures(&mut self, order: u32) {
        let value = self.peek(0x16273);
        let clock = value >> 16 & 0x7fff;
        // the slowest and the fastest, in MHz: how the clocks are numbered is in `dcn32_smu13_driver_if.h`
        let range = match clock { 8 | 9 => [400, 1720], 10 => [717, 717], 11 => [500, 1564], 12 => [716, 1564], 2 => [97, 1125], 3 => [300, 2450], _ => [500, 1200] };
        let back = match order {
            2 => 0x0050_5a00,
            3 | 4 => 1,
            9 => (value & 0xffff).clamp(range[0], range[1]),
            0xb => match value & 0xff { 0xff => 2, 0 => range[0], _ => range[1] },
            0xc => range[1],
            0x15 => !0,
            _ => 0,
        };
        self.say(&format!("POWER for pictures: order {order:x}, {value:x} -> {back:x}"));
        self.poke(0x16273, back);
        self.poke(0x16274, 1);
    }
}
