//! From Apple's compiled shader to code for the card.
use crate::{air, entry, functions, llvm};
use std::collections::BTreeSet;
use std::sync::OnceLock;

static LIBRARY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/card.bc"));

#[derive(Clone, Debug, Default)]
pub struct Settings {
    /// Where the values of a vertex stand. None: as `entry::natural` says.
    pub attributes: Option<Vec<entry::Attribute>>,
    /// What the function constants are: 0 for none set, 1 for all 1, and from 2 on some mix.
    pub constant: i64,
}

/// Finished code. The first `text` bytes are instructions, then come constants.
#[derive(Clone, Debug)]
pub struct Code {
    pub shader: air::Shader,
    pub bytes: Vec<u8>,
    pub text: usize,
    /// Addresses to fill in where the code lies in the end: at which byte, how far from the start, and whether it is the upper half.
    pub addresses: Vec<(usize, u64, bool)>,
    /// What the driver must write into the card's registers for this shader.
    pub registers: Vec<(u32, u32)>,
    pub links: entry::Links,
    pub attributes: Vec<entry::Attribute>,
    /// The shader can give up a pixel, and it wants depth to be tested before it runs.
    pub discards: bool,
    pub early: bool,
}

fn layout() -> &'static str {
    static LINE: OnceLock<String> = OnceLock::new();
    LINE.get_or_init(|| llvm::text(LIBRARY).expect("our own library").lines().find(|line| line.starts_with("target datalayout")).expect("a layout").to_string())
}

/// Apple writes a fixed sampler as one number of 64 bits. In the card's own four words:
pub fn sampler(state: u64) -> [u32; 4] {
    let bits = |at: u32, n: u32| (state >> at) as u32 & ((1 << n) - 1);
    // Apple: 0 in the edge (0), the last pixel (1), over again (2), mirrored (3), a border's colour (4)
    let side = |at| match bits(at, 3) {
        1 => 2,
        2 => 0,
        3 => 1,
        _ => 6,
    };
    let free = bits(15, 1);
    let most = bits(20, 4) + 1;
    let step = if most >= 16 { 4 } else { most.ilog2() };
    let level = |at| (crate::half::to(bits(at, 16) as u16).clamp(0.0, 15.99) * 256.0) as u32;
    let compare = match bits(16, 4) {
        // Apple: less 1, less or equal 2, greater 3, greater or equal 4, equal 5, not equal 6, always 7, never 8
        1 => 1,
        2 => 3,
        3 => 4,
        4 => 6,
        5 => 2,
        6 => 5,
        7 => 7,
        _ => 0,
    };
    let filter = |at| bits(at, 2).min(1) | if step > 0 { 2 } else { 0 };
    let zfilter = bits(9, 2).min(1) + 1;
    [
        side(0) | side(3) << 3 | side(6) << 6 | step << 9 | compare << 12 | free << 15,
        level(24) | level(40) << 12,
        filter(9) << 20 | filter(11) << 22 | zfilter << 24 | bits(13, 2) << 26,
        0,
    ]
}

/// What `Settings::constant` makes of the constant with this name: 0 and 1 are the same for all, anything else mixes them.
fn chosen(name: &str, ty: &str, constant: i64) -> String {
    if constant & !1 == 0 {
        return number(ty, constant);
    }
    let mut mixed = constant as u64;
    let mut next = || {
        mixed = name.bytes().fold(mixed.wrapping_add(1), |all, byte| (all ^ byte as u64).wrapping_mul(0x100_0000_01b3)).rotate_left(29);
        mixed
    };
    match ty {
        // many switches in one value
        _ if ty.starts_with('<') && ty.ends_with("i32>") => format!("<{}>", (0..functions::vector(ty).0).map(|_| format!("i32 {}", next() as u32 as i32)).collect::<Vec<_>>().join(", ")),
        "i1" | "i8" => number(ty, next() as i64 & 1),
        _ => number(ty, next() as i64 & 3),
    }
}

