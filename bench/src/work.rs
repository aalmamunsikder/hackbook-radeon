//! The queues of the made-up card: it reads the orders out of memory and carries them out, as far as they have to do with memory,
//! registers and interrupts. Nothing is drawn. What it doesn't know goes to the log.
use crate::card::Card;
use crate::life::{long, word, GRAPHICS, OTHERS};
use crate::wire::Pc;

// Where things stand in the scheduler's orders, in bytes.
const KIND: usize = 108;
const BELL: usize = 72;
const LIST: usize = 76;
const PIPE: usize = 192;
/// Order, and where it says how to answer.
const STATUS: [(u32, usize); 8] = [(0, 200), (1, 128), (2, 148), (3, 20), (9, 24), (11, 8), (14, 8), (19, 4)];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    /// Orders of the 3D part ("PM4").
    Graphics,
    /// The scheduler's own.
    Scheduler,
    Copy,
}

#[derive(Clone, Debug)]
pub struct Queue {
    pub name: String,
    pub kind: Kind,
    /// Which bell rings for it, in steps of four bytes.
    pub bell: u32,
    base: u64,
    size: u64,
    /// Where it stands, and until where there is work; in bytes.
    at: u64,
    until: u64,
    report: u64,
    /// For its interrupts.
    ring: u32,
}

/// Whether a register exists once for each queue: which one is meant is chosen by the register 0xa900.
pub fn banked(register: u32) -> bool {
    (0x3209..0x3270).contains(&register) || (0x30e0..0x3100).contains(&register) || (0xc800..0xc807).contains(&register) || (0xc808..0xc8ff).contains(&register)
}

/// The part of the card that draws and calculates; see the folder `metal`. Without one, such orders only go to the log.
pub trait Painter: Send {
    /// Carries out an order: its number, its first word, and what follows. Says whether it knew it.
    fn order(&mut self, card: &mut Card, order: u32, head: u32, words: &[u32], pc: &Pc) -> bool;
}

impl Card {
    /// A queue that a driver describes with registers.
    pub fn queue_by_registers(&mut self, active: u32) {
        let choice = self.peek(0xa900);
        let (pipe, me, number) = (choice & 3, choice >> 2 & 3, choice >> 8 & 7);
        if active & 1 == 0 {
            let name = format!("{me}.{pipe}.{number}");
            self.life.queues.retain(|queue| queue.name != name);
            return;
        }
        let pair = |card: &Card, low: u32| card.peek(low) as u64 | (card.peek(low + 1) as u64) << 32;
        self.life.queues.retain(|queue| queue.name != format!("{me}.{pipe}.{number}"));
        let queue = Queue {
            name: format!("{me}.{pipe}.{number}"),
            kind: if me == 3 && pipe == 0 { Kind::Scheduler } else { Kind::Graphics },
            bell: self.peek(0x3218) >> 2 & 0x3ff_ffff,
            base: pair(self, 0x3211) << 8,
            size: 8 << (self.peek(0x321a) & 0x3f),
            at: 0,
            until: 0,
            report: pair(self, 0x3214),
            ring: number << 4 | me << 2 | pipe,
        };
        self.add(queue);
    }

    fn add(&mut self, queue: Queue) {
        self.say(&format!("QUEUE {}: {:?}, {:x} bytes, bell {:x}", queue.name, queue.kind, queue.size, queue.bell));
        self.life.queues.retain(|old| old.name != queue.name);
        self.life.queues.push(queue);
    }

    /// A queue of the copy engine, by registers.
    pub fn copy_queue(&mut self, first: u32, control: u32) {
        let name = format!("copy {:x}", first);
        self.life.queues.retain(|queue| queue.name != name);
        if control & 1 == 0 {
            return;
        }
        let bell = if self.peek(first + 0x12) >> 28 & 1 != 0 { self.peek(first + 0x2b) >> 2 & 0x3ff_ffff } else { !0 };
        let queue = Queue {
            name,
            kind: Kind::Copy,
            bell,
            base: (self.peek(first + 1) as u64 | (self.peek(first + 2) as u64) << 32) << 8,
            size: 4 << (control >> 1 & 0x1f),
            at: 0,
            until: 0,
            report: (self.peek(first + 9) as u64) | (self.peek(first + 8) as u64) << 32,
            ring: if first == 0x12e0 { 0 } else { 0x10 },
        };
        self.add(queue);
    }

