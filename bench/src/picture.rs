//! The picture part of the made-up card: its own small processor, the lines to the screens, the clocks that make a picture run, and
//! an eye that works out what each screen shows, or why it stays dark.
use crate::card::Card;
use crate::life::{Hub, Place, FIRST, OTHERS};
use crate::screens::{Flaw, Kind, Mode, Screen, Sends, SOCKETS};
use crate::wire::Pc;
use std::time::{Duration, Instant};

// Where things are, and how far the next of the same kind is away.
const TIMING: (u32, u32) = (0x4fea, 0x80);
const READER: (u32, u32) = (0x3aa5, 0xdc);
const SCALER: (u32, u32) = (0x418f, 0x16b);
const MIXER: (u32, u32) = (0x9000, 0x15);
const OUT: (u32, u32) = (0x4d00, 0x5a);
const SENDER: (u32, u32) = (0x554b, 0x100);
const PLUG: (u32, u32) = (0x53d4, 8);
const SIDE: (u32, u32) = (0x5410, 0x1c);
/// The clock that the clocks of DisplayPort pictures are made from, in Hz.
const BASE: f64 = 716_666_000.0;

#[derive(Default)]
pub struct Line {
    bytes: Vec<u8>,
    at: usize,
    answer: Vec<u8>,
}

/// What the picture part has been told so far.
#[derive(Default)]
pub struct Picture {
    pub screens: [Option<Screen>; 4],
    side: [Line; 5],
    thin: Line,
    sends: [Sends; 5],
    /// Which picture clock runs how fast, in kHz.
    clocks: [u32; 4],
    since: [Option<Instant>; 4],
    frames: [u64; 4],
    /// The surface that is shown, and the next one.
    shown: [u64; 4],
    next: [Option<u64>; 4],
    seen: [(String, u32); 4],
    /// Where to put what the screens show, once it has stood still for two seconds, and every 20 seconds after that.
    pub album: Option<std::path::PathBuf>,
    look: Option<Instant>,
    ring_at: u32,
    pub orders: Vec<(u8, u8)>,
}

/// A picture as a screen shows it: three bytes for each point.
pub struct Image {
    pub wide: usize,
    pub high: usize,
    pub points: Vec<u8>,
}

impl Image {
    pub fn keep(&self, file: &std::path::Path) -> std::io::Result<()> {
        std::fs::write(file, [format!("P6\n{} {}\n255\n", self.wide, self.high).as_bytes(), &self.points].concat())
    }
}

fn which(register: u32, place: (u32, u32), count: u32) -> Option<(usize, u32)> {
    let far = register.checked_sub(place.0)?;
    (far / place.1 < count).then_some(((far / place.1) as usize, far % place.1))
}
fn high(value: u32) -> u32 {
    value >> 16 & 0x7fff
}
fn low(value: u32) -> u32 {
    value & 0x7fff
}

impl Card {
    fn of(&self, place: (u32, u32), number: usize, register: u32) -> u32 {
        self.peek(place.0 + place.1 * number as u32 + register)
    }

    /// The state before a driver comes: the picture part is there, and switched on.
    pub fn picture_ready(&mut self) {
        self.poke(0x358a, 1 << 16); // it has the small processor
        for register in [0x4fea, 0x506a, 0x50ea, 0x516a] {
            self.poke(register + 0x5b, 0);
        }
        self.poke(0x16274, 1);
        self.poke(0x3935, FIRST); // left there by the card's own start
        self.poke(0x39e5, 1 << 12 | 2); // its own clock: 50 MHz
        self.poke(0x16e37, 43); // the mother clock, 4300 MHz, and what each picture clock takes of it: here a sixth
        for register in [0x16e64, 0x16e67, 0x16e6a, 0x16e6d, 0x16e70] {
            self.poke(register, 0x18);
        }
        for i in 0..4 {
            self.poke(MIXER.0 + MIXER.1 * i + 0xe, 5);
            self.poke(0x3ab3 + i * READER.1, 0x1 | 0x2 | 0x8); // dark, and nothing on its way
        }
    }

