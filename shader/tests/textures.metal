#include <metal_stdlib>
using namespace metal;

constexpr sampler near(coord::normalized, address::repeat, filter::nearest), lin(coord::normalized, address::clamp_to_edge, filter::linear), px(coord::pixel, address::clamp_to_zero, filter::linear), mir(coord::normalized, address::mirrored_repeat, filter::linear, mip_filter::linear), cmp(coord::normalized, filter::nearest, compare_func::less);
kernel void k_sample(texture2d<float> t [[texture(0)]], texture2d<half> h [[texture(1)]], sampler s [[sampler(0)]], device float4 *out [[buffer(0)]], uint i [[thread_position_in_grid]]) {
	float2 p = float2(i % 8, i / 8) / 5.0f - 0.31f; device float4 *o = out + i * 12;
	o[0] = t.sample(near, p); o[1] = t.sample(lin, p); o[2] = t.sample(px, p * 9); o[3] = t.sample(s, p); o[4] = t.sample(lin, p, int2(1, -2)); o[5] = t.sample(mir, p, level(1.25f)); o[6] = t.sample(mir, p, gradient2d(float2(0.3f, 0), float2(0, 0.2f)));
	o[7] = float4(h.sample(lin, p)); o[8] = t.read(uint2(i % 8, i / 8)); o[9] = t.read(uint2(i % 4, i / 16), 1); o[10] = t.gather(lin, p); o[11] = float4(t.get_width(), t.get_height(1), t.get_num_mip_levels(), 0) + t.gather(near, p, int2(0), component::y); }
kernel void k_kinds(texture1d<float> a [[texture(0)]], texture2d_array<float> b [[texture(1)]], texture3d<float> c [[texture(2)]], texturecube<float> d [[texture(3)]], texture2d<uint> e [[texture(4)]], texture2d<int> f [[texture(5)]], depth2d<float> g [[texture(6)]], texture_buffer<float> h [[texture(7)]], device float4 *out [[buffer(0)]], uint i [[thread_position_in_grid]]) {
	float2 p = float2(i % 8, i / 8) / 8.0f + 0.03f; device float4 *o = out + i * 12;
	o[0] = a.sample(lin, p.x); o[1] = b.sample(lin, p, i % 3); o[2] = c.sample(lin, float3(p, p.x * p.y)); o[3] = d.sample(lin, float3(p * 2 - 1, i & 1 ? 0.8f : -0.6f)); o[4] = float4(e.read(uint2(i % 8, i / 8))); o[5] = float4(f.read(uint2(i % 8, i / 8)));
	o[6] = g.sample(lin, p); o[7] = g.sample_compare(cmp, p, 0.5f); o[8] = b.read(uint2(i % 4, i / 16), 2); o[9] = c.read(uint3(i % 4, i / 16, 1)); o[10] = h.read(i); o[11] = float4(b.get_array_size(), c.get_depth(), h.get_width(), d.get_width()); }
kernel void k_write(texture2d<float, access::write> a [[texture(0)]], texture2d<uint, access::write> b [[texture(1)]], texture2d<half, access::write> c [[texture(2)]], texture2d_array<float, access::write> d [[texture(3)]], uint2 p [[thread_position_in_grid]]) {
	a.write(float4(p.x / 7.0f, p.y / 9.0f, 0.5f, 1.5f), p); b.write(uint4(p, p.x * p.y, 300), p); c.write(half4(half2(p), -1, 0.25h), p); d.write(float4(p.x, p.y, 1, 2), p, 1); }
struct Bag { texture2d<float> t [[id(0)]]; device float4 *b [[id(1)]]; sampler s [[id(2)]]; constant float4 *c [[id(3)]]; float k [[id(4)]]; };
kernel void k_bag(constant Bag &g [[buffer(0)]], uint i [[thread_position_in_grid]]) { g.b[i] = g.t.sample(g.s, float2(i % 8, i / 8) / 8.0f) * g.k + g.c[i & 3]; }
