//! The made-up screens on the made-up card: what they say about themselves, and how a DisplayPort screen learns to understand its
//! card. As strict as a real one: a screen that was not spoken to in the right way stays dark.

/// Whether a socket is DisplayPort or HDMI, in the order of the BIOS's list.
pub const SOCKETS: [Kind; 4] = [Kind::Port, Kind::Hdmi, Kind::Port, Kind::Port];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Port,
    Hdmi,
}

/// How a picture is sent: points visible, before, during and after the pulse, for the width and the height.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mode {
    pub khz: u32,
    pub wide: [u32; 4],
    pub high: [u32; 4],
    /// Whether the pulses go up.
    pub up: [bool; 2],
}
impl Mode {
    pub fn total(points: [u32; 4]) -> u32 {
        points.iter().sum()
    }
    pub fn hertz(&self) -> f64 {
        self.khz as f64 * 1000.0 / Mode::total(self.wide) as f64 / Mode::total(self.high) as f64
    }
}

pub const FULL_HD: Mode = Mode { khz: 148_500, wide: [1920, 88, 44, 148], high: [1080, 4, 5, 36], up: [true, true] };
pub const HD: Mode = Mode { khz: 74_250, wide: [1280, 110, 40, 220], high: [720, 5, 5, 20], up: [true, true] };
pub const QUAD_HD: Mode = Mode { khz: 241_500, wide: [2560, 48, 32, 80], high: [1440, 3, 5, 33], up: [true, false] };
pub const ULTRA_HD: Mode = Mode { khz: 533_250, wide: [3840, 48, 32, 80], high: [2160, 3, 5, 54], up: [true, false] };
/// The old sizes every screen here takes too (VESA's list), with their bits in the screen's description.
const OLD: [(usize, u8, Mode); 3] = [
    (35, 0x20, Mode { khz: 25_175, wide: [640, 16, 96, 48], high: [480, 10, 2, 33], up: [false, false] }),
    (35, 0x01, Mode { khz: 40_000, wide: [800, 40, 128, 88], high: [600, 1, 4, 23], up: [true, true] }),
    (36, 0x08, Mode { khz: 65_000, wide: [1024, 24, 136, 160], high: [768, 3, 6, 29], up: [false, false] }),
];

/// Screens from words like "qhd+fhd,hd": for each socket the sizes its screen takes, the best one first; "-" is an empty socket.
pub fn from_words(words: &str) -> Vec<Option<Screen>> {
    let mode = |name: &str| match name {
        "uhd" => ULTRA_HD,
        "qhd" => QUAD_HD,
        "fhd" => FULL_HD,
        "hd" => HD,
        _ => panic!("{name} is not a size: uhd, qhd, fhd or hd"),
    };
    let one = |(i, sizes): (usize, &str)| (sizes != "-").then(|| Screen::new(&format!("Made up {}", i + 1), SOCKETS[i], &sizes.split('+').map(mode).collect::<Vec<_>>()));
    words.split(',').take(SOCKETS.len()).enumerate().map(one).collect()
}

pub struct Screen {
    pub kind: Kind,
    pub modes: Vec<Mode>,
    pub about: Vec<u8>,
    /// The place in `about` that is read next.
    pub at: usize,
    /// What a DisplayPort screen keeps: its abilities, its orders, its state.
    pub notes: Vec<u8>,
    pub learnt: Learnt,
    pub flaw: Flaw,
}

/// What can be wrong with a screen.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Flaw {
    None,
    /// Its description is damaged.
    Muddled,
    /// It never follows the line's clock.
    Deaf,
    /// It follows the clock, but never finds where a word begins.
    Lost,
    /// It does not answer over the side line.
    Silent,
}

/// How far a DisplayPort screen has come with understanding its card.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Learnt {
    Nothing,
    Clock,
    Everything,
}

/// What the card's end of the line sends.
#[derive(Clone, Copy, Default, Debug)]
pub struct Sends {
    pub on: bool,
    pub lanes: u32,
    /// The speed of the line in 10 kHz.
    pub speed: u32,
    /// The lesson that is sent (1 to 4), or 0: a picture or nothing.
    pub lesson: u8,
    pub force: [u8; 4],
}

