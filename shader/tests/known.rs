//! Small shaders written by hand in the form that Apple's compiler produces, with answers that are known beforehand.
use shader::compare::{Both, World};
use shader::translate::Settings;

const HEAD: &str = "target triple = \"air64-apple-macosx15.0.0\"\n";
fn both(text: &str) -> Both {
    Both::new(format!("{HEAD}{text}").as_bytes(), &Settings::default()).unwrap()
}
fn floats(data: &[u8]) -> Vec<f32> {
    data.chunks_exact(4).map(|four| f32::from_le_bytes(four.try_into().unwrap())).collect()
}

/// out[i] = in[i] x 2 + 7
const TWICE: &str = r#"
define void @twice(ptr addrspace(1) %in, ptr addrspace(1) %out, i32 %i) {
  %n = zext i32 %i to i64
  %from = getelementptr i32, ptr addrspace(1) %in, i64 %n
  %x = load i32, ptr addrspace(1) %from, align 4
  %y = shl i32 %x, 1
  %z = add i32 %y, 7
  %to = getelementptr i32, ptr addrspace(1) %out, i64 %n
  store i32 %z, ptr addrspace(1) %to, align 4
  ret void
}
!air.kernel = !{!0}
!0 = !{ptr @twice, !1, !2}
!1 = !{}
!2 = !{!3, !4, !5}
!3 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"int", !"air.arg_name", !"in"}
!4 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"int", !"air.arg_name", !"out"}
!5 = !{i32 2, !"air.thread_position_in_grid", !"air.arg_type_name", !"uint", !"air.arg_name", !"i"}
"#;

#[test]
fn twice_five_and_seven_is_seventeen() {
    let both = both(TWICE);
    let (result, world) = both
        .with(World::new(1), &mut |world: &mut World| {
            let first = world.find("int", 0);
            (0..256).for_each(|i| first[i * 4..i * 4 + 4].copy_from_slice(&(i as i32 - 3).to_le_bytes()));
        })
        .unwrap();
    let out = world.find("int", 1);
    assert_eq!(i32::from_le_bytes(out[32..36].try_into().unwrap()), 17, "from 5");
    assert_eq!(i32::from_le_bytes(out[0..4].try_into().unwrap()), 1, "from -3");
    assert_eq!((result.off, result.same), (0, result.numbers));
}

/// Eight functions of one number.
const MATHS: &str = r#"
declare float @air.sin.f32(float)
declare float @air.exp2.f32(float)
declare float @air.fast_sqrt.f32(float)
declare float @air.pow.f32(float, float)
define void @maths(ptr addrspace(1) %in, ptr addrspace(1) %out, i32 %i) {
  %n = zext i32 %i to i64
  %from = getelementptr float, ptr addrspace(1) %in, i64 %n
  %x = load float, ptr addrspace(1) %from, align 4
  %a = tail call float @air.sin.f32(float %x)
  %b = tail call float @air.exp2.f32(float %x)
  %c = tail call fast float @air.fast_sqrt.f32(float %x)
  %d = tail call float @air.pow.f32(float %x, float 3.0)
  %v0 = insertelement <4 x float> poison, float %a, i64 0
  %v1 = insertelement <4 x float> %v0, float %b, i64 1
  %v2 = insertelement <4 x float> %v1, float %c, i64 2
  %v3 = insertelement <4 x float> %v2, float %d, i64 3
  %to = getelementptr <4 x float>, ptr addrspace(1) %out, i64 %n
  store <4 x float> %v3, ptr addrspace(1) %to, align 16
  ret void
}
!air.kernel = !{!0}
!0 = !{ptr @maths, !1, !2}
!1 = !{}
!2 = !{!3, !4, !5}
!3 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"float", !"air.arg_name", !"in"}
!4 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_size", i32 16, !"air.arg_type_align_size", i32 16, !"air.arg_type_name", !"float4", !"air.arg_name", !"out"}
!5 = !{i32 2, !"air.thread_position_in_grid", !"air.arg_type_name", !"uint", !"air.arg_name", !"i"}
"#;

