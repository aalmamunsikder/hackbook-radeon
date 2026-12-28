//! The card as a PC sees it: its settings, its memory and its registers.
use crate::{table, wire::{Device, Pc}};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::os::unix::fs::FileExt;

pub const MEMORY_MB: u32 = 8192;
/// How much of the memory a PC can see at once.
pub const WINDOW: u64 = 256 << 20;
const DOORBELLS: u64 = 2 << 20;
const PORTS: u64 = 256;
const REGISTERS: u64 = 1 << 20;

pub struct Card {
    pub settings: [u8; 4096],
    pub memory: File,
    registers: HashMap<u32, u32>,
    place: u64,
    log: Option<File>,
    /// Registers that were read and that this card knows nothing about.
    pub unknown: Vec<u32>,
}

impl Card {
    pub fn new(log: Option<File>) -> std::io::Result<Card> {
        let memory = File::from(rustix::fs::memfd_create("radeon", rustix::fs::MemfdFlags::CLOEXEC)?);
        memory.set_len((MEMORY_MB as u64) << 20)?; // takes room only where something is written
        memory.write_all_at(&table::rx7600(), ((MEMORY_MB as u64) << 20) - (64 << 10))?;
        let registers = HashMap::from([(0xde3, MEMORY_MB), (0x16061, 0x8000_0000)]);
        Ok(Card { settings: settings(), memory, registers, place: 0, log, unknown: Vec::new() })
    }

    fn note(&mut self, what: &str, register: u32, value: u32) {
        if let Some(log) = &mut self.log {
            let _ = writeln!(log, "{what} {register:05x} {value:08x}");
        }
    }

    pub fn register(&mut self, register: u32) -> u32 {
        let value = match register {
            0 => self.place as u32 | 0x8000_0000,
            6 => (self.place >> 31) as u32,
            1 => {
                let mut word = [0; 4];
                let _ = self.memory.read_exact_at(&mut word, self.place);
                return u32::from_le_bytes(word); // the memory is no register: not written down
            }
            _ => match self.registers.get(&register) {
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

    pub fn set_register(&mut self, register: u32, value: u32) {
        match register {
            0 => self.place = self.place & !0x7fff_ffff | (value & 0x7fff_ffff) as u64,
            6 => self.place = self.place & 0x7fff_ffff | (value as u64) << 31,
            1 => drop(self.memory.write_all_at(&value.to_le_bytes(), self.place)),
            0xde3 | 0x16061 => self.note("write", register, value), // the card's own, nobody can change them
            _ => {
                self.note("write", register, value);
                self.registers.insert(register, value);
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

    fn read(&mut self, window: u32, at: u64, bytes: &mut [u8], _: &Pc) {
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

    fn write(&mut self, window: u32, at: u64, bytes: &[u8], _: &Pc) {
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
                    self.set_register((at / 4) as u32 + i as u32, u32::from_le_bytes([word[0], word[1], word[2], word[3]]));
                }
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