/// A whole number written as a value of some type.
fn number(ty: &str, value: i64) -> String {
    match ty {
        _ if ty.starts_with('<') => {
            let (n, one) = functions::vector(ty);
            format!("<{}>", vec![format!("{one} {}", number(one, value)); n].join(", "))
        }
        "float" => format!("{value}.0"),
        "half" => format!("0xH{:04X}", crate::half::from(value as f32)),
        _ if ty.starts_with('i') => value.to_string(),
        _ => "zeroinitializer".into(),
    }
}

/// Rewrites Apple's text for another kind of processor. `card`: also moves constants and private memory to where the card has them.
fn rewrite(text: &str, card: bool, constant: i64) -> String {
    let mut done = String::with_capacity(text.len() + text.len() / 4);
    for line in text.lines() {
        // named notes speak only to Apple; texture and sampler types etc. stay
        if line.starts_with("target ") || line.starts_with("source_filename") || line.starts_with("!llvm.") || line.starts_with("!air.") || line.starts_with("@llvm.compiler.used") || line.starts_with("@llvm.used") {
            continue;
        }
        if line.contains("@llvm.lifetime.") || line.contains("@llvm.experimental.noalias.scope.decl") || line.contains("@llvm.assume") {
            continue;
        }
        if let Some(rest) = line.strip_prefix("attributes #") {
            let number = rest.split(' ').next().unwrap_or("0");
            let more = if rest.contains(" convergent") { " convergent" } else { "" };
            done.push_str(&format!("attributes #{number} = {{ nounwind{more} }}\n"));
            continue;
        }
        let mut line = if card { line.replace("addrspace(2)", "addrspace(4)").replace(".p2.", ".p4.") } else { line.to_string() };
        if line.starts_with('@') {
            line = line.replace(" externally_initialized", "");
            if line.contains("__air_sampler_state") {
                let state = line.split("i64 ").find_map(|word| word.split([',', ']', ' ']).next()?.parse::<i64>().ok()).unwrap_or(0);
                let words = sampler(state as u64).map(|word| format!("i32 {word}")).join(", ");
                let space = if card { 4 } else { 2 };
                line = format!("{} = internal addrspace({space}) constant [4 x i32] [{words}], align 16", line.split(" = ").next().unwrap());
            } else if line.contains(" addrspace(3) global ") {
                // memory of a group starts with anything
                let start = line.find(" global ").unwrap() + 8;
                let ty = air::take_type(&line[start..]).0.len();
                let rest = air::split(&line[start + ty..]).get(1).map_or(String::new(), |rest| format!(", {rest}"));
                line = format!("{} poison{rest}", &line[..start + ty]);
            } else if line.contains("MTL_FC_INIT") {
                // a constant that the program sets when it makes the pipeline
                line = line.replacen(" undef", &format!(" {}", chosen(line.split(" = ").next().unwrap(), air::take_type(&line[line.find(" constant ").map_or(0, |at| at + 10)..]).0, constant)), 1);
            } else if line.contains(" addrspace(") && line.contains(" global ") {
                // gets its value from the start function
                line = line.replacen(" undef", " zeroinitializer", 1);
            } else if line.contains(" external ") {
                line = line.replace(" external ", " internal ");
                let start = line.find(" constant ").map(|at| at + 10).or_else(|| line.find(" global ").map(|at| at + 8));
                if let Some(start) = start {
                    let ty = air::take_type(&line[start..]).0.to_string();
                    let value = chosen(line.split(" = ").next().unwrap(), &ty, constant);
                    line.insert_str(start + ty.len(), &format!(" {value}"));
                }
            }
        }
        if line.starts_with("declare i1 @air.is_function_constant_defined(") {
            let space = if card { 4 } else { 2 };
            line = format!("define internal i1 @air.is_function_constant_defined(ptr addrspace({space}) %a) #0 {{\n  ret i1 {}\n}}", constant != 0);
        }
        if !card && !line.contains(" atomic ") && line.starts_with("  ") && (line.contains(" = load ") || line.trim_start().starts_with("store ")) {
            // this PC would stop at places that aren't even; the card doesn't
            if let Some(at) = line.find(", align ") {
                let end = line[at + 8..].find(|c: char| !c.is_ascii_digit()).map_or(line.len(), |n| at + 8 + n);
                line.replace_range(at + 8..end, "1");
            }
        }
        if card {
            // Apple's "fast" also promises that no number is infinite. Many a shader asks about that all the same
            line = line.replace(" fast ", " reassoc nsz arcp contract afn ");
            if let Some((name, rest)) = line.trim_start().split_once(" = alloca ") {
                let private = format!("%private.{}", name.trim_start_matches('%').trim_matches('"'));
                let private = if name.contains('"') { format!("%\"{}\"", &private[1..]) } else { private };
                done.push_str(&format!("  {private} = alloca {rest}, addrspace(5)\n  {name} = addrspacecast ptr addrspace(5) {private} to ptr\n"));
                continue;
            }
        }
        done.push_str(&line);
        done.push('\n');
    }
    done
}

