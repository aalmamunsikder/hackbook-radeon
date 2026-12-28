#include <metal_stdlib>
using namespace metal;

struct In { float3 p [[attribute(0)]]; float4 c [[attribute(1)]]; float2 t [[attribute(2)]]; int2 n [[attribute(3)]]; uint4 u [[attribute(4)]]; };
struct Out { float4 p [[position]]; float4 c; float2 t [[center_no_perspective]]; int k [[flat]]; float e [[centroid_perspective]]; half2 h; float s [[point_size]]; };
vertex Out v_main(In i [[stage_in]], constant float4x4 &m [[buffer(0)]], uint id [[vertex_id]], uint n [[instance_id]]) {
	Out o; o.p = m * float4(i.p, 1); o.c = i.c * (id + 1); o.t = i.t + n; o.k = i.n.x * 3 + i.n.y + i.u.w; o.e = i.p.x * i.p.y; o.h = half2(i.t) * 2; o.s = 1; return o; }
struct Two { float4 a [[color(0)]]; uint4 b [[color(1)]]; half4 c [[color(2)]]; float d [[depth(any)]]; };
fragment Two f_main(Out i [[stage_in]], bool front [[front_facing]], constant float &cut [[buffer(0)]], texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]]) {
	if (i.c.x < cut) discard_fragment(); Two o; o.a = i.c + float4(i.t, i.e, front); o.b = uint4(i.k, uint2(i.p.xy), 7); o.c = half4(i.h, half2(i.p.zw)); o.d = i.p.z * 0.5f; o.a += t.sample(s, i.t); return o; }
fragment float4 f_slope(Out i [[stage_in]]) { return float4(dfdx(i.c.x), dfdy(i.c.x), fwidth(i.t.x), dfdx(i.t.y * i.t.x)); }