    /// The PC's start left a picture on a screen, in the screen's own size, from the beginning of the memory. Which pieces it took
    /// for this nobody can know, so they are mixed here.
    pub fn lit(&mut self, socket: usize) {
        let (timing, out, mixer, reader) = (1, 0, 2, 3);
        let screen = self.picture.screens[socket].as_mut().expect("a screen");
        let mode = screen.modes[0];
        let port = screen.kind == Kind::Port;
        let sends = Sends { on: true, lanes: 4, speed: if port { 54_000 } else { mode.khz / 10 }, lesson: 0, force: [1; 4] };
        screen.learnt = crate::screens::Learnt::Everything;
        screen.notes[0x100..0x103].copy_from_slice(&[0x14, 0x84, 0]);
        screen.notes[0x600] = 1;
        self.picture.sends[socket] = sends;
        let (w, h, all, down) = (mode.wide, mode.high, Mode::total(mode.wide), Mode::total(mode.high));
        let area = h[0] << 16 | w[0];
        let mut put = |place: (u32, u32), which: usize, list: &[(u32, u32)]| {
            for &(register, value) in list {
                self.poke(place.0 + place.1 * which as u32 + register, value);
            }
        };
        put(TIMING, timing, &[(0, all - 1), (1, (w[2] + w[3]) << 16 | (all - w[1])), (2, w[2] << 16), (3, !mode.up[0] as u32), (5, down - 1), (6, down - 1), (7, down - 1),
            (12, (h[2] + h[3]) << 16 | (down - h[1])), (13, h[2] << 16), (14, !mode.up[1] as u32), (0x17, 0x1_1201), (0x5b, 0x103)]);
        put((0x4f8a, 0x10), timing, &[(1, 0xfff0_0000 | (out as u32) << 16), (5, 7)]);
        put(OUT, out, &[(0x4c, 3)]);
        put((0x93d8, 4), out, &[(0, mixer as u32)]);
        put(MIXER, mixer, &[(0, reader as u32), (1, 0xf), (2, out as u32), (3, 0xffff_0422), (0xe, 2)]);
        put(READER, reader, &[(0, 8), (5, area), (0xe, (timing as u32) << 4), (0xf, 0xf0_0001), (0x22, w[0].next_multiple_of(64) - 1), (0x3b, 0), (0x3c, FIRST >> 8)]);
        put(SCALER, reader, &[(0, 8), (0x43, area)]);
        put(SENDER, socket, &[(0, timing as u32), (6, 0x11d), (0x26, 0x100 << socket | if port { 0 } else { 0x2_0000 }), (0x27, 0x101), (0x7d, 0x10), (0x7e, 0x4100_0000),
            (0x81, 0x1_0001), (0xc1, all << 16 | down), (0xc4, w[0] << 16 | h[0])]);
        put((0x12f, 0), 0, &[(0, (if port { 2 } else { 6 }) << (3 * timing))]);
        if port {
            put((0x140, 4), timing, &[(0, 0x1010), (1, mode.khz * 500), (2, BASE as u32)]);
        }
        // the small processor of the PC's start runs too
        put((0x36b6, 0), 0, &[(0, 0x90000), (0x36c0 - 0x36b6, 0)]);
        put((0x36a3, 0), 0, &[(0, 3)]);
        self.picture.clocks[timing] = mode.khz;
        self.picture.shown[reader] = (FIRST as u64) << 24;
        self.picture.since[timing] = Some(Instant::now());
    }

    /// A screen is plugged in (or, with None, pulled out).
    pub fn plug(&mut self, socket: usize, screen: Option<Screen>, pc: &Pc) {
        let there = screen.is_some();
        self.picture.screens[socket] = screen;
        let status = PLUG.0 + PLUG.1 * socket as u32;
        self.poke(status, if there { 0x12 } else { 0 });
        self.poke(0x5db7, self.peek(0x5db7) & !(1 << (socket * 8)) | (there as u32) << (socket * 8));
        self.say(&format!("SCREEN {}: {}", socket + 1, if there { "plugged in" } else { "pulled out" }));
        self.felt(socket, pc);
    }
    /// The interrupt of a plug: when the state is the one that was asked for.
    fn felt(&mut self, socket: usize, pc: &Pc) {
        let status = PLUG.0 + PLUG.1 * socket as u32;
        let control = self.peek(status + 1);
        if control >> 16 & 1 != 0 && control >> 8 & 1 == self.peek(status) >> 1 & 1 && self.peek(status) & 1 == 0 {
            self.poke(status, self.peek(status) | 1);
            self.interrupt(4, 9, 0, socket as u32, pc);
        }
    }

    fn khz(&self, timing: usize) -> u32 {
        let first = 0x140 + 4 * timing as u32;
        if self.peek(first) >> 4 & 1 != 0 && self.peek(first + 2) != 0 {
            // two points at a time: the clock is half as fast
            let points = 1 + (self.peek(0x12f) >> (3 * timing + 1) & 3);
            (self.peek(first + 1) as f64 / self.peek(first + 2) as f64 * BASE / 1000.0 * points as f64).round() as u32
        } else {
            self.picture.clocks[timing]
        }
    }
    fn mode(&self, timing: usize) -> Mode {
        let get = |register| self.of(TIMING, timing, register);
        let points = |total: u32, blank: u32, pulse: u32| {
            let (total, start, end, length) = (total + 1, low(blank), high(blank), high(pulse).wrapping_sub(low(pulse)));
            let before = total.wrapping_sub(start); // the pulse is where counting begins
            [start.wrapping_sub(end), before, length, end.wrapping_sub(length)]
        };
        Mode { khz: self.khz(timing), wide: points(get(0), get(1), get(2)), high: points(get(5), get(12), get(13)), up: [get(3) & 1 == 0, get(14) & 1 == 0] }
    }
    fn frame(&self, timing: usize) -> Option<f64> {
        let points = (self.of(TIMING, timing, 0) as f64 + 1.0) * (self.of(TIMING, timing, 5) as f64 + 1.0);
        let khz = self.khz(timing);
        (khz != 0).then(|| points / khz as f64 / 1000.0).filter(|time| (0.001..1.0).contains(time))
    }
    /// Which line is being drawn, and how many pictures there were.
    fn beam(&self, timing: usize) -> Option<(u32, u64)> {
        let time = self.picture.since[timing]?.elapsed().as_secs_f64() / self.frame(timing)?;
        Some((((time.fract()) * (self.of(TIMING, timing, 5) + 1) as f64) as u32, time as u64))
    }