#[test]
fn known_values_of_functions() {
    let (result, world) = both(MATHS)
        .with(World::new(1), &mut |world: &mut World| {
            let first = world.find("float", 0);
            for (i, x) in [4.0f32, 0.5, 0.0, 100.0].iter().enumerate() {
                first[i * 4..i * 4 + 4].copy_from_slice(&x.to_le_bytes());
            }
        })
        .unwrap();
    let out = floats(&world.find("float4", 0)[..64]);
    let right = [-0.756_802_5, 16.0, 2.0, 64.0, 0.479_425_54, std::f32::consts::SQRT_2, 0.707_106_8, 0.125, 0.0, 1.0, 0.0, 0.0, -0.506_365_65, 1.267_650_6e30, 10.0, 1e6];
    for (x, y) in out.iter().zip(right) {
        assert!((x - y).abs() <= y.abs() * 2.5e-7, "{x} is not {y}");
    }
    assert_eq!(result.off, 0);
}

/// Goes away left of the middle, else gives how much a value changes to the right and below.
const PIXEL: &str = r#"
declare void @air.discard_fragment()
declare float @air.dfdx.f32(float)
declare float @air.dfdy.f32(float)
define <4 x float> @pixel(<4 x float> %place, <2 x float> %at) {
  %x = extractelement <2 x float> %at, i64 0
  %y = extractelement <2 x float> %at, i64 1
  %a = tail call float @air.dfdx.f32(float %x)
  %b = tail call float @air.dfdy.f32(float %y)
  %px = extractelement <4 x float> %place, i64 0
  %left = fcmp olt float %px, 8.0
  br i1 %left, label %away, label %stay
away:
  tail call void @air.discard_fragment()
  br label %stay
stay:
  %v0 = insertelement <4 x float> <float poison, float poison, float 0.25, float 1.0>, float %a, i64 0
  %v1 = insertelement <4 x float> %v0, float %b, i64 1
  ret <4 x float> %v1
}
!air.fragment = !{!0}
!0 = !{ptr @pixel, !1, !3}
!1 = !{!2}
!2 = !{!"air.render_target", i32 0, i32 0, !"air.arg_type_name", !"float4"}
!3 = !{!4, !5}
!4 = !{i32 0, !"air.position", !"air.center", !"air.no_perspective", !"air.arg_type_name", !"float4", !"air.arg_name", !"place"}
!5 = !{i32 1, !"air.fragment_input", !"user(at)", !"air.center", !"air.perspective", !"air.arg_type_name", !"float2", !"air.arg_name", !"at"}
"#;

#[test]
fn pixels_that_go_away_and_slopes() {
    let both = both(PIXEL);
    assert_eq!(both.code.links.values, [("user(at)".to_string(), false)]);
    let mut shown = 0;
    for seed in 1..20 {
        let result = both.compare(seed).unwrap();
        assert_eq!(result.off, 0, "{}", result.first);
        shown += result.written;
    }
    assert!(shown > 0);
}

/// A corner from its number: the usual triangle that covers a whole picture.
const CORNER: &str = r#"
declare float @air.convert.f.f32.u.i32(i32)
define <{ <4 x float>, <2 x float> }> @corner(i32 %id) {
  %one = shl i32 %id, 1
  %a = and i32 %one, 2
  %b = and i32 %id, 2
  %x = tail call fast float @air.convert.f.f32.u.i32(i32 %a)
  %y = tail call fast float @air.convert.f.f32.u.i32(i32 %b)
  %x2 = fmul float %x, 2.0
  %x3 = fadd float %x2, -1.0
  %y2 = fmul float %y, -2.0
  %y3 = fadd float %y2, 1.0
  %p0 = insertelement <4 x float> <float poison, float poison, float 0.0, float 1.0>, float %x3, i64 0
  %p1 = insertelement <4 x float> %p0, float %y3, i64 1
  %t0 = insertelement <2 x float> poison, float %x, i64 0
  %t1 = insertelement <2 x float> %t0, float %y, i64 1
  %r0 = insertvalue <{ <4 x float>, <2 x float> }> undef, <4 x float> %p1, 0
  %r1 = insertvalue <{ <4 x float>, <2 x float> }> %r0, <2 x float> %t1, 1
  ret <{ <4 x float>, <2 x float> }> %r1
}
!air.vertex = !{!0}
!0 = !{ptr @corner, !1, !4}
!1 = !{!2, !3}
!2 = !{!"air.position", !"air.arg_type_name", !"float4", !"air.arg_name", !"p"}
!3 = !{!"air.vertex_output", !"user(at)", !"air.arg_type_name", !"float2", !"air.arg_name", !"at"}
!4 = !{!5}
!5 = !{i32 0, !"air.vertex_id", !"air.arg_type_name", !"uint", !"air.arg_name", !"id"}
"#;

