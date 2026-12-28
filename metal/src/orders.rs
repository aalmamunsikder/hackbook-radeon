//! Writes lists of orders for the 3D part of the RX 7600, as its small processors read them.
use crate::names::*;

#[derive(Clone, Debug, Default)]
pub struct Orders(pub Vec<u32>);

/// Where a register's own kind of order begins, and that order's number.
fn kind(register: u32) -> (u32, u32) {
    match register {
        0x2c00..=0x2fff => (0x76, 0x2c00),
        0xa000..=0xbfff => (0x69, 0xa000),
        _ => (0x79, 0xc000),
    }
}
fn low(at: u64) -> u32 {
    at as u32
}
fn high(at: u64) -> u32 {
    (at >> 32) as u32
}

impl Orders {
    pub fn order(&mut self, number: u32, words: &[u32]) {
        self.0.push(3 << 30 | (words.len() as u32 - 1) << 16 | number << 8);
        self.0.extend(words);
    }
    /// The same for the part that calculates.
    fn calculate(&mut self, number: u32, words: &[u32]) {
        self.order(number, words);
        let head = self.0.len() - words.len() - 1;
        self.0[head] |= 2;
    }
    /// Sets registers that stand one after another.
    pub fn set(&mut self, register: u32, values: &[u32]) {
        let (number, first) = kind(register);
        let mut words = vec![register - first];
        words.extend(values);
        self.order(number, &words);
    }
    pub fn floats(&mut self, register: u32, values: &[f32]) {
        self.set(register, &values.iter().map(|x| x.to_bits()).collect::<Vec<_>>());
    }

    /// Everything that no draw changes. The values are those that AMD's Mesa sets for this card (MIT licence).
    pub fn begin(&mut self) {
        self.order(0x28, &[0x8000_0000, 0x8000_0000]); // the registers as they are now count
        for (register, value) in [
            (SPI_SHADER_PGM_RSRC3_PS, 0x007f_00ff),
            (SPI_SHADER_REQ_CTRL_PS, 7),
            (SPI_SHADER_PGM_RSRC3_HS, 0xffff_003f),
            (PA_SC_SCREEN_SCISSOR_TL, 0),
            (PA_SC_SCREEN_SCISSOR_BR, 0x4000_4000),
            (PA_SC_GENERIC_SCISSOR_TL, 0x8000_0000),
            (PA_SC_GENERIC_SCISSOR_BR, 0x4000_4000),
            (PA_SC_WINDOW_SCISSOR_TL, 0x8000_0000),
            (PA_SC_TILE_STEERING_OVERRIDE, 0),
            (PA_SC_VRS_RATE_CACHE_CNTL, 0),
            (CB_COVERAGE_OUT_CONTROL, 0),
            (PA_CL_NANINF_CNTL, 0),
            (PA_SU_LINE_STIPPLE_CNTL, 0),
            (PA_SU_OVER_RASTERIZATION_CNTL, 0),
            (PA_STEREO_CNTL, 0),
            (VGT_ENHANCE, 0),
            (VGT_PRIMITIVEID_RESET, 0),
            (VGT_REUSE_OFF, 0),
            (PA_SC_SHADER_CONTROL, 0),
            (DB_RMI_L2_CACHE_CONTROL, 0x40),
            (CB_RMI_GL2_CACHE_CONTROL, 0x00aa_0015),
            (SX_PS_DOWNCONVERT_CONTROL, 0xff),
            (PA_SU_SMALL_PRIM_FILTER_CNTL, 1),
            (VGT_ESGS_RING_ITEMSIZE, 1),
            (PA_SC_BINNER_CNTL_1, 0x03ff_0010),
            (PA_SC_BINNER_CNTL_2, 0),
            (PA_SC_NGG_MODE_CNTL, 0x10),
            (GE_MIN_VTX_INDX, 0),
            (GE_INDX_OFFSET, 0),
            (GE_MULTI_PRIM_IB_RESET_EN, 4),
            (GE_MAX_VTX_INDX, !0),
            (VGT_INSTANCE_BASE_ID, 0),
            (GE_STEREO_CNTL, 0),
            (GE_USER_VGPR_EN, 0),
            (PA_SU_LINE_STIPPLE_VALUE, 0),
            (PA_SC_LINE_STIPPLE_STATE, 0),
            (PA_SU_PRIM_FILTER_CNTL, 0xc000_0000),
            (SPI_SHADER_IDX_FORMAT, 1),
            (PA_CL_VRS_CNTL, 0x201),
            (SPI_BARYC_CNTL, 0),
            (PA_SU_LINE_STIPPLE_SCALE, 0),
            (VGT_DRAW_PAYLOAD_CNTL, 0),
            (VGT_STRMOUT_DRAW_OPAQUE_OFFSET, 0),
            (PA_SC_CONSERVATIVE_RASTERIZATION_CNTL, 0x0010_0000),
            (DB_ALPHA_TO_MASK, 0xaa00),
            (SPI_INTERP_CONTROL_0, 0x486b),
            (PA_CL_NGG_CNTL, 0x78),
            (PA_SC_EDGERULE, 0xaa95_9a6a),
            (GE_NGG_SUBGRP_CNTL, 1),
            (GE_MAX_OUTPUT_PER_SUBGROUP, 0x80),
            (VGT_PRIMITIVEID_EN, 0),
            (VGT_GS_MAX_VERT_OUT, 1),
            (VGT_GS_INSTANCE_CNT, 0),
            (GE_PC_ALLOC, 0x1ff),
            (SPI_SHADER_PGM_RSRC3_GS, 0x003f_fffd),
            (SPI_SHADER_PGM_RSRC4_GS, 0x02bf_0001),
            (SPI_SHADER_PGM_RSRC4_PS, 0x0003_0000),
            (DB_RENDER_CONTROL, 0x0001_0000),
            (DB_COUNT_CONTROL, 4),
            (DB_RENDER_OVERRIDE, 0),
            (DB_RENDER_OVERRIDE2, 0x0800_0000),
            (PA_SC_VRS_OVERRIDE_CNTL, 0),
            (PA_SC_BINNER_CNTL_0, 0x19fc_0130),
            (PA_SC_LINE_CNTL, 0),
            (PA_SC_MODE_CNTL_1, 0x7602_01b5),
            (CB_FDCC_CONTROL, 0),
            (SX_PS_DOWNCONVERT, 0),
            (SX_BLEND_OPT_EPSILON, 0),
            (SX_BLEND_OPT_CONTROL, 0),
            (PA_SU_VTX_CNTL, 0x3d),
            (PA_CL_GB_VERT_CLIP_ADJ, 1f32.to_bits()),
            (PA_CL_GB_VERT_DISC_ADJ, 1f32.to_bits()),
            (PA_CL_GB_HORZ_CLIP_ADJ, 1f32.to_bits()),
            (PA_CL_GB_HORZ_DISC_ADJ, 1f32.to_bits()),
            (PA_SU_HARDWARE_SCREEN_OFFSET, 0),
            (PA_SC_CLIPRECT_RULE, 0xffff),
            (PA_SU_POINT_MINMAX, 0xffff_0000),
            (PA_SC_CENTROID_PRIORITY_0, 0x7654_3210),
            (PA_SC_CENTROID_PRIORITY_1, 0xfedc_ba98),
            (COMPUTE_STATIC_THREAD_MGMT_SE0, !0),
            (COMPUTE_STATIC_THREAD_MGMT_SE1, !0),
            (COMPUTE_DISPATCH_INTERLEAVE, 0x100),
            (COMPUTE_DISPATCH_TUNNEL, 0),
            (COMPUTE_RESOURCE_LIMITS, 0x0100_0000),
        ] {
            self.set(register, &[value]);
        }
        self.set(COMPUTE_START_X, &[0, 0, 0]);
    }

