//! Compares a chip with Apple's drivers, part by part.
use crate::{
    chips::{Chip, FAMILY},
    collection::{u32_at, u64_at, Collection, Kext},
};

const PREFIX: &str = "com.apple.kext.AMDRadeon";
const DEVICES: &str = "__ZL15deviceTypeTable";
const CAPABILITIES: &str = "__ZL20CAIL_ASIC_CAPS_TABLE";
const VIDEO: &str = "__ZL18aucVcn3v0_Firmware";
/// Bytes of one row in Apple's table of capabilities.
pub const ROW: usize = 40;
/// Pointers in a collection carry more than the address, which is in the low 30 bits.
const POINTER: u64 = 0x3fff_ffff;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Apple's driver has it for this chip.
    Ready,
    /// Apple's driver has it for a sister chip, and ours must open it for this one.
    Open,
    /// It is not there. Ours must bring it.
    Bring,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: &'static str,
    pub state: State,
    pub detail: String,
}

/// One row of Apple's table of capabilities, as `findDeviceAsicCaps` compares it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub family: u32,
    pub device: u32,
    pub revision: u32,
    pub external_revision: u32,
    /// `u32::MAX` fits every card.
    pub pci_revision: u32,
}

impl Row {
    pub fn read(row: &[u8]) -> Option<Row> {
        let field = |index: usize| u32_at(row, index * 4);
        Some(Row { family: field(0)?, device: field(1)?, revision: field(2)?, external_revision: field(3)?, pci_revision: field(4)? })
    }

    pub fn write(self) -> [u8; 20] {
        let mut row = [0; 20];
        let fields = [self.family, self.device, self.revision, self.external_revision, self.pci_revision];
        for (place, field) in row.chunks_exact_mut(4).zip(fields) {
            place.copy_from_slice(&field.to_le_bytes());
        }
        row
    }
}

pub struct Library<'a> {
    pub name: String,
    pub kext: Kext<'a>,
}

/// The library that carries the power firmware of a chip.
pub fn library<'a>(all: &Collection<'a>, number: u32) -> Option<Library<'a>> {
    let symbol = power_firmware(number);
    let names: Vec<_> = all.names().filter(|name| name.starts_with(PREFIX) && name.ends_with("HWLibs")).map(str::to_owned).collect();
    names.into_iter().find_map(|name| {
        let kext = all.kext(&name)?;
        kext.address(&symbol).is_some().then_some(Library { name, kext })
    })
}

fn power_firmware(number: u32) -> String {
    let name = format!("navi{number}_smc_firmware");
    format!("__ZL{}{name}", name.len())
}

/// Apple's own numbers for the devices of a chip: `(device, number)`.
pub fn devices(library: &Kext, chip: &Chip) -> Vec<(u32, u32)> {
    let table = library.data(DEVICES).unwrap_or_default();
    let rows = table.chunks_exact(8).filter_map(|row| Some((u32_at(row, 0)?, u32_at(row, 4)?)));
    rows.take_while(|row| *row != (0, 0)).filter(|(device, _)| chip.devices.contains(device)).collect()
}

/// The rows for a chip in the table of capabilities, each with the name of its set.
pub fn capabilities(library: &Kext, chip: &Chip) -> Vec<(Row, String)> {
    let table = library.data(CAPABILITIES).unwrap_or_default();
    let rows = table.chunks_exact(ROW).filter_map(|bytes| Some((Row::read(bytes)?, u64_at(bytes, 24)?)));
    rows.filter(|(row, _)| row.family == FAMILY && chip.devices.contains(&row.device))
        .map(|(row, set)| (row, library.name_of(set & POINTER).unwrap_or("?").to_owned()))
        .collect()
}

/// The rows that ours must add. Apple's search accepts one row for all revisions of a card.
pub fn missing_rows(chip: &Chip, known: &[(u32, u32)]) -> Vec<Row> {
    let row = |device| Row { family: FAMILY, device, revision: 0, external_revision: chip.external_revision, pci_revision: u32::MAX };
    known.iter().map(|(device, _)| row(*device)).collect()
}

/// One entry in Apple's list of graphics firmware: a name and the size of its data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub size: u32,
}

/// The list for Navi 23, which our driver fills with the files of another chip. An entry takes 56 bytes, the size is the
/// fourth word.
pub fn graphics_firmware(library: &Kext) -> Vec<Entry> {
    let mut all: Vec<_> = library.symbols().filter_map(|symbol| {
        let name = symbol.strip_prefix("_gc_10_3_4_")?;
        let entry = library.data(symbol).filter(|entry| entry.len() == 56)?;
        Some(Entry { name: name.to_owned(), size: u32_at(entry, 12)? })
    }).collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

/// `None` if the collection is not from a macOS with Apple's RDNA 2 drivers.
pub fn survey(all: &Collection, chip: &Chip) -> Option<Vec<Part>> {
    // Navi 23 is the nearest sister of Navi 22 and Navi 24.
    let near = library(all, chip.number).or_else(|| library(all, 23))?;
    let (kext, label) = (&near.kext, near.name.trim_start_matches("com.apple.kext."));
    let sister = |ready: bool| if ready { State::Ready } else { State::Open };
    let mut parts = Vec::new();
    let mut add = |name, state, detail| parts.push(Part { name, state, detail });

    let known = devices(kext, chip);
    let numbers: Vec<_> = known.iter().map(|(device, number)| format!("{device:x}={number}")).collect();
    add("Card list", if known.is_empty() { State::Bring } else { State::Ready }, format!("{label}: {}", if known.is_empty() { "no card of this chip".into() } else { numbers.join(" ") }));

    let rows = capabilities(kext, chip);
    add("Capabilities", if rows.is_empty() { State::Bring } else { State::Ready }, format!("{} rows", rows.len()));

    let has = kext.says(chip.power);
    let detail = if has { format!("Apple's source folder {}", chip.power) } else { format!("nothing named {}", chip.power) };
    add("Power control code", sister(has), detail);

    let firmware = kext.address(&power_firmware(chip.number)).is_some();
    add("Power firmware", if firmware { State::Ready } else { State::Bring }, format!("navi{}_smc_firmware", chip.number));

    let video = kext.data(VIDEO).map_or(0, <[u8]>::len);
    add("Video firmware", if firmware { State::Ready } else { State::Open }, format!("{video} bytes for RDNA 2, registered per chip"));

    let class = |kext: &str, class: &str| all.kext(&format!("{PREFIX}{kext}")).is_some_and(|kext| {
        kext.symbols().any(|name| name.contains(&format!("{class}Navi{}", chip.number)) && name.ends_with("gMetaClassE"))
    });
    add("3D driver", sister(class("X6000", "AMD")), format!("class AMDNavi{}GraphicsAccelerator", chip.number));
    add("Display driver", sister(class("X6000Framebuffer", "AmdAsicInfo")), format!("class AmdAsicInfoNavi{}", chip.number));
    Some(parts)
}
