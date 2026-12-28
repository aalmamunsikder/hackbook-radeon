//! Metal's built-in functions ("air...."), written for the card in LLVM's words.
use crate::air::Kind;
use std::fmt::Write as _;

/// The lines of a function while it is written.
#[derive(Default)]
pub struct Body {
    pub text: String,
    count: u32,
}
impl Body {
    pub fn line(&mut self, line: impl AsRef<str>) {
        self.text.push_str("  ");
        self.text.push_str(line.as_ref());
        self.text.push('\n');
    }
    /// A line with a result; gives the result's name.
    pub fn v(&mut self, what: impl AsRef<str>) -> String {
        self.count += 1;
        let name = format!("%t{}", self.count);
        self.line(format!("{name} = {}", what.as_ref()));
        name
    }
    pub fn label(&mut self, name: &str) {
        let _ = writeln!(self.text, "{name}:");
    }
    /// The parts of a vector (or the one number itself).
    pub fn parts(&mut self, ty: &str, value: &str) -> Vec<String> {
        match vector(ty) {
            (1, _) if !ty.starts_with('<') => vec![value.to_string()],
            (n, _) => (0..n).map(|i| self.v(format!("extractelement {ty} {value}, i32 {i}"))).collect(),
        }
    }
    pub fn join(&mut self, ty: &str, parts: &[String]) -> String {
        if !ty.starts_with('<') {
            return parts[0].clone();
        }
        let (_, one) = vector(ty);
        parts.iter().enumerate().fold("poison".to_string(), |all, (i, part)| self.v(format!("insertelement {ty} {all}, {one} {part}, i32 {i}")))
    }
    /// One number to all parts of a vector.
    pub fn spread(&mut self, ty: &str, value: &str) -> String {
        let n = vector(ty).0;
        self.join(ty, &vec![value.to_string(); n])
    }
}

/// "<3 x float>" is (3, "float"), "float" is (1, "float").
pub fn vector(ty: &str) -> (usize, &str) {
    match ty.strip_prefix('<').and_then(|rest| rest.strip_suffix('>')).and_then(|rest| rest.split_once(" x ")) {
        Some((n, one)) => (n.parse().unwrap_or(1), one),
        None => (1, ty),
    }
}
/// The same shape with another kind of number.
pub fn like(ty: &str, one: &str) -> String {
    if ty.starts_with('<') { format!("<{} x {one}>", vector(ty).0) } else { one.to_string() }
}
/// How LLVM writes a type in a function's name.
pub fn short(ty: &str) -> String {
    let (n, one) = vector(ty);
    let one = match one {
        "half" => "f16",
        "float" => "f32",
        "double" => "f64",
        one => one,
    };
    if ty.starts_with('<') { format!("v{n}{one}") } else { one.to_string() }
}
fn is_type(word: &str) -> bool {
    let word = word.strip_prefix('v').map_or(word, |rest| rest.trim_start_matches(|c: char| c.is_ascii_digit()));
    matches!(word, "f16" | "f32" | "f64" | "i1" | "i8" | "i16" | "i32" | "i64" | "bf16")
}
/// A number as LLVM wants it written.
fn number(ty: &str, value: f64) -> String {
    let one = vector(ty).1;
    let text = match one {
        "half" => format!("{:?}", half_of(value)),
        "float" => format!("0x{:016X}", (value as f32 as f64).to_bits()),
        "double" => format!("0x{:016X}", value.to_bits()),
        _ => format!("{}", value as i64),
    };
    let text = if one == "half" { format!("0xH{:04X}", crate::half::from(value as f32)) } else { text };
    if ty.starts_with('<') { format!("splat ({one} {text})") } else { text }
}
fn half_of(value: f64) -> f64 {
    value
}

type Made = Result<(), String>;

/// Writes what stands between the braces of `declare <result> @<name>(<types>)`; its values are %a0, %a1...
pub fn write(name: &str, result: &str, types: &[&str], kind: Kind, body: &mut Body) -> Made {
    let words = name.trim_start_matches("air.").split('.').collect::<Vec<_>>();
    let first = words.iter().position(|word| is_type(word)).unwrap_or(words.len());
    let base = words[..first].join(".");
    if base.contains("_texture_") || base.contains("_depth_") || base.starts_with("is_null_") || base.starts_with("get_null_") {
        return texture(&base, result, types, kind, body);
    }
    if let Some(rest) = base.strip_prefix("atomic.") {
        return atomic(rest, result, types, body);
    }
    let value = match base.as_str() {
        "convert.f" | "convert.s" | "convert.u" => convert(words[1], words[3], result, types[0], body),
        "wg.barrier" => {
            body.line("fence syncscope(\"workgroup\") acq_rel");
            body.line("call void @llvm.amdgcn.s.barrier()");
            body.line("fence syncscope(\"workgroup\") acq_rel");
            String::new()
        }
        "discard_fragment" => {
            body.line("call void @llvm.amdgcn.wqm.demote(i1 false)");
            String::new()
        }
        "dfdx" | "dfdy" | "fwidth" => slope(&base, result, body),
        "any" | "all" if types[0].contains("i1") => {
            let n = vector(types[0]).0;
            reduce(body, base == "all", types[0], n)
        }
        "normalize_function_constant_predicate" => "%a0".into(),
        _ if base.starts_with("pack.") => pack(&base, result, types[0], body),
        _ if base.starts_with("unpack.") => unpack(&base, result, types[0], body),
        _ => match result.trim_start_matches('<') {
            _ if matches!(vector(types.first().ok_or("no value goes in")?).1, "float" | "half") && !name.contains("atomic") => floats(&base, result, types, body)?,
            _ => integers(&base, result, body)?,
        },
    };
    body.line(if result == "void" { "ret void".to_string() } else { format!("ret {result} {value}") });
    Ok(())
}