    /// A queue that is described in memory.
    fn queue_by_memory(&mut self, name: String, at: u64, copy: bool, bell: u32, ring: u32, pc: &Pc) {
        let Some(list) = self.fetch(&GRAPHICS, at, 512 * if copy { 1 } else { 4 }, pc) else { return };
        let at = |i: usize| word(&list, i * 4);
        let filled = (0..list.len() / 4).filter(|&i| at(i) != 0).map(|i| format!("{i}={:x}", at(i))).collect::<Vec<_>>().join(" ");
        self.say(&format!("LIST {name}: {filled}"));
        let queue = if copy {
            Queue { name, kind: Kind::Copy, bell, base: (at(1) as u64 | (at(2) as u64) << 32) << 8, size: 4 << (at(0) >> 1 & 0x1f), at: 0, until: 0, report: at(8) as u64 | (at(9) as u64) << 32, ring }
        } else {
            Queue { name, kind: Kind::Graphics, bell, base: (at(136) as u64 | (at(137) as u64) << 32) << 8, size: 8 << (at(145) & 0x3f), at: 0, until: 0, report: at(139) as u64 | (at(140) as u64) << 32, ring }
        };
        self.add(queue);
    }

    /// Somebody rings: `value` is how much has been written into the queue altogether.
    pub fn ring(&mut self, bell: u32, value: u64, pc: &Pc) {
        if self.peek(0xde0) & 1 == 0 {
            return self.say(&format!("BELL {bell:x}: bells are switched off"));
        }
        let Some(i) = self.life.queues.iter().position(|queue| queue.bell == bell) else {
            return if bell != self.peek(0x1127) & 0x3ff_ffff { self.say(&format!("BELL {bell:x}: no queue has it")) };
        };
        let queue = &mut self.life.queues[i];
        queue.until = value * if queue.kind == Kind::Copy { 1 } else { 4 };
        self.work(pc);
    }

    /// Every queue goes on as far as it can.
    pub fn work(&mut self, pc: &Pc) {
        if self.life.working {
            return;
        }
        self.life.working = true;
        loop {
            let mut moved = false;
            let mut i = 0;
            while i < self.life.queues.len() {
                let queue = self.life.queues[i].clone();
                if queue.at < queue.until && self.awake(&queue) {
                    let long = (queue.until - queue.at).min(queue.size) as usize;
                    let mut data = Vec::with_capacity(long);
                    let from = queue.at % queue.size;
                    let first = long.min((queue.size - from) as usize);
                    for (at, size) in [(queue.base + from, first), (queue.base, long - first)] {
                        match self.fetch(&GRAPHICS, at, size, pc) {
                            Some(piece) => data.extend(piece),
                            None => {
                                self.say(&format!("QUEUE {} stops", queue.name));
                                self.life.queues[i].until = queue.at;
                            }
                        }
                    }
                    let done = if data.len() < long { 0 } else { self.carry_out(&queue, &data, pc) };
                    // an order may have changed the list of queues
                    if let Some(queue) = self.life.queues.iter_mut().find(|one| one.name == queue.name) {
                        queue.at += done as u64;
                        let (report, at, size) = (queue.report, if queue.kind == Kind::Copy { queue.at } else { queue.at / 4 }, if queue.kind == Kind::Copy { 8 } else { 4 });
                        if done > 0 {
                            moved = true;
                            self.store(&GRAPHICS, report, &at.to_le_bytes()[..size], pc);
                        }
                    }
                }
                i += 1;
            }
            if !moved {
                break;
            }
        }
        self.life.working = false;
    }

    /// Carries out a list of orders for a program, without a queue around it.
    pub fn list(&mut self, user: u32, words: &[u32], pc: &Pc) {
        let queue = Queue { name: "list".into(), kind: Kind::Graphics, bell: !0, base: 0, size: 0, at: 0, until: 0, report: 0, ring: 0 };
        let data = words.iter().flat_map(|word| word.to_le_bytes()).collect::<Vec<_>>();
        self.life.user = user;
        let done = self.carry_out(&queue, &data, pc);
        self.life.user = 0;
        if done < data.len() {
            self.say(&format!("LIST of user {user} stands still after {done:x} of {:x} bytes", data.len()));
        }
    }

    /// Whether the small processor behind a queue has been started.
    fn awake(&self, queue: &Queue) -> bool {
        let running = self.peek(0xc807);
        self.life.autoload && match (queue.kind, queue.name.as_str()) {
            (Kind::Scheduler, _) => running >> 26 & 1 != 0 && running >> 16 & 1 == 0,
            (_, name) if name.starts_with("3.1") => running >> 27 & 1 != 0 && running >> 17 & 1 == 0,
            _ => true,
        }
    }