fn detail(mode: &Mode) -> [u8; 18] {
    let blank = |points: [u32; 4]| points[1] + points[2] + points[3];
    let (w, h, clock) = (mode.wide, mode.high, mode.khz / 10);
    let split = |a: u32, b: u32| ((a >> 8 & 15) << 4 | (b >> 8 & 15)) as u8;
    [clock as u8, (clock >> 8) as u8, w[0] as u8, blank(w) as u8, split(w[0], blank(w)), h[0] as u8, blank(h) as u8, split(h[0], blank(h)), w[1] as u8, w[2] as u8,
        ((h[1] & 15) << 4 | (h[2] & 15)) as u8, ((w[1] >> 8) << 6 | (w[2] >> 8) << 4 | (h[1] >> 4) << 2 | h[2] >> 4) as u8, 0x58, 0x38, 0x21, 0, 0,
        0x18 | (mode.up[1] as u8) << 2 | (mode.up[0] as u8) << 1]
}

fn sum(block: &mut [u8]) {
    let last = block.len() - 1;
    block[last] = 0u8.wrapping_sub(block[..last].iter().fold(0, |sum: u8, &byte| sum.wrapping_add(byte)));
}

/// A screen's description of itself (EDID 1.4).
fn about(name: &str, kind: Kind, modes: &[Mode]) -> Vec<u8> {
    let mut all = vec![0; 256];
    all[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
    all[8..18].copy_from_slice(&[0x20, 0x42, 1, 0, 1, 0, 0, 0, 1, 36]); // "HBB", made in 2026
    all[18..25].copy_from_slice(&[1, 4, if kind == Kind::Port { 0xa5 } else { 0xa2 }, 60, 34, 120, 0x06]);
    all[25..35].copy_from_slice(&[0xee, 0x91, 0xa3, 0x54, 0x4c, 0x99, 0x26, 0x0f, 0x50, 0x54]); // the colours of sRGB
    for (at, bit, _) in OLD {
        all[at] |= bit;
    }
    all[38..54].fill(1);
    for i in 0..2 {
        all[54 + i * 18..][..18].copy_from_slice(&detail(&modes[i.min(modes.len() - 1)]));
    }
    all[90..108].copy_from_slice(&[0, 0, 0, 0xfd, 0, 48, 75, 30, 140, 60, 1, 10, 32, 32, 32, 32, 32, 32]);
    all[108..126].copy_from_slice(&[0, 0, 0, 0xfc, 0, 10, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32]);
    all[113..113 + name.len()].copy_from_slice(name.as_bytes());
    all[126] = 1;
    sum(&mut all[..128]);
    let more = &mut all[128..];
    more[..4].copy_from_slice(&[2, 3, if kind == Kind::Hdmi { 17 } else { 7 }, 0x40]);
    more[4..7].copy_from_slice(&[0x42, 16, 4]);
    if kind == Kind::Hdmi {
        more[7..17].copy_from_slice(&[0x67, 0x03, 0x0c, 0, 0x10, 0, 0x00, 0x44, 0xe2, 0x00]); // HDMI, up to 340 MHz
    }
    let start = more[2] as usize;
    for (i, mode) in modes.iter().skip(2).enumerate() {
        more[start + i * 18..][..18].copy_from_slice(&detail(mode));
    }
    sum(more);
    all
}

impl Screen {
    pub fn new(name: &str, kind: Kind, modes: &[Mode]) -> Screen {
        let mut notes = vec![0; 0x800];
        notes[..7].copy_from_slice(&[0x12, 0x14, 0xc4, 1, 1, 0, 1]); // DisplayPort 1.2, 5.4 GHz, four lines, three lessons
        notes[0x200] = 1;
        notes[0x600] = 1;
        let modes = modes.iter().copied().chain(OLD.map(|old| old.2)).chain([HD, FULL_HD]).fold(Vec::new(), |mut all, mode| {
            if !all.contains(&mode) {
                all.push(mode);
            }
            all
        });
        let own = modes.iter().copied().filter(|mode| !OLD.iter().any(|old| old.2 == *mode)).collect::<Vec<_>>();
        Screen { kind, about: about(name, kind, &own), modes, at: 0, notes, learnt: Learnt::Nothing, flaw: Flaw::None }
    }

    /// Reads or writes over the thin line of an HDMI screen, or through the side channel of a DisplayPort one. None: nobody has
    /// this address.
    pub fn say(&mut self, address: u8, bytes: &[u8]) -> Option<()> {
        match address {
            0x50 => self.at = bytes.first().copied().map_or(self.at, usize::from),
            0x30 if bytes.first().is_none_or(|&part| part == 0) => {}
            _ => return None,
        }
        Some(())
    }
    pub fn ask(&mut self, address: u8, count: usize) -> Option<Vec<u8>> {
        (address == 0x50).then(|| {
            let all = (0..count).map(|i| self.about[(self.at + i) % 256] ^ (self.flaw == Flaw::Muddled) as u8).collect();
            self.at = (self.at + count) % 256;
            all
        })
    }

    /// What the line does to the screen's understanding.
    pub fn listen(&mut self, sends: &Sends) {
        let (speed, lanes, lesson) = (self.notes[0x100] as u32 * 2700, self.notes[0x101] as u32 & 0x1f, self.notes[0x102] & 0xf);
        let good = sends.on && self.notes[0x600] & 3 == 1 && lanes != 0 && sends.lanes == lanes && sends.speed == speed;
        let force = (0..lanes.min(4) as usize).all(|lane| self.notes[0x103 + lane] & 3 >= 1 && sends.force[lane] == self.notes[0x103 + lane] & 0x1b);
        let better = (0..lanes.min(4) as usize).all(|lane| self.notes[0x103 + lane] >> 3 & 3 >= 1);
        let most = match self.flaw {
            Flaw::Deaf => Learnt::Nothing,
            Flaw::Lost => Learnt::Clock,
            _ => Learnt::Everything,
        };
        self.learnt = match (good, lesson, self.learnt) {
            (false, _, _) => Learnt::Nothing,
            (_, 1, Learnt::Nothing) if sends.lesson == 1 && force => Learnt::Clock,
            (_, 1, now) => now.min(Learnt::Clock),
            (_, 2 | 3, Learnt::Clock) if sends.lesson == lesson && force && better => Learnt::Everything,
            (_, _, now) => now,
        }
        .min(most);
    }

    /// The side channel: reads the screen's notes.
    pub fn read(&mut self, address: usize, count: usize, sends: &Sends) -> Vec<u8> {
        self.listen(sends);
        let lanes = (self.notes[0x101] & 0x1f).min(4) as usize;
        let one = [0, 1, 7][self.learnt as usize];
        for lane in 0..4 {
            let shift = lane % 2 * 4;
            let place = 0x202 + lane / 2;
            self.notes[place] = self.notes[place] & !(0xf << shift) | (if lane < lanes { one } else { 0 }) << shift;
        }
        self.notes[0x204] = (self.learnt == Learnt::Everything) as u8;
        // it wants the signal one step stronger, and clearer once it follows the clock
        let wish = if self.learnt == Learnt::Nothing { 0x11 } else { 0x55 };
        self.notes[0x206..0x208].fill(wish);
        (address..address + count).map(|at| self.notes.get(at).copied().unwrap_or(0)).collect()
    }
    pub fn write(&mut self, address: usize, bytes: &[u8], sends: &Sends) {
        for (i, &byte) in bytes.iter().enumerate() {
            if let 0x100..0x200 | 0x600 = address + i {
                self.notes[address + i] = byte;
            }
        }
        self.listen(sends);
    }

    /// Whether the screen can show pictures that are sent in this way.
    pub fn takes(&self, mode: &Mode) -> bool {
        self.modes.iter().any(|own| own.wide == mode.wide && own.high == mode.high && own.up == mode.up && own.khz.abs_diff(mode.khz) <= own.khz / 200)
    }
}
