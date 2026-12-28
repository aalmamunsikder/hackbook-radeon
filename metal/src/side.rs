//! The card with all that the drawing side keeps in its memory: shaders, tables, the ring for values, and each program's addresses.
use crate::{draw::{Placed, Table}, orders::Orders, space::{Heap, Space, CARD}};
use bench::{card::Card, wire::Pc};
use shader::{entry, translate::{self, Code, Settings}};
use std::{collections::HashMap, os::unix::fs::FileExt, sync::Arc};

/// For each half of the card.
const RING: u32 = 22 << 16;
/// Tables and small things that only one list of orders needs.
const SMALL: u64 = 16 << 20;

pub struct Side {
    pub card: Card,
    pub heap: Heap,
    ring: u64,
    /// Zeros, for everything that a program didn't give to a shader.
    nothing: u64,
    small: u64,
    used: u64,
    shaders: HashMap<Vec<u8>, Result<Arc<Placed>, String>>,
}

pub type Doing<T> = Result<T, String>;

impl Side {
    pub fn new(card: Card) -> Doing<Side> {
        // the first and the last megabytes belong to the driver and to the card itself
        let mut heap = Heap::new(64 << 20, ((bench::card::MEMORY_MB as u64) << 20) - (64 << 20));
        let full = || "the card's memory is full".to_string();
        let ring = heap.take(RING as u64 * 2, 1 << 16).ok_or_else(full)?;
        let small = heap.take(SMALL, 1 << 16).ok_or_else(full)?;
        let nothing = heap.take(1 << 16, 1 << 16).ok_or_else(full)?;
        card.memory.write_all_at(&[0; 1 << 16], nothing).map_err(|e| e.to_string())?;
        Ok(Side { card, heap, ring, nothing, small, used: 0, shaders: HashMap::new() })
    }
    pub fn space(&mut self) -> Doing<Space> {
        Space::new(&mut self.card, &mut self.heap).ok_or_else(|| "no memory for address tables".into())
    }
    pub fn write(&mut self, at: u64, bytes: &[u8]) -> Doing<()> {
        self.card.memory.write_all_at(bytes, at - CARD).map_err(|e| e.to_string())
    }
    pub fn read(&self, at: u64, size: usize) -> Vec<u8> {
        let mut all = vec![0; size];
        let _ = self.card.memory.read_exact_at(&mut all, at - CARD);
        all
    }
    /// A piece of memory that stays, as programs see it.
    pub fn keep(&mut self, size: u64, even: u64) -> Doing<u64> {
        self.heap.take(size, even).map(|at| at + CARD).ok_or_else(|| "the card's memory is full".into())
    }
    pub fn give(&mut self, at: u64) {
        self.heap.give(at - CARD);
    }
    /// Puts something down for the list of orders that is being written.
    pub fn small(&mut self, bytes: &[u8]) -> Doing<u64> {
        let at = self.used.next_multiple_of(256);
        if at + bytes.len() as u64 > SMALL {
            return Err("too many small things for one list of orders".into());
        }
        self.used = at + bytes.len() as u64;
        let at = self.small + at + CARD;
        self.write(at, bytes)?;
        Ok(at)
    }
    /// Whether the list should end soon: a draw can need some hundred kilobytes.
    pub fn nearly_full(&self) -> bool {
        self.used > SMALL * 3 / 4
    }
    pub fn table(&mut self, table: &mut Table) -> Doing<u64> {
        table.ring(self.ring + CARD);
        table.0[..entry::SHARED as usize * 8].chunks_exact_mut(8).filter(|slot| slot.iter().all(|&byte| byte == 0)).for_each(|slot| slot.copy_from_slice(&(self.nothing + CARD).to_le_bytes()));
        self.small(&table.0)
    }

    /// Makes a shader ready, or finds it again. `key`: what makes it different from others.
    pub fn shader(&mut self, key: Vec<u8>, make: impl FnOnce() -> Doing<Code>) -> Doing<Arc<Placed>> {
        if let Some(there) = self.shaders.get(&key) {
            return there.clone();
        }
        let done = make().and_then(|code| self.place(code)).map(Arc::new);
        self.shaders.insert(key, done.clone());
        done
    }
    pub fn from_text(&mut self, text: &str) -> Doing<Arc<Placed>> {
        self.shader(text.as_bytes().to_vec(), || translate::card_of(text, &Settings::default()))
    }
    fn place(&mut self, mut code: Code) -> Doing<Placed> {
        let mut bytes = std::mem::take(&mut code.bytes);
        // the card reads ahead: behind the shader stand orders to stop
        let size = bytes.len().next_multiple_of(256) + 256;
        bytes.resize(bytes.len().next_multiple_of(4), 0);
        while bytes.len() < size {
            bytes.extend(0xbf9f_0000u32.to_le_bytes());
        }
        let at = self.keep(size as u64, 256)?;
        for &(place, far, upper) in &code.addresses {
            let address = at + far;
            let word = if upper { (address >> 32) as u32 } else { address as u32 };
            bytes[place..place + 4].copy_from_slice(&word.to_le_bytes());
        }
        self.write(at, &bytes)?;
        let placed = Placed { at, code };
        if placed.needs_more() {
            return Err(format!("{} needs memory for its registers", placed.name()));
        }
        Ok(placed)
    }

    /// A new list, with all that never changes.
    pub fn begin(&mut self) -> Orders {
        self.used = 0;
        let mut orders = Orders::default();
        orders.begin();
        orders.values_ring(self.ring + CARD, RING);
        orders
    }
    /// Lets the card carry the list out for a user.
    pub fn run(&mut self, user: u32, orders: &Orders, pc: &Pc) {
        self.card.list(user, &orders.0, pc);
    }
}
