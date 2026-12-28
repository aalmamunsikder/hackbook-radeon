//! The card as a PC sees it: its settings, its memory and its registers.
use crate::{picture::Picture, life::{Life, FIRST, LAST, GRAPHICS, OTHERS}, rom, table, wire::{Device, Pc}, work};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::os::unix::fs::FileExt;
use std::time::{Duration, Instant};

pub const MEMORY_MB: u32 = 8192;
/// How much of the memory a PC can see at once.
pub const WINDOW: u64 = 256 << 20;
const DOORBELLS: u64 = 2 << 20;
const PORTS: u64 = 256;
const REGISTERS: u64 = 1 << 20;

pub struct Card {
    /// What the drawing part could not do.
    pub trouble: Vec<String>,
    pub settings: [u8; 4096],
    pub memory: File,
    registers: HashMap<u32, u32>,
    place: u64,
    rom: Vec<u8>,
    rom_place: usize,
    far: u32,
    pub life: Life,
    pub painter: Option<Box<dyn crate::work::Painter>>,
    pub picture: Picture,
    /// Screens to plug in or to pull out later: when, where, which.
    pub later: Vec<(Duration, usize, Option<crate::screens::Screen>)>,
    begun: Option<Instant>,
    log: Option<File>,
    /// When a register was used last.
    last: Instant,
    /// Registers that were read and that this card knows nothing about.
    pub unknown: Vec<u32>,
}

impl Card {
    pub fn new(log: Option<File>) -> std::io::Result<Card> {
        let memory = File::from(rustix::fs::memfd_create("radeon", rustix::fs::MemfdFlags::CLOEXEC)?);
        memory.set_len((MEMORY_MB as u64) << 20)?; // takes room only where something is written
        memory.write_all_at(&table::rx7600(), ((MEMORY_MB as u64) << 20) - (64 << 10))?;
        let mut registers = HashMap::from([(0xde3, MEMORY_MB), (0x16061, 0x8000_0000), (0x16063, 0x8000_0000)]);
        registers.insert(0x53, 0x200); // its BIOS has run
        registers.insert(0x263e, 0x0808_0243); // how its memory is spread: made up, the real value is still unknown
        for place in [0x28d8, 0x1a86c] {
            registers.insert(place, FIRST);
            registers.insert(place + 1, LAST);
        }
        for hub in [&GRAPHICS, &OTHERS] {
            registers.extend((0..18).map(|i| (hub.busy + i, 1))); // nobody else is changing addresses
        }
        let mut card = Card {
            trouble: Vec::new(), settings: settings(), memory, registers, place: 0, rom: rom::build(), rom_place: 0, far: 0, life: Life::default(), painter: None, picture: Picture::default(), later: Vec::new(), begun: None, log, last: Instant::now(), unknown: Vec::new() };
        card.picture_ready();
        Ok(card)
    }

    fn note(&mut self, what: &str, register: u32, value: u32) {
        let long = std::mem::replace(&mut self.last, Instant::now()).elapsed().as_millis();
        if long > 300 {
            self.say(&format!("nothing for {long} ms"));
        }
        if let Some(log) = &mut self.log {
            let _ = writeln!(log, "{what} {register:05x} {value:08x}");
        }
    }

    /// Something that the card itself has to say, for the log.
    pub fn say(&mut self, what: &str) {
        if let Some(log) = &mut self.log {
            let _ = writeln!(log, "= {what}");
        }
    }
    pub fn has_log(&self) -> bool {
        self.log.is_some()
    }
    pub fn peek(&self, register: u32) -> u32 {
        self.registers.get(&self.slot(register)).copied().unwrap_or(0)
    }
    pub fn poke(&mut self, register: u32, value: u32) {
        self.registers.insert(self.slot(register), value);
    }
    /// Some registers exist once for each queue.
    fn slot(&self, register: u32) -> u32 {
        let choice = self.registers.get(&0xa900).copied().unwrap_or(0);
        if work::banked(register) { register | (choice & 0xf | (choice >> 4 & 0x70)) << 24 } else { register }
    }

    pub fn register(&mut self, register: u32) -> u32 {
        self.catch_up();
        if let Some(value) = self.picture_read(register) {
            self.note("read ", register, value);
            return value;
        }
        let value = match register {
            0 => self.place as u32 | 0x8000_0000,
            6 => (self.place >> 31) as u32,
            1 => {
                let mut word = [0; 4];
                let _ = self.memory.read_exact_at(&mut word, self.place);
                return u32::from_le_bytes(word); // the memory is no register: not written down
            }
            0x14 => self.far,
            0x15 => return self.register(self.far / 4), // registers further out than the window reaches
            0x168e5 => {
                let word = self.rom.get(self.rom_place..self.rom_place + 4).map_or(!0, |word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]));
                self.rom_place += 4;
                return word;
            }
            _ => match self.registers.get(&self.slot(register)) {
                Some(&value) => value,
                None => {
                    if !self.unknown.contains(&register) {
                        self.unknown.push(register);
                    }
                    0
                }
            },
        };
        self.note("read ", register, value);
        value
    }

    pub fn set_register(&mut self, register: u32, value: u32, pc: &Pc) {
        match register {
            0 => self.place = self.place & !0x7fff_ffff | (value & 0x7fff_ffff) as u64,
            6 => self.place = self.place & 0x7fff_ffff | (value as u64) << 31,
            1 => drop(self.memory.write_all_at(&value.to_le_bytes(), self.place)),
            0x14 => self.far = value,
            0x15 => self.set_register(self.far / 4, value, pc),
            0x168e4 => self.rom_place = value as usize,
            0xde3 | 0x16061 => self.note("write", register, value), // the card's own, nobody can change them
            _ => {
                self.note(if self.life.working { "queue" } else { "write" }, register, value); // who writes: the PC, or an order in a queue
                if !(0..18).any(|i| register == GRAPHICS.busy + i || register == OTHERS.busy + i) {
                    self.poke(register, value);
                }
                self.react(register, value, pc);
                self.picture_react(register, value, pc);
            }
        }
    }
}

