//! Lays a kernel collection out as macOS would load it, for the test that runs Apple's functions (`kext/test`).
//! The result is Apple's code: it goes into `target`, and nowhere else.
use crate::collection::{u32_at, u64_at, Collection};
use std::{fmt::Write, fs::{self, File}, os::unix::fs::FileExt, path::Path};

const CHAINED_FIXUPS: u32 = 0x8000_0034;
/// `DYLD_CHAINED_PTR_X86_64_KERNEL_CACHE`: each pointer names its goal and how many bytes further the next one stands.
const KERNEL_CACHE: u16 = 11;
/// Pointers into the other collection, with the kernel itself, get this value. Using one stops the test at once.
pub const ELSEWHERE: u64 = 0xdead_0000_0000_0000;

fn u16_at(file: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(file.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

/// `image.bin` is memory as if the collection stood at `base`, `image.txt` has the names of `kexts`.
pub fn write(file: &[u8], kexts: &[&str], base: u64, out: &Path) -> Result<(), String> {
    let damaged = || "the collection is damaged".to_owned();
    let all = Collection::read(file).ok_or_else(damaged)?;
    fs::create_dir_all(out).map_err(|fault| fault.to_string())?;
    let image = File::create(out.join("image.bin")).map_err(|fault| fault.to_string())?;
    let mut done = whole(file, 0, base, &image, true)?;
    for name in kexts {
        let start = all.place(name).ok_or(format!("{name} is not in the collection"))?;
        done += whole(file, start, base, &image, false)?;
    }
    let mut names = String::new();
    for name in kexts {
        let kext = all.kext(name).ok_or(format!("{name} is not in the collection"))?;
        for symbol in kext.symbols() {
            let _ = writeln!(names, "{name} {:x} {symbol}", base + kext.address(symbol).unwrap_or(0));
        }
    }
    fs::write(out.join("image.txt"), names).map_err(|fault| fault.to_string())?;
    println!("{done} pointers set, {} kexts", kexts.len());
    Ok(())
}

/// The program or kext whose header stands at `start`: its bytes if asked for, and its pointers as they are after loading.
fn whole(file: &[u8], start: usize, base: u64, image: &File, copy: bool) -> Result<u64, String> {
    let damaged = || "the collection is damaged".to_owned();
    let count = u32_at(file, start + 16).ok_or_else(damaged)?;
    let (mut at, mut segments, mut fixups) = (start + 32, Vec::new(), None);
    for _ in 0..count {
        let (kind, size) = (u32_at(file, at).ok_or_else(damaged)?, u32_at(file, at + 4).ok_or_else(damaged)?);
        let field = |place| u64_at(file, at + place).map(|value| value as usize).ok_or_else(damaged);
        if kind == 0x19 {
            segments.push((field(24)?, field(40)?, field(48)?));
        } else if kind == CHAINED_FIXUPS {
            fixups = Some(u32_at(file, at + 8).ok_or_else(damaged)? as usize);
        }
        at += (size as usize).max(8);
    }
    for (address, offset, size) in segments.iter().filter(|_| copy) {
        let bytes = file.get(*offset..offset + size).ok_or_else(damaged)?;
        image.write_all_at(bytes, *address as u64).map_err(|fault| fault.to_string())?;
    }
    let list = fixups.ok_or("the collection has no list of its pointers")?;
    let starts = list + u32_at(file, list + 4).ok_or_else(damaged)? as usize;
    let mut done = 0u64;
    for index in 0..u32_at(file, starts).ok_or_else(damaged)? as usize {
        let place = u32_at(file, starts + 4 + index * 4).ok_or_else(damaged)? as usize;
        let Some((address, offset, _)) = segments.get(index).filter(|_| place != 0) else { continue };
        let chain = starts + place;
        let (page, form) = (u16_at(file, chain + 4).ok_or_else(damaged)?, u16_at(file, chain + 6).ok_or_else(damaged)?);
        if form != KERNEL_CACHE {
            return Err(format!("the pointers have the unknown form {form}"));
        }
        for number in 0..u16_at(file, chain + 20).ok_or_else(damaged)? as usize {
            let first = u16_at(file, chain + 22 + number * 2).ok_or_else(damaged)?;
            if first == 0xffff {
                continue;
            }
            let mut here = number * page as usize + first as usize;
            loop {
                let raw = u64_at(file, offset + here).ok_or_else(damaged)?;
                let goal = raw & 0x3fff_ffff;
                let value = if raw >> 30 & 3 == 1 { base + goal } else { ELSEWHERE | goal };
                image.write_all_at(&value.to_le_bytes(), (address + here) as u64).map_err(|fault| fault.to_string())?;
                done += 1;
                match raw >> 51 & 0xfff {
                    0 => break,
                    next => here += next as usize,
                }
            }
        }
    }
    Ok(done)
}