    fn dark_now(&self, timing: usize) -> bool {
        let blank = self.of(TIMING, timing, 12);
        self.beam(timing).is_none_or(|(line, _)| line < high(blank) || line >= low(blank))
    }

    /// Registers that answer something else than what was written to them.
    pub fn picture_read(&mut self, register: u32) -> Option<u32> {
        if let Some((i, 6)) = which(register, SIDE, 5) {
            let line = &mut self.picture.side[i];
            let value = line.answer.get(line.at).copied().unwrap_or(0);
            line.at += 1;
            return Some((value as u32) << 8 | self.peek(register) & 0x8000_0001);
        }
        if register == 0x5372 {
            let line = &mut self.picture.thin;
            let value = line.bytes.get(line.at).copied().unwrap_or(0);
            line.at += 1;
            return Some((value as u32) << 8 | 1);
        }
        if let Some((i, far)) = which(register, TIMING, 4) {
            let (line, count) = self.beam(i).unwrap_or((0, 0));
            return match far {
                0x1f => Some(if self.dark_now(i) { 1 } else { 2 }),
                0x20 | 0x21 => Some(line),
                0x22 => Some(count as u32 & 0xff_ffff),
                _ => None,
            };
        }
        if let Some((_, 0xe)) = which(register, READER, 4) {
            // nothing is on its way while it is held dark, or between two pictures
            let value = self.peek(register);
            let still = value & 5 != 0 || self.dark_now((value >> 4 & 3) as usize);
            return Some(value & !0xa | if still { 0xa } else { 0 });
        }
        if let Some((i, 0)) = which(register, SENDER, 5) {
            // the front has a clock when a line that runs listens to it
            let runs = (0..5).any(|line| self.picture.sends[line].on && self.of(SENDER, line, 0x26) >> (8 + i) & 1 != 0);
            return Some(self.peek(register) & !(1 << 24) | (runs as u32) << 24);
        }
        match register {
            0x124 => Some(self.peek(register) | 0x18_0000), // clocks change at once
            _ => None,
        }
    }

    /// Something of the picture part is written.
    pub fn picture_react(&mut self, register: u32, value: u32, pc: &Pc) {
        if let Some((i, far)) = which(register, SIDE, 5) {
            return self.side(i, far, value);
        }
        if let Some((i, 1)) = which(register, PLUG, 4) {
            let status = PLUG.0 + PLUG.1 * i as u32;
            if value & 1 != 0 {
                self.poke(status, self.peek(status) & !1);
            }
            self.poke(register, value & !0x10_0001);
            return self.felt(i, pc);
        }
        if let Some((i, far)) = which(register, TIMING, 4) {
            return self.timing(i, far, value);
        }
        if let Some((i, far)) = which(register, READER, 4) {
            return self.reader(i, far, value);
        }
        if let Some((i, 0..=3)) = which(register, MIXER, 4) {
            let empty = self.of(MIXER, i, 2) & 0xf == 0xf;
            return self.poke(MIXER.0 + MIXER.1 * i as u32 + 0xe, if empty { 5 } else { 2 });
        }
        if let Some((_, far)) = which(register, OUT, 4) {
            if far == 0x4c {
                self.poke(register, value & !2 | (value & 1) << 1);
            }
            return;
        }
        if let Some((_, far)) = which(register, SENDER, 5) {
            match far {
                6 => self.poke(register, value & !(1 << 20) | (value >> 1 & 1) << 20),
                0x81 => self.poke(register, value & !(1 << 16) | (value & 1) << 16),
                _ => {}
            }
            return;
        }
        match register {
            0x3540 | 0x3542 | 0x3544 | 0x3546 | 0x3549 | 0x354b | 0x354d | 0x354f => {
                // power for one piece: the state follows
                self.poke(register + 1, if value >> 8 & 1 != 0 { 2 << 30 | 1 << 28 } else { 0 });
            }
            0x4f8f | 0x4f9f | 0x4faf | 0x4fbf => self.poke(register, value & !4 | (value >> 1 & 1) << 2),
            0x36b6 | 0x36c0 => self.wake_up(),
            // the short mailbox: a lock asked for or given back
            0x3692 if value != 0 && self.peek(0x36a3) & 3 == 3 => {
                self.poke(0x3693, value);
                self.poke(0x36b4, 1);
            }
            0x36b8 if value >> 28 != 0 => {
                // a short word to the small processor
                let order = value >> 16 & 0xfff;
                self.say(&format!("DISPLAY word {order}, {:x}", value & 0xffff));
                self.poke(0x36aa, match order { 1 => 0x0700_3700, 2 => 0xdead_dead, _ => 0 });
                if order == 2 {
                    self.poke(0x36b6, self.peek(0x36b6) | 1 << 20);
                }
                self.poke(register, value & 0xfff_ffff);
            }
            0x3696 => self.display_orders(value, pc),
            0x5358 => self.thin(value),
            0x5359 => {
                let status = if value >> 21 & 1 != 0 { 0 } else { value >> 20 & 1 };
                self.poke(register, value & !(1 << 21 | 1 << 20 | 3 << 2) | status << 2 | status << 20);
            }
            0x535a if value & 2 != 0 => self.poke(0x535b, 0),
            0x5372 => {
                let line = &mut self.picture.thin;
                if value >> 31 != 0 {
                    line.at = (value >> 16 & 0x3ff) as usize;
                }
                if value & 1 == 0 {
                    line.bytes.resize(line.bytes.len().max(line.at + 1), 0);
                    line.bytes[line.at] = (value >> 8) as u8;
                    line.at += 1;
                }
            }
            _ => {}
        }
    }

