use radeon::{chips, collection::Collection, firmware::{self, Firmware}, image, pack, survey};
use std::{env, fs, path::Path, process::ExitCode};

const HELP: &str = "radeon survey <kernel collection>   what Apple's drivers have for each chip\n\
                    radeon firmware <folder>            checks AMD's published firmware, usually /lib/firmware/amdgpu\n\
                    radeon fit <kernel collection> <folder> <22|23|24>   whether that firmware fits Apple's list\n\
                    radeon pack <folder> <new folder> <22> [24]   the firmware as source for the driver\n\
                    radeon image <kernel collection> <new folder>   Apple's drivers as the test of ours runs them";

fn main() -> ExitCode {
    let words: Vec<String> = env::args().skip(1).collect();
    let done = match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["survey", file] => look(Path::new(file)),
        ["firmware", folder] => published(Path::new(folder)),
        ["fit", file, folder, number] => fit(Path::new(file), Path::new(folder), number),
        ["pack", folder, out, ref numbers @ ..] if !numbers.is_empty() => {
            let chips: Option<Vec<_>> = numbers.iter().map(|number| number.parse().ok().and_then(chips::chip)).collect();
            let chips = chips.ok_or("the chips are 22 and 24".to_owned());
            chips.and_then(|chips| pack::pack(Path::new(folder), &chips, Path::new(out)))
        }
        ["image", file, out, ref own @ ..] => {
            let bytes = fs::read(file).map_err(|fault| format!("{file}: {fault}"));
            let kexts = ["com.apple.kext.AMDRadeonX6000HWLibs", "com.apple.kext.AMDRadeonX6000", "com.apple.kext.AMDRadeonX6000Framebuffer", "com.apple.driver.AppleGraphicsDevicePolicy"];
            let kexts = if own.is_empty() { &kexts[..] } else { own };
            bytes.and_then(|bytes| image::write(&bytes, kexts, 0x4000_0000, Path::new(out)))
        }
        _ => Err(HELP.to_owned()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

fn look(file: &Path) -> Result<(), String> {
    let bytes = fs::read(file).map_err(|fault| format!("{}: {fault}", file.display()))?;
    let all = Collection::read(&bytes).ok_or("this is not a kernel collection")?;
    for chip in &chips::CHIPS {
        let parts = survey::survey(&all, chip).ok_or("this macOS has no drivers for Radeon RX 6000 cards")?;
        println!("\nNavi {}  {}", chip.number, chip.cards);
        for part in parts {
            println!("  {:<6} {:<19} {}", format!("{:?}", part.state), part.name, part.detail);
        }
    }
    Ok(())
}

fn published(folder: &Path) -> Result<(), String> {
    let mut faults = 0;
    for chip in &chips::CHIPS {
        println!("\nNavi {}", chip.number);
        for part in ["sos", "ta", "smc", "dmcub", "pfp", "me", "ce", "mec", "rlc", "sdma", "vcn"] {
            match Firmware::open(folder, chip.linux, part) {
                Ok(firmware) => {
                    let signed = (part == "smc").then(|| Firmware::signed_version(&firmware.body));
                    let note = match signed {
                        Some(Some(version)) if version == firmware.version => "  the signed part names the same version",
                        Some(_) => {
                            faults += 1;
                            "  THE SIGNED PART DOES NOT FIT"
                        }
                        None => "",
                    };
                    println!("  {part:<6} version {:08x} {:>7} bytes{note}", firmware.version, firmware.body.len());
                }
                Err(fault) => {
                    faults += 1;
                    println!("  {part:<6} {fault}");
                }
            }
        }
    }
    if faults == 0 { Ok(()) } else { Err(format!("{faults} files can't be used")) }
}

fn fit(file: &Path, folder: &Path, number: &str) -> Result<(), String> {
    let chip = number.parse().ok().and_then(chips::chip).ok_or("the chip is 22, 23 or 24")?;
    let bytes = fs::read(file).map_err(|fault| format!("{}: {fault}", file.display()))?;
    let all = Collection::read(&bytes).ok_or("this is not a kernel collection")?;
    let library = survey::library(&all, 23).ok_or("this macOS has no driver for Navi 23")?;
    let list = survey::graphics_firmware(&library.kext);
    if list.is_empty() {
        return Err("Apple's list of graphics firmware was not found".into());
    }
    println!("{:<22} {:>9} {:>9}", format!("Navi {}", chip.number), "Apple", "AMD");
    for entry in list {
        let found = firmware::file_of(&entry.name).map(|part| Firmware::open(folder, chip.linux, part)).transpose();
        let found = found.map_err(|fault| fault.to_string())?;
        let size = found.as_ref().and_then(|firmware| firmware.part(&entry.name)).map(<[u8]>::len);
        let note = match size {
            None => "not in AMD's files",
            Some(size) if size == entry.size as usize => "same size",
            Some(_) => "other size",
        };
        println!("{:<22} {:>9} {:>9}  {note}", entry.name, entry.size, size.map_or("-".into(), |size| size.to_string()));
    }
    Ok(())
}