    /// Returns how many bytes are done; less than all of them if it has to wait for something.
    fn carry_out(&mut self, queue: &Queue, data: &[u8], pc: &Pc) -> usize {
        let mut at = 0;
        while at < data.len() {
            let done = match queue.kind {
                Kind::Scheduler => self.schedule(&data[at..], pc),
                Kind::Graphics => self.graphics(queue, &data[at..], pc),
                Kind::Copy => self.copy(queue, &data[at..], pc),
            };
            if done == 0 {
                break;
            }
            at += done;
        }
        at.min(data.len())
    }

    fn write_words(&mut self, address: u64, words: &[u32], pc: &Pc) {
        let bytes = words.iter().flat_map(|word| word.to_le_bytes()).collect::<Vec<_>>();
        self.store(&GRAPHICS, address, &bytes, pc);
    }

    /// Orders of the 3D part.
    fn graphics(&mut self, queue: &Queue, data: &[u8], pc: &Pc) -> usize {
        let head = word(data, 0);
        if head >> 30 == 2 {
            return 4; // fills up
        }
        let (order, count) = (head >> 8 & 0xff, (head >> 16 & 0x3fff) as usize);
        if head >> 30 != 3 || (order == 0x10 && count == 0x3fff) {
            if head >> 30 != 3 {
                self.say(&format!("QUEUE {}: {head:08x} is no order", queue.name));
            }
            return 4;
        }
        let size = (count + 2) * 4;
        if size > data.len() {
            self.say(&format!("QUEUE {}: order {order:x} is cut off", queue.name));
            return data.len();
        }
        let w = |i: usize| word(data, i * 4);
        let shown = if self.life.user != 0 { 200 } else { 9 };
        if self.has_log() {
            self.say(&format!("DOES {}: {order:x} {}", queue.name, (1..(count + 2).min(shown)).map(|i| format!("{:x}", w(i))).collect::<Vec<_>>().join(" ")));
        }
        let place = |i: usize| long(data, i * 4);
        match order {
            0x10 | 0x12 | 0x22 | 0x28 | 0x42 | 0x4a | 0x58 | 0x90 | 0x8b | 0x46 | 0xa0 | 0x11 | 0x13 => {} // nothing, wait for others, empty caches...
            0x79 | 0x69 | 0x76 | 0x68 => {
                let first = match order { 0x79 => 0xc000, 0x69 => 0xa000, 0x68 => 0x2000, _ => 0x2c00 } + (w(1) & 0xffff);
                (0..count).for_each(|i| self.set_register(first + i as u32, w(2 + i), pc));
            }
            0x37 => {
                let words = (4..count + 2).map(w).collect::<Vec<_>>();
                match w(1) >> 8 & 0xf {
                    0 => words.iter().enumerate().for_each(|(i, &word)| self.set_register(w(2) + if w(1) >> 16 & 1 == 0 { i as u32 } else { 0 }, word, pc)),
                    _ => self.write_words(place(2), &words, pc),
                }
            }
            0x40 => {
                let value = match w(1) & 0xf { 0 => self.register(w(2)) as u64, 5 => place(2), 1 | 2 => self.fetch(&GRAPHICS, place(2), 8, pc).map_or(0, |data| long(&data, 0)), _ => 0 };
                match w(1) >> 8 & 0xf {
                    0 => self.set_register(w(4), value as u32, pc),
                    _ => self.write_words(place(4), &[value as u32, (value >> 32) as u32][..1 + (w(1) >> 16 & 1) as usize], pc),
                }
            }
            0x49 => {
                match w(2) >> 29 {
                    1 => self.write_words(place(3), &[w(5)], pc),
                    2 | 3 => self.write_words(place(3), &[w(5), w(6)], pc),
                    _ => {}
                }
                if w(2) >> 24 & 7 != 0 {
                    self.interrupt(0x14, 181, queue.ring, w(7), pc);
                }
            }
            0x3c => {
                if w(1) >> 6 & 3 == 1 {
                    self.set_register(w(2), w(4), pc);
                }
                let value = if w(1) >> 4 & 1 != 0 { self.fetch(&GRAPHICS, place(2) & !3, 4, pc).map_or(0, |data| word(&data, 0)) } else { self.register(if w(1) >> 6 & 3 == 1 { w(3) } else { w(2) }) };
                if !compare(w(1) & 7, value & w(5), if w(1) >> 6 & 3 == 1 { w(4) & w(5) } else { w(4) }) {
                    self.say(&format!("QUEUE {} waits: {value:x}", queue.name));
                    return 0;
                }
            }
            0x3f | 0x33 => {
                let user = w(3) >> 24 & 0xf;
                let before = self.life.user;
                self.life.user = if before != 0 { before } else { user };
                self.life.epoch += 1; // a program may have got other memory since the last list
                if let Some(list) = self.fetch(&GRAPHICS, place(1) & !3, (w(3) & 0xf_ffff) as usize * 4, pc) {
                    self.say(&format!("LIST of user {}, {} words at {:x}", self.life.user, list.len() / 4, place(1) & !3));
                    self.carry_out(queue, &list, pc);
                }
                self.life.user = before;
            }
            0xa2 => {
                let (me, pipe, number) = (w(1) >> 18 & 3, w(1) >> 16 & 3, w(1) >> 13 & 7);
                let me = match w(1) >> 26 & 7 { 4 => 0, 5 => 3, _ => me.max(1) };
                self.queue_by_memory(format!("{me}.{pipe}.{number}"), place(3), false, w(2) >> 2 & 0x3ff_ffff, number << 4 | me << 2 | pipe, pc);
                if let Some(queue) = self.life.queues.last_mut().filter(|_| me == 3) {
                    queue.kind = Kind::Scheduler; // it has its own kind of orders
                }
            }
            0xa3 => {
                let bell = w(2) >> 2 & 0x3ff_ffff;
                self.life.queues.retain(|queue| queue.bell != bell);
            }
            _ => {
                let words = (1..count + 2).map(w).collect::<Vec<_>>();
                let mut painter = self.painter.take();
                if !painter.as_mut().is_some_and(|painter| painter.order(self, order, head, &words, pc)) {
                    self.say(&format!("QUEUE {}: order {order:x} is unknown here", queue.name));
                }
                self.painter = painter;
            }
        }
        size
    }