/// One line "declare": result, name, types.
pub fn declared(line: &str) -> Option<(String, &str, Vec<String>)> {
    let rest = line.strip_prefix("declare ")?;
    let at = rest.find('@')?;
    let open = at + rest[at..].find('(')?;
    let name = rest[at + 1..open].trim_matches('"');
    let mut depth = 0;
    let close = open + rest[open..].char_indices().find(|&(_, c)| {
        depth += (c == '(') as i32 - (c == ')') as i32;
        depth == 0
    })?.0;
    let mut result = rest[..at].trim();
    // words before the type: "zeroext", "noundef"...
    while let Some((word, more)) = result.split_once(' ') {
        if word.starts_with(['<', '{', '[', 'i']) && !word.starts_with("inreg") || matches!(word, "ptr" | "void" | "float" | "half" | "double") {
            break;
        }
        result = more;
    }
    let result = air::take_type(result).0.to_string();
    Some((result, name, air::split(&rest[open + 1..close]).into_iter().map(|part| air::take_type(part).0.to_string()).collect()))
}

/// What the switches in the notes are, once the start functions have run. `text` is already rewritten.
fn switches(whole: &str, text: &str) -> Result<air::Switches, String> {
    let names = air::switches(whole);
    if names.is_empty() {
        return Ok(air::Switches::new());
    }
    let mut asked = text.replace("declare i8 @air.normalize_function_constant_predicate.i8(i8)", "define internal i8 @air.normalize_function_constant_predicate.i8(i8 %a) {\n  ret i8 %a\n}\n;");
    let space = if text.contains(" addrspace(4) ") { 4 } else { 2 };
    for (i, (name, ty)) in names.iter().enumerate() {
        asked.push_str(&format!("define {ty} @switch.{i}() {{\n  %x = load {ty}, ptr addrspace({space}) {name}\n  ret {ty} %x\n}}\n"));
    }
    let done = llvm::improve(&asked, "always-inline,function(sroa,instsimplify),globalopt,function(sroa,instsimplify)")?;
    let mut all = air::Switches::new();
    for (i, (name, _)) in names.iter().enumerate() {
        let sign = format!(" @switch.{i}()");
        let value = done.lines().skip_while(|line| !(line.starts_with("define") && line.contains(&sign))).find_map(|line| line.trim().strip_prefix("ret ")?.split(' ').nth(1)?.parse().ok());
        all.insert(name.trim_matches(['@', '"']).to_string(), value.ok_or_else(|| format!("a switch that could not be worked out beforehand ({name})"))?);
    }
    Ok(all)
}

