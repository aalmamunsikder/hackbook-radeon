//! The made-up card for a program that runs beside it, without a virtual PC: the program gets a line to the card as its input, and
//! the memory of the card and of the PC as files (their names are in CARD_MEMORY and PC_MEMORY).
//! A question has 16 bytes: what (0 read a register, 1 write one, 2 ring a bell), which, and the value. The answer has eight.
use crate::card::Card;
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
    let pc = Pc { shared: vec![Shared { address: PC, size: PC_SIZE, offset: 0, file: Some(memory) }], bells: Vec::new() };
    let mut question = [0; 16];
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
            _ => card.write(2, which as u64 * 4, &value.to_le_bytes(), &pc),
        }
        line.write_all(&answer.to_le_bytes())?;
    }
    program.wait()
}
