//! The talk between QEMU and the card (`vfio-user`, docs/interop/vfio-user.rst in QEMU).
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::io::Errno;
use rustix::net::{recvmsg, sendmsg, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags};
use std::fs::File;
use std::io::{Error, ErrorKind, IoSlice, IoSliceMut, Read, Result, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::{fs::FileExt, net::UnixStream};
use std::sync::Arc;

const HEAD: usize = 16;
/// The most bytes of one read or write.
const MOST: usize = 1 << 20;

/// A piece of the virtual PC's memory that the card may use.
#[derive(Clone)]
pub struct Shared {
    pub address: u64,
    pub size: u64,
    pub offset: u64,
    pub file: Option<Arc<File>>,
}

/// The virtual PC as a card sees it.
#[derive(Clone, Default)]
pub struct Pc {
    pub shared: Vec<Shared>,
    /// One for each interrupt by message.
    pub bells: Vec<Option<Arc<OwnedFd>>>,
}

impl Pc {
    /// The file behind an address, and the place in it.
    pub fn place(&self, address: u64, size: usize) -> Option<(&File, u64)> {
        let part = self.shared.iter().find(|part| address >= part.address && address - part.address < part.size)?;
        (part.size - (address - part.address) >= size as u64).then_some(())?;
        Some((part.file.as_deref()?, part.offset + address - part.address))
    }
    /// Reads the PC's memory. False: there is none at this address.
    pub fn read(&self, address: u64, bytes: &mut [u8]) -> bool {
        self.place(address, bytes.len()).is_some_and(|(file, at)| file.read_exact_at(bytes, at).is_ok())
    }
    pub fn write(&self, address: u64, bytes: &[u8]) -> bool {
        self.place(address, bytes.len()).is_some_and(|(file, at)| file.write_all_at(bytes, at).is_ok())
    }
    /// Interrupts the PC.
    pub fn ring(&self, bell: usize) {
        if let Some(Some(bell)) = self.bells.get(bell) {
            let _ = rustix::io::write(&**bell, &1u64.to_ne_bytes());
        }
    }
}

/// A card that can be put into a virtual PC.
pub trait Device {
    /// Size of a window of the card, by its number in PCI (7 are its settings). Zero: there is none.
    fn window(&self, number: u32) -> u64;
    /// The memory behind window 0, if the PC may use it directly.
    fn memory(&self) -> Option<&File> {
        None
    }
    /// Called again and again while nobody asks anything: time passes for the card too.
    fn tick(&mut self, _: &Pc) {}
    fn read(&mut self, window: u32, at: u64, bytes: &mut [u8], pc: &Pc);
    fn write(&mut self, window: u32, at: u64, bytes: &[u8], pc: &Pc);
}

pub struct Wire {
    line: UnixStream,
    pub pc: Pc,
}

struct Message {
    id: u16,
    command: u16,
    quiet: bool,
    body: Vec<u8>,
    files: Vec<OwnedFd>,
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32> {
    let word = bytes.get(at..at + 4).ok_or(ErrorKind::InvalidData)?;
    Ok(u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
}
fn u64_at(bytes: &[u8], at: usize) -> Result<u64> {
    Ok(u32_at(bytes, at)? as u64 | (u32_at(bytes, at + 4)? as u64) << 32)
}
fn words(list: &[u32]) -> Vec<u8> {
    list.iter().flat_map(|word| word.to_le_bytes()).collect()
}

impl Wire {
    pub fn new(line: UnixStream) -> Wire {
        Wire { line, pc: Pc::default() }
    }

    fn next(&mut self) -> Result<Option<Message>> {
        let mut head = [0; HEAD];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(16))];
        let mut extra = RecvAncillaryBuffer::new(&mut space);
        let got = recvmsg(&self.line, &mut [IoSliceMut::new(&mut head)], &mut extra, RecvFlags::CMSG_CLOEXEC)?.bytes;
        if got == 0 {
            return Ok(None);
        }
        let mut files = Vec::new();
        for message in extra.drain() {
            if let RecvAncillaryMessage::ScmRights(list) = message {
                files.extend(list);
            }
        }
        self.line.read_exact(&mut head[got..])?;
        let size = u32_at(&head, 4)? as usize;
        if !(HEAD..=HEAD + MOST + 64).contains(&size) {
            return Err(Error::new(ErrorKind::InvalidData, format!("a message of {size} bytes")));
        }
        let mut body = vec![0; size - HEAD];
        self.line.read_exact(&mut body)?;
        let id = u16::from_le_bytes([head[0], head[1]]);
        Ok(Some(Message { id, command: u16::from_le_bytes([head[2], head[3]]), quiet: u32_at(&head, 8)? & 0x10 != 0, body, files }))
    }

    fn answer(&mut self, to: &Message, answer: std::result::Result<Vec<u8>, Errno>, file: Option<BorrowedFd>) -> Result<()> {
        if to.quiet {
            return Ok(());
        }
        let (flags, error, body) = match answer {
            Ok(body) => (1u32, 0, body),
            Err(error) => (0x21, error.raw_os_error() as u32, Vec::new()),
        };
        let mut all = Vec::with_capacity(HEAD + body.len());
        all.extend(to.id.to_le_bytes());
        all.extend(to.command.to_le_bytes());
        all.extend(words(&[(HEAD + body.len()) as u32, flags, error]));
        all.extend(body);
        let Some(file) = file else { return self.line.write_all(&all) };
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut extra = SendAncillaryBuffer::new(&mut space);
        let files = [file];
        extra.push(SendAncillaryMessage::ScmRights(&files));
        let sent = sendmsg(&self.line, &[IoSlice::new(&all)], &mut extra, SendFlags::empty())?;
        self.line.write_all(&all[sent..])
    }

    /// Answers until the virtual PC is switched off.
    pub fn serve(&mut self, card: &mut dyn Device) -> Result<()> {
        loop {
            let mut wait = [PollFd::new(&self.line, PollFlags::IN)];
            if poll(&mut wait, Some(&Timespec { tv_sec: 0, tv_nsec: 2_000_000 }))? == 0 {
                card.tick(&self.pc);
                continue;
            }
            let Some(mut message) = self.next()? else { return Ok(()) };
            let files = std::mem::take(&mut message.files);
            let body = &message.body;
            let answer = match message.command {
                1 => {
                    let mut all = body.get(..4).ok_or(ErrorKind::InvalidData)?.to_vec(); // the same version as QEMU
                    all.extend(br#"{"capabilities":{"max_msg_fds":8,"max_data_xfer_size":1048576,"pgsizes":4096}}"#);
                    all.push(0);
                    Ok(all)
                }
                2 => {
                    let (offset, address, size) = (u64_at(body, 8)?, u64_at(body, 16)?, u64_at(body, 24)?);
                    self.pc.shared.push(Shared { address, size, offset, file: files.into_iter().next().map(|file| Arc::new(File::from(file))) });
                    Ok(Vec::new())
                }
                3 => {
                    let (address, size) = (u64_at(body, 8)?, u64_at(body, 16)?);
                    let everything = u32_at(body, 4)? & 2 != 0;
                    self.pc.shared.retain(|part| !everything && (part.address < address || part.address >= address + size));
                    Ok(body.clone())
                }
                4 => Ok(words(&[16, 3, 9, 5])), // a PCI card that can be reset, nine windows, five kinds of interrupts
                5 => {
                    let window = u32_at(body, 8)?;
                    let size = card.window(window);
                    let memory = if window == 0 { card.memory().map(File::try_clone).transpose()? } else { None };
                    let flags = if size == 0 { 0 } else if memory.is_some() { 7 } else { 3 };
                    let info = words(&[32, flags, window, 0, size as u32, (size >> 32) as u32, 0, 0]);
                    if let Some(memory) = memory {
                        self.answer(&message, Ok(info), Some(memory.as_fd()))?;
                        continue;
                    }
                    Ok(info)
                }
                7 => {
                    let kind = u32_at(body, 8)?;
                    let count = match kind {
                        0 => 1,
                        1 => 4,
                        3 | 4 => 1,
                        _ => 0,
                    };
                    Ok(words(&[16, 1 | if kind == 0 { 6 } else { 8 }, kind, count]))
                }
                8 => {
                    let (flags, kind, start, count) = (u32_at(body, 4)?, u32_at(body, 8)?, u32_at(body, 12)?, u32_at(body, 16)?);
                    if kind == 1 && flags & 0x20 != 0 && start < 4 && count <= 4 {
                        self.pc.bells.resize_with(4, || None);
                        if count == 0 {
                            self.pc.bells.clear();
                        } else if flags & 4 != 0 {
                            for (i, file) in files.into_iter().enumerate().take(4 - start as usize) {
                                self.pc.bells[start as usize + i] = Some(Arc::new(file));
                            }
                        }
                    }
                    Ok(Vec::new())
                }
                9 => {
                    let (at, window, count) = (u64_at(body, 0)?, u32_at(body, 8)?, u32_at(body, 12)? as usize);
                    if count > MOST {
                        Err(Errno::INVAL)
                    } else {
                        let mut all = body[..16].to_vec();
                        all.resize(16 + count, 0);
                        card.read(window, at, &mut all[16..], &self.pc);
                        Ok(all)
                    }
                }
                10 => {
                    let (at, window) = (u64_at(body, 0)?, u32_at(body, 8)?);
                    let count = (u32_at(body, 12)? as usize).min(body.len() - 16);
                    card.write(window, at, &body[16..16 + count], &self.pc);
                    Ok(body[..16].to_vec())
                }
                15 => {
                    // Many small writes in one message: each has its place, its window, its size and eight bytes.
                    for i in 0..u64_at(body, 0)? as usize {
                        let one = 8 + i * 24;
                        let count = u32_at(body, one + 12)?.min(8) as usize;
                        u64_at(body, one + 16)?;
                        card.write(u32_at(body, one + 8)?, u64_at(body, one)?, &body[one + 16..one + 16 + count], &self.pc);
                    }
                    Ok(Vec::new())
                }
                13 => Ok(Vec::new()),
                _ => Err(Errno::NOTSUP),
            };
            self.answer(&message, answer, None)?;
        }
    }
}