    /// Orders of the scheduler: 64 words each.
    fn schedule(&mut self, data: &[u8], pc: &Pc) -> usize {
        let head = word(data, 0);
        let (order, size) = (head >> 4 & 0xff, (head >> 12 & 0xff) as usize * 4);
        if head & 0xf != 1 || size == 0 {
            self.say(&format!("SCHEDULER: {head:08x} is no order"));
            return data.len();
        }
        let status = STATUS.iter().find(|one| one.0 == order).map_or(0, |one| one.1);
        self.say(&format!("SCHEDULER does {order:x}"));
        match order {
            2 => {
                let (kind, bell) = (word(data, KIND), word(data, BELL));
                let (pipe, number) = (word(data, PIPE), word(data, PIPE + 4));
                self.say(&format!("SCHEDULER adds kind {kind}, bell {bell:x}, pipe {pipe}, number {number}"));
                let me = if kind == 1 { 1 } else { 0 };
                self.queue_by_memory(format!("{} {bell:x}", ["graphics", "compute", "copy"][kind.min(2) as usize]), long(data, LIST), kind == 2, bell, number << 4 | me << 2 | pipe, pc);
            }
            3 => {
                let bell = word(data, 4);
                self.life.queues.retain(|queue| queue.bell != bell);
            }
            14 => self.misc(data, pc),
            _ => {}
        }
        if status == 0 {
            self.say(&format!("SCHEDULER: order {order:x} is unknown here"));
        } else if long(data, status) != 0 {
            let value = long(data, status + 8);
            self.write_words(long(data, status), &[value as u32, (value >> 32) as u32], pc);
        }
        size
    }

    fn misc(&mut self, data: &[u8], pc: &Pc) {
        let w = |i: usize| word(data, 24 + i * 4);
        match word(data, 4) {
            0 => self.set_register(w(0), w(1), pc),
            3 => {
                let value = self.register(w(0));
                self.write_words(long(data, 28), &[value], pc);
            }
            4 => {
                // kind, wait for, mask, first register, second register: write the first, wait for the second
                if w(0) != 0 {
                    self.set_register(w(3), w(1), pc);
                }
                let value = self.register(if w(0) != 0 { w(4) } else { w(3) });
                self.say(&format!("SCHEDULER waits for {:x}: {value:x}, wanted {:x} of {:x}", w(4), w(1), w(2)));
            }
            other => self.say(&format!("SCHEDULER: small order {other}")),
        }
    }

