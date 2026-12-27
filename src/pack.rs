//! Writes AMD's firmware for one chip as source text for the driver: every part as it is, with the name Apple gives it.
use crate::{chips::Chip, firmware::Firmware};
use std::{fmt::Write, fs, path::Path};

/// Apple's name of the entry, the file it comes from, and whether Apple's entry names that file's version.
const GRAPHICS: [(&str, &str, bool); 16] = [
    ("me_ucode", "me", true),
    ("ce_ucode", "ce", true),
    ("pfp_ucode", "pfp", true),
    ("mec_ucode", "mec", true),
    ("mec_jt_ucode", "mec", true),
    ("rlc_ucode", "rlc", true),
    ("rlc_lx6_iram_ucode", "rlc", false),
    ("rlc_lx6_dram_ucode", "rlc", false),
    ("rlc_toc", "sos", false),
    ("rlc_srlist_cntl", "rlc", false),
    ("rlc_srlist_gpm_mem", "rlc", false),
    ("rlc_srlist_srm_mem", "rlc", false),
    ("global_tap_delays", "rlc", false),
    ("se0_tap_delays", "rlc", false),
    ("se1_tap_delays", "rlc", false),
    ("smc", "smc", true),
];
pub const SECURITY: [&str; 4] = ["psp_keydb.bin", "tos_spl_table.sbin", "psp_sysdrv.sbin", "psp_sos.sbin"];

/// The firmware of several chips: each in a namespace of its own, such as `navi22`.
pub fn pack(folder: &Path, chips: &[&Chip], out: &Path) -> Result<(), String> {
    fs::create_dir_all(out).map_err(|fault| format!("{}: {fault}", out.display()))?;
    let (mut data, mut tables) = (String::new(), String::new());
    for chip in chips {
        one(folder, chip, out, &mut data, &mut tables)?;
    }
    let table = format!(
        "// Made by `radeon pack` from AMD's firmware files. Do not edit.\n#pragma once\n#include <stdint.h>\n\
         struct Part {{ const char *name; const uint8_t *data; uint32_t size; const char *version; uint32_t number, feature; bool versioned; }};\n\
         struct Security {{ const char *name; const uint8_t *data; uint32_t size; }};\n{tables}"
    );
    for (name, text) in [("firmware.hpp", table), ("firmware.S", format!(".section __DATA,__firmware\n{data}"))] {
        fs::write(out.join(name), text).map_err(|fault| format!("{name}: {fault}"))?;
    }
    Ok(())
}

fn one(folder: &Path, chip: &Chip, out: &Path, data: &mut String, tables: &mut String) -> Result<(), String> {
    let open = |part: &str| {
        Firmware::open(folder, chip.linux, part).map_err(|fault| format!("{} {part}: {fault}", chip.linux))
    };
    let (mut rows, mut names) = (String::new(), String::new());
    let mut add = |name: &str, bytes: &[u8]| -> Result<String, String> {
        let label = format!("firmware{}_{}", chip.number, name.replace('.', "_"));
        let file = out.join(format!("{label}.bin"));
        fs::write(&file, bytes).map_err(|fault| format!("{}: {fault}", file.display()))?;
        // 4096: the card gets some parts by their page.
        let _ = write!(data, ".private_extern _{label}\n.globl _{label}\n.p2align 12\n_{label}:\n.incbin \"{label}.bin\"\n");
        let _ = writeln!(names, "extern \"C\" const uint8_t {label}[{}];", bytes.len());
        Ok(label)
    };
    let mut parts = 0;
    for (name, file, versioned) in GRAPHICS {
        let firmware = open(file)?;
        let Some(part) = firmware.part(name) else {
            // The second half of the chip, which Navi 24 does not have.
            if name == "se1_tap_delays" && chip.shader_engines == 1 {
                continue;
            }
            return Err(format!("{} has no {name}", chip.linux));
        };
        let label = add(name, part)?;
        let (version, feature) = if versioned { (firmware.version, firmware.feature()) } else { (0, 0) };
        let _ = writeln!(rows, "\t{{\"{name}\", {label}, {}, \"#{version}\", {version}, {feature}, {versioned}}},", part.len());
        parts += 1;
    }
    let sos = open("sos")?;
    let mut security = String::new();
    for name in SECURITY {
        let part = sos.security(name).ok_or(format!("{} has no {name}", chip.linux))?;
        let label = add(name, part)?;
        let _ = writeln!(security, "\t{{\"{name}\", {label}, {}}},", part.len());
        parts += 1;
    }
    let _ = write!(
        tables,
        "{names}namespace navi{} {{\nstatic const Part graphicsParts[] {{\n{rows}}};\nstatic const Security securityParts[] {{\n{security}}};\n}}\n",
        chip.number
    );
    println!("Navi {}: {parts} parts in {}", chip.number, out.display());
    Ok(())
}
