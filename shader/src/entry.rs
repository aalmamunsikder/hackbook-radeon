//! The frame around a shader: takes what the card hands over at the start, calls Apple's function, and passes its results on.
use crate::air::{self, Item, Kind, Shader};
use crate::functions::{like, vector, Body};

/// Where things stand in the table whose address the card gets in its first two registers. Each place has 8 bytes: the address of a
/// buffer, or of the words that describe a texture or sampler, or how far into the group's shared memory a piece begins.
pub const BUFFERS: u64 = 0;
pub const TEXTURES: u64 = 31;
pub const SAMPLERS: u64 = 159;
pub const SHARED: u64 = 175;
/// Bytes: threads per group, groups, threads in all (three words and a gap each), first vertex, first instance.
pub const FACTS: u64 = 206 * 8;
/// Bytes: describes the memory through which a vertex shader hands values to the fragment shader.
pub const RING: u64 = FACTS + 64;
pub const TABLE: usize = RING as usize + 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Form {
    Float,
    Unorm,
    Snorm,
    Uint,
    Sint,
}
/// One value of a vertex, as the program describes it.
#[derive(Clone, Copy, Debug)]
pub struct Attribute {
    pub place: i64,
    pub buffer: u64,
    pub offset: u64,
    pub stride: u64,
    pub each_instance: bool,
    pub form: Form,
    pub bits: u32,
    pub count: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Links {
    /// What passes from the vertex to the fragment shader, by name, four words each. For a fragment shader: and whether it is flat.
    pub values: Vec<(String, bool)>,
    /// A fragment shader's colours: number, and Metal's name of the type.
    pub colours: Vec<(i64, String)>,
    /// How many positions a vertex shader hands over (1 to 4).
    pub positions: usize,
}

fn at(b: &mut Body, bytes: u64, ty: &str, align: u32) -> String {
    let place = b.v(format!("getelementptr i8, ptr addrspace(4) %table, i64 {bytes}"));
    b.v(format!("load {ty}, ptr addrspace(4) {place}, align {align}, !invariant.load !900000"))
}
fn slot(b: &mut Body, number: u64, ty: &str) -> String {
    if ty == "ptr addrspace(3)" {
        let far = at(b, number * 8, "i32", 8);
        return b.v(format!("inttoptr i32 {far} to {ty}"));
    }
    let address = at(b, number * 8, "i64", 8);
    b.v(format!("inttoptr i64 {address} to {ty}"))
}
/// Makes a whole number, or three, fit the type that the shader wants.
fn fit(b: &mut Body, ty: &str, values: &[String]) -> Result<String, String> {
    let (n, one) = vector(ty);
    if !one.starts_with('i') || n > values.len() {
        return Err(format!("a number of type {ty}"));
    }
    let parts = values[..n].iter().map(|value| if one == "i32" { value.clone() } else { b.v(format!("{} i32 {value} to {one}", if one == "i64" { "zext" } else { "trunc" })) }).collect::<Vec<_>>();
    Ok(b.join(ty, &parts))
}

fn bound(b: &mut Body, item: &Item) -> Result<Option<String>, String> {
    let first = match item.kind.as_str() {
        "buffer" | "indirect_buffer" if item.ty == "ptr addrspace(3)" => SHARED,
        "buffer" | "indirect_buffer" => BUFFERS,
        "texture" => TEXTURES,
        "sampler" => SAMPLERS,
        _ => return Ok(None),
    } + item.place as u64;
    if let Some((n, one)) = item.ty.strip_prefix('[').and_then(|ty| ty.strip_suffix(']')).and_then(|ty| ty.split_once(" x ")) {
        let mut all = "poison".to_string();
        for i in 0..n.parse::<u64>().unwrap_or(0) {
            let x = slot(b, first + i, one);
            all = b.v(format!("insertvalue {} {all}, {one} {x}, {i}", item.ty));
        }
        return Ok(Some(all));
    }
    if !item.ty.starts_with("ptr") {
        return Err(format!("{} of type {}", item.kind, item.ty));
    }
    Ok(Some(slot(b, first, &item.ty)))
}

/// A word of 32 bits for each part of a value, as it goes to the fragment shader or into a picture.
fn words(b: &mut Body, ty: &str, value: &str, metal: &str) -> Vec<String> {
    let one = vector(ty).1.to_string();
    b.parts(ty, value)
        .into_iter()
        .map(|part| match one.as_str() {
            "float" => part,
            "half" => b.v(format!("fpext half {part} to float")),
            "i32" => b.v(format!("bitcast i32 {part} to float")),
            _ => {
                let signed = metal.starts_with("short") || metal.starts_with("char");
                let part = b.v(format!("{} {one} {part} to i32", if signed { "sext" } else { "zext" }));
                b.v(format!("bitcast i32 {part} to float"))
            }
        })
        .collect()
}

pub fn write(shader: &Shader, attributes: &[Attribute]) -> Result<(String, Links), String> {
    match shader.kind {
        Kind::Kernel => kernel(shader, attributes),
        Kind::Fragment => fragment(shader),
        Kind::Vertex => vertex(shader, attributes),
    }
}

fn call(shader: &Shader, b: &mut Body, values: &[String]) -> String {
    let list = shader.inputs.iter().zip(values).map(|(item, value)| format!("{} {value}", item.ty)).collect::<Vec<_>>().join(", ");
    let name = if shader.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.') { shader.name.clone() } else { format!("\"{}\"", shader.name) };
    if shader.result == "void" {
        b.line(format!("call void @{name}({list})"));
        return String::new();
    }
    b.v(format!("call {} @{name}({list})", shader.result))
}

fn kernel(shader: &Shader, attributes: &[Attribute]) -> Result<(String, Links), String> {
    let mut body = Body::default();
    let b = &mut body;
    let facts = |b: &mut Body, bytes: u64| (0..3).map(|i| at(b, FACTS + bytes + i * 4, "i32", 4)).collect::<Vec<_>>();
    let size = facts(b, 0);
    let group = ["%gx", "%gy", "%gz"].map(String::from);
    let local = [0, 10, 20].map(|shift| {
        let x = b.v(format!("lshr i32 %local, {shift}"));
        b.v(format!("and i32 {x}, 1023"))
    });
    let row = b.v(format!("mul i32 {}, {}", local[2], size[1]));
    let row = b.v(format!("add i32 {row}, {}", local[1]));
    let row = b.v(format!("mul i32 {row}, {}", size[0]));
    let index = b.v(format!("add i32 {row}, {}", local[0]));
    let x = b.v(format!("mul i32 %gx, {}", size[0]));
    b.line(format!("%vertex.all = add i32 {x}, {}", local[0]));
    b.line("%instance.all = add i32 0, 0");
    let mut values = Vec::new();
    for item in &shader.inputs {
        if let Some(value) = bound(b, item)? {
            values.push(value);
            continue;
        }
        if item.kind == "stage_in" {
            let given = attributes.iter().find(|a| a.place == item.place).ok_or_else(|| format!("nobody says where value {} stands", item.place))?;
            values.push(fetch(b, item, given)?);
            continue;
        }
        let numbers = match item.kind.as_str() {
            "thread_position_in_grid" => (0..3)
                .map(|i| {
                    let x = b.v(format!("mul i32 {}, {}", group[i], size[i]));
                    b.v(format!("add i32 {x}, {}", local[i]))
                })
                .collect(),
            "thread_position_in_threadgroup" => local.to_vec(),
            "threadgroup_position_in_grid" => group.to_vec(),
            "thread_index_in_threadgroup" => vec![index.clone()],
            "threads_per_threadgroup" | "dispatch_threads_per_threadgroup" => size.clone(),
            "threadgroups_per_grid" => facts(b, 16),
            "threads_per_grid" => facts(b, 32),
            "thread_execution_width" | "threads_per_simdgroup" => vec!["32".into()],
            "thread_index_in_simdgroup" => vec![b.v(format!("and i32 {index}, 31"))],
            "simdgroup_index_in_threadgroup" => vec![b.v(format!("lshr i32 {index}, 5"))],
            "nothing" => {
                values.push("zeroinitializer".into());
                continue;
            }
            kind => return Err(format!("input {kind}")),
        };
        values.push(fit(b, &item.ty, &numbers)?);
    }
    call(shader, b, &values);
    let text = format!("define amdgpu_cs void @card_main(ptr addrspace(4) inreg %table, i32 inreg %gx, i32 inreg %gy, i32 inreg %gz, i32 %local) #900000 {{\n{}  ret void\n}}\n", body.text);
    Ok((text, Links::default()))
}

fn fragment(shader: &Shader) -> Result<(String, Links), String> {
    let mut body = Body::default();
    let b = &mut body;
    let mut links = Links::default();
    let mut values = Vec::new();
    for item in &shader.inputs {
        if let Some(value) = bound(b, item)? {
            values.push(value);
            continue;
        }
        let has = |word: &str| item.words.iter().any(|w| w == word);
        let value = match item.kind.as_str() {
            "position" => {
                let w = b.v("fdiv float 1.0, %pw");
                b.join(&item.ty, &["%px".into(), "%py".into(), "%pz".into(), w])
            }
            "fragment_input" | "point_coord" | "primitive_id" | "clip_distance" | "viewport_array_index" => {
                let (n, one) = vector(&item.ty);
                let flat = has("flat") || one.starts_with('i');
                let number = links.values.len();
                links.values.push((if item.link.is_empty() { item.kind.clone() } else { item.link.clone() }, flat));
                let pair = match (has("no_perspective") || item.kind == "point_coord", has("sample"), has("centroid")) {
                    (false, true, _) => "%ps",
                    (false, _, true) => "%pd",
                    (false, ..) => "%pc",
                    (true, true, _) => "%ls",
                    (true, _, true) => "%ld",
                    (true, ..) => "%lc",
                };
                if n > 4 || item.ty.starts_with('[') {
                    return Err(format!("a value of type {} from the vertex shader", item.ty));
                }
                let mut parts = Vec::new();
                for i in 0..n {
                    let p = b.v(format!("call float @llvm.amdgcn.lds.param.load(i32 {i}, i32 {number}, i32 %mask)"));
                    let x = if flat {
                        // the first corner's value stands in the first pixel of each four
                        let p = b.v(format!("call float @llvm.amdgcn.wqm.f32(float {p})"));
                        let p = b.v(format!("bitcast float {p} to i32"));
                        let p = b.v(format!("call i32 @llvm.amdgcn.update.dpp.i32(i32 poison, i32 {p}, i32 0, i32 15, i32 15, i1 true)"));
                        let p = b.v(format!("bitcast i32 {p} to float"));
                        b.v(format!("call float @llvm.amdgcn.wqm.f32(float {p})"))
                    } else {
                        let (x, y) = (b.v(format!("extractelement <2 x float> {pair}, i32 0")), b.v(format!("extractelement <2 x float> {pair}, i32 1")));
                        let q = b.v(format!("call float @llvm.amdgcn.interp.inreg.p10(float {p}, float {x}, float {p})"));
                        b.v(format!("call float @llvm.amdgcn.interp.inreg.p2(float {p}, float {y}, float {q})"))
                    };
                    parts.push(match one {
                        "float" => x,
                        "half" => b.v(format!("fptrunc float {x} to half")),
                        "i32" => b.v(format!("bitcast float {x} to i32")),
                        _ => {
                            let x = b.v(format!("bitcast float {x} to i32"));
                            b.v(format!("trunc i32 {x} to {one}"))
                        }
                    });
                }
                b.join(&item.ty, &parts)
            }
            "front_facing" => {
                let x = b.v("icmp ne i32 %front, 0");
                if item.ty == "i1" { x } else { b.v(format!("zext i1 {x} to {}", item.ty)) }
            }
            "sample_id" | "render_target_array_index" => {
                let (shift, mask) = match item.kind.as_str() {
                    "sample_id" => (8, 15),
                    _ => (16, 0x1fff),
                };
                let x = b.v(format!("lshr i32 %more, {shift}"));
                let x = b.v(format!("and i32 {x}, {mask}"));
                fit(b, &item.ty, &[x])?
            }
            "sample_mask_in" | "sample_mask" => fit(b, &item.ty, &["%samples".into()])?,
            "amplification_id" | "amplification_count" => format!("{}", (item.kind == "amplification_count") as u32),
            "nothing" => "zeroinitializer".into(),
            "render_target" => return Err("the colour that is already in the picture".into()),
            kind => return Err(format!("input {kind}")),
        };
        values.push(value);
    }
    let result = call(shader, b, &values);
    let single = !result.is_empty() && !shader.result.starts_with(['{', '<']) || shader.result.starts_with('<') && !shader.result.starts_with("<{");
    let (mut extra, mut mask, mut exports) = (["poison", "poison", "poison"].map(String::from), 0, Vec::new());
    for (i, item) in shader.outputs.iter().enumerate() {
        let value = if single { result.clone() } else { b.v(format!("extractvalue {} {result}, {i}", shader.result)) };
        if item.kind == "nothing" {
            continue;
        }
        let mut parts = words(b, &item.ty, &value, &item.metal);
        match item.kind.as_str() {
            "render_target" => {
                if item.words.iter().any(|word| word == "index1") {
                    return Err("two colours for one picture".into());
                }
                let mask = (1 << parts.len()) - 1;
                parts.resize(4, "poison".into());
                links.colours.push((item.place, item.metal.clone()));
                exports.push((item.place, mask, parts));
            }
            "depth" => (extra[0], mask) = (parts.remove(0), mask | 1),
            "stencil" => (extra[1], mask) = (parts.remove(0), mask | 2),
            "sample_mask" => (extra[2], mask) = (parts.remove(0), mask | 4),
            // switched off
            "nothing" => {}
            kind => return Err(format!("output {kind}")),
        }
    }
    if mask != 0 {
        let [z, s, m] = extra;
        exports.insert(0, (8, mask, vec![z, s, m, "poison".into()]));
    }
    if exports.is_empty() {
        exports.push((0, 0, vec!["poison".to_string(); 4]));
    }
    for (i, (target, mask, parts)) in exports.iter().enumerate() {
        let last = i + 1 == exports.len();
        b.line(format!("call void @llvm.amdgcn.exp.f32(i32 {target}, i32 {mask}, float {}, float {}, float {}, float {}, i1 {last}, i1 {last})", parts[0], parts[1], parts[2], parts[3]));
    }
    let text = format!(
        "define amdgpu_ps void @card_main(ptr addrspace(4) inreg %table, i32 inreg %mask, <2 x float> %ps, <2 x float> %pc, <2 x float> %pd, <3 x float> %pull, <2 x float> %ls, <2 x float> %lc, <2 x float> %ld, float %stipple, float %px, float %py, float %pz, float %pw, i32 %front, i32 %more, i32 %samples, i32 %fixed) #900000 {{\n{}  ret void\n}}\n",
        body.text
    );
    Ok((text, links))
}

/// Reads one value of a vertex out of a buffer.
fn fetch(b: &mut Body, item: &Item, given: &Attribute) -> Result<String, String> {
    let (n, one) = vector(&item.ty);
    let index = if given.each_instance { "%instance.all" } else { "%vertex.all" };
    let start = slot(b, BUFFERS + given.buffer, "ptr addrspace(4)");
    let wide = b.v(format!("zext i32 {index} to i64"));
    let far = b.v(format!("mul i64 {wide}, {}", if given.stride == 0 { 0 } else { given.stride }));
    let far = b.v(format!("add i64 {far}, {}", given.offset));
    let place = b.v(format!("getelementptr i8, ptr addrspace(4) {start}, i64 {far}"));
    let mut parts = Vec::new();
    let packed = given.bits == 10;
    let raw = if packed { "i32".to_string() } else { format!("i{}", given.bits) };
    let whole = packed.then(|| b.v(format!("load i32, ptr addrspace(4) {place}, align 4")));
    for i in 0..n {
        if i >= given.count {
            // what the buffer doesn't have: 0, and 1 for the fourth
            let missing = if i == 3 { 1 } else { 0 };
            parts.push(if one.starts_with('i') { format!("{missing}") } else { format!("{missing}.0") });
            continue;
        }
        let signed = matches!(given.form, Form::Snorm | Form::Sint);
        let (x, bits) = match &whole {
            Some(whole) => {
                let bits = if i == 3 { 2 } else { 10 };
                let x = b.v(format!("shl i32 {whole}, {}", 32 - bits - 10 * i as u32));
                (b.v(format!("{} i32 {x}, {}", if signed { "ashr" } else { "lshr" }, 32 - bits)), bits)
            }
            None => {
                let part = b.v(format!("getelementptr {raw}, ptr addrspace(4) {place}, i64 {i}"));
                (b.v(format!("load {raw}, ptr addrspace(4) {part}, align {}", (given.bits / 8).min(4))), given.bits)
            }
        };
        let x = if given.form == Form::Float {
            let float = if bits == 16 { "half" } else { "float" };
            let x = b.v(format!("bitcast {raw} {x} to {float}"));
            match (float, one) {
                (a, b) if a == b => x,
                ("half", "float") => b.v(format!("fpext half {x} to float")),
                ("float", "half") => b.v(format!("fptrunc float {x} to half")),
                _ => return Err(format!("a vertex value with a point for a {one}")),
            }
        } else {
            let x = if raw == "i32" { x } else { b.v(format!("{} {raw} {x} to i32", if signed { "sext" } else { "zext" })) };
            if one.starts_with('i') {
                if one == "i32" { x } else { b.v(format!("trunc i32 {x} to {one}")) }
            } else {
                let x = b.v(format!("{} i32 {x} to float", if signed { "sitofp" } else { "uitofp" }));
                let most = ((1u64 << (bits - signed as u32)) - 1) as f32;
                let x = b.v(format!("fmul float {x}, 0x{:016X}", ((1.0 / most) as f64).to_bits()));
                let x = if signed { b.v(format!("call float @llvm.maxnum.f32(float {x}, float -1.0)")) } else { x };
                if one == "half" { b.v(format!("fptrunc float {x} to half")) } else { x }
            }
        };
        parts.push(x);
    }
    Ok(b.join(&item.ty, &parts))
}

/// Puts up to four words where the fragment shader finds them.
fn hand(b: &mut Body, links: &mut Links, name: &str, mut parts: Vec<String>, ring: &mut Option<String>, lane: &str) {
    let number = links.values.len();
    links.values.push((name.to_string(), false));
    parts.resize(4, "0.0".into());
    let ring = ring.get_or_insert_with(|| at(b, RING, "<4 x i32>", 16)).clone();
    let all = b.join("<4 x float>", &parts);
    b.line(format!("call void @llvm.amdgcn.struct.buffer.store.v4f32(<4 x float> {all}, <4 x i32> {ring}, i32 {lane}, i32 {}, i32 %far.bytes, i32 9)", number * 16));
}

fn vertex(shader: &Shader, attributes: &[Attribute]) -> Result<(String, Links), String> {
    let mut body = Body::default();
    let b = &mut body;
    let mut links = Links::default();
    // several threads for corners and for triangles start as one; each does the part it was started for
    b.line("call void @llvm.amdgcn.init.exec(i64 -1)");
    b.line("br label %begin");
    b.label("begin");
    let field = |b: &mut Body, value: &str, shift: u32, mask: u32| {
        let x = b.v(format!("lshr i32 {value}, {shift}"));
        b.v(format!("and i32 {x}, {mask}"))
    };
    let (corners, triangles, wave) = (field(b, "%wave", 0, 255), field(b, "%wave", 8, 255), field(b, "%wave", 24, 15));
    let lane = b.v("call i32 @llvm.amdgcn.mbcnt.lo(i32 -1, i32 0)");
    let first = b.v(format!("icmp eq i32 {wave}, 0"));
    b.line(format!("br i1 {first}, label %ask, label %asked"));
    b.label("ask");
    let (all_corners, all_triangles) = (field(b, "%group", 12, 511), field(b, "%group", 22, 511));
    let x = b.v(format!("shl i32 {all_triangles}, 12"));
    let x = b.v(format!("or i32 {x}, {all_corners}"));
    b.line(format!("call void @llvm.amdgcn.s.sendmsg(i32 9, i32 {x})"));
    b.line("br label %asked");
    b.label("asked");
    let mine = b.v(format!("icmp ult i32 {lane}, {triangles}"));
    b.line(format!("br i1 {mine}, label %triangle, label %after"));
    b.label("triangle");
    b.line("call void @llvm.amdgcn.exp.i32(i32 20, i32 1, i32 %ready, i32 poison, i32 poison, i32 poison, i1 true, i1 false)");
    b.line("br label %after");
    b.label("after");
    let mine = b.v(format!("icmp ult i32 {lane}, {corners}"));
    b.line(format!("br i1 {mine}, label %corner, label %end"));
    b.label("corner");
    let (first_vertex, first_instance) = (at(b, FACTS + 48, "i32", 4), at(b, FACTS + 52, "i32", 4));
    b.line(format!("%vertex.all = add i32 %vertex, {first_vertex}"));
    b.line(format!("%instance.all = add i32 %instance, {first_instance}"));
    let mut values = Vec::new();
    for item in &shader.inputs {
        if let Some(value) = bound(b, item)? {
            values.push(value);
            continue;
        }
        values.push(match item.kind.as_str() {
            "vertex_input" => {
                let given = attributes.iter().find(|a| a.place == item.place).ok_or_else(|| format!("nobody says where value {} of a vertex stands", item.place))?;
                fetch(b, item, given)?
            }
            "vertex_id" => fit(b, &item.ty, &["%vertex.all".into()])?,
            "instance_id" => fit(b, &item.ty, &["%instance.all".into()])?,
            "base_vertex" => fit(b, &item.ty, &[first_vertex.clone()])?,
            "base_instance" => fit(b, &item.ty, &[first_instance.clone()])?,
            "amplification_id" => "0".into(),
            "amplification_count" => "1".into(),
            "nothing" => "zeroinitializer".into(),
            kind => return Err(format!("input {kind}")),
        });
    }
    let result = call(shader, b, &values);
    let single = !shader.result.starts_with("<{") && !shader.result.starts_with('{');
    let (mut position, mut extra, mut has_extra, mut cuts) = (None, ["0.0", "0.0", "0", "0.0"].map(String::from), false, Vec::new());
    let mut ring = None;
    let mut layer = "0".to_string();
    for (i, item) in shader.outputs.iter().enumerate() {
        let value = if single { result.clone() } else { b.v(format!("extractvalue {} {result}, {i}", shader.result)) };
        match item.kind.as_str() {
            "position" => position = Some(words(b, &item.ty, &value, "float4")),
            "point_size" => (extra[0], has_extra) = (words(b, &item.ty, &value, "").remove(0), true),
            "render_target_array_index" | "viewport_array_index" => {
                let x = if item.ty == "i32" { value } else { b.v(format!("zext {} {value} to i32", item.ty)) };
                // layer and viewport share a word; if a shader leaves one open, the other must not get lost
                let x = b.v(format!("freeze i32 {x}"));
                let x = if item.kind.starts_with('v') {
                    // the card doesn't tell the fragment shader, so it also travels as a value
                    let value = b.v(format!("bitcast i32 {x} to float"));
                    hand(b, &mut links, &item.kind, vec![value], &mut ring, &lane);
                    b.v(format!("shl i32 {x}, 16"))
                } else {
                    x
                };
                layer = b.v(format!("or i32 {layer}, {x}"));
                has_extra = true;
            }
            "clip_distance" => match item.ty.strip_prefix('[').and_then(|ty| ty.split_once(" x ")) {
                Some((n, _)) => {
                    for i in 0..n.parse().unwrap_or(0) {
                        cuts.push(b.v(format!("extractvalue {} {value}, {i}", item.ty)));
                    }
                }
                None => cuts.push(value),
            },
            "vertex_output" => {
                if item.ty.starts_with('[') {
                    return Err(format!("a value of type {} for the fragment shader", item.ty));
                }
                let parts = words(b, &item.ty, &value, &item.metal);
                hand(b, &mut links, &item.link, parts, &mut ring, &lane);
            }
            // switched off
            "nothing" => {}
            kind => return Err(format!("output {kind}")),
        }
    }
    let far = "  %far.low = and i32 %far, 32767\n  %far.bytes = shl i32 %far.low, 9\n";
    if ring.is_some() {
        b.line("fence syncscope(\"agent\") release");
    }
    let mut positions = vec![position.ok_or("a vertex shader without a position")?];
    if has_extra {
        extra[2] = b.v(format!("bitcast i32 {layer} to float"));
        positions.push(extra.to_vec());
    }
    for four in cuts.chunks(4) {
        let mut four = four.to_vec();
        four.resize(4, "0.0".into());
        positions.push(four);
    }
    links.positions = positions.len();
    for (i, parts) in positions.iter().enumerate() {
        b.line(format!("call void @llvm.amdgcn.exp.f32(i32 {}, i32 15, float {}, float {}, float {}, float {}, i1 {}, i1 false)", 12 + i, parts[0], parts[1], parts[2], parts[3], i + 1 == positions.len()));
    }
    b.line("br label %end");
    b.label("end");
    let text = body.text.replacen("begin:\n", &format!("begin:\n{far}"), 1);
    let text = format!(
        "define amdgpu_gs void @card_main(i32 inreg %s0, i32 inreg %s1, i32 inreg %group, i32 inreg %wave, i32 inreg %s4, i32 inreg %far, i32 inreg %s6, i32 inreg %s7, ptr addrspace(4) inreg %table, i32 %ready, i32 %v1, i32 %v2, i32 %v3, i32 %v4, i32 %vertex, i32 %v6, i32 %v7, i32 %instance) #900000 {{\n{text}  ret void\n}}\n"
    );
    Ok((text, links))
}

/// A form for the vertices where nobody gave one: all values one after another in buffer 30, each as the shader wants it.
pub fn natural(shader: &Shader) -> Vec<Attribute> {
    let mut list = Vec::new();
    let mut offset = 0;
    for item in shader.inputs.iter().filter(|item| matches!(item.kind.as_str(), "vertex_input" | "stage_in")) {
        let (count, one) = vector(&item.ty);
        let signed = item.metal.starts_with("int") || item.metal.starts_with("short") || item.metal.starts_with("char");
        let (form, bits) = match one {
            "float" => (Form::Float, 32),
            "half" => (Form::Float, 16),
            _ => (if signed { Form::Sint } else { Form::Uint }, one[1..].parse().unwrap_or(32)),
        };
        list.push(Attribute { place: item.place, buffer: 30, offset, stride: 0, each_instance: false, form, bits, count });
        offset += (count as u64 * bits as u64 / 8).next_multiple_of(4);
    }
    list.iter_mut().for_each(|one| one.stride = offset);
    list
}

/// Kept here so that both sides name types alike.
pub fn same_shape(ty: &str, one: &str) -> String {
    like(ty, one)
}
pub use air::split;