/// All of a shader for the card, as text.
pub fn text(bitcode: &[u8], settings: &Settings) -> Result<(String, air::Shader, entry::Links, Vec<entry::Attribute>), String> {
    text_of(&llvm::text(bitcode)?, settings)
}
fn text_of(whole: &str, settings: &Settings) -> Result<(String, air::Shader, entry::Links, Vec<entry::Attribute>), String> {
    let text = rewrite(whole, true, settings.constant);
    let shader = air::read(&whole.replace("addrspace(2)", "addrspace(4)"), &switches(whole, &text)?)?;
    let attributes = settings.attributes.clone().unwrap_or_else(|| entry::natural(&shader));
    let (entry, links) = entry::write(&shader, &attributes)?;
    let mut done = format!("target triple = \"{}\"\n{}\n", llvm::CARD.triple, layout());
    let mut library = BTreeSet::new();
    for line in text.lines() {
        if let Some((result, name, types)) = declared(line).filter(|(_, name, _)| name.starts_with("air.")) {
            let mut body = functions::Body::default();
            functions::write(name, &result, &types.iter().map(String::as_str).collect::<Vec<_>>(), shader.kind, &mut body).map_err(|e| format!("{e} ({name})"))?;
            let list = types.iter().enumerate().map(|(i, ty)| format!("{ty} %a{i}")).collect::<Vec<_>>().join(", ");
            done.push_str(&format!("define internal {result} @{name}({list}) #900001 {{\n{}}}\n", body.text));
            for call in body.text.split("@card_").skip(1) {
                let (name, rest) = call.split_once('(').unwrap();
                library.insert((name.to_string(), rest[..rest.find(')').unwrap()].matches("float").count()));
            }
        } else if line.starts_with("define") {
            // the shader's own functions all go into one
            let at = line.find(" local_unnamed_addr").or_else(|| line.rfind(" #")).or_else(|| line.rfind(" {")).unwrap();
            let end = line.rfind('{').unwrap();
            let head = line[..at].replacen("define ", "define internal ", 1).replace("internal internal", "internal").replace("internal linkonce_odr", "internal").replace("internal hidden", "internal").replace("internal weak_odr", "internal");
            done.push_str(&format!("{head} #900001 {}\n", &line[end..]));
        } else {
            done.push_str(line);
            done.push('\n');
        }
    }
    for (name, count) in library {
        done.push_str(&format!("declare float @card_{name}({})\n", vec!["float"; count].join(", ")));
    }
    done.push_str(&entry);
    done.push_str(
        "attributes #900000 = { nounwind convergent \"InitialPSInputAddr\"=\"0\" \"amdgpu-flat-work-group-size\"=\"1,1024\" \"denormal-fp-math-f32\"=\"preserve-sign,preserve-sign\" }\n\
         attributes #900001 = { nounwind convergent alwaysinline \"denormal-fp-math-f32\"=\"preserve-sign,preserve-sign\" }\n!900000 = !{}\n",
    );
    Ok((done, shader, links, attributes))
}

/// The functions that run once before the shader, and set its constants.
pub fn starts(text: &str) -> Vec<&str> {
    let line = text.lines().find(|line| line.starts_with("@llvm.global_ctors")).unwrap_or("");
    line.split("{ i32 ").skip(1).filter_map(|one| one.split("ptr ").nth(1)?.split(',').next()).filter(|name| name.starts_with('@')).collect()
}

pub fn card(bitcode: &[u8], settings: &Settings) -> Result<Code, String> {
    card_of(&llvm::text(bitcode)?, settings)
}
/// The same from a shader's text.
pub fn card_of(whole: &str, settings: &Settings) -> Result<Code, String> {
    let discards = whole.lines().any(|line| line.contains("call ") && line.contains("@air.discard_fragment"));
    let early = whole.contains("\"early_fragment_tests\"") || whole.contains("air.early_fragment_tests");
    let (text, shader, links, attributes) = text_of(whole, settings)?;
    let object = llvm::compile(&llvm::CARD, &text, Some(LIBRARY), "always-inline,function(sroa,instsimplify),globalopt,default<O2>").inspect_err(|_| {
        if let Some(path) = std::env::var_os("SHADER_BAD") {
            let _ = std::fs::write(path, &text);
        }
    })?;
    let (bytes, text, registers, addresses) = join(&object)?;
    Ok(Code { shader, bytes, text, addresses, registers, links, attributes, discards, early })
}

