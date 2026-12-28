//! The other side of Apple's forwarding Metal part (`AppleParavirtGPU`), as far as it is needed to see what macOS hands over:
//! it answers every command at once, carries nothing out, and writes everything down. How it talks was read in Apple's driver.
use crate::wire::{Device, Pc};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Write as _;
use std::path::PathBuf;

const WINDOW: u64 = 16 << 10;
/// The registers start here in the window.
const REGISTERS: u64 = 0x1000;
/// The version of the talk that this side knows.
const VERSION: u32 = 6;
const PAGE: usize = 4096;

/// What the card says about itself: the number that Apple's driver knows it by, its name, our answer.
pub const FACTS: [(u32, &str, u32); 41] = [
    (0x01, "MSAASamples", 8),
    (0x02, "D24S8Supported", 0),
    (0x03, "MaxThreadsPerThreadgroupW", 1024),
    (0x04, "MaxThreadsPerThreadgroupH", 1024),
    (0x05, "MaxThreadsPerThreadgroupD", 1024),
    (0x06, "MaxThreadgroupMemoryLength", 65536),
    (0x07, "IsFramebufferReadSupported", 0),
    (0x08, "IsRGB10A2GammaSupported", 1),
    (0x09, "SupportsNativeHardwareFP16", 1),
    (0x0a, "DeserializerVersion", u32::MAX),
    (0x0b, "PrimitiveTypeSupport", u32::MAX),
    (0x0c, "SupportsMultiplaneTextures", 1),
    (0x0d, "LinearTextureAlignment", 256),
    (0x0e, "HeapBuffers", 1),
    (0x0f, "HeapBufferAlignment", 256),
    (0x10, "HeapTextures", 1),
    (0x11, "BufferFromIOSurface", 1),
    (0x12, "MaxMetalShaderVersion", 0x20007),
    (0x13, "SupportsSharedTextures", 1),
    (0x14, "MaxVertexAmplificationCount", 2),
    (0x15, "SupportsProgrammableSamplePositions", 1),
    (0x16, "RasterizationRateLayerCount", 0),
    (0x17, "TileShaders", 0),
    (0x18, "ImageBlocks", 0),
    (0x19, "RasterOrderGroups", 1),
    (0x1a, "MemoryOrderAtomics", 1),
    (0x1b, "LargeMRT", 1),
    (0x1c, "SupportFlags2023", 0b110),
    (0x1d, "MaxTotalComputeThreadsPerThreadgroup", 1024),
    (0x1e, "MaxComputeLocalMemorySizes", 65536),
    (0x1f, "MaxComputeThreadgroupMemory", 65536),
    (0x20, "MaxComputeThreadgroupMemoryAlignmentBytes", 16),
    (0x21, "SupportFlags2024", 0b1111_1111_1111),
    (0x22, "GpuCoreCount", 32),
    (0x23, "MaxTextureLayers", 2048),
    (0x24, "MaxPredicatedNestingDepth", 4),
    (0x25, "HostGPUFamily", 2002),
    (0x26, "ArgumentBuffersTier", 1),
    (0x27, "ArgumentBuffersMaxSamplerCount", 2048),
    (0x28, "MinimumLinearTextureAlignment", 256),
    (0x29, "SupportedTextureWriteRoundingModes", 3),
];

fn name(command: u16) -> &'static str {
    match command {
        1 => "screen: shared state",
        2 => "screen: on",
        4 => "screen: pointer picture",
        5 => "screen: pointer place",
        6 => "screen: present",
        7 => "screen: colours",
        0x1e => "empty, for its answer",
        0x20 => "task ends",
        0x22 => "memory goes",
        0x25 => "object goes",
        0x28 => "objects go",
        0x30 => "queue begins",
        0x31 => "queue ends",
        0x33 => "list of objects",
        0x34 => "memory from the drive",
        0x35 => "memory to the PC",
        0x36 | 0x41 => "shared picture goes",
        0x37 => "WORK",
        0x38 => "task begins",
        0x39 => "memory comes",
        0x3a => "what are you?",
        0x3b => "COMPUTE PIPELINE",
        0x3c => "memory moved",
        _ => "?",
    }
}

/// One of the rings that commands come in.
struct Ring {
    /// The pages of its commands.
    pages: Vec<u32>,
    /// Where its places stand in the PC's memory, for all but the first ring.
    places: Option<u64>,
    stamp: u32,
}

struct Task {
    root: u32,
    /// Where its list of objects stands in its own memory, and the size.
    objects: Option<(u64, u32)>,
}