    /// Orders of the copy engine.
    fn copy(&mut self, queue: &Queue, data: &[u8], pc: &Pc) -> usize {
        let head = word(data, 0);
        let w = |i: usize| word(data, i * 4);
        let place = |i: usize| long(data, i * 4);
        let order = head & 0xff;
        if order != 0 {
            self.say(&format!("DOES {}: {head:x} {}", queue.name, (1..7).map(|i| format!("{:x}", w(i))).collect::<Vec<_>>().join(" ")));
        }
        let words = match order {
            0 => 1 + (head >> 16 & 0x3fff) as usize,
            1 if head >> 8 & 0xff == 0 => {
                if let Some(data) = self.fetch(&GRAPHICS, place(3), (w(1) as usize & 0x3fff_ffff) + 1, pc) {
                    self.store(&GRAPHICS, place(5), &data, pc);
                }
                7
            }
            2 => {
                let count = (w(3) & 0xf_ffff) as usize + 1;
                self.write_words(place(1), &(4..4 + count).map(w).collect::<Vec<_>>(), pc);
                4 + count
            }
            4 => {
                let user = head >> 16 & 0xf;
                if user != 0 {
                    self.say(&format!("QUEUE {}: a list of user {user}, which this card can't find", queue.name));
                } else if let Some(list) = self.fetch(&GRAPHICS, place(1), w(3) as usize * 4, pc) {
                    self.carry_out(queue, &list, pc);
                }
                6
            }
            5 => {
                self.write_words(place(1), &[w(3)], pc);
                4
            }
            6 => {
                self.interrupt(0xa, 49, queue.ring, w(1), pc);
                2
            }
            8 => {
                let value = if head >> 31 != 0 { self.fetch(&GRAPHICS, place(1), 4, pc).map_or(0, |data| word(&data, 0)) } else {
                    if head >> 26 & 3 == 1 { self.set_register(w(2) >> 2, w(3), pc); }
                    self.register(w(1) >> 2)
                };
                if !compare(head >> 28 & 7, value & w(4), w(3)) {
                    self.say(&format!("QUEUE {} waits: {value:x}", queue.name));
                    return 0;
                }
                6
            }
            9 => 5,
            11 => {
                let count = (w(4) as usize & 0x3fff_fffc) + 4;
                let bytes = w(3).to_le_bytes().repeat(count / 4);
                self.store(&GRAPHICS, place(1), &bytes, pc);
                5
            }
            12 => {
                // entries of an address table: the same bits for each, and a place that goes up
                let entries = (0..(w(9) & 0x7_ffff) as u64 + 1).flat_map(|i| (place(5) + i * place(7) | place(3)).to_le_bytes()).collect::<Vec<_>>();
                self.store(&GRAPHICS, place(1), &entries, pc);
                10
            }
            14 => {
                self.set_register(w(1) & 0x3_ffff, w(2), pc);
                3
            }
            17 => 5,
            _ => {
                self.say(&format!("QUEUE {}: order {head:x} is unknown here", queue.name));
                return data.len();
            }
        };
        words * 4
    }

    /// Tells the PC that something has happened: 32 bytes into a ring, and a message.
    pub fn interrupt(&mut self, client: u32, source: u32, ring: u32, data: u32, pc: &Pc) {
        let control = self.peek(0x1120);
        self.say(&format!("INTERRUPT {client:x} {source} from {ring:x}{}", if control & 1 == 0 { ": nobody listens" } else { "" }));
        if control & 1 == 0 {
            return;
        }
        let base = (self.peek(0x1121) as u64 | (self.peek(0x1122) as u64) << 32) << 8;
        let (size, at) = (4u32 << (control >> 1 & 0x1f), self.peek(0x1124) & 0x3_fffc);
        let entry = [client | source << 8 | ring << 16, 0, 0, 0, data, 0, 0, 0];
        let bytes = entry.iter().flat_map(|word| word.to_le_bytes()).collect::<Vec<_>>();
        self.store(&OTHERS, base + at as u64, &bytes, pc);
        let at = (at + 32) % size;
        self.poke(0x1124, at);
        let report = self.peek(0x1126) as u64 | (self.peek(0x1125) as u64) << 32;
        if report != 0 {
            self.store(&OTHERS, report, &at.to_le_bytes(), pc);
        }
        if control >> 17 & 1 != 0 {
            pc.ring(0);
        }
    }
}

fn compare(how: u32, value: u32, with: u32) -> bool {
    match how { 1 => value < with, 2 => value <= with, 3 => value == with, 4 => value != with, 5 => value >= with, 6 => value > with, _ => true }
}
