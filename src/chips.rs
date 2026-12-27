//! The RDNA 2 chips, as AMD's Linux driver describes them.

/// `AMDGPU_FAMILY_NV`: the family number that Apple's table of capabilities uses too.
pub const FAMILY: u32 = 0x8f;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chip {
    /// The number in Apple's names, such as 22 in `navi22`.
    pub number: u32,
    /// AMD's name in Linux, which the firmware files carry.
    pub linux: &'static str,
    /// Names on the box.
    pub cards: &'static str,
    /// `external_rev_id` of the first revision, from `nv_common_early_init` in `nv.c`.
    pub external_revision: u32,
    /// The folder in Apple's source with the code for the power controller. Navi 23 has none of its own: its library
    /// names only that of Navi 22, and the cards work with it.
    pub power: &'static str,
    /// Halves of the shader part, from the length of AMD's list of delays: Navi 24 is a half chip.
    pub shader_engines: u32,
    /// PCI device ids, from `amdgpu_drv.c`.
    pub devices: &'static [u32],
}

pub const CHIPS: [Chip; 4] = [
    Chip {
        number: 21,
        linux: "sienna_cichlid",
        cards: "Radeon RX 6800, 6900 and 6950",
        external_revision: 0x28,
        power: "11_0_7_navi21",
        shader_engines: 4,
        devices: &[0x73a0, 0x73a1, 0x73a2, 0x73a3, 0x73a5, 0x73a8, 0x73a9, 0x73ab, 0x73ac, 0x73ad, 0x73ae, 0x73af, 0x73bf],
    },
    Chip {
        number: 22,
        linux: "navy_flounder",
        cards: "Radeon RX 6700 and 6750, RX 6800M",
        external_revision: 0x32,
        power: "11_0_11_navi22",
        shader_engines: 2,
        devices: &[0x73c0, 0x73c1, 0x73c3, 0x73da, 0x73db, 0x73dc, 0x73dd, 0x73de, 0x73df],
    },
    Chip {
        number: 23,
        linux: "dimgrey_cavefish",
        cards: "Radeon RX 6600 and 6650",
        external_revision: 0x3c,
        power: "11_0_11_navi22",
        shader_engines: 2,
        devices: &[0x73e0, 0x73e1, 0x73e2, 0x73e3, 0x73e8, 0x73e9, 0x73ea, 0x73eb, 0x73ec, 0x73ed, 0x73ef, 0x73ff],
    },
    Chip {
        number: 24,
        linux: "beige_goby",
        cards: "Radeon RX 6300, 6400 and 6500",
        external_revision: 0x46,
        power: "11_0_13_navi24",
        shader_engines: 1,
        devices: &[0x7420, 0x7421, 0x7422, 0x7423, 0x7424, 0x743f],
    },
];

pub fn chip(number: u32) -> Option<&'static Chip> {
    CHIPS.iter().find(|chip| chip.number == number)
}