pub struct Forward {
    settings: [u8; 4096],
    registers: HashMap<u32, u32>,
    rings: BTreeMap<u32, Ring>,
    tasks: BTreeMap<u32, Task>,
    facts: Vec<(u32, u32)>,
    folder: PathBuf,
    log: File,
    count: u32,
    /// Objects that are written down already.
    seen: BTreeSet<(u32, u32, u64, u32)>,
}

fn word(bytes: &[u8], at: usize) -> u32 {
    bytes.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}
fn long(bytes: &[u8], at: usize) -> u64 {
    word(bytes, at) as u64 | (word(bytes, at + 4) as u64) << 32
}
fn page(number: u32) -> u64 {
    (number as u64 & 0x7fff_ffff) << 12
}

impl Forward {
    /// `other`: answers that differ from `FACTS`.
    pub fn new(folder: PathBuf, other: &[(u32, u32)]) -> std::io::Result<Forward> {
        fs::create_dir_all(&folder)?;
        let log = File::create(folder.join("log.txt"))?;
        let mut settings = [0; 4096];
        let mut put = |at: usize, bytes: &[u8]| settings[at..at + bytes.len()].copy_from_slice(bytes);
        put(0x00, &[0x6b, 0x10, 0xee, 0xee]); // the number that Apple's forwarding driver looks for
        put(0x06, &[0x10, 0x00, 0x01, 0x00, 0x80, 0x03]); // has a list of abilities; graphics, but no VGA
        put(0x34, &[0xa0]);
        put(0x3d, &[0x01]);
        put(0xa0, &[0x05, 0x00, 0x80, 0x00]); // interrupts by message, 64 bits
        Ok(Forward {
            settings,
            registers: HashMap::from([(0x8b, 1)]), // one screen, with nothing connected
            rings: BTreeMap::new(),
            tasks: BTreeMap::new(),
            facts: FACTS.iter().map(|&(number, _, value)| (number, other.iter().find(|o| o.0 == number).map_or(value, |o| o.1))).collect(),
            folder,
            log,
            count: 0,
            seen: BTreeSet::new(),
        })
    }

    fn note(&mut self, text: &str) {
        let _ = writeln!(self.log, "{text}");
    }

    fn get(&self, register: u32) -> u32 {
        self.registers.get(&register).copied().unwrap_or(0)
    }

    /// Where a place in a task's own memory stands in the PC's.
    fn place(&self, pc: &Pc, task: u32, address: u64) -> Option<u64> {
        let mut head = [0; 8];
        pc.read(page(self.tasks.get(&task)?.root), &mut head).then_some(())?;
        let mut entry = word(&head, 0);
        for level in (0..word(&head, 4).min(4)).rev() {
            let mut bytes = [0; 4];
            pc.read(page(entry) + (address >> (12 + 10 * level) & 0x3ff) * 4, &mut bytes).then_some(())?;
            entry = word(&bytes, 0);
            (entry != 0).then_some(())?;
        }
        Some(page(entry) + address % PAGE as u64)
    }

    /// Reads a task's own memory.
    fn task_memory(&self, pc: &Pc, task: u32, address: u64, size: usize) -> Option<Vec<u8>> {
        let mut all = Vec::new();
        while all.len() < size {
            let at = address.checked_add(all.len() as u64)?;
            let mut part = vec![0; (PAGE - at as usize % PAGE).min(size - all.len())];
            pc.read(self.place(pc, task, at)?, &mut part).then_some(())?;
            all.extend(part);
        }
        Some(all)
    }

    fn save(&mut self, what: &str, bytes: &[u8]) {
        self.count += 1;
        let name = format!("{:05}-{what}.bin", self.count);
        let _ = fs::write(self.folder.join(&name), bytes);
        self.note(&format!("    {name}: {} bytes", bytes.len()));
    }

    /// Writes down the objects of a task that are new.
    fn look_at_objects(&mut self, pc: &Pc, task: u32) {
        let Some((at, size)) = self.tasks.get(&task).and_then(|task| task.objects) else { return };
        // The heap begins with a table; objects made later may stand past the first page of it.
        let Some(table) = self.task_memory(pc, task, at, (size as usize).min(12 << 12)) else {
            return self.note("    the list of objects cannot be read");
        };
        for (number, entry) in table.chunks_exact(12).enumerate() {
            let (kind, length, place) = (entry[0], word(entry, 0) >> 8, long(entry, 4));
            let key = (task, number as u32, place, word(entry, 0));
            if kind == 0 || length > 1 << 20 || !self.seen.insert(key) {
                continue;
            }
            let Some(object) = self.task_memory(pc, task, place, length as usize) else {
                self.note(&format!("    object {number} of kind {kind} cannot be read"));
                continue;
            };
            self.save(&format!("task{task}-object{number}-kind{kind}"), &object);
            if kind == 6 {
                // A function: where its code stands, and how long it is.
                if let Some(code) = self.task_memory(pc, task, long(&object, 0), word(&object, 8) as usize) {
                    self.save(&format!("task{task}-object{number}-code"), &code);
                }
            }
        }
    }

