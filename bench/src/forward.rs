//! The other side of Apple's forwarding Metal part (`AppleParavirtGPU`), as far as it is needed to see what macOS hands over:
//! it answers every command, carries out only what a `Drawer` can, and writes everything down. How it talks was read in Apple's driver.
use crate::wire::{Device, Pc};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{atomic::{AtomicU64, Ordering}, mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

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

/// Carries out the work that the card gets.
pub trait Drawer: Send {
    /// `what`: the command's own words, without its head.
    fn command(&mut self, command: u16, what: &[u8], pc: &Pc);
}

/// One of the rings that commands come in.
#[derive(Clone)]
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

type Registers = Arc<Mutex<HashMap<u32, u32>>>;

/// The card as the PC sees it. The work itself is done beside it, so that the PC never waits for a bell.
pub struct Forward {
    settings: [u8; 4096],
    registers: Registers,
    bells: mpsc::Sender<(Bell, Pc)>,
    log: File,
    /// Where the page stands that the PC and its screen share. 0: nowhere yet.
    screen: Arc<AtomicU64>,
    /// When the screen last began a picture.
    begun: Instant,
}
enum Bell {
    /// The card was switched on.
    On,
    Ring(u32),
}

struct Back {
    registers: Registers,
    /// Width and height of the screen, if one is plugged in, and the page that it shares with the PC.
    size: Option<[u16; 2]>,
    screen: Arc<AtomicU64>,
    drawer: Option<Box<dyn Drawer>>,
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

fn happens(registers: &Registers, pc: &Pc, at: u64, what: u32) {
    let mut there = [0; 8];
    if pc.read(at + 0x100, &mut there) {
        pc.write(at + 0x100, &(word(&there, 0) | what).to_le_bytes());
        *registers.lock().unwrap().entry(5).or_default() |= 1;
        pc.ring(0);
    }
}

impl Forward {
    /// `other`: answers that differ from `FACTS`; `size`: of the screen that is plugged in.
    pub fn new(folder: PathBuf, other: &[(u32, u32)], drawer: Option<Box<dyn Drawer>>, size: Option<[u16; 2]>) -> std::io::Result<Forward> {
        fs::create_dir_all(&folder)?;
        let log = File::options().create(true).append(true).open(folder.join("log.txt"))?;
        let mut settings = [0; 4096];
        let mut put = |at: usize, bytes: &[u8]| settings[at..at + bytes.len()].copy_from_slice(bytes);
        put(0x00, &[0x6b, 0x10, 0xee, 0xee]); // the number that Apple's forwarding driver looks for
        put(0x06, &[0x10, 0x00, 0x01, 0x00, 0x80, 0x03]); // has a list of abilities; graphics, but no VGA
        put(0x34, &[0xa0]);
        put(0x3d, &[0x01]);
        put(0xa0, &[0x05, 0x00, 0x80, 0x00]); // interrupts by message, 64 bits
        let registers = Registers::new(Mutex::new(HashMap::from([(0x8b, 1)]))); // one screen, with nothing connected
        let screen = Arc::new(AtomicU64::new(0));
        let mut back = Back {
            registers: registers.clone(),
            size,
            screen: screen.clone(),
            drawer,
            rings: BTreeMap::new(),
            tasks: BTreeMap::new(),
            facts: FACTS.iter().map(|&(number, _, value)| (number, other.iter().find(|o| o.0 == number).map_or(value, |o| o.1))).collect(),
            folder,
            log: log.try_clone()?,
            count: 0,
            seen: BTreeSet::new(),
        };
        let (bells, heard) = mpsc::channel();
        thread::Builder::new().stack_size(64 << 20).spawn(move || {
            while let Ok((bell, pc)) = heard.recv() {
                back.hear(bell, &pc);
            }
        })?;
        Ok(Forward { settings, registers, bells, log, screen, begun: Instant::now() })
    }

    fn note(&mut self, text: &str) {
        let _ = writeln!(self.log, "{text}");
    }
    fn get(&self, register: u32) -> u32 {
        self.registers.lock().unwrap().get(&register).copied().unwrap_or(0)
    }
}

impl Back {
    fn note(&mut self, text: &str) {
        let _ = writeln!(self.log, "{text}");
    }
    fn get(&self, register: u32) -> u32 {
        self.registers.lock().unwrap().get(&register).copied().unwrap_or(0)
    }

    fn hear(&mut self, bell: Bell, pc: &Pc) {
        match bell {
            // the first ring stands after the page of stamps
            Bell::On => {
                let (first, start) = (self.get(12), self.get(4) >> 12);
                let pages = (first + start..first + (self.get(1) >> 12)).collect();
                self.registers.lock().unwrap().insert(3, 0);
                self.rings = BTreeMap::from([(0, Ring { pages, places: None, stamp: 0 })]);
                self.tasks.clear();
            }
            Bell::Ring(number) => {
                if !self.rings.contains_key(&number) {
                    return self.note(&format!("a bell for ring {number}, which there is not"));
                }
                // one ring can wait for another: all are looked at until none goes on
                while self.rings.keys().copied().collect::<Vec<_>>().into_iter().fold(false, |on, ring| self.take_new(pc, ring) || on) {}
            }
        }
    }
    /// The PC made a page to share with a screen: the screen says there what it is.
    fn plug(&mut self, pc: &Pc, port: u32, at: u64) {
        let half = |place: u64, value: u16| pc.write(at + place, &value.to_le_bytes());
        half(0x12, port as u16);
        let Some([width, height]) = self.size.filter(|_| port == 0) else { return };
        pc.write(at, &1u32.to_le_bytes()); // its number
        pc.write(at + 4, b"Hackbook\0");
        half(0x14, 600); // millimetres
        half(0x16, 340);
        pc.write(at + 0x50, &[1]);
        pc.write(at + 0x200, &1u32.to_le_bytes());
        half(0x208, 1); // one size, 60 times a second
        half(0x210, width);
        half(0x212, height);
        pc.write(at + 0x214, &(60u32 << 16).to_le_bytes());
        self.screen.store(at, Ordering::Release);
        self.happens(pc, at, 4);
    }
    /// Tells the PC that something happened at the screen: 1 a picture is through, 4 it is there, 8 it is gone.
    fn happens(&self, pc: &Pc, at: u64, what: u32) {
        happens(&self.registers, pc, at, what);
    }
    /// Whether everything that a command waits for is done.
    fn ready(&self, pc: &Pc, command: &[u8]) -> bool {
        let barriers = (word(command, 0) >> 16) as usize;
        (0..barriers).all(|i| {
            let mut stamp = [0; 4];
            pc.read(page(self.get(12)) + word(command, 12 + i * 8) as u64 * 4, &mut stamp);
            word(&stamp, 0).wrapping_sub(word(command, 16 + i * 8)) as i32 >= 0
        })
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
        if let Some(drawer) = &mut self.drawer {
            drawer.command(command, what, pc);
        }
        match command {
            1 => self.plug(pc, task, page(word(what, 4))),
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

    /// Takes the commands of a ring that are new, and says whether there were any.
    fn take_new(&mut self, pc: &Pc, number: u32) -> bool {
        let Some(Ring { pages, places, stamp }) = self.rings.get(&number).cloned() else { return false };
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
        let start = at;
        while at != end {
            let length = word(&read(at, 12), 4);
            if length < 12 || length > end.wrapping_sub(at) || length > size {
                self.note(&format!("ring {number}: a command of {length} bytes at {at:#x}, written up to {end:#x}"));
                match places {
                    Some(places) => drop(pc.write(places + 4, &end.to_le_bytes())),
                    None => drop(self.registers.lock().unwrap().insert(3, end)),
                }
                return true;
            }
            let command = read(at, length as usize);
            if !self.ready(pc, &command) {
                break;
            }
            self.command(pc, number, &command);
            at = at.wrapping_add(length);
            let answer = word(&command, 8);
            if answer != 0 {
                pc.write(page(self.get(12)) + stamp as u64 * 4, &answer.to_le_bytes());
            }
            match places {
                Some(places) => drop(pc.write(places + 4, &at.to_le_bytes())),
                None => drop(self.registers.lock().unwrap().insert(3, at)),
            }
            if answer != 0 {
                *self.registers.lock().unwrap().entry(6).or_default() |= 1 << (stamp % 32);
                pc.ring(0);
            }
        }
        at != start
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

    fn tick(&mut self, pc: &Pc) {
        let at = self.screen.load(Ordering::Acquire);
        if at == 0 || self.begun.elapsed() < Duration::from_millis(16) {
            return;
        }
        self.begun = Instant::now();
        let mut wanted = [0; 4];
        if pc.read(at + 0x104, &mut wanted) && wanted[0] & 1 == 1 {
            happens(&self.registers, pc, at, 1);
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
            5 | 6 | 11 => self.registers.lock().unwrap().insert(register, 0).unwrap_or(0), // what happened; gone when it is read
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
        self.registers.lock().unwrap().insert(register, value);
        let bell = match register {
            0 if value & 1 != 0 => Bell::On,
            2 => Bell::Ring(0),
            8 => Bell::Ring(value),
            13 if value & 0x7fff_ffff != VERSION => {
                self.registers.lock().unwrap().insert(13, VERSION | 0x8000_0000);
                return;
            }
            _ => return,
        };
        let _ = self.bells.send((bell, pc.clone()));
    }
}
