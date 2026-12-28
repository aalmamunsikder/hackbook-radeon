//! Reads and writes the made-up card's memory from many threads at once: the files behind it are laid into this program.
use bench::{card::Card, life::{Place, GRAPHICS}, wire::Pc};
use rustix::{fs, mm};
use shader::card::Far;
use std::{cell::RefCell, collections::HashMap, fs::File, os::fd::{AsFd, BorrowedFd}, ptr::null_mut, sync::{atomic::{AtomicU64, Ordering}, Mutex, RwLock}};

const PAGE: u64 = 4096;

/// A file as a whole: its number, where it lies in this program, and how long it is.
struct Laid {
    number: u64,
    at: usize,
    size: usize,
    file: File,
}
#[derive(Clone, Copy)]
struct Page {
    laid: usize,
    offset: u64,
}
/// What one thread knows already, so that it doesn't have to ask (and wait) again: pages and rows.
#[derive(Default)]
struct Mine {
    time: u64,
    pages: HashMap<u64, usize>,
    rows: HashMap<(u64, u64), usize>,
}
thread_local!(static MINE: RefCell<Mine> = RefCell::default());
/// Asks the thread's own memory first. `time`: when it is older than this, everything in it is wrong.
fn mine(time: u64, look: impl Fn(&mut Mine) -> Option<usize>, keep: impl FnOnce(&mut Mine, usize), ask: impl FnOnce() -> Option<usize>) -> Option<usize> {
    let there = MINE.with_borrow_mut(|mine| {
        if mine.time != time {
            *mine = Mine { time, ..Mine::default() };
        }
        look(mine)
    });
    there.or_else(|| {
        let place = ask()?;
        MINE.with_borrow_mut(|mine| keep(mine, place));
        Some(place)
    })
}
static TIME: AtomicU64 = AtomicU64::new(1);

/// What is already known about the card's addresses.
#[derive(Default)]
pub struct Known {
    laid: RwLock<Vec<Laid>>,
    pages: RwLock<HashMap<u64, (usize, Page)>>,
    /// Memory that stands in pieces, laid out in a row: by start and size.
    rows: Mutex<HashMap<(u64, u64), (usize, usize)>>,
    epoch: u64,
    user: u32,
    time: u64,
}
impl Known {
    /// Forgets the addresses if they may have changed.
    pub fn fresh(&mut self, epoch: u64, user: u32) {
        if (self.epoch, self.user) != (epoch, user) {
            (self.epoch, self.user) = (epoch, user);
            self.time = TIME.fetch_add(1, Ordering::Relaxed);
            self.pages.get_mut().unwrap().clear();
            for (_, (at, size)) in self.rows.get_mut().unwrap().drain() {
                // SAFETY: laid out by `row`, and nobody uses it between two orders.
                let _ = unsafe { mm::munmap(at as *mut _, size) };
            }
        }
    }
}

pub struct Reach<'a> {
    known: &'a Known,
    card: Mutex<&'a mut Card>,
    pc: &'a Pc,
}
impl std::fmt::Debug for Reach<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "the card's memory")
    }
}