/// Text for this PC, to compare with: Apple's functions stay calls, and nothing may be made less exact.
pub fn plain(bitcode: &[u8], constant: i64) -> Result<(String, air::Shader), String> {
    let whole = llvm::text(bitcode)?;
    let text = rewrite(&whole, false, constant);
    let shader = air::read(&whole, &switches(&whole, &text)?)?;
    Ok((text, shader))
}

/// Takes an object file apart: instructions, then constants, with the distances between them filled in.
#[allow(clippy::type_complexity)]
fn join(object: &[u8]) -> Result<(Vec<u8>, usize, Vec<(u32, u32)>, Vec<(usize, u64, bool)>), String> {
    let n = |at: usize, size: usize| object.get(at..at + size).map_or(0, |b| b.iter().rev().fold(0u64, |all, &b| all << 8 | b as u64)) as usize;
    let (table, count, names) = (n(40, 8), n(60, 2), n(62, 2));
    let head = |i: usize| table + i * 64;
    let word = |at: usize| object[at..].split(|&b| b == 0).next().map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
    let names = n(head(names) + 24, 8);
    let section = |i: usize| (word(names + n(head(i), 4)), n(head(i) + 4, 4), n(head(i) + 24, 8), n(head(i) + 32, 8), n(head(i) + 48, 8).max(1));
    let (mut bytes, mut places, mut text, mut registers) = (Vec::new(), vec![None; count], 0, Vec::new());
    let mut addresses = Vec::new();
    for (i, place) in places.iter_mut().enumerate() {
        let (name, _, at, size, _) = section(i);
        if name == ".text" {
            bytes.extend_from_slice(&object[at..at + size]);
            *place = Some(0);
            text = size;
        } else if name == ".AMDGPU.config" {
            registers = object[at..at + size].chunks_exact(8).map(|pair| (u32::from_le_bytes(pair[..4].try_into().unwrap()), u32::from_le_bytes(pair[4..].try_into().unwrap()))).collect();
        }
    }
    for i in 0..count {
        let (name, _, at, size, align) = section(i);
        if name.starts_with(".rodata") {
            bytes.resize(bytes.len().next_multiple_of(align.max(4)), 0);
            places[i] = Some(bytes.len());
            bytes.extend_from_slice(&object[at..at + size]);
        }
    }
    for i in 0..count {
        let (name, kind, at, size, _) = section(i);
        let into = n(head(i) + 44, 4);
        // 9: distances with the first part in place, 4: with it in the list
        if !matches!(kind, 4 | 9) || places.get(into).copied().flatten().is_none() {
            continue;
        }
        let symbols = section(n(head(i) + 40, 4)).2;
        let base = places[into].unwrap();
        for entry in (at..at + size).step_by(if kind == 4 { 24 } else { 16 }) {
            let (place, info) = (base + n(entry, 8), n(entry + 8, 8));
            let symbol = symbols + (info >> 32) * 24;
            let target = places.get(n(symbol + 6, 2)).copied().flatten().ok_or_else(|| format!("{name} needs a part that is put in later: {}", word(section(n(head(n(head(i) + 40, 4)) + 40, 4)).2 + n(symbol, 4))))? + n(symbol + 8, 8);
            let more = if kind == 4 { n(entry + 16, 8) as i64 } else { i32::from_le_bytes(bytes[place..place + 4].try_into().unwrap()) as i64 };
            let far = target as i64 + more - place as i64;
            let value = match info & 0xffff_ffff {
                4 | 10 => far as u32,
                11 => (far >> 32) as u32,
                kind @ (1 | 2) => {
                    addresses.push((place, target as u64 + if kind == 1 { more as u32 as u64 } else { 0 }, kind == 2));
                    0
                }
                other => return Err(format!("a distance of kind {other}")),
            };
            bytes[place..place + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    Ok((bytes, text, registers, addresses))
}
