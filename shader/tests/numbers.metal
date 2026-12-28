#include <metal_stdlib>
using namespace metal;

kernel void k_int(device const int *in [[buffer(0)]], device int *out [[buffer(1)]], uint i [[thread_position_in_grid]]) {
	int a = in[i * 3], b = in[i * 3 + 1], c = in[i * 3 + 2]; uint x = a, y = b, z = c; device int *o = out + i * 64;
	o[0] = mulhi(a, b); o[1] = mulhi(x, y); o[2] = madhi(a, b, c); o[3] = madsat(a, b, c); o[4] = madsat(x, y, z); o[5] = addsat(a, b); o[6] = addsat(x, y); o[7] = subsat(a, b); o[8] = subsat(x, y);
	o[9] = hadd(a, b); o[10] = hadd(x, y); o[11] = rhadd(a, b); o[12] = rhadd(x, y); o[13] = absdiff(a, b); o[14] = absdiff(x, y); o[15] = clz(x); o[16] = ctz(x); o[17] = popcount(x); o[18] = reverse_bits(x);
	o[19] = rotate(x, y & 31); o[20] = extract_bits(a, 3, 9); o[21] = extract_bits(x, 5, 11); o[22] = insert_bits(x, y, 4, 13); o[23] = min(a, b); o[24] = min(x, y); o[25] = max(a, b); o[26] = max(x, y); o[27] = clamp(a, min(b, c), max(b, c));
	o[28] = clamp(x, min(y, z), max(y, z)); o[29] = abs(a); o[30] = mul24(a >> 8, b >> 8); o[31] = mad24(x & 0xffffff, y & 0xffffff, z); o[32] = median3(a, b, c); o[33] = a / (b | 1); o[34] = a % (b | 1); o[35] = x / (y | 1); o[36] = x % (y | 1);
	o[37] = a >> (b & 31); o[38] = x >> (b & 31); o[39] = a << (b & 31); long l = (long)a * b; o[40] = l >> 32; o[41] = (l * c) >> 20; ulong u = (ulong)x * y; o[42] = u >> (c & 63); o[43] = u > (ulong)z << 9;
	short s = a, t = b; ushort p = a, q = b; o[44] = s * t; o[45] = addsat(s, t); o[46] = subsat(p, q); o[47] = mulhi(s, t); o[48] = clz(p); o[49] = popcount(p); o[50] = reverse_bits(p); o[51] = ushort(rotate(p, ushort(q & 15)));
	char d = a, e = b; uchar f = a, g = b; o[52] = addsat(d, e); o[53] = subsat(f, g); o[54] = max(d, e); o[55] = min(f, g); o[56] = clz(f); o[57] = abs(d); o[58] = max(s, t); o[59] = min(p, q); o[60] = hadd(s, t); o[61] = mad24(a >> 8, b >> 8, c); o[62] = l / ((long)c * 3 + 1); o[63] = as_type<int>(as_type<float>(a) ); }
kernel void k_convert(device const float *in [[buffer(0)]], device int *out [[buffer(1)]], device float *fl [[buffer(2)]], uint i [[thread_position_in_grid]]) {
	float a = in[i * 3], b = in[i * 3 + 1] * 1e7f; int n = as_type<int>(b); device int *o = out + i * 16; device float *f = fl + i * 16;
	o[0] = int(a); o[1] = uint(a); o[2] = int(b); o[3] = uint(b); o[4] = short(a); o[5] = ushort(a); o[6] = char(a); o[7] = uchar(a); o[8] = short4(float4(a, b, -b, 0)).y; o[9] = as_type<ushort>(half(a)); o[10] = as_type<ushort>(half(b)); o[11] = bool(a); o[12] = int(half(a)); o[13] = uint(half(-a)); o[14] = long(b) >> 3; o[15] = ulong(b * 1e6f) >> 30;
	f[0] = n; f[1] = uint(n); f[2] = short(n); f[3] = ushort(n); f[4] = char(n); f[5] = uchar(n); f[6] = half(short(n)); f[7] = half(uchar(n)); f[8] = as_type<half2>(n).x; f[9] = half(a); f[10] = (long)n * 77777; f[11] = (ulong)n * 3; f[12] = bool(n & 1); f[13] = half(ushort(n)); f[14] = float2(as_type<short2>(n)).y; f[15] = half(n); }
kernel void k_pack(device const float *in [[buffer(0)]], device uint *out [[buffer(1)]], device float4 *fl [[buffer(2)]], uint i [[thread_position_in_grid]]) {
	float4 a = float4(in[i * 3], in[i * 3 + 1], in[i * 3 + 2], 0.5f) / 4; uint n = as_type<uint>(a.x) * 2654435761u; device uint *o = out + i * 12; device float4 *f = fl + i * 12;
	o[0] = pack_float_to_unorm4x8(a); o[1] = pack_float_to_snorm4x8(a); o[2] = pack_float_to_srgb_unorm4x8(a); o[3] = pack_float_to_unorm2x16(a.xy); o[4] = pack_float_to_snorm2x16(a.xy); o[5] = pack_float_to_unorm10a2(a); o[6] = pack_float_to_unorm565(a.xyz);
	o[7] = pack_half_to_unorm4x8(half4(a)); o[8] = pack_half_to_snorm4x8(half4(a)); o[9] = pack_half_to_srgb_unorm4x8(half4(a)); o[10] = pack_half_to_unorm2x16(half2(a.xy)); o[11] = pack_half_to_unorm10a2(half4(a));
	f[0] = unpack_unorm4x8_to_float(n); f[1] = unpack_snorm4x8_to_float(n); f[2] = unpack_unorm4x8_srgb_to_float(n); f[3].xy = unpack_unorm2x16_to_float(n); f[3].zw = unpack_snorm2x16_to_float(n); f[4] = unpack_unorm10a2_to_float(n); f[5] = float4(unpack_unorm565_to_float(ushort(n)), 1);
	f[6] = float4(unpack_unorm4x8_to_half(n)); f[7] = float4(unpack_snorm4x8_to_half(n)); f[8] = float4(unpack_unorm4x8_srgb_to_half(n)); f[9].xy = float2(unpack_unorm2x16_to_half(n)); f[9].zw = float2(unpack_snorm2x16_to_half(n)); f[10] = float4(unpack_unorm10a2_to_half(n)); f[11] = 1; }