    fn timing(&mut self, i: usize, far: u32, value: u32) {
        let register = TIMING.0 + TIMING.1 * i as u32 + far;
        match far {
            0x17 => {
                self.poke(register, value & !(1 << 16) | (value & 1) << 16);
                if value & 1 == 0 {
                    self.picture.since[i] = None;
                } else if self.picture.since[i].is_none() {
                    self.picture.since[i] = Some(Instant::now());
                    self.picture.frames[i] = 0;
                }
            }
            0x5b => self.poke(register, value & !(1 << 8) | (value & 1) << 8),
            0x60 => self.poke(register, value & !(1 << 8) | (value & 1) << 8),
            0x5f => {
                // "I have seen it" for the start of a picture and its two others
                let gone = [(4, 0xc), (10, 0x300), (16, 0xc000), (22, 0x30_0000)].iter().filter(|one| value >> one.0 & 1 != 0).fold(0, |all, one| all | one.1);
                self.poke(register, value & !(gone | 1 << 4 | 1 << 10 | 1 << 16 | 1 << 22));
            }
            0x39 | 0x3b | 0x3d => self.poke(register, value & !(1 << 20) & if value >> 20 & 1 != 0 { !0x1_1000 } else { !0 }),
            _ => {}
        }
    }

    fn reader(&mut self, i: usize, far: u32, value: u32) {
        let register = READER.0 + READER.1 * i as u32 + far;
        match far {
            0xe => self.poke(register, value & !(2 | 8) | if value & 5 != 0 { 0xa } else { 0 }),
            0xf => self.poke(register, value & 0xff0f_ffff | if value & 1 != 0 { 0xf0_0000 } else { 0 }),
            0x25 => {
                // the lower half of the place starts the change
                self.picture.next[i] = Some((self.peek(register + 1) as u64 & 0xffff) << 32 | value as u64);
                self.poke(register + 0x11, self.peek(register + 0x11) | 0x100);
                if self.picture.since[(self.of(READER, i, 0xe) >> 4 & 3) as usize].is_none() {
                    self.flip(i);
                }
            }
            0x3a => self.poke(register, value & !(1 << 8 | 1 << 9) & if value >> 8 & 1 != 0 { !0x3_0000 } else { !0 } & if value >> 9 & 1 != 0 { !0xc_0000 } else { !0 }),
            _ => {}
        }
    }
    fn flip(&mut self, i: usize) -> bool {
        let Some(next) = self.picture.next[i].take() else { return false };
        self.picture.shown[i] = next;
        let first = READER.0 + READER.1 * i as u32;
        for register in [0x3b, 0x3f] {
            self.poke(first + register, next as u32);
            self.poke(first + register + 1, (next >> 32) as u32);
        }
        self.poke(first + 0x36, self.peek(first + 0x36) & !0x100);
        true
    }