fn reduce(b: &mut Body, all: bool, ty: &str, n: usize) -> String {
    if n == 1 {
        return "%a0".into();
    }
    b.v(format!("call i1 @llvm.vector.reduce.{}.{}({ty} %a0)", if all { "and" } else { "or" }, short(ty)))
}

/// Functions of numbers with a point.
fn floats(base: &str, result: &str, types: &[&str], b: &mut Body) -> Result<String, String> {
    let (fast, plain) = base.strip_prefix("fast_").map_or((false, base), |rest| (true, rest));
    let (t, s) = (types[0], short(types[0]));
    let f = if fast || vector(t).1 == "half" { "fast " } else { "" };
    let direct = match plain {
        "fabs" | "floor" | "ceil" | "trunc" | "rint" | "round" | "sqrt" => Some(plain),
        "fmin" => Some("minnum"),
        "fmax" => Some("maxnum"),
        "fma" => Some("fma"),
        "copysign" => Some("copysign"),
        _ => None,
    };
    let list = (0..types.len()).map(|i| format!("{t} %a{i}")).collect::<Vec<_>>().join(", ");
    let two = |b: &mut Body, function: &str, x: &str, y: &str| b.v(format!("call {t} @llvm.{function}.{s}({t} {x}, {t} {y})"));
    let (zero, one) = (number(t, 0.0), number(t, 1.0));
    Ok(match plain {
        // an exact root needs more than the card's instruction: LLVM adds what is missing, unless it may be fast
        _ if direct.is_some() => b.v(format!("call {}{t} @llvm.{}.{s}({list})", if plain == "sqrt" { f } else { "" }, direct.unwrap())),
        "saturate" => {
            let up = two(b, "maxnum", "%a0", &zero);
            two(b, "minnum", &up, &one)
        }
        "clamp" => {
            let up = two(b, "maxnum", "%a0", "%a1");
            two(b, "minnum", &up, "%a2")
        }
        "fmin3" | "fmax3" => {
            let function = if plain == "fmin3" { "minnum" } else { "maxnum" };
            let first = two(b, function, "%a0", "%a1");
            two(b, function, &first, "%a2")
        }
        "fmedian3" => {
            let (low, high) = (two(b, "minnum", "%a0", "%a1"), two(b, "maxnum", "%a0", "%a1"));
            let right = two(b, "minnum", &high, "%a2");
            two(b, "maxnum", &low, &right)
        }
        "fract" => {
            // never 1, also for a tiny number below 0
            let down = b.v(format!("call {t} @llvm.floor.{s}({t} %a0)"));
            let rest = b.v(format!("fsub {t} %a0, {down}"));
            let most = if vector(t).1 == "half" { 1.0 - 1.0 / 2048.0 } else { 1.0 - 1.0 / 16777216.0 };
            two(b, "minnum", &rest, &number(t, most))
        }
        "sign" => {
            let (up, down) = (b.v(format!("fcmp ogt {t} %a0, {zero}")), b.v(format!("fcmp olt {t} %a0, {zero}")));
            let i = like(t, "i1");
            let below = b.v(format!("select {i} {down}, {t} {}, {t} {zero}", number(t, -1.0)));
            b.v(format!("select {i} {up}, {t} {one}, {t} {below}"))
        }
        "mix" => {
            let way = b.v(format!("fsub {f}{t} %a1, %a0"));
            let part = b.v(format!("fmul {f}contract {t} {way}, %a2").replace("fast contract", "fast"));
            b.v(format!("fadd {f}contract {t} %a0, {part}").replace("fast contract", "fast"))
        }
        "dot" => {
            let (x, y) = (b.parts(t, "%a0"), b.parts(t, "%a1"));
            let r = result;
            let mut sum = b.v(format!("fmul contract {r} {}, {}", x[0], y[0]));
            for i in 1..x.len() {
                let part = b.v(format!("fmul contract {r} {}, {}", x[i], y[i]));
                sum = b.v(format!("fadd contract {r} {sum}, {part}"));
            }
            sum
        }
        "rsqrt" => {
            let root = b.v(format!("call {f}{t} @llvm.sqrt.{s}({t} %a0)"));
            b.v(format!("fdiv {f}{t} {one}, {root}"))
        }
        "fmod" => b.v(format!("frem {f}{t} %a0, %a1")),
        "ldexp" => b.v(format!("call {t} @llvm.ldexp.{s}.{}({t} %a0, {} %a1)", short(types[1]), types[1])),
        "sincos" => {
            let (sine, cosine) = (library(b, fast, "sin", t, &["%a0"])?, library(b, fast, "cos", t, &["%a0"])?);
            b.line(format!("store {t} {cosine}, ptr %a1"));
            sine
        }
        _ => {
            let values = (0..types.len()).map(|i| format!("%a{i}")).collect::<Vec<_>>();
            library(b, fast, plain, t, &values.iter().map(String::as_str).collect::<Vec<_>>())?
        }
    })
}

