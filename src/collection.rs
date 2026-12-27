//! Reads a macOS kernel collection: one big Mach-O file with all kexts in it. Nothing in the file is trusted.
use std::{collections::HashMap, ops::Range};

const FILESET: u32 = 0x8000_0035;
const SEGMENT: u32 = 0x19;
const SYMBOLS: u32 = 0x2;

#[derive(Debug, Clone, Copy)]
struct Segment {
    address: u64,
    offset: u64,
    size: u64,
}

pub struct Collection<'a> {
    file: &'a [u8],
    kexts: Vec<(String, usize)>,
}

/// One kext in the collection, with the names it defines.
pub struct Kext<'a> {
    file: &'a [u8],
    segments: Vec<Segment>,
    symbols: HashMap<String, u64>,
    addresses: Vec<u64>,
}

fn bytes(file: &[u8], at: usize, length: usize) -> Option<&[u8]> {
    file.get(at..at.checked_add(length)?)
}

pub fn u32_at(file: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes(file, at, 4)?.try_into().ok()?))
}

pub fn u64_at(file: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes(file, at, 8)?.try_into().ok()?))
}

fn text(file: &[u8], at: usize) -> Option<String> {
    let rest = file.get(at..)?;
    let end = rest.iter().position(|byte| *byte == 0)?;
    Some(String::from_utf8_lossy(&rest[..end]).into_owned())
}

/// The load commands of the Mach-O that starts at `start`: kind and place in the file.
fn commands(file: &[u8], start: usize) -> Option<Vec<(u32, usize)>> {
    if u32_at(file, start)? != 0xfeed_facf {
        return None;
    }
    let count = u32_at(file, start.checked_add(16)?)?;
    let mut at = start.checked_add(32)?;
    let mut all = Vec::new();
    for _ in 0..count {
        let size = u32_at(file, at.checked_add(4)?)? as usize;
        if size < 8 {
            return None;
        }
        all.push((u32_at(file, at)?, at));
        at = at.checked_add(size)?;
    }
    Some(all)
}

impl<'a> Collection<'a> {
    pub fn read(file: &'a [u8]) -> Option<Collection<'a>> {
        let mut kexts = Vec::new();
        for (kind, at) in commands(file, 0)? {
            if kind == FILESET {
                let name = text(file, at.checked_add(u32_at(file, at + 24)? as usize)?)?;
                kexts.push((name, usize::try_from(u64_at(file, at + 16)?).ok()?));
            }
        }
        (!kexts.is_empty()).then_some(Collection { file, kexts })
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.kexts.iter().map(|(name, _)| name.as_str())
    }

    /// Where the header of a kext stands in the file.
    pub fn place(&self, name: &str) -> Option<usize> {
        self.kexts.iter().find(|(other, _)| other == name).map(|(_, start)| *start)
    }

    pub fn kext(&self, name: &str) -> Option<Kext<'a>> {
        Kext::read(self.file, self.place(name)?)
    }
}

impl<'a> Kext<'a> {
    fn read(file: &'a [u8], start: usize) -> Option<Kext<'a>> {
        let (mut segments, mut symbols, mut addresses) = (Vec::new(), HashMap::new(), Vec::new());
        for (kind, at) in commands(file, start)? {
            if kind == SEGMENT {
                segments.push(Segment { address: u64_at(file, at + 24)?, offset: u64_at(file, at + 40)?, size: u64_at(file, at + 48)? });
            } else if kind == SYMBOLS {
                let (table, count) = (u32_at(file, at + 8)? as usize, u32_at(file, at + 12)? as usize);
                let names = u32_at(file, at + 16)? as usize;
                for index in 0..count {
                    let entry = table.checked_add(index.checked_mul(16)?)?;
                    // Only what the kext itself defines in one of its sections.
                    if bytes(file, entry, 16)?[4] & 0x0e != 0x0e {
                        continue;
                    }
                    let address = u64_at(file, entry + 8)?;
                    addresses.push(address);
                    symbols.insert(text(file, names.checked_add(u32_at(file, entry)? as usize)?)?, address);
                }
            }
        }
        addresses.sort_unstable();
        addresses.dedup();
        Some(Kext { file, segments, symbols, addresses })
    }

    pub fn symbols(&self) -> impl Iterator<Item = &str> {
        self.symbols.keys().map(String::as_str)
    }

    pub fn address(&self, symbol: &str) -> Option<u64> {
        self.symbols.get(symbol).copied()
    }

    /// Where the thing at `address` ends: at the next name or at the end of its segment.
    fn extent(&self, address: u64) -> Option<Range<usize>> {
        let segment = self.segments.iter().find(|s| s.address <= address && address - s.address < s.size)?;
        let next = self.addresses.partition_point(|other| *other <= address);
        let end = self.addresses.get(next).copied().unwrap_or(u64::MAX).min(segment.address.checked_add(segment.size)?);
        let place = |address: u64| usize::try_from(segment.offset.checked_add(address - segment.address)?).ok();
        Some(place(address)?..place(end)?)
    }

    /// The bytes behind a name.
    pub fn data(&self, symbol: &str) -> Option<&'a [u8]> {
        self.file.get(self.extent(self.address(symbol)?)?)
    }

    pub fn name_of(&self, address: u64) -> Option<&str> {
        self.symbols.iter().filter(|(_, other)| **other == address).map(|(name, _)| name.as_str()).min()
    }

    /// Whether the text stands anywhere in the kext's own segments, except in the names that all kexts share.
    pub fn says(&self, words: &str) -> bool {
        self.segments.iter().filter(|s| s.address != self.shared()).any(|s| {
            let range = usize::try_from(s.offset).ok().zip(usize::try_from(s.size).ok()).and_then(|(at, size)| bytes(self.file, at, size));
            range.is_some_and(|all| find(all, words.as_bytes()))
        })
    }

    /// `__LINKEDIT` is the last segment of a kext and the same for the whole collection.
    fn shared(&self) -> u64 {
        self.segments.iter().map(|s| s.address).max().unwrap_or(0)
    }
}

fn find(all: &[u8], words: &[u8]) -> bool {
    let Some(first) = words.first() else { return true };
    let mut rest = all;
    while let Some(at) = rest.iter().position(|byte| byte == first) {
        if rest[at..].starts_with(words) {
            return true;
        }
        rest = &rest[at + 1..];
    }
    false
}