    /// Time passes: pictures begin, and those that wait for it hear of it.
    pub fn tick(&mut self, pc: &Pc) {
        for i in 0..4 {
            let Some((_, count)) = self.beam(i) else { continue };
            if count == self.picture.frames[i] {
                continue;
            }
            self.picture.frames[i] = count;
            let events = TIMING.0 + TIMING.1 * i as u32 + 0x5f;
            let state = self.peek(events) | 0x4 | 0x100 | 0x4000;
            self.poke(events, state);
            if state & 1 != 0 {
                self.interrupt(4, 0x3c + i as u32, 0, 0, pc);
            }
            if self.of(TIMING, i, 0x39) >> 8 & 1 != 0 {
                self.interrupt(4, 0x1e + i as u32, 0, 6, pc);
            }
            if self.of(TIMING, i, 0x60) & 1 == 0 {
                for reader in 0..4 {
                    if (self.of(READER, reader, 0xe) >> 4 & 0xf) as usize == i && self.flip(reader) {
                        let place = READER.0 + READER.1 * reader as u32 + 0x3a;
                        self.poke(place, self.peek(place) | 0x1_0000);
                        if self.peek(place) & 1 != 0 {
                            self.interrupt(4, 0x4f + reader as u32, 0, 0, pc);
                        }
                    }
                }
            }
            if state >> 12 & 1 != 0 {
                self.interrupt(4, 0x57 + i as u32, 0, 0, pc);
            }
        }
        if self.picture.look.is_none_or(|last| last.elapsed() > Duration::from_millis(250)) {
            self.picture.look = Some(Instant::now());
            for i in 0..4 {
                if self.picture.screens[i].is_none() {
                    continue;
                }
                let words = match self.sees(i) {
                    Ok(seen) => seen.words,
                    Err(why) => format!("dark, {why}"),
                };
                if words != self.picture.seen[i].0 {
                    self.say(&format!("SCREEN {}: {words}", i + 1));
                    self.picture.seen[i] = (words, 0);
                }
                self.picture.seen[i].1 += 1;
                if self.picture.seen[i].1 % 80 == 8 {
                    match (self.picture.album.clone(), self.image(i, pc)) {
                        (Some(album), Ok(image)) => drop(image.keep(&album.with_extension(format!("screen{}.{}x{}.ppm", i + 1, image.wide, image.high)))),
                        (_, Err(why)) if !self.picture.seen[i].0.starts_with("dark") => self.say(&format!("SCREEN {}: no picture, {why}", i + 1)),
                        _ => {}
                    }
                }
            }
        }
    }

    /// The side channel of a DisplayPort socket.
    fn side(&mut self, i: usize, far: u32, value: u32) {
        let first = SIDE.0 + SIDE.1 * i as u32;
        match far {
            0 => self.poke(first, value & !(1 << 5) | (value >> 4 & 1) << 5),
            2 => {
                let mine = if value >> 17 & 1 != 0 { 0 } else { value >> 16 & 1 };
                self.poke(first + 2, value & !(1 << 17 | 1 << 16 | 3 << 2) | mine << 2 | mine << 16);
            }
            3 if value & 2 != 0 => {
                self.poke(first + 4, 0);
                self.poke(first + 3, value & !2);
            }
            6 => {
                let line = &mut self.picture.side[i];
                if value >> 31 != 0 {
                    line.at = (value >> 16 & 31) as usize;
                }
                if value & 1 == 0 {
                    line.bytes.resize(line.bytes.len().max(line.at + 1), 0);
                    line.bytes[line.at] = (value >> 8) as u8;
                    line.at += 1;
                }
            }
            1 if value & 1 != 0 => {
                self.poke(first + 1, value & !1);
                let mut asked = std::mem::take(&mut self.picture.side[i]).bytes;
                asked.truncate((value >> 16 & 31) as usize);
                let pad = self.peek(0x5d90 + 4 * i as u32) >> 16 & 1;
                let on = self.peek(first) & 1;
                let good = asked.len() >= 3 && on != 0 && pad != 0 && self.picture.screens.get(i).is_some_and(|screen| screen.as_ref().is_some_and(|screen| screen.kind == Kind::Port && screen.flaw != Flaw::Silent));
                let answer = if good { self.answer(i, &asked) } else { Vec::new() };
                if answer.is_empty() {
                    let gone = if self.peek(PLUG.0 + PLUG.1 * i as u32) & 2 == 0 { 1 << 9 } else { 1 << 7 };
                    self.say(&format!("SIDE {}: no answer to {asked:02x?} (switched on {on}, pins {pad})", i + 1));
                    return self.poke(first + 4, 1 | gone);
                }
                self.poke(first + 4, 1 | (answer.len() as u32) << 24);
                self.picture.side[i] = Line { answer, ..Line::default() };
            }
            _ => {}
        }
    }
    fn answer(&mut self, i: usize, asked: &[u8]) -> Vec<u8> {
        let (order, place) = (asked[0] >> 4, (asked[0] as usize & 0xf) << 16 | (asked[1] as usize) << 8 | asked[2] as usize);
        let count = asked.get(3).map_or(0, |&last| last as usize + 1);
        let data = asked.get(4..).unwrap_or_default().to_vec();
        let sends = self.what_is_sent(i);
        let screen = self.picture.screens[i].as_mut().expect("a screen");
        let before = screen.learnt;
        let answer = match order {
            8 if data.len() == count => {
                screen.write(place, &data, &sends);
                vec![0]
            }
            9 => [vec![0], screen.read(place, count, &sends)].concat(),
            0 | 4 => vec![if count == 0 && matches!(place, 0x50 | 0x30) || screen.say(place as u8, &data).is_some() { 0 } else { 0x40 }],
            1 | 5 => screen.ask(place as u8, count).map_or(vec![0x40], |all| [vec![0], all].concat()),
            _ => vec![0x10],
        };
        let after = screen.learnt;
        if place != 0x50 {
            let shown = if order == 8 { &data[..] } else { &answer[1..] };
            self.say(&format!("SIDE {}: {} {place:x}: {shown:02x?}", i + 1, if order & 1 == 0 { "to" } else { "from" }));
        }
        if before != after {
            self.say(&format!("SCREEN {}: has learnt {after:?}", i + 1));
        }
        answer
    }
    fn what_is_sent(&self, i: usize) -> Sends {
        let mut sends = self.picture.sends[i];
        let get = |register| self.of(SENDER, i, register);
        sends.lesson = if get(0x7d) >> 4 & 1 == 0 && get(0x8c) >> 16 & 1 == 0 { (get(0x8d) & 3) as u8 + 1 } else { 0 };
        sends
    }