/// Calls the maths library for each part. Half numbers go through the fast functions, which are more exact than a half can hold.
fn library(b: &mut Body, fast: bool, name: &str, ty: &str, values: &[&str]) -> Result<String, String> {
    const ONE: &str = " exp2 exp exp10 log2 log log10 sin cos tan sinpi cospi tanpi atan asin acos sinh cosh tanh asinh acosh atanh to_linear to_srgb ";
    let count = if ONE.contains(&format!(" {name} ")) { 1 } else if matches!(name, "atan2" | "pow" | "powr") { 2 } else { 0 };
    if count != values.len() {
        return Err(format!("function {name}"));
    }
    let half = vector(ty).1 == "half";
    let prefix = if (fast || half) && !name.starts_with("to_") { "fast_" } else { "" };
    let parts = values.iter().map(|value| b.parts(ty, value)).collect::<Vec<_>>();
    let mut done = Vec::new();
    for i in 0..vector(ty).0 {
        let mut list = Vec::new();
        for value in &parts {
            list.push(format!("float {}", if half { b.v(format!("fpext half {} to float", value[i])) } else { value[i].clone() }));
        }
        let result = b.v(format!("call float @card_{prefix}{name}({})", list.join(", ")));
        done.push(if half { b.v(format!("fptrunc float {result} to half")) } else { result });
    }
    Ok(b.join(ty, &done))
}

/// Functions of whole numbers.
fn integers(base: &str, t: &str, b: &mut Body) -> Result<String, String> {
    let (name, signed) = match base.rsplit_once('.') {
        Some((name, "s")) => (name, true),
        Some((name, "u")) => (name, false),
        _ => (base, false),
    };
    let s = short(t);
    let bits: u32 = vector(t).1.trim_start_matches('i').parse().map_err(|_| format!("function {base}"))?;
    let (u, extend, shift) = if signed { ("s", "sext", "ashr") } else { ("u", "zext", "lshr") };
    let n = |value: i64| number(t, value as f64);
    let call = |b: &mut Body, name: &str, x: &str, y: &str| b.v(format!("call {t} @llvm.{name}.{s}({t} {x}, {t} {y})"));
    Ok(match name {
        "abs" => b.v(format!("call {t} @llvm.abs.{s}({t} %a0, i1 false)")),
        "min" | "max" => call(b, &format!("{u}{name}"), "%a0", "%a1"),
        "min3" | "max3" => {
            let first = call(b, &format!("{u}{}", &name[..3]), "%a0", "%a1");
            call(b, &format!("{u}{}", &name[..3]), &first, "%a2")
        }
        "median3" => {
            let (low, high) = (call(b, &format!("{u}min"), "%a0", "%a1"), call(b, &format!("{u}max"), "%a0", "%a1"));
            let right = call(b, &format!("{u}min"), &high, "%a2");
            call(b, &format!("{u}max"), &low, &right)
        }
        "clamp" => {
            let up = call(b, &format!("{u}max"), "%a0", "%a1");
            call(b, &format!("{u}min"), &up, "%a2")
        }
        "add_sat" => call(b, &format!("{u}add.sat"), "%a0", "%a1"),
        "sub_sat" => call(b, &format!("{u}sub.sat"), "%a0", "%a1"),
        "clz" => b.v(format!("call {t} @llvm.ctlz.{s}({t} %a0, i1 false)")),
        "ctz" => b.v(format!("call {t} @llvm.cttz.{s}({t} %a0, i1 false)")),
        "popcount" => b.v(format!("call {t} @llvm.ctpop.{s}({t} %a0)")),
        "reverse_bits" => b.v(format!("call {t} @llvm.bitreverse.{s}({t} %a0)")),
        "rotate" => b.v(format!("call {t} @llvm.fshl.{s}({t} %a0, {t} %a0, {t} %a1)")),
        "abs_diff" => {
            let (high, low) = (call(b, &format!("{u}max"), "%a0", "%a1"), call(b, &format!("{u}min"), "%a0", "%a1"));
            b.v(format!("sub {t} {high}, {low}"))
        }
        "hadd" | "rhadd" => {
            let same = b.v(format!("{} {t} %a0, %a1", if name == "hadd" { "and" } else { "or" }));
            let other = b.v(format!("xor {t} %a0, %a1"));
            let half = b.v(format!("{shift} {t} {other}, {}", n(1)));
            b.v(format!("{} {t} {same}, {half}", if name == "hadd" { "add" } else { "sub" }))
        }
        "mul_hi" | "mad_hi" | "mad_sat" => {
            let wide = like(t, &format!("i{}", bits * 2));
            let (x, y) = (b.v(format!("{extend} {t} %a0 to {wide}")), b.v(format!("{extend} {t} %a1 to {wide}")));
            let product = b.v(format!("mul {wide} {x}, {y}"));
            if name == "mad_sat" {
                let z = b.v(format!("{extend} {t} %a2 to {wide}"));
                let ws = short(&wide);
                let sum = b.v(format!("call {wide} @llvm.{u}add.sat.{ws}({wide} {product}, {wide} {z})"));
                let (low, high) = if signed { (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1) } else { (0, (1i128 << bits) - 1) };
                let limit = |value: i128| if wide.starts_with('<') { format!("splat ({} {value})", vector(&wide).1) } else { value.to_string() };
                let sum = b.v(format!("call {wide} @llvm.{u}min.{ws}({wide} {sum}, {wide} {})", limit(high)));
                let sum = b.v(format!("call {wide} @llvm.{u}max.{ws}({wide} {sum}, {wide} {})", limit(low)));
                b.v(format!("trunc {wide} {sum} to {t}"))
            } else {
                let half = b.v(format!("lshr {wide} {product}, {}", number(&wide, bits as f64)));
                let high = b.v(format!("trunc {wide} {half} to {t}"));
                if name == "mad_hi" { b.v(format!("add {t} {high}, %a2")) } else { high }
            }
        }
        "mul24" | "mad24" => {
            let mut low = |x: &str| {
                let up = b.v(format!("shl {t} {x}, {}", n(8)));
                b.v(format!("{shift} {t} {up}, {}", n(8)))
            };
            let (x, y) = (low("%a0"), low("%a1"));
            let product = b.v(format!("mul {t} {x}, {y}"));
            if name == "mad24" { b.v(format!("add {t} {product}, %a2")) } else { product }
        }
        "extract_bits" | "insert_bits" => {
            let insert = name == "insert_bits";
            let (at, width) = if insert { ("%a2", "%a3") } else { ("%a1", "%a2") };
            let mut fit = |x: &str| if bits < 32 { b.v(format!("trunc i32 {x} to {}", vector(t).1)) } else if bits > 32 { b.v(format!("zext i32 {x} to i64")) } else { x.to_string() };
            let (at, width) = (fit(at), fit(width));
            let (at, width) = (b.spread(t, &at), b.spread(t, &width));
            let none = b.v(format!("icmp eq {t} {width}, {}", n(0)));
            let rest = b.v(format!("sub {t} {}, {width}", n(bits as i64)));
            let i = like(t, "i1");
            if insert {
                let mask = b.v(format!("lshr {t} {}, {rest}", n(-1)));
                let mask = b.v(format!("shl {t} {mask}, {at}"));
                let mask = b.v(format!("select {i} {none}, {t} {}, {t} {mask}", n(0)));
                let new = b.v(format!("shl {t} %a1, {at}"));
                let new = b.v(format!("and {t} {new}, {mask}"));
                let keep = b.v(format!("xor {t} {mask}, {}", n(-1)));
                let old = b.v(format!("and {t} %a0, {keep}"));
                b.v(format!("or {t} {old}, {new}"))
            } else {
                let up = b.v(format!("sub {t} {rest}, {at}"));
                let value = b.v(format!("shl {t} %a0, {up}"));
                let value = b.v(format!("{shift} {t} {value}, {rest}"));
                b.v(format!("select {i} {none}, {t} {}, {t} {value}", n(0)))
            }
        }
        "any" | "all" => return Err(format!("function {base} of whole numbers")),
        _ => return Err(format!("function {base}")),
    })
}

