//! Pictures as Metal describes them, and the words by which the card knows them.
use shader::texture::{Shape, Texture};

/// How a kind of pixel is called by the part that reads (as in `shader::texture`) and by the one that draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pixel {
    pub read: u32,
    /// Bits and meaning of a colour (CB_COLOR0_INFO, FORMAT and NUMBER_TYPE), and the order of its parts.
    pub draw: (u32, u32, u32),
    pub parts: [u32; 4],
}
const RGBA: [u32; 4] = [4, 5, 6, 7];
const RGB: [u32; 4] = [4, 5, 6, 1];
const RG: [u32; 4] = [4, 5, 0, 1];
const R: [u32; 4] = [4, 0, 0, 1];
const BGRA: [u32; 4] = [6, 5, 4, 7];

/// `number`: Metal's MTLPixelFormat.
pub fn pixel(number: u32) -> Option<Pixel> {
    let (read, bits, kind, order, parts) = match number {
        1 => (1, 1, 0, 3, [0, 0, 0, 4]),
        10 | 11 => (1, 1, 0, 0, R),
        12 => (2, 1, 1, 0, R),
        13 | 253 | 261 => (5, 1, 4, 0, R),
        14 => (6, 1, 5, 0, R),
        20 | 250 => (7, 2, 0, 0, R),
        22 => (8, 2, 1, 0, R),
        23 => (11, 2, 4, 0, R),
        24 => (12, 2, 5, 0, R),
        25 => (13, 2, 7, 0, R),
        30 | 31 => (14, 3, 0, 0, RG),
        32 => (15, 3, 1, 0, RG),
        33 => (18, 3, 4, 0, RG),
        34 => (19, 3, 5, 0, RG),
        40 => (68, 16, 0, 1, [6, 5, 4, 1]),
        53 => (20, 4, 4, 0, R),
        54 => (21, 4, 5, 0, R),
        55 | 252 | 260 => (22, 4, 7, 0, R),
        60 => (23, 5, 0, 0, RG),
        62 => (24, 5, 1, 0, RG),
        63 => (27, 5, 4, 0, RG),
        64 => (28, 5, 5, 0, RG),
        65 => (29, 5, 7, 0, RG),
        70 => (42, 10, 0, 0, RGBA),
        71 => (66, 10, 6, 0, RGBA),
        72 => (43, 10, 1, 0, RGBA),
        73 => (46, 10, 4, 0, RGBA),
        74 => (47, 10, 5, 0, RGBA),
        80 => (42, 10, 0, 1, BGRA),
        81 => (66, 10, 6, 1, BGRA),
        90 => (36, 9, 0, 0, RGBA),
        91 => (40, 9, 4, 0, RGBA),
        92 => (30, 6, 7, 0, RGB),
        94 => (36, 9, 0, 1, BGRA),
        103 => (48, 11, 4, 0, RG),
        104 => (49, 11, 5, 0, RG),
        105 => (50, 11, 7, 0, RG),
        110 => (51, 12, 0, 0, RGBA),
        112 => (52, 12, 1, 0, RGBA),
        113 => (55, 12, 4, 0, RGBA),
        114 => (56, 12, 5, 0, RGBA),
        115 => (57, 12, 7, 0, RGBA),
        123 => (61, 14, 4, 0, RGBA),
        124 => (62, 14, 5, 0, RGBA),
        125 => (63, 14, 7, 0, RGBA),
        _ => return None,
    };
    Some(Pixel { read, draw: (bits, kind, order), parts })
}

/// Depth (0: none, 1: 16 bits, 3: a number with a point) and stencil of a kind of pixel.
pub fn depth(number: u32) -> Option<(u32, bool)> {
    match number {
        250 => Some((1, false)),
        252 => Some((3, false)),
        253 | 261 => Some((0, true)),
        260 => Some((3, true)),
        _ => None,
    }
}

/// How a picture stands in memory.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Order {
    /// One row after another.
    Flat,
    /// In squares of 64 KB, as depth and several samples per pixel need it.
    Squares,
}

/// A picture that the card can use.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// Metal's number for the kind of pixel, and for the shape (MTLTextureType).
    pub format: u32,
    pub shape: u32,
    pub size: [u32; 3],
    pub levels: u32,
    /// How many sizes there are in memory, also if this is a view of fewer.
    pub all: u32,
    /// Layers of a list; the six sides of a cube count as six.
    pub layers: u32,
    pub samples: u32,
    pub order: Order,
    /// Where the card finds it, and where its stencil stands if it has one beside its depth.
    pub at: u64,
    pub stencil: u64,
    /// Pixels from one row to the next, if it is more than the width needs.
    pub row: u32,
    /// Which size and layer count as the first, for a view of another picture.
    pub first: [u32; 2],
    /// Which part is seen as red, green, blue, alpha: 0 none, 1 one, 2 to 5 the parts.
    pub swizzle: [u8; 4],
}

