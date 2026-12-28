//! The card's own small program (its BIOS), with the tables that a driver reads (`atomfirmware.h` in AMD's Linux driver).
//! Made up: nothing of a real card's is in it, and it can't be run.

const SIZE: usize = 64 << 10;

/// Socket, encoder and device: the numbers of `ObjectID.h`.
const SOCKETS: [(u32, u32, u32); 4] = [(0x3113, 0x211e, 0x08), (0x310c, 0x221e, 0x80), (0x3213, 0x2120, 0x200), (0x3313, 0x2220, 0x400)];

/// The values of the board (voltages and so on; 488 bytes after a head of four): here only a pattern, to see whether a driver
/// passes it on unchanged.
fn board() -> Vec<u8> {
    (0..492u32).map(|i| (i * 7 + 3) as u8).collect()
}

/// The table that the power processor itself has ready (`smu_13_0_7_powerplay_table`, 4804 bytes): a pattern too, apart from what
/// it may ask of the slot.
pub fn power() -> Vec<u8> {
    let mut all = (0..4804u32).map(|i| if i < 832 { 0 } else { (i * 5 + 1) as u8 & 0x3f }).collect::<Vec<_>>();
    all[832 + 1232..][..12].copy_from_slice(&[0, 1, 3, 6, 6, 6, 0x2c, 1, 0x58, 2, 0x20, 3]); // three steps: speed, width, clock
    all
}

pub fn build() -> Vec<u8> {
    let mut rom = vec![0; SIZE];
    let mut put = |at: usize, bytes: &[u8]| rom[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, &[0x55, 0xaa, (SIZE / 512) as u8]);
    put(0x18, &[0x40, 0]);
    put(0x2f, &[0]); // no names
    put(0x30, b" 761295520");
    put(0x48, &0x100u16.to_le_bytes());
    put(0x50, b"12/28/26 00:00");
    put(0x80, b"MADE-UP-7600\0");
    // the head: its size, the version, and where the lists of programs and tables are
    put(0x100, &[40, 0, 2, 2]);
    put(0x104, b"ATOM");
    put(0x100 + 30, &0x200u16.to_le_bytes());
    put(0x100 + 32, &0x400u16.to_le_bytes());
    // the programs: only which version of its values each would take. The picture part's own processor carries them out.
    put(0x200, &[4 + 81 * 2, 0, 2, 1]);
    for (i, (number, version)) in [(4usize, 5u8), (12, 7), (13, 1), (76, 7)].into_iter().enumerate() {
        put(0x204 + number * 2, &(0x300 + i as u16 * 16).to_le_bytes());
        put(0x300 + i * 16, &[8, 0, 1, version, 0, 0, 0x5b, 0]);
    }
    put(0x400, &[4 + 34 * 2, 0, 2, 1]);
    let mut next = 0x500usize;
    let mut table = |number: usize, size: u16, version: [u8; 2], values: &[(usize, u32)]| {
        put(0x404 + number * 2, &(next as u16).to_le_bytes());
        put(next, &size.to_le_bytes());
        put(next + 2, &version);
        for &(at, value) in values {
            let bytes = value.to_le_bytes();
            // the small fields lie close together: only as many bytes as the value has
            let long = if value > 0xffff { 4 } else if value > 0xff { 2 } else { 1 };
            put(next + at, &bytes[..long]);
        }
        next += (size as usize).next_multiple_of(16);
    };
    // the firmware: clocks at the start in 10 kHz, volts in mV
    table(4, 108, [3, 4], &[(4, 0x1_0000), (8, 50_000), (12, 9_600), (24, 0x4c), (28, 700), (30, 675), (32, 1350), (34, 700), (84, 20 << 10)]);
    table(8, 288, [4, 0], &[(16, 10_000), (40, 50_000), (88, 71_730)]);
    // the memory: GDDR6, 8 channels of 16 bits
    table(28, 608, [3, 0], &[(20, 1), (24, 0x70), (25, 8), (26, 4), (28, 0xff), (64 + 3, 1)]);
    table(24, 84, [4, 0], &[(26, 0x70), (28, 10_000), (64, 8), (65, 4)]);
    table(14, 136, [3, 0], &[(6, 2), (8, 8), (9, 2), (10, 4), (11, 8), (40, 10_000)]);
    // the picture part: clocks and how many of each piece it has
    table(27, 220, [4, 5], &[(8, 1200_00), (12, 10_000), (14, 10_000), (40, 10_000), (44, 3), (45, 2), (46, 4), (47, 1), (48, 5), (49, 5), (50, 5), (52, 400_000), (56, 71_730)]);
    // the pins: the thin line to each screen (five), and the pins that feel whether one is plugged in
    let pins = (0..5).map(|i| (0x34c0 + 0x28d1 + 4 * i, 0u8, 0x90 + i as u8)).chain([0, 8, 16, 24].into_iter().zip(1..).map(|(shift, id)| (0x34c0 + 0x28f5, shift, id)));
    let pins = pins.enumerate().flat_map(|(i, (register, shift, id))| [(4 + i * 8, register), (8 + i * 8, shift as u32), (10 + i * 8, id as u32)]).collect::<Vec<_>>();
    table(12, 4 + 9 * 8, [2, 1], &pins);
    // the sockets: DisplayPort, HDMI, DisplayPort, DisplayPort; each with its line, its pin and how fast it may be
    let mut sockets = vec![(4, 0x0f), (6, SOCKETS.len() as u32)];
    for (i, (socket, encoder, device)) in SOCKETS.into_iter().enumerate() {
        let notes = 8 + SOCKETS.len() * 16 + i * 32;
        sockets.extend([(8 + i * 16, socket), (10 + i * 16, notes as u32), (12 + i * 16, encoder), (20 + i * 16, device)]);
        sockets.extend([(notes, 0x0401), (notes + 2, 0x90 + i as u32), (notes + 4, 0x0402), (notes + 6, 0x0100 | (i as u32 + 1)), (notes + 8, 0x0804), (notes + 10, 10_000), (notes + 16, 0xff)]);
    }
    table(22, (8 + SOCKETS.len() * 48) as u16, [1, 5], &sockets);
    let board = board();
    table(2, board.len() as u16, [5, 0], &[]);
    let at = next - board.len().next_multiple_of(16);
    rom[at + 4..at + board.len()].copy_from_slice(&board[4..]);
    let sum = rom.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte));
    rom[0x21] = 0u8.wrapping_sub(sum);
    rom
}