/// From one kind of number to another. Too big or too small becomes the nearest that fits, "not a number" becomes 0.
fn convert(to: &str, from: &str, result: &str, ty: &str, b: &mut Body) -> String {
    let bits = |ty: &str| match vector(ty).1 {
        "half" => 16,
        "float" => 32,
        "double" => 64,
        one => one[1..].parse::<u32>().unwrap_or(32),
    };
    match (to, from) {
        _ if result == ty => "%a0".into(),
        ("f", "f") => b.v(format!("{} {ty} %a0 to {result}", if bits(result) > bits(ty) { "fpext" } else { "fptrunc" })),
        ("f", _) => b.v(format!("{}itofp {ty} %a0 to {result}", from)),
        (_, "f") if bits(result) == 1 => b.v(format!("fcmp une {ty} %a0, zeroinitializer").replace("zeroinitializer", &number(ty, 0.0))),
        (_, "f") => b.v(format!("call {result} @llvm.fpto{to}i.sat.{}.{}({ty} %a0)", short(result), short(ty))),
        _ if bits(result) == 1 => b.v(format!("icmp ne {ty} %a0, {}", number(ty, 0.0))),
        _ if bits(result) < bits(ty) => b.v(format!("trunc {ty} %a0 to {result}")),
        _ => b.v(format!("{} {ty} %a0 to {result}", if from == "s" { "sext" } else { "zext" })),
    }
}