#[test]
fn corners_of_a_triangle() {
    let both = both(CORNER);
    assert_eq!((both.code.links.positions, both.code.links.values.len()), (1, 1));
    let result = both.compare(1).unwrap();
    assert_eq!((result.off, result.same), (0, 30 * 6), "{}", result.first);
}

#[test]
fn what_is_not_supported_says_so() {
    let colour = PIXEL.replace("\"air.position\"", "\"air.render_target\"");
    let why = Both::new(format!("{HEAD}{colour}").as_bytes(), &Settings::default()).err().unwrap();
    assert!(why.contains("already in the picture"), "{why}");
}

/// A switch that a small function sets before the shader runs, as Apple's compiler does it: x 2 without it, x 3 with it.
const SWITCH: &str = r#"
@switch = internal unnamed_addr addrspace(2) global i8 undef, align 1
@switch.MTL_FC_INIT_1_b = internal unnamed_addr addrspace(2) externally_initialized constant i8 undef, section "air.fc_initializer", align 1
@llvm.global_ctors = appending global [1 x { i32, ptr, ptr }] [{ i32, ptr, ptr } { i32 65535, ptr @begin, ptr null }]
define internal void @begin() #0 section "air.static_init" {
  %1 = load i8, ptr addrspace(2) @switch.MTL_FC_INIT_1_b, align 1
  store i8 %1, ptr addrspace(2) @switch, align 1
  ret void
}
define void @times(ptr addrspace(1) %in, ptr addrspace(1) %out, i32 %i) {
  %n = zext i32 %i to i64
  %from = getelementptr i32, ptr addrspace(1) %in, i64 %n
  %x = load i32, ptr addrspace(1) %from, align 4
  %s = load i8, ptr addrspace(2) @switch, align 1
  %off = icmp eq i8 %s, 0
  %by = select i1 %off, i32 2, i32 3
  %z = mul i32 %x, %by
  %to = getelementptr i32, ptr addrspace(1) %out, i64 %n
  store i32 %z, ptr addrspace(1) %to, align 4
  ret void
}
attributes #0 = { nounwind }
"#;

#[test]
fn switches_are_set_before_the_shader() {
    let notes = &TWICE[TWICE.find("!air.kernel").unwrap()..].replace("@twice", "@times");
    for constant in [0, 1] {
        let both = Both::new(format!("{HEAD}{SWITCH}{notes}").as_bytes(), &Settings { constant, ..Default::default() }).unwrap();
        let (result, world) = both.with(World::new(1), &mut |world: &mut World| world.find("int", 0)[..4].copy_from_slice(&7i32.to_le_bytes())).unwrap();
        assert_eq!(i32::from_le_bytes(world.find("int", 1)[..4].try_into().unwrap()), if constant == 0 { 14 } else { 21 });
        assert_eq!(result.off, 0);
    }
}

/// Copies a picture of depth. The number behind the picture is not the level; the one behind the place is.
const DEPTH: &str = r#"
declare { float, i8 } @air.read_depth_2d.f32(ptr addrspace(1), i32, <2 x i32>, i32, i32)
define void @copy(ptr addrspace(1) %from, ptr addrspace(1) %out, i32 %i) {
  %x = and i32 %i, 15
  %y = lshr i32 %i, 4
  %a = insertelement <2 x i32> poison, i32 %x, i64 0
  %b = insertelement <2 x i32> %a, i32 %y, i64 1
  %c = tail call { float, i8 } @air.read_depth_2d.f32(ptr addrspace(1) %from, i32 1, <2 x i32> %b, i32 0, i32 1)
  %d = extractvalue { float, i8 } %c, 0
  %n = zext i32 %i to i64
  %to = getelementptr float, ptr addrspace(1) %out, i64 %n
  store float %d, ptr addrspace(1) %to, align 4
  ret void
}
!air.kernel = !{!0}
!0 = !{ptr @copy, !1, !2}
!1 = !{}
!2 = !{!3, !4, !5}
!3 = !{i32 0, !"air.texture", !"air.location_index", i32 0, i32 1, !"air.read", !"air.arg_type_name", !"depth2d<float, read>", !"air.arg_name", !"from"}
!4 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"float", !"air.arg_name", !"out"}
!5 = !{i32 2, !"air.thread_position_in_grid", !"air.arg_type_name", !"uint", !"air.arg_name", !"i"}
"#;