    /// Carries a command out as far as the PC can see, and writes it down.
    fn command(&mut self, pc: &Pc, ring: u32, bytes: &[u8]) {
        let (command, barriers) = (word(bytes, 0) as u16, (word(bytes, 0) >> 16) as usize);
        let what = bytes.get(12 + barriers * 8..).unwrap_or_default();
        let mut line = format!("ring {ring} {command:#04x} {} answer {:#x}:", name(command), word(bytes, 8));
        for i in 0..barriers {
            let _ = write!(line, " (after {}={:#x})", word(bytes, 12 + i * 8), word(bytes, 16 + i * 8));
        }
        for part in what.chunks(4) {
            let _ = write!(line, " {:08x}", word(part, 0));
        }
        self.note(&line);
        let task = word(what, 0);
        match command {
            0x3a => {
                let mut all: Vec<u8> = Vec::new();
                for (number, value) in &self.facts {
                    all.extend(number.to_le_bytes());
                    all.extend(value.to_le_bytes());
                }
                all.resize(word(what, 4) as usize * 8, 0);
                pc.write(page(word(what, 8)), &all);
            }
            0x38 => drop(self.tasks.insert(task >> 1, Task { root: word(what, 12), objects: None })),
            0x20 => drop(self.tasks.remove(&task)),
            0x33 => {
                if let Some(entry) = self.tasks.get_mut(&task) {
                    entry.objects = Some((page(word(what, 4)), word(what, 8)));
                }
            }
            0x30 => {
                // The queue's five words stand in the page of rings: written up to, read up to, -, its stamp, its page of pages.
                let places = page(self.get(7)) + 0x400 + (task as u64 - 1) * 20;
                let mut words = [0; 20];
                let mut list = vec![0; PAGE];
                if pc.read(places, &mut words) && pc.read(page(word(&words, 16)), &mut list) {
                    let pages = list.chunks_exact(4).map(|entry| word(entry, 0)).take_while(|&entry| entry != 0).collect();
                    self.rings.insert(task, Ring { pages, places: Some(places), stamp: word(&words, 12) & 0xffff });
                }
            }
            0x31 => drop(self.rings.remove(&task)),
            0x37 => {
                self.look_at_objects(pc, 0);
                self.look_at_objects(pc, task);
                let start = 12 + word(what, 4) as usize * 24;
                for i in 0..word(what, 8) as usize {
                    let (at, size) = (long(what, start + i * 16), long(what, start + i * 16 + 8) as usize);
                    match self.task_memory(pc, task, at, size.min(1 << 26)) {
                        Some(work) => self.save(&format!("task{task}-work{i}"), &work),
                        None => self.note(&format!("    the work at {at:#x} ({size} bytes) cannot be read")),
                    }
                }
            }
            0x3b => {
                self.look_at_objects(pc, 0);
                self.look_at_objects(pc, task);
                // The answer is a list of pairs: threads in a group, ?, threads at once, memory of a group.
                for (i, (key, value)) in [(1, 1024), (2, 0), (3, 32), (4, 0), (0, 0), (0, 0)].into_iter().take(word(what, 12) as usize).enumerate() {
                    let place = self.place(pc, task, long(what, 16) + i as u64 * 8);
                    if !place.is_some_and(|place| pc.write(place, &(key as u64 | (value as u64) << 32).to_le_bytes())) {
                        self.note("    the place for the answer cannot be reached");
                        break;
                    }
                }
            }
            _ => {}
        }
    }

    /// Takes the commands of a ring until there are none: the PC rings only when it sees that all before were read, so a
    /// command that comes while the last one is carried out has no bell of its own.
    fn take(&mut self, pc: &Pc, number: u32) {
        while self.take_new(pc, number) {}
    }

