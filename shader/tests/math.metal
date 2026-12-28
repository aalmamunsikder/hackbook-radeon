#include <metal_stdlib>
using namespace metal;

// one group per thread: a, b, c -> out[i * 48 ...]
#define EACH(ns, T, name) kernel void name(device const T *in [[buffer(0)]], device T *out [[buffer(1)]], uint i [[thread_position_in_grid]]) { \
	T a = in[i * 3], b = in[i * 3 + 1], c = in[i * 3 + 2]; device T *o = out + i * 48; \
	o[0] = ns::sin(a); o[1] = ns::cos(a); o[2] = ns::tan(a); o[3] = ns::asin(a / 16); o[4] = ns::acos(a / 16); o[5] = ns::atan(a); \
	o[6] = ns::sinh(a); o[7] = ns::cosh(a); o[8] = ns::tanh(a); o[9] = ns::exp(a); o[10] = ns::exp2(a); o[11] = ns::exp10(a / 4); \
	o[12] = ns::log(b); o[13] = ns::log2(b); o[14] = ns::log10(b); o[15] = ns::sqrt(b); o[16] = ns::rsqrt(b); o[17] = ns::floor(a); \
	o[18] = ns::ceil(a); o[19] = ns::round(a); o[20] = ns::rint(a); o[21] = ns::trunc(a); o[22] = ns::fract(a); o[23] = ns::sinpi(a); \
	o[24] = ns::cospi(a); o[25] = ns::pow(b, c); o[26] = ns::powr(b, a / 4); o[27] = ns::fmod(a, b); o[28] = ns::atan2(a, c); o[29] = ns::fmin(a, c); \
	o[30] = ns::fmax(a, c); o[31] = metal::copysign(a, c); o[32] = metal::mix(a, b, c / 16); o[33] = ns::clamp(a, T(-1), b); o[34] = metal::smoothstep(T(-4), b, a); o[35] = metal::step(a, c); \
	o[36] = metal::fma(a, b, c); o[37] = ns::median3(a, b, c); o[38] = ns::min3(a, b, c); o[39] = ns::max3(a, b, c); o[40] = ns::fdim(a, c); o[41] = metal::sign(a); \
	o[42] = ns::abs(a); o[43] = ns::saturate(a); T w; o[44] = ns::modf(a, w); o[45] = w; o[46] = ns::asinh(a); o[47] = ns::atanh(a / 16); }
EACH(fast, float, k_math_fast)
EACH(precise, float, k_math_precise)
EACH(metal, half, k_math_half)
kernel void k_math_more(device const float *in [[buffer(0)]], device float4 *out [[buffer(1)]], uint i [[thread_position_in_grid]]) {
	float a = in[i * 3], b = in[i * 3 + 1], c = in[i * 3 + 2]; device float4 *o = out + i * 8; int e; float co;
	o[0].x = frexp(a, e); o[0].y = e; o[0].z = ldexp(a, 3); o[0].w = sincos(a, co); o[1] = float4(co, isnan(a) ? 1 : 0, isinf(b / 0.0f) ? 1 : 0, acosh(b + 1));
	float4 v(a, b, c, a * b), w(c, a, b, 1); o[2] = normalize(v); o[3] = float4(length(v), distance(v, w), dot(v, w), length_squared(v.xyz));
	o[4] = float4(cross(v.xyz, w.xyz), dot(v.xy, w.xy)); o[5] = float4(reflect(v.xyz, normalize(w.xyz)), 0); o[6] = float4(refract(normalize(v.xyz), normalize(w.xyz), 0.7f), 1);
	float3x3 m(v.xyz, w.xyz, float3(1, 2, 3)); o[7] = float4(transpose(m) * v.xyz, determinant(m)); }