    /// Where the vertex shaders put the values for the pixel shaders: `size` bytes for each of the two halves of the card.
    pub fn values_ring(&mut self, at: u64, size: u32) {
        self.wait();
        self.set(SPI_GS_THROTTLE_CNTL1, &[0x1235_5123, 0x0001_544d]);
        self.set(SPI_ATTRIBUTE_RING_BASE, &[(at >> 16) as u32, 0x0003_0000 | ((size >> 16) - 1)]);
    }

    /// Waits until everything before is done and has reached the memory, so that what comes next finds it.
    pub fn wait(&mut self) {
        self.order(0x46, &[0x407]); // kernels are done
        self.order(0x46, &[0x2e]); // notes about colours and depth
        self.order(0x46, &[0x2c]);
        // when all pixels are done their caches are written out, and the next order waits for that; then everything that
        // reads starts afresh. The words are Mesa's, with the event for colours and depth together (0x14)
        self.order(0x49, &[0x8070_f514, 0, 0, 0, 0, 0, 0]);
        self.order(0x58, &[0x0002_2800, !0, 0x01ff_ffff, 0, 0, 0x8000_0000, 0]);
        self.order(0x58, &[0x8000_0000, !0, 0x00ff_ffff, 0, 0, 10, 0xc3b1]);
    }

    /// Copies bytes, or fills with one word if `from` is none. In pieces that the card can take.
    pub fn copy(&mut self, from: Result<u64, u32>, to: u64, size: u64) {
        const MOST: u64 = 0x3ff_ffe0;
        let mut done = 0;
        while done < size {
            let part = (size - done).min(MOST);
            let (how, a, b) = match from {
                Ok(from) => (0x6030_0000, low(from + done), high(from + done)),
                Err(value) => (0x4030_0000, value, 0),
            };
            self.order(0x50, &[how, a, b, low(to + done), high(to + done), part as u32]);
            done += part;
        }
    }
    /// Waits until the copies before are done.
    pub fn copied(&mut self) {
        self.order(0x50, &[0xe030_0000, 0, 0, 0, 0, 0]);
    }

    pub fn dispatch(&mut self, groups: [u32; 3]) {
        // switched on, 32 threads side by side, from group 0 on
        self.calculate(0x15, &[groups[0], groups[1], groups[2], 0x8005]);
    }
    /// Counted in threads: the last groups can be smaller.
    pub fn dispatch_threads(&mut self, threads: [u32; 3]) {
        self.calculate(0x15, &[threads[0], threads[1], threads[2], 0x8025]);
    }
    /// The same with the number of groups in memory.
    pub fn dispatch_from(&mut self, at: u64) {
        self.calculate(0x11, &[1, low(at), high(at)]);
        self.calculate(0x16, &[0, 0x8005]);
    }
    pub fn draw(&mut self, kind: u32, instances: u32, count: u32) {
        self.set(VGT_PRIMITIVE_TYPE, &[kind]);
        self.order(0x2f, &[instances]);
        self.order(0x2d, &[count, 2]);
    }
    /// `wide`: indices of 32 bits, otherwise 16.
    pub fn draw_indexed(&mut self, kind: u32, instances: u32, count: u32, at: u64, wide: bool) {
        self.set(VGT_PRIMITIVE_TYPE, &[kind]);
        self.order(0x2a, &[wide as u32]);
        self.order(0x2f, &[instances]);
        self.order(0x27, &[count, low(at), high(at), count, 0]);
    }
}