    /// Takes the commands of a ring that are new, and says whether there were any.
    fn take_new(&mut self, pc: &Pc, number: u32) -> bool {
        let Some(ring) = self.rings.get(&number) else {
            self.note(&format!("a bell for ring {number}, which there is not"));
            return false;
        };
        let (pages, places, stamp) = (ring.pages.clone(), ring.places, ring.stamp);
        let size = (pages.len() * PAGE) as u32;
        let mut state = [0; 8];
        match places {
            Some(places) => drop(pc.read(places, &mut state)),
            None => {
                state[..4].copy_from_slice(&self.get(2).to_le_bytes());
                state[4..].copy_from_slice(&self.get(3).to_le_bytes());
            }
        }
        let (end, mut at) = (word(&state, 0), word(&state, 4));
        if size == 0 {
            self.note(&format!("ring {number} has no memory"));
            return false;
        }
        if at == end {
            return false;
        }
        let read = |mut from: u32, count: usize| {
            let mut all = Vec::with_capacity(count);
            while all.len() < count {
                let place = (from % size) as usize;
                let mut part = vec![0; (PAGE - place % PAGE).min(count - all.len())];
                pc.read(page(pages[place / PAGE]) + (place % PAGE) as u64, &mut part);
                from = from.wrapping_add(part.len() as u32);
                all.extend(part);
            }
            all
        };
        let mut answered = false;
        while at != end {
            let length = word(&read(at, 12), 4);
            if length < 12 || length > end.wrapping_sub(at) || length > size {
                self.note(&format!("ring {number}: a command of {length} bytes at {at:#x}, written up to {end:#x}"));
                at = end;
                break;
            }
            let command = read(at, length as usize);
            self.command(pc, number, &command);
            at = at.wrapping_add(length);
            let answer = word(&command, 8);
            if answer != 0 {
                pc.write(page(self.get(12)) + stamp as u64 * 4, &answer.to_le_bytes());
                answered = true;
            }
        }
        match places {
            Some(places) => drop(pc.write(places + 4, &at.to_le_bytes())),
            None => drop(self.registers.insert(3, at)),
        }
        if answered {
            *self.registers.entry(6).or_default() |= 1 << (stamp % 32);
            pc.ring(0);
        }
        places.is_some()
    }
}

impl Device for Forward {
    fn window(&self, number: u32) -> u64 {
        match number {
            0 => WINDOW,
            7 => 4096,
            _ => 0,
        }
    }

    fn read(&mut self, window: u32, at: u64, bytes: &mut [u8], _: &Pc) {
        bytes.fill(0);
        if at.checked_add(bytes.len() as u64).is_none_or(|end| end > self.window(window)) {
            return;
        }
        if window == 7 {
            return bytes.copy_from_slice(&self.settings[at as usize..at as usize + bytes.len()]);
        }
        if at < REGISTERS || !at.is_multiple_of(4) {
            return self.note(&format!("read of {at:#x}, {} bytes", bytes.len()));
        }
        let register = ((at - REGISTERS) / 4) as u32;
        let value = match register {
            5 | 6 | 11 => self.registers.insert(register, 0).unwrap_or(0), // what happened; gone when it is read
            _ => self.get(register),
        };
        if !matches!(register, 3 | 5 | 6 | 11) {
            self.note(&format!("read {:#x} = {value:#x}", register * 4));
        }
        for (byte, value) in bytes.iter_mut().zip(value.to_le_bytes()) {
            *byte = value;
        }
    }

    fn write(&mut self, window: u32, at: u64, bytes: &[u8], pc: &Pc) {
        if at.checked_add(bytes.len() as u64).is_none_or(|end| end > self.window(window)) {
            return;
        }
        if window == 7 {
            for (i, &byte) in bytes.iter().enumerate() {
                let place = at as usize + i;
                if matches!(place, 0x4 | 0x5 | 0xc | 0xd | 0x10..=0x13 | 0x3c | 0xa2..=0xaf) {
                    self.settings[place] = byte;
                }
            }
            return;
        }
        if at < REGISTERS || !at.is_multiple_of(4) || bytes.len() != 4 {
            return self.note(&format!("write to {at:#x}: {bytes:02x?}"));
        }
        let (register, value) = (((at - REGISTERS) / 4) as u32, word(bytes, 0));
        if !matches!(register, 2 | 8) {
            self.note(&format!("write {:#x} = {value:#x}", register * 4));
        }
        self.registers.insert(register, value);
        match register {
            // On: the first ring stands after the page of stamps.
            0 if value & 1 != 0 => {
                let (first, start) = (self.get(12), self.get(4) >> 12);
                let pages = (first + start..first + (self.get(1) >> 12)).collect();
                self.registers.insert(3, 0);
                self.rings = BTreeMap::from([(0, Ring { pages, places: None, stamp: 0 })]);
                self.tasks.clear();
            }
            2 => self.take(pc, 0),
            8 => self.take(pc, value),
            13 if value & 0x7fff_ffff != VERSION => drop(self.registers.insert(13, VERSION | 0x8000_0000)),
            _ => {}
        }
    }
}