/// How many bits each part has, and whether below 0 is allowed.
fn packing(base: &str) -> (&'static [u32], bool, bool) {
    let bits: &[u32] = match base {
        _ if base.contains("4x8") => &[8, 8, 8, 8],
        _ if base.contains("2x16") => &[16, 16],
        _ if base.contains("rgb10a2") => &[10, 10, 10, 2],
        _ => &[5, 6, 5],
    };
    (bits, base.contains("snorm"), base.contains("srgb"))
}
fn pack(base: &str, result: &str, ty: &str, b: &mut Body) -> String {
    let (bits, signed, srgb) = packing(base);
    let parts = b.parts(ty, "%a0");
    // 5, 6, 5 has its first part on top
    let mut at = if bits.len() == 3 { 16 } else { 0 };
    let mut all = "0".to_string();
    for (i, (part, &width)) in parts.iter().zip(bits).enumerate() {
        let x = if ty.contains("half") { b.v(format!("fpext half {part} to float")) } else { part.clone() };
        let low = number("float", if signed { -1.0 } else { 0.0 });
        let x = b.v(format!("call float @llvm.maxnum.f32(float {x}, float {low})"));
        let mut x = b.v(format!("call float @llvm.minnum.f32(float {x}, float 1.0)"));
        if srgb && i < 3 {
            x = b.v(format!("call float @card_to_srgb(float {x})"));
        }
        let most = (1u32 << (width - signed as u32)) - 1;
        let x = b.v(format!("fmul float {x}, {}", number("float", most as f64)));
        let x = b.v(format!("call float @llvm.rint.f32(float {x})"));
        let x = b.v(format!("fptosi float {x} to i32"));
        let x = b.v(format!("and i32 {x}, {}", (1u64 << width) - 1));
        if bits.len() == 3 {
            at -= width;
        }
        let x = b.v(format!("shl i32 {x}, {at}"));
        all = b.v(format!("or i32 {all}, {x}"));
        if bits.len() != 3 {
            at += width;
        }
    }
    if result == "i32" { all } else { b.v(format!("trunc i32 {all} to {result}")) }
}
fn unpack(base: &str, result: &str, ty: &str, b: &mut Body) -> String {
    let (bits, signed, srgb) = packing(base);
    let whole = if ty == "i32" { "%a0".to_string() } else { b.v(format!("zext {ty} %a0 to i32")) };
    let mut at = if bits.len() == 3 { 16 } else { 0 };
    let mut parts = Vec::new();
    for (i, &width) in bits.iter().enumerate() {
        if bits.len() == 3 {
            at -= width;
        }
        let x = b.v(format!("shl i32 {whole}, {}", 32 - width - at));
        let x = b.v(format!("{} i32 {x}, {}", if signed { "ashr" } else { "lshr" }, 32 - width));
        if bits.len() != 3 {
            at += width;
        }
        let x = b.v(format!("{} i32 {x} to float", if signed { "sitofp" } else { "uitofp" }));
        let mut x = b.v(format!("fmul float {x}, {}", number("float", 1.0 / ((1u32 << (width - signed as u32)) - 1) as f64)));
        if signed {
            x = b.v(format!("call float @llvm.maxnum.f32(float {x}, float -1.0)"));
        }
        if srgb && i < 3 {
            x = b.v(format!("call float @card_to_linear(float {x})"));
        }
        parts.push(if result.contains("half") { b.v(format!("fptrunc float {x} to half")) } else { x });
    }
    b.join(result, &parts)
}

/// How much a value changes from one pixel to the next: the difference inside a square of 2 x 2 pixels.
fn slope(base: &str, ty: &str, b: &mut Body) -> String {
    let (_, one) = vector(ty);
    let parts = b.parts(ty, "%a0");
    let mut done = Vec::new();
    for part in parts {
        let part = if one == "half" { b.v(format!("fpext half {part} to float")) } else { part };
        let part = b.v(format!("bitcast float {part} to i32"));
        // the other pixel's value: which pixel each of the four looks at, 2 bits each
        let mut way = |from: u32, to: u32| {
            let mut side = |order: u32| {
                let x = b.v(format!("call i32 @llvm.amdgcn.update.dpp.i32(i32 poison, i32 {part}, i32 {order}, i32 15, i32 15, i1 true)"));
                b.v(format!("bitcast i32 {x} to float"))
            };
            let (first, second) = (side(from), side(to));
            let x = b.v(format!("fsub float {second}, {first}"));
            b.v(format!("call float @llvm.amdgcn.wqm.f32(float {x})"))
        };
        let result = match base {
            "dfdx" => way(0b10_10_00_00, 0b11_11_01_01),
            "dfdy" => way(0b01_00_01_00, 0b11_10_11_10),
            _ => {
                let (x, y) = (way(0b10_10_00_00, 0b11_11_01_01), way(0b01_00_01_00, 0b11_10_11_10));
                let (x, y) = (b.v(format!("call float @llvm.fabs.f32(float {x})")), b.v(format!("call float @llvm.fabs.f32(float {y})")));
                b.v(format!("fadd float {x}, {y}"))
            }
        };
        done.push(if one == "half" { b.v(format!("fptrunc float {result} to half")) } else { result });
    }
    b.join(ty, &done)
}

/// Changes of memory that no other thread can get between.
fn atomic(base: &str, result: &str, types: &[&str], b: &mut Body) -> Made {
    let words = base.split('.').collect::<Vec<_>>();
    let (space, what) = (if words[0] == "local" { 3 } else { 1 }, words[1]);
    let signed = words.last() == Some(&"s");
    let float = words.last() == Some(&"f") || matches!(vector(result).1, "float");
    let scope = if space == 3 { "syncscope(\"workgroup\")" } else { "syncscope(\"agent\")" };
    let p = format!("ptr addrspace({space}) %a0");
    let t = types.get(1).copied().unwrap_or(result);
    let align = if t == "i64" { 8 } else { 4 };
    match what {
        "load" => {
            let x = b.v(format!("load atomic {result}, {p} {scope} monotonic, align 4"));
            b.line(format!("ret {result} {x}"));
        }
        "store" => {
            b.line(format!("store atomic {t} %a1, {p} {scope} monotonic, align {align}"));
            b.line("ret void");
        }
        "cmpxchg" => {
            let t = types[2];
            let old = b.v(format!("load {t}, ptr %a1"));
            let both = b.v(format!("cmpxchg {p}, {t} {old}, {t} %a2 {scope} monotonic monotonic"));
            let now = b.v(format!("extractvalue {{ {t}, i1 }} {both}, 0"));
            b.line(format!("store {t} {now}, ptr %a1"));
            b.line(format!("ret {t} {now}"));
        }
        _ => {
            let what = match (what, float, signed) {
                ("xchg" | "add" | "sub" | "and" | "or" | "xor" | "min" | "max", false, true) => what.to_string(),
                ("xchg" | "add" | "sub" | "and" | "or" | "xor", false, _) => what.to_string(),
                ("min" | "max", false, false) => format!("u{what}"),
                ("xchg", true, _) => what.to_string(),
                ("add" | "sub" | "min" | "max", true, _) => format!("f{what}"),
                _ => return Err(format!("atomic function {base}")),
            };
            let x = b.v(format!("atomicrmw {what} {p}, {t} %a1 {scope} monotonic"));
            b.line(if result == "void" { "ret void".into() } else { format!("ret {result} {x}") });
        }
    }
    Ok(())
}

