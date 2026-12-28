//! Shaders of our own, written the way Apple's compiler hands them over: for clearing, for joining samples, for making pictures smaller.
use std::fmt::Write;

const FOUR: &str = "<4 x float>";

/// What a colour's numbers are: with a point, whole without a sign, whole with one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Number {
    Float,
    Uint,
    Int,
}
impl Number {
    pub fn of(format: u32) -> Number {
        match crate::pictures::pixel(format).map(|pixel| pixel.draw.1) {
            Some(4) => Number::Uint,
            Some(5) => Number::Int,
            _ => Number::Float,
        }
    }
    fn types(self) -> (&'static str, &'static str) {
        match self {
            Number::Float => (FOUR, "float4"),
            Number::Uint => ("<4 x i32>", "uint4"),
            Number::Int => ("<4 x i32>", "int4"),
        }
    }
}

const CORNERS: &str = "  %x.bit = and i32 %id, 1
  %y.bit = lshr i32 %id, 1
  %x.far = shl i32 %x.bit, 2
  %y.far = shl i32 %y.bit, 2
  %x.whole = add i32 %x.far, -1
  %y.whole = add i32 %y.far, -1
  %x = sitofp i32 %x.whole to float
  %y = sitofp i32 %y.whole to float
";

/// One triangle over everything, once for each layer. Buffer 0: the depth.
pub fn everything() -> String {
    format!("define <{{ {FOUR}, i32 }}> @everything(i32 %id, i32 %instance, ptr addrspace(2) %depth) #0 {{
{CORNERS}  %z = load float, ptr addrspace(2) %depth, align 4
  %a = insertelement {FOUR} <float 0.0, float 0.0, float 0.0, float 1.0>, float %x, i64 0
  %b = insertelement {FOUR} %a, float %y, i64 1
  %c = insertelement {FOUR} %b, float %z, i64 2
  %d = insertvalue <{{ {FOUR}, i32 }}> undef, {FOUR} %c, 0
  %e = insertvalue <{{ {FOUR}, i32 }}> %d, i32 %instance, 1
  ret <{{ {FOUR}, i32 }}> %e
}}
attributes #0 = {{ nounwind }}
!air.vertex = !{{!0}}
!0 = !{{ptr @everything, !1, !2}}
!1 = !{{!3, !4}}
!2 = !{{!5, !6, !7}}
!3 = !{{!\"air.position\", !\"air.arg_type_name\", !\"float4\"}}
!4 = !{{!\"air.render_target_array_index\", !\"air.arg_type_name\", !\"uint\"}}
!5 = !{{i32 0, !\"air.vertex_id\", !\"air.arg_type_name\", !\"uint\"}}
!6 = !{{i32 1, !\"air.instance_id\", !\"air.arg_type_name\", !\"uint\"}}
!7 = !{{i32 2, !\"air.buffer\", !\"air.location_index\", i32 0, i32 1, !\"air.read\", !\"air.address_space\", i32 2, !\"air.arg_type_size\", i32 4, !\"air.arg_type_name\", !\"float\"}}
")
}

/// Gives all pixels the colours that stand in buffer 0, 16 bytes for each of the eight pictures.
pub fn colours(kinds: &[(usize, Number)]) -> String {
    let result = format!("<{{ {} }}>", kinds.iter().map(|(_, kind)| kind.types().0).collect::<Vec<_>>().join(", "));
    let mut text = format!("define {result} @colours(ptr addrspace(2) %all) #0 {{\n");
    let mut last = "undef".to_string();
    for (i, (slot, kind)) in kinds.iter().enumerate() {
        let ty = kind.types().0;
        let _ = write!(text, "  %p.{i} = getelementptr i8, ptr addrspace(2) %all, i64 {}\n  %c.{i} = load {ty}, ptr addrspace(2) %p.{i}, align 16\n  %r.{i} = insertvalue {result} {last}, {ty} %c.{i}, {i}\n", slot * 16);
        last = format!("%r.{i}");
    }
    let _ = write!(text, "  ret {result} {last}\n}}\nattributes #0 = {{ nounwind }}\n!air.fragment = !{{!0}}\n!0 = !{{ptr @colours, !1, !2}}\n");
    let _ = writeln!(text, "!1 = !{{{}}}", (0..kinds.len()).map(|i| format!("!{}", i + 4)).collect::<Vec<_>>().join(", "));
    text += "!2 = !{!3}\n!3 = !{i32 0, !\"air.buffer\", !\"air.location_index\", i32 0, i32 1, !\"air.read\", !\"air.address_space\", i32 2, !\"air.arg_type_size\", i32 128, !\"air.arg_type_name\", !\"float4\"}\n";
    for (i, (slot, kind)) in kinds.iter().enumerate() {
        let _ = writeln!(text, "!{} = !{{!\"air.render_target\", i32 {slot}, i32 0, !\"air.arg_type_name\", !\"{}\"}}", i + 4, kind.types().1);
    }
    text
}

/// A triangle with a colour at each corner, to see whether drawing works at all.
pub fn triangle() -> (String, String) {
    let vertex = format!("define <{{ {FOUR}, {FOUR}, {FOUR} }}> @corners(i32 %id, ptr addrspace(2) %all) #0 {{
  %far = zext i32 %id to i64
  %p = getelementptr [2 x {FOUR}], ptr addrspace(2) %all, i64 %far, i64 0
  %q = getelementptr [2 x {FOUR}], ptr addrspace(2) %all, i64 %far, i64 1
  %a = load {FOUR}, ptr addrspace(2) %p, align 16
  %b = load {FOUR}, ptr addrspace(2) %q, align 16
  %c = insertvalue <{{ {FOUR}, {FOUR}, {FOUR} }}> undef, {FOUR} %a, 0
  %d = insertvalue <{{ {FOUR}, {FOUR}, {FOUR} }}> %c, {FOUR} %b, 1
  %e = insertvalue <{{ {FOUR}, {FOUR}, {FOUR} }}> %d, {FOUR} %b, 2
  ret <{{ {FOUR}, {FOUR}, {FOUR} }}> %e
}}
attributes #0 = {{ nounwind }}
!air.vertex = !{{!0}}
!0 = !{{ptr @corners, !1, !2}}
!1 = !{{!3, !4, !7}}
!2 = !{{!5, !6}}
!3 = !{{!\"air.position\", !\"air.arg_type_name\", !\"float4\"}}
!4 = !{{!\"air.vertex_output\", !\"colour\", !\"air.arg_type_name\", !\"float4\"}}
!5 = !{{i32 0, !\"air.vertex_id\", !\"air.arg_type_name\", !\"uint\"}}
!6 = !{{i32 1, !\"air.buffer\", !\"air.location_index\", i32 0, i32 1, !\"air.read\", !\"air.address_space\", i32 2, !\"air.arg_type_size\", i32 32, !\"air.arg_type_name\", !\"float4\"}}
!7 = !{{!\"air.vertex_output\", !\"again\", !\"air.arg_type_name\", !\"float4\"}}
");
    let fragment = format!("define <{{ {FOUR} }}> @paint({FOUR} %colour, {FOUR} %again) #0 {{
  %sum = fadd {FOUR} %colour, %again
  %half = fmul {FOUR} %sum, splat (float 5.000000e-01)
  %a = insertvalue <{{ {FOUR} }}> undef, {FOUR} %half, 0
  ret <{{ {FOUR} }}> %a
}}
attributes #0 = {{ nounwind }}
!air.fragment = !{{!0}}
!0 = !{{ptr @paint, !1, !2}}
!1 = !{{!3}}
!2 = !{{!4, !5}}
!3 = !{{!\"air.render_target\", i32 0, i32 0, !\"air.arg_type_name\", !\"float4\"}}
!4 = !{{i32 0, !\"air.fragment_input\", !\"colour\", !\"air.center\", !\"air.perspective\", !\"air.arg_type_name\", !\"float4\"}}
!5 = !{{i32 1, !\"air.fragment_input\", !\"again\", !\"air.center\", !\"air.perspective\", !\"air.arg_type_name\", !\"float4\"}}
");
    (vertex, fragment)
}

/// The middle of all samples of a pixel.
pub fn join(samples: u32) -> String {
    let mut text = format!("define <{{ {FOUR} }}> @join({FOUR} %place, ptr addrspace(1) %picture) #0 {{
  %two = shufflevector {FOUR} %place, {FOUR} poison, <2 x i32> <i32 0, i32 1>
  %at = fptoui <2 x float> %two to <2 x i32>
  %sum.0 = fadd {FOUR} zeroinitializer, zeroinitializer
");
    for i in 0..samples {
        let _ = write!(text, "  %one.{i} = call {{ {FOUR}, i8 }} @air.read_texture_2d_ms.v4f32(ptr addrspace(1) %picture, <2 x i32> %at, i32 {i}, i32 0)
  %value.{i} = extractvalue {{ {FOUR}, i8 }} %one.{i}, 0
  %sum.{} = fadd {FOUR} %sum.{i}, %value.{i}
", i + 1);
    }
    let part = 1.0 / samples as f64;
    let _ = write!(text, "  %all = fmul {FOUR} %sum.{samples}, <float {part:?}, float {part:?}, float {part:?}, float {part:?}>
  %end = insertvalue <{{ {FOUR} }}> undef, {FOUR} %all, 0
  ret <{{ {FOUR} }}> %end
}}
declare {{ {FOUR}, i8 }} @air.read_texture_2d_ms.v4f32(ptr addrspace(1), <2 x i32>, i32, i32)
attributes #0 = {{ nounwind }}
!air.fragment = !{{!0}}
!0 = !{{ptr @join, !1, !2}}
!1 = !{{!3}}
!2 = !{{!4, !5}}
!3 = !{{!\"air.render_target\", i32 0, i32 0, !\"air.arg_type_name\", !\"float4\"}}
!4 = !{{i32 0, !\"air.position\", !\"air.center\", !\"air.no_perspective\", !\"air.arg_type_name\", !\"float4\"}}
!5 = !{{i32 1, !\"air.texture\", !\"air.location_index\", i32 0, i32 1, !\"air.read\", !\"air.arg_type_name\", !\"texture2d_ms<float, read>\"}}
");
    text
}

/// Half the size: each pixel is the middle of those under it. Buffer 0: how wide and high a pixel is.
pub fn smaller() -> String {
    format!("define <{{ {FOUR} }}> @smaller({FOUR} %place, ptr addrspace(2) %step, ptr addrspace(1) %picture, ptr addrspace(2) %sampler) #0 {{
  %two = shufflevector {FOUR} %place, {FOUR} poison, <2 x i32> <i32 0, i32 1>
  %one = load <2 x float>, ptr addrspace(2) %step, align 8
  %at = fmul <2 x float> %two, %one
  %seen = call {{ {FOUR}, i8 }} @air.sample_texture_2d.v4f32(ptr addrspace(1) %picture, ptr addrspace(2) %sampler, <2 x float> %at, i1 true, <2 x i32> zeroinitializer, i1 true, float 0.0, float 0.0, i32 0)
  %all = extractvalue {{ {FOUR}, i8 }} %seen, 0
  %end = insertvalue <{{ {FOUR} }}> undef, {FOUR} %all, 0
  ret <{{ {FOUR} }}> %end
}}
declare {{ {FOUR}, i8 }} @air.sample_texture_2d.v4f32(ptr addrspace(1), ptr addrspace(2), <2 x float>, i1, <2 x i32>, i1, float, float, i32)
attributes #0 = {{ nounwind }}
!air.fragment = !{{!0}}
!0 = !{{ptr @smaller, !1, !2}}
!1 = !{{!3}}
!2 = !{{!4, !5, !6, !7}}
!3 = !{{!\"air.render_target\", i32 0, i32 0, !\"air.arg_type_name\", !\"float4\"}}
!4 = !{{i32 0, !\"air.position\", !\"air.center\", !\"air.no_perspective\", !\"air.arg_type_name\", !\"float4\"}}
!5 = !{{i32 1, !\"air.buffer\", !\"air.location_index\", i32 0, i32 1, !\"air.read\", !\"air.address_space\", i32 2, !\"air.arg_type_size\", i32 16, !\"air.arg_type_name\", !\"float2\"}}
!6 = !{{i32 2, !\"air.texture\", !\"air.location_index\", i32 0, i32 1, !\"air.sample\", !\"air.arg_type_name\", !\"texture2d<float, sample>\"}}
!7 = !{{i32 3, !\"air.sampler\", !\"air.location_index\", i32 0, i32 1, !\"air.arg_type_name\", !\"sampler\"}}
")
}