    /// The thin line of an HDMI socket.
    fn thin(&mut self, value: u32) {
        if value & 8 != 0 {
            self.poke(0x535b, 0);
        }
        if value & 1 == 0 {
            return;
        }
        self.poke(0x5358, value & !1);
        let socket = (value >> 8 & 7) as usize;
        let mut line = std::mem::take(&mut self.picture.thin);
        line.bytes.resize(line.bytes.len().max(1024), 0);
        let (mut at, mut status) = (0, 4);
        let pins = self.peek(0x5d90 + 4 * socket as u32) >> 16 & 1 == 0;
        for i in 0..=value >> 20 & 3 {
            let part = self.peek(0x536e + i);
            let (address, count) = (line.bytes[at] >> 1, (part >> 16 & 0x3ff) as usize);
            at += 1;
            let screen = self.picture.screens.get_mut(socket).and_then(Option::as_mut).filter(|screen| screen.kind == Kind::Hdmi && pins);
            let good = match (part & 1, screen) {
                (0, Some(screen)) => screen.say(address, &line.bytes[at..at + count]).is_some(),
                (_, Some(screen)) => screen.ask(address, count).map(|all| line.bytes[at..at + count].copy_from_slice(&all)).is_some(),
                _ => false,
            };
            at += count;
            if !good {
                status = 4 | 1 << 8 | 0x1000 << i;
                self.say(&format!("THIN {}: nobody at {address:x}", socket + 1));
                break;
            }
        }
        self.poke(0x535b, status);
        self.picture.thin = line;
    }

    /// The small processor starts when it is let go.
    fn wake_up(&mut self) {
        let runs = self.peek(0x36b6) >> 16 & 1 != 0 && self.peek(0x36c0) & 1 == 0;
        if !runs {
            return self.poke(0x36b6, self.peek(0x36b6) & !(1 << 20));
        }
        if self.peek(0x36a3) & 1 == 0 {
            if !self.life.loaded.contains(&51) {
                return self.say("DISPLAY: the small processor has no firmware");
            }
            self.picture.ring_at = 0;
            self.say("DISPLAY: the small processor starts");
            self.life.later.push((Instant::now() + Duration::from_millis(3), 0x36a3, 3));
        }
    }

    /// Where an address of the small processor is for the card.
    fn window(&self, address: u32) -> Option<u64> {
        (0..8).find_map(|i| {
            let (base, top) = (self.peek(0x3665 + i) & 0x1fff_ffff, self.peek(0x366d + i));
            let far = (address & 0x1fff_ffff).checked_sub(base)?;
            (top >> 31 != 0 && address & 0x1fff_ffff <= top & 0x1fff_ffff).then(|| (self.peek(0x3675 + i * 2) as u64 | (self.peek(0x3676 + i * 2) as u64) << 32) + far as u64)
        })
    }

    fn display_orders(&mut self, until: u32, pc: &Pc) {
        if self.peek(0x36b6) >> 16 & 1 == 0 || self.peek(0x36c0) & 1 != 0 {
            return; // it is held still
        }
        if self.peek(0x36a3) & 3 != 3 {
            return if until != 0 { self.say("DISPLAY: orders, but the small processor isn't running") };
        }
        let (base, size) = (self.peek(0x3694), self.peek(0x3695));
        while self.picture.ring_at != until && size != 0 {
            let at = self.picture.ring_at;
            self.picture.ring_at = (at + 64) % size;
            let Some(order) = self.window(base + at).and_then(|place| self.fetch(&OTHERS, place, 64, pc).map(|order| (place, order))) else {
                return self.say(&format!("DISPLAY: no order at {:x}", base + at));
            };
            self.display_order(order.0, &order.1, pc);
        }
        self.poke(0x3697, until);
    }

    fn display_order(&mut self, place: u64, order: &[u8], pc: &Pc) {
        let (kind, part, size) = (order[0], order[1], (order[3] & 0x3f) as usize);
        let data = &order[4..];
        let word = |at: usize| u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]);
        if !self.picture.orders.contains(&(kind, part)) {
            self.picture.orders.push((kind, part));
        }
        self.say(&format!("DISPLAY order {kind}.{part}: {:02x?}", &data[..size.min(60)]));
        if kind != 128 {
            return;
        }
        match part {
            1 => {
                let (phy, action, lanes, speed) = (data[0] as usize, data[1], data[3] as u32, word(4));
                let Some(sends) = self.picture.sends.get_mut(phy) else { return };
                let enable = SENDER.0 + SENDER.1 * phy as u32 + 0x27;
                match action {
                    0 => {
                        *sends = Sends::default();
                        self.poke(enable, 0);
                    }
                    1 => {
                        *sends = Sends { on: true, lanes, speed, ..*sends };
                        self.poke(enable, 0x101);
                    }
                    // the strength of one line: which one it is stands in the place of their number
                    11 => sends.force = [data[2]; 4],
                    _ => {}
                }
                let sends = self.what_is_sent(phy);
                if let Some(Some(screen)) = self.picture.screens.get_mut(phy) {
                    screen.listen(&sends);
                }
            }
            2 => {
                if let Some(clock) = self.picture.clocks.get_mut(data[8] as usize) {
                    *clock = word(0) / 10;
                }
            }
            26 => {
                let mut answer = order.to_vec();
                answer[2] |= 1;
                answer[5] = 1; // no USB-C
                self.store(&OTHERS, place, &answer, pc);
            }
            _ => {}
        }
    }
}

