//! What a draw needs in the card's registers. The meaning of the bits is from AMD's Linux driver and Mesa (both MIT licence).
use crate::{names::*, orders::Orders, pictures::{depth, pixel, Order, Picture}};
use shader::{air::Kind, entry, translate::Code};

/// A shader that lies in the card's memory.
pub struct Placed {
    pub at: u64,
    pub code: Code,
}
impl Placed {
    /// What LLVM says about a register. It counts bytes, the lists of orders count words.
    fn told(&self, register: u32) -> u32 {
        self.code.registers.iter().find(|one| one.0 == register * 4).map_or(0, |one| one.1)
    }
    /// The piece of memory for registers that didn't fit; there is none yet.
    pub fn needs_more(&self) -> bool {
        let second = match self.code.shader.kind {
            Kind::Kernel => COMPUTE_PGM_RSRC2,
            Kind::Vertex => SPI_SHADER_PGM_RSRC2_GS,
            Kind::Fragment => SPI_SHADER_PGM_RSRC2_PS,
        };
        self.told(second) & 1 == 1
    }
    pub fn name(&self) -> &str {
        &self.code.shader.name
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blend {
    pub on: bool,
    /// In Metal's numbers: source, target and operation, for the colour and for alpha.
    pub colour: [u32; 3],
    pub alpha: [u32; 3],
    /// Red 8, green 4, blue 2, alpha 1.
    pub write: u32,
}
impl Default for Blend {
    fn default() -> Blend {
        Blend { on: false, colour: [1, 0, 0], alpha: [1, 0, 0], write: 15 }
    }
}
impl Blend {
    fn words(&self) -> u32 {
        // zero, one, source colour and 1-, source alpha and 1-, target colour and 1-, target alpha and 1-, ...
        const PART: [u32; 19] = [0, 1, 2, 3, 4, 5, 8, 9, 6, 7, 10, 11, 12, 17, 18, 13, 14, 15, 16];
        const HOW: [u32; 5] = [0, 1, 4, 2, 3];
        let [a, b] = [self.colour, self.alpha].map(|[from, to, how]| {
            let [from, to, how] = [PART[from.min(18) as usize], PART[to.min(18) as usize], HOW[how.min(4) as usize]];
            from | how << 5 | to << 8
        });
        a | b << 16 | 1 << 29 | (self.on as u32) << 30
    }
    fn mask(&self) -> u32 {
        self.write >> 3 & 1 | self.write >> 1 & 2 | (self.write << 1 & 4) | self.write << 3 & 8
    }
}

/// One side of a surface against the stencil: comparison, what to do if it fails, if the depth fails, if all is well; masks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stencil {
    pub compare: u32,
    pub act: [u32; 3],
    pub read: u32,
    pub write: u32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Depth {
    pub compare: u32,
    pub write: bool,
    pub sides: [Option<Stencil>; 2],
}

/// A place to draw into: the picture, its size, its layer.
pub type Target = (Picture, u32, u32);

#[derive(Clone, Debug, Default)]
pub struct Pass {
    pub colours: [Option<Target>; 8],
    pub depth: Option<Target>,
    pub stencil: Option<Target>,
}
impl Pass {
    fn all(&self) -> impl Iterator<Item = &Target> {
        self.colours.iter().flatten().chain(&self.depth).chain(&self.stencil)
    }
    pub fn size(&self) -> [u32; 2] {
        let small = |i: usize| self.all().map(|(picture, level, _)| (picture.size[i] >> level).max(1)).min().unwrap_or(16384);
        [small(0), small(1)]
    }
    pub fn samples(&self) -> u32 {
        self.all().map(|target| target.0.samples).max().unwrap_or(1)
    }
}

/// Everything that a program can change between two draws.
#[derive(Clone, Debug)]
pub struct Look {
    pub ports: Vec<[f64; 6]>,
    pub cuts: Vec<[u32; 4]>,
    /// In Metal's numbers.
    pub cull: u32,
    pub front: u32,
    pub lines: bool,
    pub clamp: bool,
    pub bias: [f32; 3],
    pub depth: Depth,
    pub stencil: [u32; 2],
    pub colour: [f32; 4],
    pub blends: [Blend; 8],
    /// Alpha decides how many samples are covered.
    pub alpha_covers: bool,
}
impl Default for Look {
    fn default() -> Look {
        Look { ports: Vec::new(), cuts: Vec::new(), cull: 0, front: 0, lines: false, clamp: false, bias: [0.0; 3], depth: Depth { compare: 7, ..Default::default() }, stencil: [0; 2], colour: [0.0; 4], blends: Default::default(), alpha_covers: false }
    }
}

/// Where the samples of a pixel stand, in sixteenths from its upper left corner. Metal's usual places.
fn places(samples: u32) -> &'static [(i32, i32)] {
    match samples {
        2 => &[(12, 12), (4, 4)],
        4 => &[(6, 2), (14, 6), (2, 10), (10, 14)],
        8 => &[(9, 5), (7, 11), (13, 9), (5, 3), (3, 13), (1, 7), (11, 15), (15, 1)],
        _ => &[(8, 8)],
    }
}

/// The pictures that are drawn into.
pub fn pass(pass: &Pass, orders: &mut Orders) -> Result<(), String> {
    for (slot, target) in pass.colours.iter().enumerate() {
        match target {
            Some((picture, level, layer)) => picture.colour(slot as u32, *level, *layer, orders).ok_or_else(|| format!("no colours of kind {}", picture.format))?,
            None => orders.set(CB_COLOR0_INFO + 15 * slot as u32, &[0]),
        }
    }
    let (mut z, mut s) = (0, 0);
    for (target, stencil) in [(&pass.depth, false), (&pass.stencil, true)] {
        let Some((picture, level, layer)) = target else { continue };
        let (format, has) = depth(picture.format).ok_or_else(|| format!("no depth of kind {}", picture.format))?;
        let (level, layer) = (level + picture.first[0], layer + picture.first[1]);
        let mode = 24 << 4 | 1 << 20; // ADDR_SW_64KB_Z_X, in steps of 256 bytes
        orders.set(DB_DEPTH_VIEW, &[layer & 0x7ff | (picture.layers - 1) << 13 | level << 26]);
        orders.set(DB_DEPTH_SIZE_XY, &[(picture.size[0] - 1) | (picture.size[1] - 1) << 16]);
        if !stencil {
            z = format | picture.samples.ilog2() << 2 | mode | (picture.all - 1) << 16 | 1 << 31;
            for (low, high) in [(DB_Z_READ_BASE, DB_Z_READ_BASE_HI), (DB_Z_WRITE_BASE, DB_Z_WRITE_BASE_HI)] {
                orders.set(low, &[(picture.at >> 8) as u32]);
                orders.set(high, &[(picture.at >> 40) as u32]);
            }
        } else if has {
            s = 1 | mode;
            let at = if format == 0 { picture.at } else { picture.stencil };
            for (low, high) in [(DB_STENCIL_READ_BASE, DB_STENCIL_READ_BASE_HI), (DB_STENCIL_WRITE_BASE, DB_STENCIL_WRITE_BASE_HI)] {
                orders.set(low, &[(at >> 8) as u32]);
                orders.set(high, &[(at >> 40) as u32]);
            }
            z |= picture.samples.ilog2() << 2;
        }
    }
    orders.set(DB_Z_INFO, &[z]);
    orders.set(DB_STENCIL_INFO, &[s]);
    orders.set(DB_HTILE_SURFACE, &[0]);
    let [width, height] = pass.size();
    orders.set(PA_SC_WINDOW_SCISSOR_BR, &[width.min(16384) | height.min(16384) << 16]);

    let samples = pass.samples();
    let list = places(samples);
    let mut words = [0u32; 16];
    for pixel in 0..4 {
        for (i, (x, y)) in list.iter().enumerate() {
            words[pixel * 4 + i / 4] |= (((x - 8) & 15) as u32 | (((y - 8) & 15) as u32) << 4) << (8 * (i % 4));
        }
    }
    orders.set(PA_SC_AA_SAMPLE_LOCS_PIXEL_X0Y0_0, &words);
    // the samples from the nearest to the middle to the furthest
    let far = |i: usize| (list[i].0 - 8).pow(2) + (list[i].1 - 8).pow(2);
    let mut near = (0..list.len()).collect::<Vec<_>>();
    near.sort_by_key(|&i| far(i));
    let near = (0..16).fold(0u64, |all, i| all | (near[i % near.len()] as u64) << (4 * i));
    orders.set(PA_SC_CENTROID_PRIORITY_0, &[near as u32, (near >> 32) as u32]);
    let (steps, most) = (samples.ilog2(), list.iter().map(|&(x, y)| (x - 8).abs().max((y - 8).abs())).max().unwrap_or(0) as u32);
    orders.set(PA_SC_AA_CONFIG, &[steps | most << 13 | steps << 20]);
    orders.set(DB_EQAA, &[0x0013_0000 | steps | steps << 8 | steps << 12]);
    orders.set(PA_SC_MODE_CNTL_0, &[0x22 | (samples > 1) as u32]);
    orders.set(PA_SC_AA_MASK_X0Y0_X1Y0, &[!0, !0]);
    Ok(())
}

/// The shaders, and what lies between them.
pub fn shaders(vertex: &Placed, fragment: Option<&Placed>, tables: [u64; 2], kind: u32, target: &Pass, orders: &mut Orders) -> Result<(), String> {
    let links = &vertex.code.links;
    // corners are put together by the card, three at a time; our shader passes them on (PRIMGEN_PASSTHRU). 32 threads side by side
    orders.set(VGT_SHADER_STAGES_EN, &[1 << 25 | 1 << 22 | 0x0001_2010]);
    orders.set(GE_CNTL, &[0x1f81_0080]);
    orders.set(VGT_GS_OUT_PRIM_TYPE, &[match kind { 0 => 0, 1 | 2 => 1, _ => 2 }]);
    orders.set(SPI_SHADER_PGM_LO_ES, &[(vertex.at >> 8) as u32, (vertex.at >> 40) as u32]);
    // the numbers of the corner and of its instance come in the registers 5 and 8
    let first = vertex.told(SPI_SHADER_PGM_RSRC1_GS) & !(3 << 29) | 3 << 29 | 1 << 25;
    let second = vertex.told(SPI_SHADER_PGM_RSRC2_GS) & !(3 << 16 | 0x3e) | 3 << 16 | 2 << 1;
    orders.set(SPI_SHADER_PGM_RSRC1_GS, &[first, second]);
    orders.set(SPI_SHADER_USER_DATA_GS_0, &[tables[0] as u32, (tables[0] >> 32) as u32]);
    let values = links.values.len() as u32;
    orders.set(SPI_VS_OUT_CONFIG, &[if values == 0 { 1 << 7 } else { (values - 1) << 1 }]);
    orders.set(SPI_SHADER_POS_FORMAT, &[(0..links.positions).fold(0, |all, i| all | 4 << (4 * i))]);
    let outputs = &vertex.code.shader.outputs;
    let has = |kind: &str| outputs.iter().any(|item| item.kind == kind);
    let extra = [("point_size", 16), ("render_target_array_index", 18), ("viewport_array_index", 19)].iter().filter(|(kind, _)| has(kind)).fold(0, |all, (_, bit)| all | 1 << bit);
    let cuts = outputs.iter().filter(|item| item.kind == "clip_distance").map(|item| item.ty.strip_prefix('[').and_then(|ty| ty.split(' ').next()?.parse().ok()).unwrap_or(1)).sum::<u32>();
    orders.set(PA_CL_VS_OUT_CNTL, &[3 << 29 | extra | if extra != 0 { 1 << 21 | 1 << 24 } else { 0 } | ((1u32 << cuts) - 1) | ((cuts > 0) as u32) << 22 | ((cuts > 4) as u32) << 23]);
    orders.set(PA_CL_VTE_CNTL, &[0x43f]);

    let Some(fragment) = fragment else {
        // only depth: nothing runs for a pixel
        orders.set(SPI_SHADER_PGM_LO_PS, &[0, 0]);
        orders.set(SPI_SHADER_Z_FORMAT, &[0, 0]);
        orders.set(SPI_PS_INPUT_ENA, &[2, 2]);
        orders.set(SPI_PS_IN_CONTROL, &[1 << 15]);
        orders.set(CB_SHADER_MASK, &[0]);
        orders.set(DB_SHADER_CONTROL, &[1 << 4]);
        return Ok(());
    };
    let code = &fragment.code;
    orders.set(SPI_SHADER_PGM_LO_PS, &[(fragment.at >> 8) as u32, (fragment.at >> 40) as u32]);
    orders.set(SPI_SHADER_PGM_RSRC1_PS, &[fragment.told(SPI_SHADER_PGM_RSRC1_PS) | 1 << 25, fragment.told(SPI_SHADER_PGM_RSRC2_PS) & !0x3e | 2 << 1]);
    orders.set(SPI_SHADER_USER_DATA_PS_0, &[tables[1] as u32, (tables[1] >> 32) as u32]);
    let wanted = fragment.told(SPI_PS_INPUT_ENA);
    orders.set(SPI_PS_INPUT_ENA, &[wanted, fragment.told(SPI_PS_INPUT_ADDR).max(wanted)]);
    let each = code.shader.inputs.iter().any(|item| item.kind == "sample_id" || item.words.iter().any(|word| word == "sample"));
    if each && target.samples() > 1 {
        let steps = target.samples().ilog2();
        orders.set(DB_EQAA, &[0x0013_0000 | steps | steps << 4 | steps << 8 | steps << 12]);
    }
    for (i, (name, flat)) in code.links.values.iter().enumerate() {
        let place = links.values.iter().position(|(link, _)| link == name);
        let how = match (name.as_str(), place) {
            ("point_coord", _) => 1 << 17,
            (_, Some(place)) => place as u32 | (*flat as u32) << 10,
            (_, None) => 0x20, // nobody hands it over: zeros
        };
        orders.set(SPI_PS_INPUT_CNTL_0 + i as u32, &[how]);
    }
    orders.set(SPI_PS_IN_CONTROL, &[code.links.values.len() as u32 | 1 << 15]);
    let outputs = &code.shader.outputs;
    let has = |kind: &str| outputs.iter().any(|item| item.kind == kind);
    let z = if has("sample_mask") { 9 } else if has("stencil") { 2 } else { has("depth") as u32 };
    let (mut formats, mut mask) = (0, 0);
    for (number, metal) in &code.links.colours {
        if target.colours.get(*number as usize).is_some_and(Option::is_some) {
            let parts = metal.trim_start_matches(|c: char| c.is_ascii_alphabetic()).parse::<u32>().unwrap_or(1).min(4);
            formats |= 9 << (4 * number); // four numbers of 32 bits
            mask |= ((1 << parts) - 1) << (4 * number);
        }
    }
    orders.set(SPI_SHADER_Z_FORMAT, &[z, if formats == 0 && z == 0 { 1 } else { formats }]);
    orders.set(CB_SHADER_MASK, &[mask]);
    let late = z != 0;
    let first = code.early && !late;
    orders.set(DB_SHADER_CONTROL, &[has("depth") as u32 | (has("stencil") as u32) << 1 | (!late as u32) << 4 | (code.discards as u32) << 6 | (has("sample_mask") as u32) << 8 | (first as u32) << 12]);
    Ok(())
}

/// The rest: where on the picture, which side, depth, blending.
pub fn look(look: &Look, target: &Pass, orders: &mut Orders) {
    let size = target.size();
    let ports = if look.ports.is_empty() { vec![[0.0, 0.0, size[0] as f64, size[1] as f64, 0.0, 1.0]] } else { look.ports.clone() };
    for (i, [x, y, w, h, near, far]) in ports.iter().enumerate().take(16) {
        let i = i as u32;
        // Metal's upwards is towards the first row
        orders.floats(PA_CL_VPORT_XSCALE + 6 * i, &[w / 2.0, x + w / 2.0, -h / 2.0, y + h / 2.0, far - near, *near].map(|x| x as f32));
        orders.floats(PA_SC_VPORT_ZMIN_0 + 2 * i, &[near.min(*far) as f32, near.max(*far) as f32]);
        let cut = look.cuts.get(i as usize).or(look.cuts.first()).copied().unwrap_or([0, 0, size[0], size[1]]);
        let end = [0, 1].map(|j| (cut[j] + cut[j + 2]).min(size[j]).min(16384));
        orders.set(PA_SC_VPORT_SCISSOR_0_TL + 2 * i, &[cut[0].min(16384) | cut[1].min(16384) << 16 | 1 << 31, end[0] | end[1] << 16]);
    }
    let biased = look.bias[0] != 0.0 || look.bias[1] != 0.0;
    let shape = if look.lines { 1 << 3 | 1 << 5 | 1 << 8 } else { 2 << 5 | 2 << 8 };
    orders.set(PA_SU_SC_MODE_CNTL, &[look.cull & 3 | (!look.front & 1) << 2 | shape | if biased { 7 << 11 } else { 0 }]);
    if biased {
        let deep = target.depth.as_ref().and_then(|t| depth(t.0.format)).map_or(3, |d| d.0);
        orders.set(PA_SU_POLY_OFFSET_DB_FMT_CNTL, &[if deep == 1 { 0xf0 } else { 0xe9 | 1 << 8 }]);
        let (offset, steep) = (look.bias[0], look.bias[1] * 16.0);
        orders.floats(PA_SU_POLY_OFFSET_CLAMP, &[look.bias[2], steep, offset, steep, offset]);
    }
    orders.set(PA_CL_CLIP_CNTL, &[1 << 24 | 1 << 19 | if look.clamp { 3 << 26 } else { 0 }]);
    orders.set(PA_SU_POINT_SIZE, &[8 | 8 << 16]);
    orders.set(PA_SU_LINE_CNTL, &[8]);

    let d = &look.depth;
    let sides = if target.stencil.is_some() { d.sides } else { [None; 2] };
    let z = target.depth.is_some();
    let mut control = if z { 2 | (d.write as u32) << 2 | d.compare << 4 } else { 0 };
    let (mut acts, mut refs) = (0, [0; 2]);
    for (i, side) in sides.iter().enumerate() {
        let side = side.or(Some(Stencil { compare: 7, act: [0; 3], read: 0, write: 0 }).filter(|_| sides.iter().any(Option::is_some)));
        let Some(side) = side else { continue };
        control |= 1 | 1 << 7 | side.compare << [8, 20][i];
        // keep, zero, take the number, one more and one less (up to the end), turn around, one more and one less (over again)
        const ACT: [u32; 8] = [0, 1, 3, 5, 6, 7, 8, 9];
        let [fail, deep, good] = side.act.map(|act| ACT[act as usize & 7]);
        acts |= (fail | good << 4 | deep << 8) << (12 * i);
        refs[i] = look.stencil[i] & 0xff | (side.read & 0xff) << 8 | (side.write & 0xff) << 16 | 1 << 24;
    }
    orders.set(DB_DEPTH_CONTROL, &[control]);
    orders.set(DB_STENCIL_CONTROL, &[acts]);
    orders.set(DB_STENCILREFMASK, &refs);

    let mut mask = 0;
    for (i, blend) in look.blends.iter().enumerate() {
        let Some((picture, ..)) = &target.colours[i] else { continue };
        let whole = pixel(picture.format).is_some_and(|pixel| matches!(pixel.draw.1, 4 | 5));
        let blend = Blend { on: blend.on && !whole, ..*blend };
        orders.set(CB_BLEND0_CONTROL + i as u32, &[blend.words()]);
        orders.set(SX_MRT0_BLEND_OPT + i as u32, &[if blend.on { 0 } else { 0x0600_0600 }]);
        mask |= blend.mask() << (4 * i);
    }
    orders.set(CB_TARGET_MASK, &[mask]);
    orders.set(CB_COLOR_CONTROL, &[0x00cc_0000 | if mask == 0 { 0 } else { 0x10 }]);
    orders.floats(CB_BLEND_RED, &look.colour);
    orders.set(DB_ALPHA_TO_MASK, &[0xaa00 | look.alpha_covers as u32]);
}

/// A kernel. `size`: threads in a group; `shared`: bytes of memory that a group has beside what the shader names itself.
pub fn kernel(kernel: &Placed, table: u64, size: [u32; 3], shared: u32, orders: &mut Orders) {
    orders.set(COMPUTE_PGM_LO, &[(kernel.at >> 8) as u32, (kernel.at >> 40) as u32]);
    let own = kernel.told(COMPUTE_PGM_RSRC2) >> 15 & 0x1ff;
    // the numbers of the group in three registers, those of the thread in one
    let second = kernel.told(COMPUTE_PGM_RSRC2) & !(0x1ff << 15 | 0x3e) | 2 << 1 | 7 << 7 | 2 << 11 | (own + shared.div_ceil(512)) << 15;
    orders.set(COMPUTE_PGM_RSRC1, &[kernel.told(COMPUTE_PGM_RSRC1) | 1 << 30, second]);
    orders.set(COMPUTE_PGM_RSRC3, &[0]);
    orders.set(COMPUTE_NUM_THREAD_X, &size);
    orders.set(COMPUTE_USER_DATA_0, &[table as u32, (table >> 32) as u32]);
}
/// The bytes of a group's memory that the shader itself names; the program's own pieces come after them.
pub fn own_shared(kernel: &Placed) -> u32 {
    (kernel.told(COMPUTE_PGM_RSRC2) >> 15 & 0x1ff) * 512
}

/// The table through which a shader finds its things, see `shader::entry`.
#[derive(Clone)]
pub struct Table(pub Vec<u8>);
impl Default for Table {
    fn default() -> Table {
        Table(vec![0; entry::TABLE])
    }
}
impl Table {
    pub fn slot(&mut self, number: u64, value: u64) {
        self.0[number as usize * 8..][..8].copy_from_slice(&value.to_le_bytes());
    }
    pub fn fact(&mut self, more: u64, words: &[u32]) {
        words.iter().enumerate().for_each(|(i, word)| self.0[(entry::FACTS + more) as usize + i * 4..][..4].copy_from_slice(&word.to_le_bytes()));
    }
    /// Describes the memory for the values between the shaders: pieces of 16 bytes, spread over the 32 threads of a wave.
    /// The step says how many a corner can have, 32: the card drops what goes beyond.
    pub fn ring(&mut self, at: u64) {
        let words = [at as u32, (at >> 32) as u32 & 0xffff | 512 << 16 | 3 << 30, !0, 0x0043_ffac];
        words.iter().enumerate().for_each(|(i, word)| self.0[entry::RING as usize + i * 4..][..4].copy_from_slice(&word.to_le_bytes()));
    }
}

/// Metal's shapes of a draw in the card's numbers: points, lines, a line in one go, triangles, a strip of them.
pub fn shape(kind: u32) -> Option<u32> {
    [1, 2, 3, 4, 6].get(kind as usize).copied()
}
/// For pictures that no program sees the inside of.
pub fn order(format: u32, samples: u32) -> Order {
    if samples > 1 || depth(format).is_some() { Order::Squares } else { Order::Flat }
}
