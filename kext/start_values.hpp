// What AMD's open driver writes into a chip before its first work: `golden_settings_gc_10_3_…` in gfx_v10_0.c.
// Copyright Advanced Micro Devices, Inc., MIT licence, see LICENSE-AMD.txt.
#pragma once
#include <stdint.h>
struct StartValue { uint32_t place, segment, mask, value; };
namespace navi22 {
static const StartValue startValues[] {   // 10.3.2
	{0x507c, 1, 0xff7f0fff, 0x78000100},   // CGTT_SPI_CS_CLK_CTRL
	{0x507d, 1, 0xff7f0fff, 0x78000100},   // CGTT_SPI_PS_CLK_CTRL
	{0x507a, 1, 0xff7f0fff, 0x30000100},   // CGTT_SPI_RA0_CLK_CTRL
	{0x507b, 1, 0xff7f0fff, 0x7e000100},   // CGTT_SPI_RA1_CLK_CTRL
	{0x1f53, 0, 0x0007ffff, 0x0000c000},   // CPF_GCR_CNTL
	{0x13ae, 0, 0xffffffff, 0x00000280},   // DB_DEBUG3
	{0x13af, 0, 0xffffffff, 0x00800000},   // DB_DEBUG4
	{0x13bf, 0, 0x7fff0f1f, 0x00b80000},   // DB_EXCEPTION_CONTROL
	{0x1580, 0, 0x1ff1ffff, 0x00000500},   // GCR_GENERAL_CNTL_Sienna_Cichlid
	{0x16f3, 0, 0xffffffff, 0xff008080},   // GCUTCL2_CGTT_CLK_CTRL_Sienna_Cichlid
	{0x15db, 0, 0xffff8fff, 0xff008080},   // GCVM_L2_CGTT_CLK_CTRL_Sienna_Cichlid
	{0x0fe5, 0, 0x003fffff, 0x00280400},   // GE_PC_CNTL
	{0x2e21, 1, 0xffffffff, 0xffffffcf},   // GL2A_ADDR_MATCH_MASK
	{0x2e03, 1, 0xffffffff, 0xffffffcf},   // GL2C_ADDR_MATCH_MASK
	{0x2e08, 1, 0xff8fff0f, 0x580f1008},   // GL2C_CM_CTRL1
	{0x2e0c, 1, 0xf7ffffff, 0x00f80988},   // GL2C_CTRL3
	{0x1025, 0, 0xf17fffff, 0x01200007},   // PA_CL_ENHANCE
	{0x1070, 0, 0xffffffff, 0x00000800},   // PA_SC_BINNER_TIMEOUT_COUNTER
	{0x107c, 0, 0xffffffbf, 0x00000820},   // PA_SC_ENHANCE_2
	{0x11ef, 0, 0xffffffff, 0x00070104},   // SPI_CONFIG_CNTL_1
	{0x11db, 0, 0x000000ff, 0x00000004},   // SPI_START_PHASE
	{0x10a0, 0, 0xe07df47f, 0x00180070},   // SQ_CONFIG
	{0x39c0, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER0_SELECT
	{0x39c1, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER1_SELECT
	{0x39ca, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER10_SELECT
	{0x39cb, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER11_SELECT
	{0x39cc, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER12_SELECT
	{0x39cd, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER13_SELECT
	{0x39ce, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER14_SELECT
	{0x39cf, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER15_SELECT
	{0x39c2, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER2_SELECT
	{0x39c3, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER3_SELECT
	{0x39c4, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER4_SELECT
	{0x39c5, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER5_SELECT
	{0x39c6, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER6_SELECT
	{0x39c7, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER7_SELECT
	{0x39c8, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER8_SELECT
	{0x39c9, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER9_SELECT
	{0x12e2, 0, 0xfff7ffff, 0x01030000},   // TA_CNTL_AUX
	{0x1588, 0, 0xffbfffff, 0x00a00000},   // UTCL1_CTRL
	{0x1009, 0, 0x00000fff, 0x000003ff},   // VGT_GS_MAX_WAVE_ID
	{0x10a2, 0, 0x00000020, 0x00000020},   // LDS_CONFIG
	{0xffffffff, 0xffffffff, 0xffffffff, 0xffffffff},   // the end
};
}
namespace navi24 {
static const StartValue startValues[] {   // 10.3.5
	{0x507c, 1, 0x78000000, 0x78000100},   // CGTT_SPI_CS_CLK_CTRL
	{0x507a, 1, 0xb0000ff0, 0x30000100},   // CGTT_SPI_RA0_CLK_CTRL
	{0x507b, 1, 0xff000000, 0x7e000100},   // CGTT_SPI_RA1_CLK_CTRL
	{0x1f53, 0, 0x0007ffff, 0x0000c000},   // CPF_GCR_CNTL
	{0x13ae, 0, 0xffffffff, 0x00000280},   // DB_DEBUG3
	{0x13af, 0, 0xffffffff, 0x00800000},   // DB_DEBUG4
	{0x1580, 0, 0x1ff1ffff, 0x00000500},   // GCR_GENERAL_CNTL_Sienna_Cichlid
	{0x2e21, 1, 0xffffffff, 0xffffffcf},   // GL2A_ADDR_MATCH_MASK
	{0x2e03, 1, 0xffffffff, 0xffffffcf},   // GL2C_ADDR_MATCH_MASK
	{0x2e08, 1, 0xff8fff0f, 0x580f1008},   // GL2C_CM_CTRL1
	{0x2e0c, 1, 0xf7ffffff, 0x00f80988},   // GL2C_CTRL3
	{0x10a2, 0, 0x000001ff, 0x00000020},   // LDS_CONFIG
	{0x1025, 0, 0xf17fffff, 0x01200007},   // PA_CL_ENHANCE
	{0x10a0, 0, 0xe07df47f, 0x00180070},   // SQ_CONFIG
	{0x39c0, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER0_SELECT
	{0x39c1, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER1_SELECT
	{0x39ca, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER10_SELECT
	{0x39cb, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER11_SELECT
	{0x39cc, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER12_SELECT
	{0x39cd, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER13_SELECT
	{0x39ce, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER14_SELECT
	{0x39cf, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER15_SELECT
	{0x39c2, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER2_SELECT
	{0x39c3, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER3_SELECT
	{0x39c4, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER4_SELECT
	{0x39c5, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER5_SELECT
	{0x39c6, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER6_SELECT
	{0x39c7, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER7_SELECT
	{0x39c8, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER8_SELECT
	{0x39c9, 1, 0xf0f001ff, 0x00000000},   // SQ_PERFCOUNTER9_SELECT
	{0x12e2, 0, 0xfff7ffff, 0x01030000},   // TA_CNTL_AUX
	{0x1588, 0, 0xffbfffff, 0x00a00000},   // UTCL1_CTRL
	{0xffffffff, 0xffffffff, 0xffffffff, 0xffffffff},   // the end
};
}