/// What a screen would show.
pub struct Seen {
    pub words: String,
    timing: usize,
    mode: Mode,
}

/// One layer: where it comes from and where it goes.
struct Layer {
    from: [i64; 4],
    to: [i64; 4],
    step: [u64; 2],
    place: u64,
    row: u64,
    format: u32,
}

impl Card {
    /// Follows the way back from a screen: its line, its timing, and what is drawn.
    pub fn sees(&self, i: usize) -> Result<Seen, String> {
        let screen = self.picture.screens[i].as_ref().ok_or("nothing is plugged in")?;
        let sends = self.what_is_sent(i);
        if !sends.on {
            return Err("nothing is sent".into());
        }
        let link = self.of(SENDER, i, 0x26);
        let Some(front) = (0..4).find(|front| link >> (8 + front) & 1 != 0) else { return Err("its line has no picture".into()) };
        let kind = link >> 16 & 7;
        let front = front as usize;
        let timing = (self.of(SENDER, front, 0) & 7) as usize;
        if timing > 3 || self.picture.since[timing].is_none() {
            return Err("no timing runs for it".into());
        }
        if self.of(TIMING, timing, 0x5b) & 1 == 0 {
            return Err("the timing has no clock".into());
        }
        if self.of(SENDER, front, 6) & 1 == 0 {
            return Err("the points don't reach the line".into());
        }
        let mode = self.mode(timing);
        if !screen.takes(&mode) {
            return Err(format!("this way of sending is unknown to it: {mode:?}"));
        }
        match SOCKETS[i] {
            Kind::Port => {
                if kind != 0 {
                    return Err("this is no DisplayPort signal".into());
                }
                if screen.learnt != crate::screens::Learnt::Everything {
                    return Err(format!("it has only learnt {:?}", screen.learnt));
                }
                if self.of(SENDER, i, 0x7d) >> 4 & 1 == 0 || screen.notes[0x102] & 0xf != 0 {
                    return Err("the lesson is not over".into());
                }
                if self.of(SENDER, front, 0x81) & 1 == 0 {
                    return Err("only the idle signal is sent".into());
                }
                // one or two points at a time: the timing and the line have to agree
                if (self.of(SENDER, front, 0x7e) >> 30 & 1) != (self.peek(0x12f) >> (3 * timing + 1) & 3) {
                    return Err("the timing and the line count points differently".into());
                }
                if mode.khz as u64 * 24 > sends.speed as u64 * 10 * 8 * sends.lanes as u64 {
                    return Err("the line is too slow for it".into());
                }
                // the picture's measures are told to the screen too
                let told = |register| self.of(SENDER, front, register);
                let total = Mode::total(mode.wide) << 16 | Mode::total(mode.high);
                if told(0xc1) != total || told(0xc4) != mode.wide[0] << 16 | mode.high[0] {
                    return Err(format!("it was told other measures: {:x} {:x}", told(0xc1), told(0xc4)));
                }
            }
            Kind::Hdmi => {
                if kind != 3 && kind != 2 {
                    return Err("this is no HDMI signal".into());
                }
                if self.peek(0x12f) >> (3 * timing) & 7 != 6 {
                    return Err("the clock is divided for another kind of line".into());
                }
                if sends.speed.abs_diff(mode.khz / 10) > mode.khz / 2000 {
                    return Err(format!("the line runs at {} instead of {}", sends.speed * 10, mode.khz));
                }
            }
        }
        let layers = self.layers(timing, &mode)?;
        let list = layers.iter().map(|one| format!("{}x{} at {},{} from {:x} as {}x{}", one.from[2], one.from[3], one.to[0], one.to[1], one.place, one.to[2], one.to[3])).collect::<Vec<_>>().join(" + ");
        let words = format!("{}x{} at {:.2} Hz, {}", mode.wide[0], mode.high[0], mode.hertz(), if list.is_empty() { "black".into() } else { list });
        Ok(Seen { words, timing, mode })
    }