impl<'a> Reach<'a> {
    pub fn new(known: &'a Known, card: &'a mut Card, pc: &'a Pc) -> Reach<'a> {
        Reach { known, card: Mutex::new(card), pc }
    }
    pub fn say(&self, what: &str) {
        self.card.lock().unwrap().say(what);
    }

    fn lay(&self, file: &File) -> Option<usize> {
        let stat = fs::fstat(file).ok()?;
        let number = stat.st_ino ^ stat.st_dev.rotate_left(32);
        let find = |all: &Vec<Laid>| all.iter().position(|laid| laid.number == number);
        if let Some(one) = find(&self.known.laid.read().unwrap()) {
            return Some(one);
        }
        let mut all = self.known.laid.write().unwrap();
        if let Some(one) = find(&all) {
            return Some(one);
        }
        let size = stat.st_size as usize;
        // SAFETY: a new place in this program, which stays until the end.
        let at = unsafe { mm::mmap(null_mut(), size, mm::ProtFlags::READ | mm::ProtFlags::WRITE, mm::MapFlags::SHARED | mm::MapFlags::NORESERVE, file, 0) }.ok()? as usize;
        all.push(Laid { number, at, size, file: file.try_clone().ok()? });
        Some(all.len() - 1)
    }

    fn page(&self, at: u64) -> Option<(usize, Page)> {
        let number = at / PAGE;
        if let Some(&page) = self.known.pages.read().unwrap().get(&number) {
            return Some(page);
        }
        let page = {
            let mut card = self.card.lock().unwrap();
            match card.find(&GRAPHICS, number * PAGE, 0x20)? {
                Place::Card(offset) => Page { laid: self.lay(&card.memory)?, offset },
                Place::Pc(address) => {
                    let (file, offset) = self.pc.place(address, PAGE as usize)?;
                    Page { laid: self.lay(file)?, offset }
                }
            }
        };
        let laid = self.known.laid.read().unwrap();
        let place = &laid[page.laid];
        let found = (page.offset + PAGE <= place.size as u64).then_some((place.at + page.offset as usize, page))?;
        self.known.pages.write().unwrap().insert(number, found);
        Some(found)
    }

    pub fn bytes(&self, at: u64, size: usize) -> Option<Vec<u8>> {
        let mut all = vec![0; size];
        let mut done = 0;
        while done < size {
            let (place, row) = self.reach(at + done as u64)?;
            let step = row.min(size - done);
            // SAFETY: `row` bytes stand at the place, and `all` has room.
            unsafe { std::ptr::copy_nonoverlapping(place, all.as_mut_ptr().add(done), step) };
            done += step;
        }
        Some(all)
    }
    /// As much as there is, up to `size`.
    pub fn some_bytes(&self, at: u64, size: usize) -> Vec<u8> {
        let mut all = Vec::new();
        while all.len() < size {
            let step = (PAGE - (at + all.len() as u64) % PAGE).min((size - all.len()) as u64);
            match self.bytes(at + all.len() as u64, step as usize) {
                Some(more) => all.extend(more),
                None => break,
            }
        }
        all
    }
}

impl Far for Reach<'_> {
    fn reach(&self, at: u64) -> Option<(*mut u8, usize)> {
        let number = at / PAGE;
        let place = mine(self.known.time, |mine| mine.pages.get(&number).copied(), |mine, place| { mine.pages.insert(number, place); }, || Some(self.page(at)?.0))?;
        let inside = at % PAGE;
        Some(((place + inside as usize) as *mut u8, (PAGE - inside) as usize))
    }

    fn row(&self, at: u64, size: u64) -> Option<*mut u8> {
        let first = at / PAGE;
        let count = (at + size).div_ceil(PAGE).max(first + 1) - first;
        let place = mine(self.known.time, |mine| mine.rows.get(&(first, count)).copied(), |mine, place| { mine.rows.insert((first, count), place); }, || self.lay_row(first, count))?;
        Some((place + (at % PAGE) as usize) as *mut u8)
    }
}
impl Reach<'_> {
    /// Finds or makes a place where these pages stand in a row.
    fn lay_row(&self, first: u64, count: u64) -> Option<usize> {
        if let Some(&(place, _)) = self.known.rows.lock().unwrap().get(&(first, count)) {
            return Some(place);
        }
        let pages = (first..first + count).map(|number| self.page(number * PAGE)).collect::<Option<Vec<_>>>()?;
        if pages.windows(2).all(|two| two[1].0 == two[0].0 + PAGE as usize) {
            return Some(pages[0].0);
        }
        let mut rows = self.known.rows.lock().unwrap();
        if let Some(&(place, _)) = rows.get(&(first, count)) {
            return Some(place);
        }
        let laid = self.known.laid.read().unwrap();
        let whole = (count * PAGE) as usize;
        let (read, shared) = (mm::ProtFlags::READ | mm::ProtFlags::WRITE, mm::MapFlags::SHARED);
        // SAFETY: a free stretch of this program's addresses is taken first, then filled piece by piece with parts of our files.
        let place = unsafe {
            let place = mm::mmap_anonymous(null_mut(), whole, mm::ProtFlags::empty(), mm::MapFlags::PRIVATE | mm::MapFlags::NORESERVE).ok()?;
            let mut i = 0;
            while i < pages.len() {
                let more = pages[i..].windows(2).take_while(|two| two[1].0 == two[0].0 + PAGE as usize).count() + 1;
                let page = pages[i].1;
                let file: BorrowedFd = laid[page.laid].file.as_fd();
                mm::mmap(place.byte_add(i * PAGE as usize), more * PAGE as usize, read, shared | mm::MapFlags::FIXED, file, page.offset).ok()?;
                i += more;
            }
            place as usize
        };
        rows.insert((first, count), (place, whole));
        Some(place)
    }
}