/// The eight words that describe a texture to the card, or the four of a sampler or a buffer.
fn described(b: &mut Body, space: u32, value: &str, words: u32) -> String {
    let place = if space == 4 { value.to_string() } else { b.v(format!("addrspacecast ptr addrspace({space}) {value} to ptr addrspace(4)")) };
    b.v(format!("load <{words} x i32>, ptr addrspace(4) {place}, align 16, !invariant.load !900000"))
}

fn texture(base: &str, result: &str, types: &[&str], kind: Kind, b: &mut Body) -> Made {
    if base.starts_with("get_null_") {
        b.line(format!("ret {result} null"));
        return Ok(());
    }
    if base.starts_with("is_null_") {
        let x = b.v("icmp eq ptr addrspace(1) %a0, null");
        b.line(format!("ret i1 {x}"));
        return Ok(());
    }
    let (what, form) = base.split_once("_texture_").or_else(|| base.split_once("_depth_")).ok_or("a texture function without a form")?;
    let form = form.split('.').next().unwrap();
    let (form, grad) = form.strip_suffix("_grad").map_or((form, false), |form| (form, true));
    let (form, array) = form.strip_suffix("_array").map_or((form, false), |form| (form, true));
    let (form, many) = form.strip_suffix("_ms").map_or((form, false), |form| (form, true));
    let depth = base.contains("_depth_");
    let cube = form == "cube";
    let size = match form {
        "1d" => 1,
        "2d" | "cube" => 2,
        "3d" => 3,
        "buffer_1d" => return texture_buffer(what, result, types, b),
        _ => return Err(format!("texture {form}")),
    };
    let dim = match (form, array, many) {
        ("2d", false, true) => "2dmsaa".to_string(),
        ("2d", true, true) => "2darraymsaa".to_string(),
        ("cube", ..) => "cube".to_string(),
        (_, true, _) => format!("{form}array"),
        _ => form.to_string(),
    };
    let image = described(b, 1, "%a0", 8);
    if let Some(what) = what.strip_prefix("get_") {
        let level = types.get(1).map_or("0".to_string(), |ty| if *ty == "i32" { "%a1".into() } else { b.v(format!("zext {ty} %a1 to i32")) });
        if what == "num_samples" {
            let word = b.v(format!("extractelement <8 x i32> {image}, i32 3"));
            let word = b.v(format!("lshr i32 {word}, 16"));
            let word = b.v(format!("and i32 {word}, 15"));
            let word = b.v(format!("shl i32 1, {word}"));
            b.line(format!("ret i32 {word}"));
            return Ok(());
        }
        let part = match what {
            "width" => 0,
            "height" => 1,
            "depth" | "array_size" => 2,
            "num_mip_levels" => 3,
            _ => return Err(format!("texture function {base}")),
        };
        // the card counts the faces of cubes as layers; LLVM calls its answer numbers with a point
        let all = b.v(format!("call <4 x float> @llvm.amdgcn.image.getresinfo.{dim}.v4f32.i32(i32 15, i32 {level}, <8 x i32> {image}, i32 0, i32 0)"));
        let all = b.v(format!("bitcast <4 x float> {all} to <4 x i32>"));
        let part = if what == "array_size" && form == "1d" { 1 } else { part };
        let mut x = b.v(format!("extractelement <4 x i32> {all}, i32 {part}"));
        if what == "array_size" && cube {
            x = b.v(format!("udiv i32 {x}, 6"));
        }
        b.line(format!("ret i32 {x}"));
        return Ok(());
    }

    let mut next = 1;
    let mut take = || {
        next += 1;
        (types.get(next - 1).copied().unwrap_or("i32"), format!("%a{}", next - 1))
    };
    let whole = |b: &mut Body, (ty, value): (&str, String)| -> Vec<String> {
        let parts = b.parts(ty, &value);
        let one = vector(ty).1;
        parts.into_iter().map(|part| if one == "i32" { part } else { b.v(format!("zext {one} {part} to i32")) }).collect()
    };
    if what == "read" || what == "write" {
        if depth {
            take(); // always 1
        }
        let mut place = whole(b, take());
        if cube || array {
            place.extend(whole(b, take()));
            if cube && array {
                // face, then number of the cube
                let more = whole(b, take());
                let first = b.v(format!("mul i32 {}, 6", more[0]));
                let face = place.pop().unwrap();
                place.push(b.v(format!("add i32 {first}, {face}")));
            }
        }
        let value = (what == "write").then(&mut take);
        place.extend(whole(b, take())); // level, or number of the sample
        let mip = if many { "" } else { ".mip" };
        let list = place.iter().map(|part| format!("i32 {part}")).collect::<Vec<_>>().join(", ");
        if let Some((ty, value)) = value {
            let (ty, value) = data(b, ty, value);
            b.line(format!("call void @llvm.amdgcn.image.store{mip}.{dim}.{}.i32({ty} {value}, i32 15, {list}, <8 x i32> {image}, i32 0, i32 0)", short(&ty)));
            b.line("ret void");
            return Ok(());
        }
        return give(b, result, depth, |b, ty, mask| b.v(format!("call {ty} @llvm.amdgcn.image.load{mip}.{dim}.{}.i32(i32 {mask}, {list}, <8 x i32> {image}, i32 0, i32 0)", short(ty))));
    }

    let (gather, compare) = (what.starts_with("gather"), what.ends_with("_compare"));
    if !gather && !what.starts_with("sample") {
        return Err(format!("texture function {base}"));
    }
    let (_, sampler) = take();
    let space = types[1].contains("(4)").then_some(4).unwrap_or(1);
    let sampler = described(b, space, &sampler, 4);
    if depth {
        take();
    }
    let (ty, value) = take();
    let mut place = b.parts(ty, &value);
    let mut layer = array.then(|| take());
    let reference = compare.then(|| take().1);
    let slopes = if grad { [take(), take()].iter().flat_map(|(ty, value)| b.parts(ty, value)).collect::<Vec<_>>() } else { Vec::new() };
    if cube {
        if grad {
            return Err("a cube with given slopes".into());
        }
        let list = format!("float {}, float {}, float {}", place[0], place[1], place[2]);
        let [s, t, most, face] = ["cubesc", "cubetc", "cubema", "cubeid"].map(|part| b.v(format!("call float @llvm.amdgcn.{part}({list})")));
        let most = b.v(format!("call float @llvm.fabs.f32(float {most})"));
        let turn = b.v(format!("fdiv fast float 1.0, {most}"));
        let mut side = |x: &str| {
            let x = b.v(format!("fmul float {x}, {turn}"));
            b.v(format!("fadd float {x}, 1.5"))
        };
        place = vec![side(&s), side(&t), face];
        if let Some(layer) = layer.take() {
            // cube number x 8 + face
            let layer = whole(b, layer);
            let layer = b.v(format!("uitofp i32 {} to float", layer[0]));
            let layer = b.v(format!("fmul float {layer}, 8.0"));
            place[2] = b.v(format!("fadd float {layer}, {}", place[2]));
        }
    }
    if let Some(layer) = layer {
        let layer = whole(b, layer);
        place.push(b.v(format!("uitofp i32 {} to float", layer[0])));
    }
    let least_given = grad.then(|| take().1);
    let mut offset = None;
    if !cube {
        let (_, used) = take();
        let parts = whole(b, take());
        let mut packed = "0".to_string();
        for (i, part) in parts.iter().enumerate() {
            let x = b.v(format!("and i32 {part}, 63"));
            let x = b.v(format!("shl i32 {x}, {}", i * 8));
            packed = b.v(format!("or i32 {packed}, {x}"));
        }
        offset = Some(b.v(format!("select i1 {used}, i32 {packed}, i32 0")));
    }
    let places = place.iter().map(|part| format!("float {part}")).collect::<Vec<_>>().join(", ");
    let _ = size;
    let (c, z) = if compare { (".c", format!("float {}, ", reference.unwrap())) } else { ("", String::new()) };
    let call = |b: &mut Body, name: &str, before: &str, after: &str, more: &str, ty: &str, mask: &str| {
        // with and without an offset: the one that isn't needed falls away later
        let one = |b: &mut Body, o: &str, first: &str| {
            b.v(format!("call {ty} @llvm.amdgcn.image.{name}{o}.{dim}.{}{more}.f32(i32 {mask}, {first}{before}{places}{after}, <8 x i32> {image}, <4 x i32> {sampler}, i1 false, i32 0, i32 0)", short(ty)))
        };
        match &offset {
            None => one(b, "", ""),
            Some(offset) => {
                b.count += 1;
                let n = b.count;
                let zero = b.v(format!("icmp eq i32 {offset}, 0"));
                b.line(format!("br i1 {zero}, label %plain{n}, label %moved{n}"));
                b.label(&format!("plain{n}"));
                let x = one(b, "", "");
                b.line(format!("br label %both{n}"));
                b.label(&format!("moved{n}"));
                let y = one(b, ".o", &format!("i32 {offset}, "));
                b.line(format!("br label %both{n}"));
                b.label(&format!("both{n}"));
                b.v(format!("phi {ty} [ {x}, %plain{n} ], [ {y}, %moved{n} ]"))
            }
        }
    };
    if gather {
        let part = if depth || compare { "0".to_string() } else { take().1 };
        return give(b, result, false, |b, ty, _| {
            // which colour is asked for must stand in the instruction itself
            if part == "0" {
                return call(b, &format!("gather4{c}.lz"), &z, "", "", ty, "1");
            }
            b.count += 1;
            let n = b.count;
            b.line(format!("switch i32 {part}, label %colour{n}.0 [ i32 1, label %colour{n}.1 i32 2, label %colour{n}.2 i32 3, label %colour{n}.3 ]"));
            let mut all = Vec::new();
            for i in 0..4 {
                b.label(&format!("colour{n}.{i}"));
                let x = call(b, &format!("gather4{c}.lz"), &z, "", "", ty, &format!("{}", 1 << i));
                b.line(format!("br label %from{n}.{i}"));
                b.label(&format!("from{n}.{i}"));
                b.line(format!("br label %colours{n}"));
                all.push(format!("[ {x}, %from{n}.{i} ]"));
            }
            b.label(&format!("colours{n}"));
            b.v(format!("phi {ty} {}", all.join(", ")))
        });
    }
    if grad {
        let list = slopes.iter().map(|part| format!("float {part}, ")).collect::<String>();
        let least = least_given.unwrap();
        return give(b, result, depth || compare, |b, ty, mask| call(b, &format!("sample{c}.d.cl"), &format!("{z}{list}"), &format!(", float {least}"), ".f32", ty, mask));
    }
    let (is_level, level, least) = (take().1, take().1, take().1);
    give(b, result, depth || compare, |b, ty, mask| {
        b.count += 1;
        let n = b.count;
        b.line(format!("br i1 {is_level}, label %level{n}, label %own{n}"));
        b.label(&format!("level{n}"));
        let x = call(b, &format!("sample{c}.l"), &z, &format!(", float {level}"), "", ty, mask);
        b.line(format!("br label %fromlevel{n}"));
        b.label(&format!("fromlevel{n}"));
        b.line(format!("br label %done{n}"));
        b.label(&format!("own{n}"));
        let y = if kind == Kind::Fragment {
            // the card finds the level itself; a wish to move it, or a least level, costs more
            let plain = b.v(format!("fcmp oeq float {level}, 0.0"));
            let free = b.v(format!("fcmp ole float {least}, 0.0"));
            let easy = b.v(format!("and i1 {plain}, {free}"));
            b.line(format!("br i1 {easy}, label %easy{n}, label %hard{n}"));
            b.label(&format!("easy{n}"));
            let x = call(b, &format!("sample{c}"), &z, "", "", ty, mask);
            b.line(format!("br label %fromeasy{n}"));
            b.label(&format!("fromeasy{n}"));
            b.line(format!("br label %eitherway{n}"));
            b.label(&format!("hard{n}"));
            let y = call(b, &format!("sample{c}.b.cl"), &format!("float {level}, {z}"), &format!(", float {least}"), ".f32", ty, mask);
            b.line(format!("br label %fromhard{n}"));
            b.label(&format!("fromhard{n}"));
            b.line(format!("br label %eitherway{n}"));
            b.label(&format!("eitherway{n}"));
            b.v(format!("phi {ty} [ {x}, %fromeasy{n} ], [ {y}, %fromhard{n} ]"))
        } else {
            call(b, &format!("sample{c}.lz"), &z, "", "", ty, mask)
        };
        b.line(format!("br label %fromown{n}"));
        b.label(&format!("fromown{n}"));
        b.line(format!("br label %done{n}"));
        b.label(&format!("done{n}"));
        b.v(format!("phi {ty} [ {x}, %fromlevel{n} ], [ {y}, %fromown{n} ]"))
    })
}