    fn layers(&self, timing: usize, mode: &Mode) -> Result<Vec<Layer>, String> {
        let source = self.peek(0x4f8b + 0x10 * timing as u32);
        let parts = (source & 3) as i64 + 1;
        let mut all = Vec::new();
        for part in 0..parts {
            let out = (source >> (16 + 4 * part) & 0xf) as usize;
            if out > 3 {
                return Err("the timing has no source".into());
            }
            if self.of(OUT, out, 0x4c) & 1 == 0 {
                return Err("the way out has no clock".into());
            }
            if self.of(OUT, out, 0) >> 16 & 3 != 0 {
                return Err("the colours are not red, green and blue".into());
            }
            let mut mixer = (self.peek(0x93d8 + 4 * out as u32) & 0xf) as usize;
            let mut layers = Vec::new();
            while mixer < 4 {
                if self.of(MIXER, mixer, 2) & 0xf != out as u32 {
                    return Err(format!("mixer {mixer} belongs to another way out"));
                }
                let reader = (self.of(MIXER, mixer, 0) & 0xf) as usize;
                if reader < 4 {
                    layers.push(self.layer(reader, timing, part * mode.wide[0] as i64 / parts)?);
                }
                mixer = if self.of(MIXER, mixer, 3) & 3 == 1 { 15 } else { (self.of(MIXER, mixer, 1) & 0xf) as usize };
            }
            layers.reverse();
            all.extend(layers);
        }
        Ok(all)
    }

    fn layer(&self, i: usize, timing: usize, right: i64) -> Result<Layer, String> {
        let get = |register| self.of(READER, i, register);
        let scale = |register| self.of(SCALER, i, register);
        if self.peek(0x3541 + 2 * i as u32) >> 30 != 0 {
            return Err(format!("reader {i} has no power"));
        }
        if get(0xe) & 5 != 0 {
            return Err(format!("reader {i} is held dark"));
        }
        if get(0xf) & 1 == 0 {
            return Err(format!("reader {i} has no clock"));
        }
        if (get(0xe) >> 4 & 0xf) as usize != timing {
            return Err(format!("reader {i} follows another timing"));
        }
        if get(2) & 0x1f != 0 {
            return Err(format!("the points lie in blocks ({:x}), this eye can't follow", get(2)));
        }
        let format = get(0) & 0x7f;
        if format != 8 && format != 10 || scale(0) & 0x7f != format {
            return Err(format!("the points are of an unknown kind: {format}, {}", scale(0)));
        }
        let pair = |value: u32| [(value & 0x3fff) as i64, (value >> 16 & 0x3fff) as i64];
        let (start, size, to, to_size) = (pair(get(4)), pair(get(5)), pair(scale(0x42)), pair(scale(0x43)));
        let step = if scale(0x2c) & 7 == 0 { [1 << 24; 2] } else { [(scale(0x31) & 0x7ff_ffff) as u64, (scale(0x35) & 0x7ff_ffff) as u64] };
        if step[0] == 0 || step[1] == 0 || to_size[0] * step[0] as i64 >> 24 > size[0] || to_size[1] * step[1] as i64 >> 24 > size[1] {
            return Err(format!("reader {i} is asked for more than it reads: {size:?} for {to_size:?}, steps {step:x?}"));
        }
        Ok(Layer { from: [start[0], start[1], size[0], size[1]], to: [to[0] + right, to[1], to_size[0], to_size[1]], step, place: self.picture.shown[i], row: (get(0x22) as u64 & 0x3fff) + 1, format })
    }

    /// The picture of a screen, point by point.
    pub fn image(&mut self, i: usize, pc: &Pc) -> Result<Image, String> {
        let seen = self.sees(i)?;
        let (wide, high) = (seen.mode.wide[0] as usize, seen.mode.high[0] as usize);
        let mut points = vec![0; wide * high * 3];
        if self.peek(0x3935) & 0xff_ffff != FIRST {
            return Err("the picture part was not told where the card's memory begins".into());
        }
        let hub = Hub { name: "picture", ..OTHERS };
        for layer in self.layers(seen.timing, &seen.mode)? {
            for y in 0..layer.to[3] {
                let line = layer.from[1] + (y * layer.step[1] as i64 >> 24);
                let from = layer.place + line as u64 * layer.row * 4;
                if !matches!(self.find(&hub, from, 0x20), Some(Place::Card(_))) {
                    return Err(format!("nothing at {from:x}"));
                }
                let Some(row) = self.fetch(&hub, from, layer.row as usize * 4, pc) else { return Err(format!("nothing at {from:x}")) };
                for x in 0..layer.to[2] {
                    let at = (layer.from[0] + (x * layer.step[0] as i64 >> 24)) as usize * 4;
                    let (tx, ty) = ((layer.to[0] + x) as usize, (layer.to[1] + y) as usize);
                    let Some(point) = row.get(at..at + 4).filter(|_| tx < wide && ty < high) else { continue };
                    let word = u32::from_le_bytes([point[0], point[1], point[2], point[3]]);
                    let colour = if layer.format == 8 { [point[2], point[1], point[0]] } else { [(word >> 22) as u8, (word >> 12) as u8, (word >> 2) as u8] };
                    points[(ty * wide + tx) * 3..][..3].copy_from_slice(&colour);
                }
            }
        }
        Ok(Image { wide, high, points })
    }
}