#[test]
fn a_picture_of_depth_is_read_at_its_full_size() {
    let (result, world) = both(DEPTH).with(World::new(3), &mut |_| {}).unwrap();
    // the card has the smallest size first: 4 and 8 lines come before the 16 of the full size, and each line begins 256 bytes after the last
    let (out, picture) = (world.find("float", 0), &world.find("depth2d<float, read>", 0)[12 * 256..]);
    assert!((0..16).all(|y| out[y * 64..y * 64 + 64] == picture[y * 256..y * 256 + 64]));
    assert_eq!(result.off, 0, "{}", result.first);
}

/// out[i] = in[2i] / in[2i + 1], without permission to be quick about it.
const DIVIDE: &str = r#"
define void @divide(ptr addrspace(1) %in, ptr addrspace(1) %out, i32 %i) {
  %n = zext i32 %i to i64
  %from = getelementptr <2 x float>, ptr addrspace(1) %in, i64 %n
  %both = load <2 x float>, ptr addrspace(1) %from, align 8
  %a = extractelement <2 x float> %both, i64 0
  %b = extractelement <2 x float> %both, i64 1
  %c = fdiv float %a, %b
  %to = getelementptr float, ptr addrspace(1) %out, i64 %n
  store float %c, ptr addrspace(1) %to, align 4
  ret void
}
!air.kernel = !{!0}
!0 = !{ptr @divide, !1, !2}
!1 = !{}
!2 = !{!3, !4, !5}
!3 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 1, !"air.arg_type_size", i32 8, !"air.arg_type_align_size", i32 8, !"air.arg_type_name", !"float2", !"air.arg_name", !"in"}
!4 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"float", !"air.arg_name", !"out"}
!5 = !{i32 2, !"air.thread_position_in_grid", !"air.arg_type_name", !"uint", !"air.arg_name", !"i"}
"#;

/// The card divides in ten steps and moves very large and very small numbers aside meanwhile.
/// Left out: quotients too large for a float, and divisors from 2^126 on. What AMD's manual says about them gives
/// "not a number" here, which can't be all; only a real card can tell.
#[test]
fn division_is_right_for_every_size_of_number() {
    let both = both(DIVIDE);
    let sizes = (-126..=127).step_by(11).chain([127]).collect::<Vec<i32>>();
    let mut pairs = Vec::new();
    for &a in &sizes {
        for &b in &sizes {
            let sign = if (a + b) % 2 == 0 { 1.0 } else { -1.0 };
            pairs.push([1.7f32 * sign * 2f32.powi(a), 1.3f32 * 2f32.powi(b)]);
        }
    }
    let (mut wrong, mut tried) = (Vec::new(), 0);
    for some in pairs.chunks(32) {
        let (_, world) = both
            .with(World::new(1), &mut |world: &mut World| {
                let first = world.find("float2", 0);
                some.iter().flatten().enumerate().for_each(|(i, x)| first[i * 4..i * 4 + 4].copy_from_slice(&x.to_le_bytes()));
            })
            .unwrap();
        for ([a, b], out) in some.iter().zip(floats(world.find("float", 0))) {
            let exact = a / b;
            let exact = if exact.is_subnormal() { 0f32.copysign(exact) } else { exact };
            if exact.is_infinite() || *b >= 2f32.powi(126) {
                continue;
            }
            tried += 1;
            if out != exact {
                wrong.push(format!("{a:e} / {b:e} = {out:e} instead of {exact:e}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {tried}: {:#?}", wrong.len(), &wrong[..wrong.len().min(12)]);
    assert!(tried > 450, "{tried}");
}