/// The card reads and writes whole numbers of textures in 32 bits.
fn data(b: &mut Body, ty: &str, value: String) -> (String, String) {
    if !vector(ty).1.starts_with('i') {
        return (ty.to_string(), value);
    }
    let (wide, float) = (like(ty, "i32"), like(ty, "float"));
    let value = if wide == ty { value } else { b.v(format!("zext {ty} {value} to {wide}")) };
    let value = b.v(format!("bitcast {wide} {value} to {float}"));
    (float, value)
}

/// Gives back what was read, as `{ colours, there is something }`.
fn give(b: &mut Body, result: &str, one: bool, read: impl FnOnce(&mut Body, &str, &str) -> String) -> Made {
    let inner = crate::air::split(&result[1..result.len() - 1])[0].to_string();
    let wide = if vector(&inner).1 == "i16" { like(&inner, "i32") } else { inner.clone() };
    let mut x = read(b, &wide, if one || !inner.starts_with('<') { "1" } else { "15" });
    if wide != inner {
        x = b.v(format!("trunc {wide} {x} to {inner}"));
    }
    let x = b.v(format!("insertvalue {result} poison, {inner} {x}, 0"));
    let x = b.v(format!("insertvalue {result} {x}, i8 1, 1"));
    b.line(format!("ret {result} {x}"));
    Ok(())
}

/// A texture that is really a buffer with a form.
fn texture_buffer(what: &str, result: &str, types: &[&str], b: &mut Body) -> Made {
    let buffer = described(b, 1, "%a0", 4);
    let at = match types.get(1) {
        Some(&"i16") => b.v("zext i16 %a1 to i32"),
        _ => "%a1".into(),
    };
    match what {
        "get_width" => {
            let x = b.v(format!("extractelement <4 x i32> {buffer}, i32 2"));
            b.line(format!("ret i32 {x}"));
            Ok(())
        }
        "read" => give(b, result, false, |b, ty, _| b.v(format!("call {ty} @llvm.amdgcn.struct.buffer.load.format.{}(<4 x i32> {buffer}, i32 {at}, i32 0, i32 0, i32 0)", short(ty)))),
        "write" => {
            let (ty, value) = data(b, types[2], "%a2".into());
            b.line(format!("call void @llvm.amdgcn.struct.buffer.store.format.{}({ty} {value}, <4 x i32> {buffer}, i32 {at}, i32 0, i32 0, i32 0)", short(&ty)));
            b.line("ret void");
            Ok(())
        }
        _ => Err(format!("{what} of a texture that is a buffer")),
    }
}
