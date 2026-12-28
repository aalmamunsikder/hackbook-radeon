#include <metal_stdlib>
using namespace metal;

constant int table[7] = {3, 1, 4, 1, 5, 9, 26};
kernel void k_flow(device const int *in [[buffer(0)]], device int *out [[buffer(1)]], constant int &many [[buffer(2)]], uint i [[thread_position_in_grid]]) {
	int stack[16], n = 0, sum = 0; uint x = in[i];
	for (int k = 0; k < many; k++) { if (x & 1) { if (n < 16) stack[n++] = x ^ k; } else if (n) sum += stack[--n]; x = x >> 1 | x << 31; if (sum > 1000000) break; if ((x & 7) == 5) continue; sum += table[x % 7]; }
	switch (x & 3) { case 0: sum ^= 77; break; case 1: sum *= 3; case 2: sum -= 9; break; default: sum = ~sum; }
	while (n) sum = sum * 31 + stack[--n]; out[i] = sum; }
kernel void k_mandel(device int *out [[buffer(0)]], uint2 p [[thread_position_in_grid]], uint2 size [[threads_per_grid]]) {
	float2 c = (float2(p) / float2(size)) * float2(3, 2) - float2(2.2, 1), z = 0; int n = 0; while (n < 200 && dot(z, z) < 4) { z = float2(z.x * z.x - z.y * z.y, 2 * z.x * z.y) + c; n++; } out[p.y * size.x + p.x] = n; }
kernel void k_group(device const uint *in [[buffer(0)]], device uint *out [[buffer(1)]], threadgroup uint *box [[threadgroup(0)]], uint l [[thread_index_in_threadgroup]], uint3 lp [[thread_position_in_threadgroup]], uint3 g [[threadgroup_position_in_grid]], uint3 size [[threads_per_threadgroup]], uint3 groups [[threadgroups_per_grid]], uint3 p [[thread_position_in_grid]]) {
	uint all = size.x * size.y * size.z, first = (g.z * groups.y + g.y) * groups.x + g.x; box[l] = in[first * all + l]; threadgroup_barrier(mem_flags::mem_threadgroup);
	for (uint s = 1; s < all; s *= 2) { uint v = box[l] + box[l ^ s]; threadgroup_barrier(mem_flags::mem_threadgroup); box[l] = v; threadgroup_barrier(mem_flags::mem_threadgroup); }
	device uint *o = out + (first * all + l) * 4; o[0] = box[l]; o[1] = lp.x | lp.y << 8 | lp.z << 16; o[2] = p.x | p.y << 8 | p.z << 16; o[3] = groups.x | groups.y << 8 | groups.z << 16; }
kernel void k_atomic(device const int *in [[buffer(0)]], device atomic_int *a [[buffer(1)]], device atomic_uint *b [[buffer(2)]], device int *out [[buffer(3)]], threadgroup atomic_uint &t [[threadgroup(0)]], uint i [[thread_position_in_grid]], uint l [[thread_index_in_threadgroup]]) {
	if (l == 0) atomic_store_explicit(&t, 0, memory_order_relaxed); threadgroup_barrier(mem_flags::mem_threadgroup); int v = in[i]; constexpr auto r = memory_order_relaxed;
	atomic_fetch_add_explicit(a, v, r); atomic_fetch_sub_explicit(a + 1, v, r); atomic_fetch_min_explicit(a + 2, v, r); atomic_fetch_max_explicit(a + 3, v, r); atomic_fetch_and_explicit(b, uint(v), r); atomic_fetch_or_explicit(b + 1, uint(v), r); atomic_fetch_xor_explicit(b + 2, uint(v), r); atomic_fetch_min_explicit(b + 3, uint(v), r); atomic_fetch_max_explicit(b + 4, uint(v), r);
	uint old = atomic_load_explicit(b + 5, r); while (!atomic_compare_exchange_weak_explicit(b + 5, &old, old * 3 + 1, r, r)); atomic_exchange_explicit(a + 4 + i, v, r);
	atomic_fetch_add_explicit(&t, uint(v) & 255, r); threadgroup_barrier(mem_flags::mem_threadgroup); out[i] = atomic_load_explicit(&t, r); }
struct Mixed { packed_float3 a; char b; half c; float4x3 m; short2 d; bool e; };
kernel void k_layout(device const Mixed *in [[buffer(0)]], device Mixed *out [[buffer(1)]], constant Mixed &one [[buffer(2)]], uint i [[thread_position_in_grid]]) {
	Mixed x = in[i]; x.a = x.a * 2 + one.a; x.b += one.b; x.c *= one.c; x.m = x.m + one.m; x.d = x.d.yx; x.e = !x.e; out[i] = x; }