impl Device for Card {
    fn window(&self, number: u32) -> u64 {
        match number {
            0 => WINDOW,
            2 => DOORBELLS,
            4 => PORTS,
            5 => REGISTERS,
            7 => 4096,
            _ => 0,
        }
    }

    fn memory(&self) -> Option<&File> {
        Some(&self.memory)
    }

    fn tick(&mut self, pc: &Pc) {
        self.catch_up();
        let begun = *self.begun.get_or_insert_with(Instant::now);
        if self.later.first().is_some_and(|first| begun.elapsed() >= first.0) {
            let (_, socket, screen) = self.later.remove(0);
            self.plug(socket, screen, pc);
        }
        Card::tick(self, pc);
    }

    fn read(&mut self, window: u32, at: u64, bytes: &mut [u8], pc: &Pc) {
        Card::tick(self, pc);
        bytes.fill(0);
        if at.checked_add(bytes.len() as u64).is_none_or(|end| end > self.window(window)) {
            return;
        }
        match window {
            0 => drop(self.memory.read_exact_at(bytes, at)),
            7 => bytes.copy_from_slice(&self.settings[at as usize..at as usize + bytes.len()]),
            5 if at % 4 == 0 && bytes.len().is_multiple_of(4) => {
                for (i, word) in bytes.chunks_mut(4).enumerate() {
                    word.copy_from_slice(&self.register((at / 4) as u32 + i as u32).to_le_bytes());
                }
            }
            _ => {}
        }
    }

    fn write(&mut self, window: u32, at: u64, bytes: &[u8], pc: &Pc) {
        Card::tick(self, pc);
        if at.checked_add(bytes.len() as u64).is_none_or(|end| end > self.window(window)) {
            return;
        }
        match window {
            0 => drop(self.memory.write_all_at(bytes, at)),
            7 => {
                for (i, &byte) in bytes.iter().enumerate() {
                    let place = at as usize + i;
                    // Command, cache line, timer, the windows, interrupt line; the rest of a card's settings is fixed.
                    if matches!(place, 0x4 | 0x5 | 0xc | 0xd | 0x10..=0x27 | 0x3c | 0x54 | 0x55 | 0x6c | 0x6d | 0xa2..=0xaf) {
                        self.settings[place] = byte;
                    }
                }
            }
            5 if at % 4 == 0 && bytes.len().is_multiple_of(4) => {
                for (i, word) in bytes.chunks(4).enumerate() {
                    self.set_register((at / 4) as u32 + i as u32, u32::from_le_bytes([word[0], word[1], word[2], word[3]]), pc);
                }
            }
            2 if bytes.len() <= 8 => {
                let value = bytes.iter().rev().fold(0, |sum, &byte| sum << 8 | byte as u64);
                self.ring((at / 4) as u32, value, pc);
            }
            _ => {}
        }
    }
}

fn settings() -> [u8; 4096] {
    let mut all = [0; 4096];
    let mut put = |at: usize, bytes: &[u8]| all[at..at + bytes.len()].copy_from_slice(bytes);
    put(0x00, &[0x02, 0x10, 0x80, 0x74]); // AMD, RX 7600
    put(0x06, &[0x10, 0x00, 0xcf, 0x00, 0x00, 0x03]); // has a list of abilities; version cf; a graphics card
    put(0x10, &[0x0c]); // the memory: 64 bits, may be read ahead
    put(0x18, &[0x0c]); // the bells, the same
    put(0x20, &[0x01]); // ports
    put(0x2c, &[0x02, 0x10, 0x00, 0x00]);
    put(0x34, &[0x50]);
    put(0x3d, &[0x01]);
    put(0x50, &[0x01, 0x64, 0x03, 0x00]); // power
    put(0x64, &[0x10, 0xa0, 0x02, 0x00, 0xa1, 0x8f, 0x2c, 0x01]); // PCI Express, an end point
    put(0x70, &[0x44, 0x0c, 0x40, 0x00, 0x00, 0x00, 0x44, 0x10]); // 16 GT/s, four lanes in use
    put(0xa0, &[0x05, 0x00, 0x80, 0x00]); // interrupts by message, 64 bits
    all
}