impl Picture {
    fn shape(&self) -> Shape {
        match self.shape {
            0 => Shape::D1,
            1 => Shape::D1Array,
            2 => Shape::D2,
            4 => Shape::D2Samples,
            5 | 6 => Shape::Cube,
            7 => Shape::D3,
            8 => Shape::D2ArraySamples,
            _ => Shape::D2Array,
        }
    }
    /// The description that the reading part has of the whole.
    pub fn whole(&self) -> Option<Texture> {
        let pixel = pixel(self.format)?;
        Some(Texture {
            base: self.at,
            size: [self.size[0], self.size[1], if self.shape == 7 { self.size[2] } else { self.layers }],
            levels: if self.samples > 1 { self.samples.ilog2() + 1 } else { self.all },
            format: pixel.read,
            shape: self.shape(),
            swizzle: self.swizzle.map(|part| match part {
                0 | 1 => part as u32,
                part => pixel.parts[(part as usize - 2).min(3)],
            }),
            row: self.row,
            first: 0,
            most: if self.samples > 1 { self.samples.ilog2() + 1 } else { self.all },
            under: 0,
        })
    }
    /// How many bytes it takes, without the stencil.
    pub fn bytes(&self) -> u64 {
        let Some(whole) = self.whole() else { return 0 };
        match self.order {
            Order::Flat => whole.total(),
            Order::Squares => {
                // a square holds 64 KB; the sides are as equal as they can be
                let pixels = (65536 / whole.bytes().max(1) / self.samples as u64).ilog2();
                let (w, h) = (1u64 << pixels.div_ceil(2), 1u64 << (pixels / 2));
                let squares = (self.size[0] as u64).div_ceil(w) * (self.size[1] as u64).div_ceil(h) * self.layers as u64 * 65536;
                (if self.levels > 1 { squares * 2 } else { squares }).max(whole.total())
            }
        }
    }
    /// The eight words for shaders. `stencil`: to read that part.
    pub fn words(&self) -> Option<[u32; 8]> {
        let mut seen = self.whole()?;
        if self.samples <= 1 {
            (seen.first, seen.levels) = (self.first[0], self.levels);
        }
        if self.shape != 7 {
            // rows one after another: the layer begins at a place of its own, so that a single one can also say how long a row is
            match self.order {
                Order::Flat => seen.base += seen.step() * self.first[1] as u64,
                Order::Squares => (seen.under, seen.size[2]) = (self.first[1], self.first[1] + self.layers),
            }
        }
        let mut words = seen.words();
        if self.order == Order::Squares {
            words[3] |= 24 << 20; // ADDR_SW_64KB_Z_X
        }
        Some(words)
    }
    /// The words for the registers of colour number `slot`: base, view, info, attributes, size, kind.
    pub fn colour(&self, slot: u32, level: u32, layer: u32, orders: &mut crate::orders::Orders) -> Option<()> {
        use crate::names::*;
        let (pixel, step) = (pixel(self.format)?, 15 * slot);
        let (bits, kind, order) = pixel.draw;
        let (level, layer) = (level + self.first[0], layer + self.first[1]);
        let whole = matches!(kind, 4 | 5);
        // numbers from 0 to 1 are cut off before blending, whole numbers can't be blended, all others are rounded to the next one
        let cut = matches!(kind, 0 | 1 | 6);
        let info = bits | kind << 8 | order << 11 | (cut as u32) << 15 | (whole as u32) << 16 | 1 << 17 | (!cut as u32) << 18;
        let width = if self.row > 0 { self.row } else { self.size[0] };
        let samples = self.samples.ilog2();
        let last = if self.shape == 7 { self.size[2] } else { self.layers } - 1;
        orders.set(CB_COLOR0_BASE + step, &[(self.at >> 8) as u32]);
        orders.set(CB_COLOR0_VIEW + step, &[layer | last << 13 | level << 26, info, samples | samples << 2, 0x428]);
        orders.set(CB_COLOR0_BASE_EXT + slot, &[(self.at >> 40) as u32]);
        orders.set(CB_COLOR0_ATTRIB2 + slot, &[(self.size[1] - 1) | (width - 1) << 14 | if samples > 0 { 0 } else { (self.all - 1) << 28 }]);
        let mode = if self.order == Order::Squares { 27 } else { 0 };
        orders.set(CB_COLOR0_ATTRIB3 + slot, &[last | mode << 14 | if self.shape == 7 { 2 } else { 1 } << 24]);
        Some(())
    }
}
