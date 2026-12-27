//! AMD's firmware files as the Linux project publishes them: a small header, then the part for the card.
use std::{fmt, fs, io::Read, path::Path};

#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    Missing(String),
    Damaged(&'static str),
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::Missing(what) => write!(f, "{what}"),
            Fault::Damaged(what) => write!(f, "the file is damaged: {what}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Firmware {
    pub version: u32,
    pub body: Vec<u8>,
    /// Version of the header, which says what else is in the file.
    form: (u16, u16),
    file: Vec<u8>,
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

impl Firmware {
    /// `struct common_firmware_header` in `amdgpu_ucode.h`.
    pub fn read(file: &[u8]) -> Result<Firmware, Fault> {
        let field = |at| word(file, at).ok_or(Fault::Damaged("it is too short"));
        let (total, version, size, start) = (field(0)?, field(16)?, field(20)? as usize, field(24)? as usize);
        if total as usize != file.len() {
            return Err(Fault::Damaged("its length is not the one it names"));
        }
        let end = start.checked_add(size).ok_or(Fault::Damaged("its parts do not fit"))?;
        let body = file.get(start..end).filter(|body| !body.is_empty() && start >= 32);
        let body = body.ok_or(Fault::Damaged("its parts do not fit"))?.to_vec();
        let form = field(8)?;
        Ok(Firmware { version, body, form: (form as u16, (form >> 16) as u16), file: file.to_vec() })
    }

    /// `<folder>/<chip>_<part>.bin`, also packed with zstd as Ubuntu and Fedora ship it.
    pub fn open(folder: &Path, chip: &str, part: &str) -> Result<Firmware, Fault> {
        let plain = folder.join(format!("{chip}_{part}.bin"));
        if let Ok(file) = fs::read(&plain) {
            return Firmware::read(&file);
        }
        let packed = plain.with_extension("bin.zst");
        let file = fs::read(&packed).map_err(|fault| Fault::Missing(format!("{}: {fault}", packed.display())))?;
        let mut all = Vec::new();
        ruzstd::decoding::StreamingDecoder::new(file.as_slice())
            .map_err(|_| Fault::Damaged("it can't be unpacked"))?
            .read_to_end(&mut all)
            .map_err(|_| Fault::Damaged("it can't be unpacked"))?;
        Firmware::read(&all)
    }

    /// One more part of the file: its size stands at `size`, its start in the word after that.
    fn extra(&self, size: usize) -> Option<&[u8]> {
        let (length, start) = (word(&self.file, size)? as usize, word(&self.file, size + 4)? as usize);
        self.file.get(start..start.checked_add(length)?).filter(|part| !part.is_empty())
    }

    /// A part of the graphics firmware under the name that Apple gives it, such as `rlc_srlist_cntl`.
    /// The places are those of `rlc_firmware_header_v2_1` to `v2_4` and `gfx_firmware_header_v1_0`.
    pub fn part(&self, name: &str) -> Option<&[u8]> {
        let (minor, place) = match name {
            "rlc_srlist_cntl" => (1, 116),
            "rlc_srlist_gpm_mem" => (1, 132),
            "rlc_srlist_srm_mem" => (1, 148),
            "rlc_lx6_iram_ucode" => (2, 156),
            "rlc_lx6_dram_ucode" => (2, 164),
            "rlcp_ucode" => (3, 180),
            "global_tap_delays" => (4, 204),
            "se0_tap_delays" => (4, 212),
            "se1_tap_delays" => (4, 220),
            // In the file for the security processor: `toc` in `psp_firmware_header_v1_1`.
            "rlc_toc" if self.form.0 == 1 && matches!(self.form.1, 1 | 3) => {
                let base = word(&self.file, 24)? as usize;
                let (start, size) = (word(&self.file, 48)? as usize, word(&self.file, 52)? as usize);
                let start = base.checked_add(start)?;
                return self.file.get(start..start.checked_add(size)?).filter(|part| !part.is_empty());
            }
            "rlc_toc" => return None,
            // The file has both in one piece: first the signed firmware, then its signed jump table. Apple has two pieces.
            "mec_ucode" | "mec_jt_ucode" if self.form.0 == 1 => {
                let (start, size) = (word(&self.file, 36)? as usize * 4, word(&self.file, 40)? as usize * 4);
                let place = if name == "mec_ucode" { 0..start } else { start..start.checked_add(size)? };
                return self.body.get(place).filter(|part| !part.is_empty());
            }
            _ => return Some(&self.body),
        };
        (self.form.0 == 2 && self.form.1 >= minor).then(|| self.extra(place))?
    }

    /// A part of the file for the security processor, under the name by which Apple's driver asks for it.
    /// `psp_firmware_header_v1_0`, `v1_1` and `v1_3` in `amdgpu_ucode.h`.
    pub fn security(&self, name: &str) -> Option<&[u8]> {
        let at = |place| Some(word(&self.file, place)? as usize);
        let range = match name {
            "psp_sysdrv.sbin" => 0..at(36)?,
            "psp_sos.sbin" => at(36)?..at(36)?.checked_add(at(40)?)?,
            "psp_keydb.bin" if self.form.1 >= 1 => at(60)?..at(60)?.checked_add(at(64)?)?,
            "tos_spl_table.sbin" if self.form.1 >= 3 => at(72)?..at(72)?.checked_add(at(76)?)?,
            _ => return None,
        };
        let base = at(24)?;
        let range = base.checked_add(range.start)?..base.checked_add(range.end)?;
        (self.form.0 == 1).then(|| self.file.get(range).filter(|part| !part.is_empty()))?
    }

    /// `ucode_feature_version` of the graphics firmware, which stands right after the common header.
    pub fn feature(&self) -> u32 {
        word(&self.file, 32).unwrap_or(0)
    }

    /// The signed part of the power controller's firmware names its own version again, right after the signature.
    /// Apple's copies have the same form, so this shows that a file can stand in the same place.
    pub fn signed_version(body: &[u8]) -> Option<u32> {
        word(body, 256).filter(|version| *version != 0 && word(body, 260) == Some(*version))
    }
}

/// The file that holds what Apple calls `name`. `None` for names that are not part of the graphics firmware.
pub fn file_of(name: &str) -> Option<&'static str> {
    Some(match name {
        "ce_ucode" => "ce",
        "me_ucode" => "me",
        "pfp_ucode" => "pfp",
        "mec_ucode" | "mec_jt_ucode" => "mec",
        "rlc_toc" => "sos",
        _ if name.starts_with("rlc") || name.ends_with("tap_delays") => "rlc",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(body: &[u8]) -> Vec<u8> {
        let mut file = Vec::new();
        for field in [32 + body.len() as u32, 32, 1, 0, 7, body.len() as u32, 32, 0] {
            file.extend(field.to_le_bytes());
        }
        file.extend(body);
        file
    }

    #[test]
    fn a_good_file_is_read() {
        let firmware = Firmware::read(&file(b"firmware")).unwrap();
        assert_eq!((firmware.version, firmware.body.as_slice()), (7, b"firmware".as_slice()));
    }

    #[test]
    fn damaged_files_are_refused() {
        let good = file(b"firmware");
        for end in 0..good.len() {
            assert!(Firmware::read(&good[..end]).is_err(), "{end} bytes");
        }
        for (place, value) in [(20, u32::MAX), (24, u32::MAX), (24, 0), (20, 0), (20, 9)] {
            let mut bad = good.clone();
            bad[place..place + 4].copy_from_slice(&u32::to_le_bytes(value));
            assert!(Firmware::read(&bad).is_err(), "{value} at {place}");
        }
    }

    #[test]
    fn parts_of_a_wrong_form_are_not_made_up() {
        assert_eq!(Firmware::read(&file(&[1; 400])).unwrap().part("rlc_srlist_cntl"), None);
    }
}
