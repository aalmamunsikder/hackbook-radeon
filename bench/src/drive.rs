//! The made-up card for a program that runs beside it, without a virtual PC: the program gets a line to the card as its input, and
//! the memory of the card and of the PC as files (their names are in CARD_MEMORY and PC_MEMORY).
//! A question has 16 bytes: what (0 read a register, 1 write one, 2 ring a bell), which, and the value. The answer has eight.
//! Two questions go to the screens, not to the card. 3: what does screen `which` show? The answer is 0 (dark), or the width, the
//! height (16 bits each) and a sum over all points. 4: it is pulled out (value 0), plugged in (1), or changed for a bad one (2 to 5).
use crate::card::Card;
use crate::screens::{Flaw, Screen};
use crate::wire::{Device, Pc, Shared};
use std::fs::File;
use std::io::{ErrorKind, Read, Result, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::process::{Command, ExitStatus, Stdio};

/// Where the PC's memory begins for the card, and how much there is.
pub const PC: u64 = 0x1_2340_0000;
const PC_SIZE: u64 = 1 << 20;

pub fn drive(card: &mut Card, words: &[&str]) -> Result<ExitStatus> {
    let memory = File::from(rustix::fs::memfd_create("pc", rustix::fs::MemfdFlags::CLOEXEC)?);
    memory.set_len(PC_SIZE)?;
    let own = |file: &File| format!("/proc/{}/fd/{}", std::process::id(), file.as_raw_fd());
    let (mut line, theirs) = UnixStream::pair()?;
    let mut program = Command::new(words[0]).args(&words[1..]).stdin(Stdio::from(OwnedFd::from(theirs)))
        .env("CARD_MEMORY", own(card.memory().expect("a card with memory"))).env("PC_MEMORY", own(&memory)).spawn()?;
    let pc = Pc { shared: vec![Shared { address: PC, size: PC_SIZE, offset: 0, file: Some(std::sync::Arc::new(memory)) }], bells: Vec::new() };
    let mut question = [0; 16];
    let mut drawer = [const { None }; 4]; // screens that are not plugged in
    loop {
        match line.read_exact(&mut question) {
            Ok(()) => {}
            Err(error) if matches!(error.kind(), ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset) => break,
            Err(error) => return Err(error),
        }
        let word = |at: usize| u32::from_le_bytes([question[at], question[at + 1], question[at + 2], question[at + 3]]);
        let (which, value) = (word(4), word(8) as u64 | (word(12) as u64) << 32);
        let mut answer = 0u64;
        match word(0) {
            0 => {
                let mut bytes = [0; 4];
                card.read(5, which as u64 * 4, &mut bytes, &pc);
                answer = u32::from_le_bytes(bytes) as u64;
            }
            1 => card.write(5, which as u64 * 4, &(value as u32).to_le_bytes(), &pc),
            3 => match card.image(which as usize, &pc) {
                Ok(image) => {
                    let sum = image.points.iter().fold(0x811c_9dc5u32, |sum, &byte| (sum ^ byte as u32).wrapping_mul(0x0100_0193));
                    answer = image.wide as u64 | (image.high as u64) << 16 | (sum as u64) << 32;
                }
                Err(why) => card.say(&format!("SCREEN {}: dark, {why}", which + 1)),
            },
            4 => {
                let which = which as usize;
                if let Some(screen) = card.picture.screens[which].take() {
                    drawer[which] = Some(screen);
                }
                let flaws = [Flaw::None, Flaw::Muddled, Flaw::Deaf, Flaw::Lost, Flaw::Silent];
                let screen = (value != 0).then(|| drawer[which].take()).flatten().map(|screen| Screen { flaw: flaws[value as usize - 1], learnt: crate::screens::Learnt::Nothing, ..screen });
                card.plug(which, screen, &pc);
            }
            _ => card.write(2, which as u64 * 4, &value.to_le_bytes(), &pc),
        }
        line.write_all(&answer.to_le_bytes())?;
    }
    program.wait()
}
