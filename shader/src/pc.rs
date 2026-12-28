//! The right numbers: the same shader on this PC's processor. Apple's built-in functions are done here a second time, in double
//! precision and without a look at the ones for the card, so that a mistake there shows.
use crate::air::{self, Shader};
use crate::functions::vector;
use crate::{half, llvm, texture, translate};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};

struct Called {
    name: String,
    /// "clamp", "convert.s"..., the name without types.
    base: String,
    types: Vec<String>,
    result: String,
    fast: bool,
}
pub struct Program {
    run: extern "C" fn(*const u8, *mut u8),
    called: Vec<Called>,
    pub shader: Shader,
    filled: bool,
}
/// Bytes for each value that goes in or comes out.
pub const ROOM: usize = 64;

/// Threads that wait for each other. One runs at a time, always in the same order.
struct Group {
    state: Mutex<State>,
    wake: Condvar,
}
struct State {
    turn: usize,
    /// 0: can run, 1: waits for the others, 2: is done.
    kind: Vec<u8>,
    given: Vec<Option<(u32, [f32; 3])>>,
    seen: Vec<Option<(u32, [f32; 3])>>,
}
impl Group {
    fn new(count: usize) -> Group {
        Group { state: Mutex::new(State { turn: 0, kind: vec![0; count], given: vec![None; count], seen: vec![None; count] }), wake: Condvar::new() }
    }
    fn start(&self, me: usize) {
        let state = self.state.lock().unwrap();
        drop(self.wake.wait_while(state, |state| state.turn != me).unwrap());
    }
    fn next(&self, state: &mut State) {
        let count = state.kind.len();
        if let Some(i) = (0..count).find(|&i| state.kind[i] == 0) {
            state.turn = i;
        } else {
            // everybody is here: go on together
            state.seen = std::mem::replace(&mut state.given, vec![None; count]);
            state.kind.iter_mut().filter(|kind| **kind == 1).for_each(|kind| *kind = 0);
            state.turn = state.kind.iter().position(|&kind| kind == 0).unwrap_or(count);
        }
        self.wake.notify_all();
    }
    fn meet(&self, me: usize, what: u32, value: [f32; 3]) -> Vec<Option<(u32, [f32; 3])>> {
        let mut state = self.state.lock().unwrap();
        state.given[me] = Some((what, value));
        state.kind[me] = 1;
        self.next(&mut state);
        let state = self.wake.wait_while(state, |state| state.turn != me).unwrap();
        state.seen.clone()
    }
    fn end(&self, me: usize) {
        let mut state = self.state.lock().unwrap();
        state.kind[me] = 2;
        self.next(&mut state);
    }
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Said {
    /// The pixel takes itself out of the picture.
    pub gone: bool,
    /// The pixels of a square went different ways where they needed each other: no right answer exists.
    pub apart: bool,
}
struct Thread {
    program: *const Program,
    group: Option<Arc<Group>>,
    me: usize,
    /// Not 0: results of inexact functions are moved a little, to see how much that changes.
    rough: u64,
    /// Which of the shaky runs this is, or 0.
    run: u64,
    /// Runs along only because a neighbour in its square needs it. It must not change anything.
    helper: bool,
    said: Said,
}
thread_local!(static THREAD: RefCell<Option<Thread>> = const { RefCell::new(None) });

/// How the PC's side is made.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way {
    /// Every step as it stands there. Whatever the shader leaves open becomes 0...
    Exact,
    /// ...or something else, to see which results nobody has set.
    Filled,
    /// Keeps Apple's permission to calculate less exactly.
    Loose,
    /// Each sum, product and quotient can be moved a little too.
    Shaky,
}

/// A value for a place that the shader leaves open.
fn filling(ty: &str, more: bool, names: &HashMap<String, String>) -> String {
    let inside = |from: usize, to: usize| crate::air::split(&ty[from..ty.len() - to]).iter().map(|one| format!("{one} {}", filling(one, more, names))).collect::<Vec<_>>().join(", ");
    match ty {
        _ if names.contains_key(ty) => filling(&names[ty], more, names),
        "i1" => if more { "true" } else { "false" }.into(),
        "float" | "double" => if more { "3.5" } else { "0.0" }.into(),
        "half" => if more { "0xH4300" } else { "0xH0000" }.into(),
        _ if ty.starts_with("ptr") => "null".into(),
        _ if ty.starts_with('i') => if more { "77" } else { "0" }.into(),
        _ if ty.starts_with("<{") => format!("<{{ {} }}>", inside(2, 2)),
        _ if ty.starts_with('{') => format!("{{ {} }}", inside(1, 1)),
        _ if ty.starts_with(['<', '[']) => {
            let (n, one) = ty[1..ty.len() - 1].split_once(" x ").unwrap_or(("1", "i32"));
            let all = vec![format!("{one} {}", filling(one, more, names)); n.trim().parse().unwrap_or(1)].join(", ");
            if ty.starts_with('<') { format!("<{all}>") } else { format!("[{all}]") }
        }
        _ => "zeroinitializer".into(),
    }
}
/// The type that ends where `text` ends.
fn type_before(text: &str) -> &str {
    let mut depth = 0;
    for (at, c) in text.char_indices().rev() {
        match c {
            '>' | '}' | ']' | ')' => depth += 1,
            '<' | '{' | '[' | '(' if depth > 0 => {
                depth -= 1;
                if depth == 0 && !(c == '{' && text[..at].ends_with('<')) {
                    return &text[at..];
                }
            }
            ' ' | ',' | '<' | '{' | '[' | '(' if depth == 0 => return &text[at + 1..],
            _ => {}
        }
    }
    text
}
/// Puts values where a line says "undef" or "poison".
fn fill(line: &str, more: bool, names: &HashMap<String, String>) -> String {
    let mut line = line.to_string();
    // which piece of a mix nobody asked for: then the first of the second value
    if let Some((_, rest)) = line.split_once(" shufflevector ") {
        let parts = crate::air::split(rest);
        if let [first, _, mask, ..] = parts.as_slice() {
            let n = vector(crate::air::take_type(first).0).0;
            if let Some(at) = line.rfind(mask) {
                let filled = format!("{}{}", &line[at..].replace("i32 poison", &format!("i32 {n}")).replace("i32 undef", &format!("i32 {n}")), "");
                let wide = crate::air::take_type(mask).0.to_string();
                let filled = filled.replacen(&format!("{wide} poison"), &format!("{wide} zeroinitializer"), 1);
                line = format!("{}{filled}", &line[..at]);
            }
        }
    }
    let phi = line.split_once(" phi ").map(|(_, rest)| crate::air::take_type(rest.trim_start_matches("fast ")).0.to_string());
    for word in [" undef", " poison"] {
        let mut from = 0;
        while let Some(at) = line[from..].find(word).map(|at| at + from) {
            let end = at + word.len();
            if line[end..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
                from = end;
                continue;
            }
            let ty = match &phi {
                Some(ty) if line[..at].ends_with('[') => ty.clone(),
                _ => type_before(&line[..at]).to_string(),
            };
            let value = filling(&ty, more, names);
            line.replace_range(at + 1..end, &value);
            from = at + 1 + value.len();
        }
    }
    line
}

impl Program {
    pub fn new(bitcode: &[u8], constant: i64, way: Way) -> Result<Program, String> {
        let loose = way == Way::Loose;
        let (mut text, shader) = translate::plain(bitcode, constant)?;
        if !loose {
            let names = text.lines().filter_map(|line| line.strip_prefix('%')?.split_once(" = type ").map(|(name, ty)| (format!("%{name}"), ty.to_string()))).collect::<HashMap<_, _>>();
            let mut inside = false;
            let (mut lines, mut shakes) = (Vec::new(), std::collections::BTreeSet::new());
            for line in text.lines() {
                inside = (inside || line.starts_with("define")) && line != "}";
                if !inside || line.starts_with("define") {
                    lines.push(line.to_string());
                    continue;
                }
                let line = fill(line, way == Way::Filled, &names);
                let words = line.trim_start().splitn(4, ' ').collect::<Vec<_>>();
                if let [name, "=", "alloca", rest] = words[..] {
                    let ty = crate::air::take_type(rest).0;
                    lines.push(line.clone());
                    lines.push(format!("  call void @llvm.memset.p0.i64(ptr {name}, i8 {}, i64 ptrtoint (ptr getelementptr ({ty}, ptr null, i64 1) to i64), i1 false)", if way == Way::Filled { 63 } else { 0 }));
                    continue;
                }
                // nobody says what comes out of a division by 0
                if let [name, "=", what @ ("udiv" | "sdiv" | "urem" | "srem"), rest] = words[..] {
                    let rest = rest.trim_start_matches("exact ");
                    let ty = crate::air::take_type(rest).0;
                    let parts = crate::air::split(rest[ty.len()..].trim());
                    if let [a, b] = parts[..] {
                        let (n, one) = vector(ty);
                        let zero = "zeroinitializer";
                        let open = if way != Way::Filled { filling(ty, false, &names) } else if n > 1 { format!("splat ({one} 3)") } else { "3".into() };
                        let (yes, by, zero) = if n > 1 { (format!("<{n} x i1>"), format!("splat ({one} 1)"), zero) } else { ("i1".into(), "1".to_string(), "0") };
                        let short = name.trim_matches(['%', '"']);
                        lines.push(format!("  %none.{short} = icmp eq {ty} {b}, {zero}"));
                        lines.push(format!("  %by.{short} = select {yes} %none.{short}, {ty} {by}, {ty} {b}"));
                        lines.push(format!("  %all.{short} = {what} {ty} {a}, %by.{short}"));
                        lines.push(format!("  {name} = select {yes} %none.{short}, {ty} {open}, {ty} %all.{short}"));
                        continue;
                    }
                }
                // a product and a sum, each a hair off
                if let (Some((name, rest)), Way::Shaky, true) = (line.trim_start().split_once(" = "), way, line.contains("@llvm.fmuladd.")) {
                    let given = &rest[rest.find('(').unwrap() + 1..rest.rfind(')').unwrap()];
                    let parts = crate::air::split(given);
                    let ty = crate::air::take_type(parts[0]).0.to_string();
                    let value = |i: usize| parts[i][ty.len()..].trim_start_matches(" noundef").trim();
                    let (n, one) = vector(&ty);
                    let kind = format!("{}{}", if n > 1 { format!("v{n}") } else { String::new() }, if one == "half" { "f16" } else { "f32" });
                    let short = name.trim_matches(['%', '"']);
                    lines.push(format!("  %times.{short} = fmul {ty} {}, {}", value(0), value(1)));
                    lines.push(format!("  %moved.{short} = call {ty} @air.shake.{kind}({ty} %times.{short})"));
                    lines.push(format!("  %plus.{short} = fadd {ty} %moved.{short}, {}", value(2)));
                    lines.push(format!("  {name} = call {ty} @air.shake.{kind}({ty} %plus.{short})"));
                    shakes.insert(format!("declare {ty} @air.shake.{kind}({ty})"));
                    continue;
                }
                if let ([name, "=", "fadd" | "fsub" | "fmul" | "fdiv", mut rest], Way::Shaky) = (&words[..], way) {
                    while let Some((word, more)) = rest.split_once(' ').filter(|(word, _)| ["fast", "nnan", "ninf", "nsz", "arcp", "contract", "afn", "reassoc"].contains(word)) {
                        let _ = word;
                        rest = more;
                    }
                    let ty = crate::air::take_type(rest).0;
                    let (n, one) = vector(ty);
                    let short = format!("{}{}", if n > 1 { format!("v{n}") } else { String::new() }, if one == "half" { "f16" } else { "f32" });
                    if one != "double" {
                        let more = if words[2] == "fdiv" { "_div" } else { "" };
                        lines.push(format!("  %shake.{} = {} {rest}", name.trim_matches(['%', '"']), words[2]));
                        lines.push(format!("  {name} = call {ty} @air.shake{more}.{short}({ty} %shake.{})", name.trim_matches(['%', '"'])));
                        shakes.insert(format!("declare {ty} @air.shake{more}.{short}({ty})"));
                        continue;
                    }
                }
                lines.push(line);
            }
            lines.extend(shakes);
            if !text.contains("@llvm.memset.p0.i64(ptr writeonly") && !text.lines().any(|line| line.starts_with("declare") && line.contains("@llvm.memset.p0.i64(")) {
                lines.push("declare void @llvm.memset.p0.i64(ptr, i8, i64, i1)".into());
            }
            text = lines.join("\n");
        }
        let (mut done, mut called) = (format!("target triple = \"{}\"\n", llvm::PC.triple), Vec::new());
        let starts = translate::starts(&text).iter().map(|name| format!("  call void {name}()\n")).collect::<String>();
        for line in text.lines() {
            if line.starts_with("@llvm.global_ctors") {
                continue;
            }
            if let Some((result, name, types)) = translate::declared(line).filter(|(_, name, _)| name.starts_with("air.")) {
                let list = types.iter().enumerate().map(|(i, ty)| format!("{ty} %a{i}")).collect::<Vec<_>>().join(", ");
                let mut body = format!("  %in = alloca [{} x i8], align 64\n  %out = alloca [64 x i8], align 64\n", ROOM * types.len().max(1));
                for (i, ty) in types.iter().enumerate() {
                    let (mut value, mut wide) = (format!("%a{i}"), ty.clone());
                    if vector(ty).1 == "i1" {
                        wide = crate::functions::like(ty, "i8");
                        body += &format!("  %w{i} = zext {ty} {value} to {wide}\n");
                        value = format!("%w{i}");
                    }
                    body += &format!("  %p{i} = getelementptr i8, ptr %in, i64 {}\n  store {wide} {value}, ptr %p{i}, align 4\n", i * ROOM);
                }
                body += &format!("  call void inttoptr (i64 {} to ptr)(i32 {}, ptr %in, ptr %out)\n", callback as *const () as usize, called.len());
                body += &match result.as_str() {
                    "void" => "  ret void\n".to_string(),
                    "i1" => "  %r = load i8, ptr %out\n  %t = trunc i8 %r to i1\n  ret i1 %t\n".into(),
                    ty => format!("  %r = load {ty}, ptr %out, align 4\n  ret {ty} %r\n"),
                };
                done += &format!("define internal {result} @{name}({list}) {{\n{body}}}\n");
                let words = name[4..].split('.').collect::<Vec<_>>();
                let first = words.iter().position(|word| matches!(word.trim_start_matches(|c: char| c == 'v').trim_start_matches(|c: char| c.is_ascii_digit()), "f16" | "f32" | "i1" | "i8" | "i16" | "i32" | "i64" | "bf16")).unwrap_or(words.len());
                let mut base = words[..first].join(".");
                if base.starts_with("convert") {
                    base = format!("convert.{}.{}", words[1], words[3]);
                }
                let (base, fast) = base.strip_prefix("fast_").map_or((base.clone(), false), |rest| (rest.to_string(), true));
                called.push(Called { name: name.to_string(), base, types, result, fast });
                continue;
            }
            let mut line = line.to_string();
            if !loose && line.starts_with("  ") {
                for word in ["fast", "nnan", "ninf", "nsz", "arcp", "contract", "afn", "reassoc"] {
                    line = line.replace(&format!(" {word} "), " ");
                }
            }
            done += &line;
            done.push('\n');
        }
        // one way in for all shaders: values lie in a row, results too
        let mut body = starts;
        let mut list = Vec::new();
        for (i, item) in shader.inputs.iter().enumerate() {
            body += &format!("  %p{i} = getelementptr i8, ptr %in, i64 {}\n", i * ROOM);
            if item.ty == "i1" {
                body += &format!("  %w{i} = load i8, ptr %p{i}\n  %v{i} = trunc i8 %w{i} to i1\n");
            } else {
                body += &format!("  %v{i} = load {}, ptr %p{i}, align 4\n", item.ty);
            }
            list.push(format!("{} %v{i}", item.ty));
        }
        let name = if shader.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.') { shader.name.clone() } else { format!("\"{}\"", shader.name) };
        body += &format!("  {}call {} @{name}({})\n", if shader.result == "void" { "" } else { "%r = " }, shader.result, list.join(", "));
        let single = !shader.result.starts_with("<{") && !shader.result.starts_with('{');
        for (i, item) in shader.outputs.iter().enumerate() {
            if !single {
                body += &format!("  %r{i} = extractvalue {} %r, {i}\n", shader.result);
            }
            body += &format!("  %q{i} = getelementptr i8, ptr %out, i64 {}\n  store {} {}, ptr %q{i}, align 4\n", i * ROOM, item.ty, if single { "%r".into() } else { format!("%r{i}") });
        }
        done += &format!("define void @card_main(ptr %in, ptr %out) {{\n{body}  ret void\n}}\n");
        let object = llvm::compile(&llvm::PC, &done, None, if loose { "default<O2>" } else { "default<O1>" }).inspect_err(|_| {
            if let Some(path) = std::env::var_os("SHADER_BAD") {
                let _ = std::fs::write(path, &done);
            }
        })?;
        let address = llvm::load(&object, "card_main")?;
        // SAFETY: this is the function written above.
        let run = unsafe { std::mem::transmute::<u64, extern "C" fn(*const u8, *mut u8)>(address) };
        Ok(Program { run, called, shader, filled: way == Way::Filled })
    }
    fn waits(&self) -> bool {
        self.called.iter().any(|one| one.base.contains("barrier") || matches!(one.base.as_str(), "dfdx" | "dfdy" | "fwidth") || one.base.starts_with("sample"))
    }

    /// Runs threads that belong together: a group, or the four pixels of a square. `values`: each thread's inputs.
    /// `helpers`: a bit for each pixel that only helps its neighbours.
    pub fn run(&self, values: &[Vec<u8>], rough: u64, helpers: u32) -> Vec<(Vec<u8>, Said)> {
        let count = values.len();
        let size = ROOM * self.shader.outputs.len().max(1);
        let one = |me: usize, group: Option<Arc<Group>>| {
            THREAD.with(|thread| *thread.borrow_mut() = Some(Thread { program: self, group: group.clone(), me, rough: if rough == 0 { 0 } else { rough * 0x9e3779b97f4a7c15 + me as u64 }, run: rough, helper: helpers >> me & 1 == 1, said: Said::default() }));
            let mut out = vec![0u8; size];
            // very small numbers count as 0, as on the card
            let mode = 0x1f80u32 | 0x8040;
            // SAFETY: only changes how this thread rounds; the function gets the room it was written for.
            unsafe { std::arch::asm!("ldmxcsr [{}]", in(reg) &mode) };
            (self.run)(values[me].as_ptr(), out.as_mut_ptr());
            unsafe { std::arch::asm!("ldmxcsr [{}]", in(reg) &0x1f80u32) };
            (out, THREAD.with(|thread| thread.borrow_mut().take().unwrap().said))
        };
        if !self.waits() || count == 1 {
            return (0..count).map(|me| one(me, None)).collect();
        }
        let group = Arc::new(Group::new(count));
        let done = Mutex::new(vec![None; count]);
        // SAFETY of sharing: only one of the threads runs at a time.
        struct Shared<T>(T);
        unsafe impl<T> Sync for Shared<T> {}
        let work = Shared(&one);
        let work = &work;
        std::thread::scope(|scope| {
            for me in 0..count {
                let (group, done) = (group.clone(), &done);
                std::thread::Builder::new()
                    .stack_size(1 << 20)
                    .spawn_scoped(scope, move || {
                        let work = &work.0;
                        group.start(me);
                        let result = work(me, Some(group.clone()));
                        done.lock().unwrap()[me] = Some(result);
                        group.end(me);
                    })
                    .expect("a thread");
            }
        });
        done.into_inner().unwrap().into_iter().map(Option::unwrap).collect()
    }
}

fn is_float(ty: &str) -> bool {
    matches!(vector(ty).1, "float" | "half")
}
fn bits(ty: &str) -> u32 {
    match vector(ty).1 {
        "half" => 16,
        "float" => 32,
        one => one.trim_start_matches('i').parse().unwrap_or(64),
    }
}
struct Call<'a> {
    called: &'a Called,
    input: *const u8,
    output: *mut u8,
}
impl Call<'_> {
    fn raw(&self, i: usize, part: usize) -> u64 {
        let size = (bits(&self.called.types[i]).max(8) / 8) as usize;
        let mut data = [0u8; 8];
        // SAFETY: the caller put each value into its own 64 bytes.
        unsafe { std::ptr::copy_nonoverlapping(self.input.add(i * ROOM + part * size), data.as_mut_ptr(), size) };
        u64::from_le_bytes(data)
    }
    fn float(&self, i: usize, part: usize) -> f64 {
        let raw = self.raw(i, part);
        if bits(&self.called.types[i]) == 16 { half::to(raw as u16) as f64 } else { small(f32::from_bits(raw as u32)) as f64 }
    }
    fn signed(&self, i: usize, part: usize) -> i64 {
        let n = 64 - bits(&self.called.types[i]).max(8);
        ((self.raw(i, part) << n) as i64) >> n
    }
    fn pointer(&self, i: usize) -> u64 {
        // SAFETY: as above.
        unsafe { self.input.add(i * ROOM).cast::<u64>().read_unaligned() }
    }
    fn put(&self, at: usize, data: &[u8]) {
        // SAFETY: results are never longer than 64 bytes.
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), self.output.add(at), data.len()) }
    }
    fn give(&self, part: usize, value: u64) {
        let size = (bits(&self.called.result).max(8) / 8) as usize;
        self.put(part * size, &value.to_le_bytes()[..size]);
    }
    fn give_float(&self, part: usize, value: f64) {
        self.give(part, if bits(&self.called.result) == 16 { half::from(value as f32) as u64 } else { small(value as f32).to_bits() as u64 });
    }
}
fn small(x: f32) -> f32 {
    if x.is_subnormal() { 0f32.copysign(x) } else { x }
}

extern "C" fn callback(number: u32, input: *const u8, output: *mut u8) {
    let program = THREAD.with(|thread| thread.borrow().as_ref().unwrap().program);
    // SAFETY: the program lives as long as its shader runs.
    let called = unsafe { &(&(*program).called)[number as usize] };
    if let Err(why) = answer(&Call { called, input, output }) {
        println!("the PC can't do {why} ({})", called.name);
        std::process::exit(3);
    }
}

/// A number from -1 to 1 that changes with each call.
fn wobble() -> f64 {
    THREAD.with(|thread| {
        let mut thread = thread.borrow_mut();
        let state = &mut thread.as_mut().unwrap().rough;
        if *state == 0 {
            return 0.0;
        }
        *state = state.wrapping_mul(0xd1342543de82ef95).wrapping_add(0x2545f4914f6cdd1d) | 1;
        (*state >> 40) as f64 / (1u64 << 23) as f64 - 1.0
    })
}
/// Whether what this thread writes counts.
fn counts() -> bool {
    THREAD.with(|thread| thread.borrow().as_ref().is_some_and(|thread| !thread.helper && !thread.said.gone))
}
fn meet(what: u32, value: [f32; 3]) -> (usize, Vec<Option<(u32, [f32; 3])>>) {
    let (group, me) = THREAD.with(|thread| {
        let thread = thread.borrow();
        let thread = thread.as_ref().unwrap();
        (thread.group.clone(), thread.me)
    });
    (me, group.map_or(vec![Some((what, value))], |group| group.meet(me, what, value)))
}
/// What the pixel to the right (1) or below (2) has, less what this one has.
fn slopes(what: u32, value: [f32; 3]) -> [[f32; 3]; 2] {
    let (me, all) = meet(what, value);
    let get = |i: usize| all.get(i).copied().flatten().filter(|(w, _)| *w == what).map(|(_, x)| x);
    if (0..4).any(|i| get(i).is_none()) {
        THREAD.with(|thread| thread.borrow_mut().as_mut().unwrap().said.apart = true);
        return [[0.0; 3]; 2];
    }
    // for the size of a picture the card takes the first pixel's slopes for all four
    let me = if what == 200 { 0 } else { me };
    let way = |from: usize, to: usize| [0, 1, 2].map(|i| get(to).unwrap()[i] - get(from).unwrap()[i]);
    [way(me & 2, me & 2 | 1), way(me & 1, me & 1 | 2)]
}

fn answer(call: &Call) -> Result<(), String> {
    let base = call.called.base.as_str();
    let types = &call.called.types;
    let result = call.called.result.as_str();
    let parts = vector(result).0;
    if base.contains("_texture_") || base.contains("_depth_") {
        return picture(call);
    }
    if let Some(rest) = base.strip_prefix("atomic.") {
        return atomic(call, rest);
    }
    if base.contains("barrier") {
        meet(call.called.types.len() as u32, [0.0; 3]);
        return Ok(());
    }
    match base {
        "discard_fragment" => {
            THREAD.with(|thread| thread.borrow_mut().as_mut().unwrap().said.gone = true);
            return Ok(());
        }
        "normalize_function_constant_predicate" => {
            call.give(0, call.raw(0, 0));
            return Ok(());
        }
        "any" | "all" => {
            let mut list = (0..vector(&types[0]).0).map(|i| call.raw(0, i) & 1 == 1);
            call.give(0, if base == "any" { list.any(|x| x) } else { list.all(|x| x) } as u64);
            return Ok(());
        }
        "dfdx" | "dfdy" | "fwidth" => {
            for part in 0..parts {
                let x = call.float(0, part) as f32;
                let [across, down] = slopes(part as u32 + 100, [x, 0.0, 0.0]).map(|slope| slope[0] as f64);
                call.give_float(part, match base {
                    "dfdx" => across,
                    "dfdy" => down,
                    _ => across.abs() + down.abs(),
                });
            }
            return Ok(());
        }
        "dot" => {
            let (mut sum, mut size) = (0.0, 0.0);
            for part in 0..vector(&types[0]).0 {
                let x = call.float(0, part) * call.float(1, part);
                (sum, size) = (sum + x, size + x.abs());
            }
            call.give_float(0, sum + size * wobble() * if bits(&types[0]) == 16 { 5e-4 } else { 1e-7 });
            return Ok(());
        }
        _ => {}
    }
    if let Some(form) = base.strip_prefix("pack.") {
        let (widths, signed, srgb) = form_of(form);
        let (mut all, mut at) = (0u64, if widths.len() == 3 { 16 } else { 0 });
        for (i, &n) in widths.iter().enumerate() {
            let x = call.float(0, i);
            let x = if x.is_nan() { 0.0 } else { x.clamp(if signed { -1.0 } else { 0.0 }, 1.0) };
            let x = if srgb && i < 3 { if x <= 0.0031308 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 } } else { x };
            let raw = (x * ((1i64 << (n - signed as u32)) - 1) as f64).round_ties_even() as i64 as u64 & ((1 << n) - 1);
            if widths.len() == 3 {
                at -= n;
                all |= raw << at;
            } else {
                all |= raw << at;
                at += n;
            }
        }
        call.give(0, all);
        return Ok(());
    }
    if let Some(form) = base.strip_prefix("unpack.") {
        let (widths, signed, srgb) = form_of(form);
        let mut at = if widths.len() == 3 { 16 } else { 0 };
        for (i, &n) in widths.iter().enumerate() {
            if widths.len() == 3 {
                at -= n;
            }
            let raw = call.raw(0, 0) >> at & ((1 << n) - 1);
            let x = if signed { (((raw << (64 - n)) as i64 >> (64 - n)) as f64 / ((1i64 << (n - 1)) - 1) as f64).max(-1.0) } else { raw as f64 / ((1i64 << n) - 1) as f64 };
            call.give_float(i, if srgb && i < 3 { if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) } } else { x });
            if widths.len() != 3 {
                at += n;
            }
        }
        return Ok(());
    }
    for part in 0..parts {
        if let Some((to, from)) = base.strip_prefix("convert.").and_then(|rest| rest.split_once('.')) {
            convert(call, part, to, from);
        } else if types.first().is_some_and(|ty| is_float(ty)) {
            let mut x = number(call, base, part)?;
            if x.is_nan() && (0..types.len()).all(|i| !is_float(&types[i]) || !call.float(i, part.min(vector(&types[i]).0 - 1)).is_nan()) {
                // the arc cosine of 2 and the like: Apple's shaders promise that it doesn't happen
                x = THREAD.with(|thread| thread.borrow().as_ref().is_some_and(|thread| unsafe { &*thread.program }.filled)).then_some(3.5).unwrap_or(x);
            }
            call.give_float(part, x);
        } else {
            let x = whole(call, base, part)?;
            call.give(part, x as u64);
        }
    }
    Ok(())
}
fn form_of(form: &str) -> (&'static [u32], bool, bool) {
    let widths: &[u32] = if form.contains("4x8") { &[8; 4] } else if form.contains("2x16") { &[16; 2] } else if form.contains("565") { &[5, 6, 5] } else { &[10, 10, 10, 2] };
    (widths, form.contains("snorm"), form.contains("srgb"))
}

fn convert(call: &Call, part: usize, to: &str, from: &str) {
    let n = bits(&call.called.result);
    let whole = |x: i128| {
        // when a whole number gets fewer bits, the upper ones fall away
        call.give(part, if n == 1 { (x != 0) as u64 } else { x as u64 });
    };
    let x = if from == "f" { 0 } else if from == "s" { call.signed(0, part) as i128 } else { call.raw(0, part) as i128 };
    match (to, from) {
        ("f", "f") => call.give_float(part, call.float(0, part)),
        ("f", _) => {
            // from 64 bits: rounded once
            if n == 32 { call.give(part, (x as f32).to_bits() as u64) } else { call.give_float(part, x as f64) }
        }
        (_, "f") => {
            let x = call.float(0, part);
            if n == 1 {
                return whole((x != 0.0) as i128);
            }
            let (low, high) = if to == "s" { (-(1i128 << (n - 1)), (1i128 << (n - 1)) - 1) } else { (0, (1i128 << n) - 1) };
            whole((x.trunc() as i128).clamp(low, high));
        }
        _ => whole(x),
    }
}

fn number(call: &Call, base: &str, part: usize) -> Result<f64, String> {
    let at = |i: usize| if i < call.called.types.len() && is_float(&call.called.types[i]) { call.float(i, part) } else { 0.0 };
    let (x, y, z) = (at(0), at(1), at(2));
    let low = |a: f64, b: f64| if a.is_nan() { b } else if b.is_nan() { a } else { a.min(b) };
    let high = |a: f64, b: f64| if a.is_nan() { b } else if b.is_nan() { a } else { a.max(b) };
    let half = bits(&call.called.types[0]) == 16;
    let exact = match base {
        "fabs" => x.abs(),
        "floor" => x.floor(),
        "ceil" => x.ceil(),
        "trunc" => x.trunc(),
        "rint" => x.round_ties_even(),
        "round" => x.round(),
        "fract" => {
            let most = if half { 1.0 - 1.0 / 2048.0 } else { 1.0 - 1.0 / 16777216.0 };
            (x - x.floor()).min(most)
        }
        "fmin" => low(x, y),
        "fmax" => high(x, y),
        "fmin3" => low(low(x, y), z),
        "fmax3" => high(high(x, y), z),
        "fmedian3" => high(low(x, y), low(high(x, y), z)),
        "clamp" => low(high(x, y), z),
        "saturate" => low(high(x, 0.0), 1.0),
        "sign" => if x > 0.0 { 1.0 } else if x < 0.0 { -1.0 } else { 0.0 },
        "copysign" => x.copysign(y),
        "fma" => if half { x * y + z } else { (x as f32).mul_add(y as f32, z as f32) as f64 },
        "ldexp" => x * 2f64.powi(call.signed(1, part) as i32),
        "fmod" => x % y,
        "to_linear" => if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) },
        _ => f64::NAN,
    };
    if matches!(base, "fabs" | "floor" | "ceil" | "trunc" | "rint" | "round" | "fract" | "fmin" | "fmax" | "fmin3" | "fmax3" | "fmedian3" | "clamp" | "saturate" | "sign" | "copysign" | "fma" | "ldexp" | "fmod") {
        return Ok(exact);
    }
    // functions that no card does exactly: Metal allows a few of the last bits
    let (rough, flat) = if half { (5e-4, 0.0) } else if call.called.fast { (4e-7, 3e-7) } else { (1.2e-7, 0.0) };
    let around = |value: f64, spread: f64| value * (1.0 + wobble() * rough * spread);
    // where a sine should be 0, one card says exactly 0 and another a hair more or less
    let bent = |value: f64, spread: f64| {
        let value = around(value, 1.0) + wobble() * flat * spread;
        if value.abs() < 2.0 * flat * spread && wobble() > 0.0 { 0.0 } else { value }
    };
    use std::f64::consts::PI;
    Ok(match base {
        "shake" => x * (1.0 + wobble() * if half { 5e-4 } else { 6e-8 }),
        // Metal allows a division two and a half last bits
        "shake_div" => x * (1.0 + wobble() * if half { 1.5e-3 } else { 1.8e-7 }),
        "mix" => x + (y - x) * z + (x.abs() + ((y - x) * z).abs()) * wobble() * rough,
        "sqrt" => around(x.sqrt(), 1.0),
        "rsqrt" => around(1.0 / x.sqrt(), 1.0),
        "sin" => bent(x.sin(), 1.0 + x.abs()),
        "cos" => bent(x.cos(), 1.0 + x.abs()),
        "tan" => around(x.tan(), 1.0 + if call.called.fast { x.tan().abs() * 2.0 + 2.0 } else { 0.0 }) + wobble() * flat * (1.0 + x.abs()),
        "sinpi" => bent((PI * (x % 2.0)).sin(), 1.0),
        "cospi" => bent((PI * (x % 2.0)).cos(), 1.0),
        "tanpi" => around((PI * (x % 1.0)).tan(), 4.0),
        "asin" => around(x.asin(), 2.0) + wobble() * flat,
        "acos" => around(x.acos(), 2.0) + wobble() * flat,
        "atan" => around(x.atan(), 2.0),
        "atan2" => around(x.atan2(y), 2.0),
        "sinh" => around(x.sinh(), 2.0 + x.abs()),
        "cosh" => around(x.cosh(), 2.0 + x.abs()),
        "tanh" => around(x.tanh(), 2.0),
        "asinh" => around(x.asinh(), 4.0) + wobble() * flat,
        "acosh" => around(x.acosh(), 2.0) + wobble() * flat,
        "atanh" => around(x.atanh(), 2.0) + wobble() * flat,
        "exp" => around(x.exp(), 1.0 + x.abs()),
        "exp2" => around(x.exp2(), 1.0 + x.abs()),
        "exp10" => around(10f64.powf(x), 1.0 + 3.0 * x.abs()),
        "log" => around(x.ln(), 1.0) + wobble() * flat,
        "log2" => around(x.log2(), 1.0) + wobble() * flat,
        "log10" => around(x.log10(), 1.0) + wobble() * flat,
        "pow" => around(x.powf(y), 1.0 + (y * x.abs().max(1e-30).log2()).abs() + y.abs()),
        "powr" => around(if x < 0.0 || x == 0.0 && y == 0.0 { f64::NAN } else { x.powf(y) }, 1.0 + (y * x.abs().max(1e-30).log2()).abs() + y.abs()),
        "sincos" => {
            let (sine, cosine) = (bent(x.sin(), 1.0 + x.abs()), bent(x.cos(), 1.0 + x.abs()));
            let size = if half { 2 } else { 4 };
            let data = if half { crate::half::from(cosine as f32) as u32 } else { small(cosine as f32).to_bits() };
            // SAFETY: the shader gave this place for the second result.
            unsafe { std::ptr::copy_nonoverlapping(data.to_le_bytes().as_ptr(), (call.pointer(1) as *mut u8).add(part * size), size) };
            sine
        }
        _ => return Err(format!("function {base}")),
    })
}

fn whole(call: &Call, base: &str, part: usize) -> Result<i128, String> {
    let (name, signed) = match base.rsplit_once('.') {
        Some((name, "s")) => (name, true),
        Some((name, _)) => (name, false),
        None => (base, false),
    };
    let n = bits(&call.called.result) as i128;
    let count = call.called.types.len();
    let get = |i: usize| if i >= count { 0 } else { let part = if vector(&call.called.types[i]).0 > part { part } else { 0 }; if signed { call.signed(i, part) as i128 } else { call.raw(i, part) as i128 } };
    let (x, y, z, w) = (get(0), get(1), get(2), get(3));
    let (low, high) = if signed { (-(1 << (n - 1)), (1 << (n - 1)) - 1) } else { (0, (1i128 << n) - 1) };
    let low24 = |x: i128| if signed { (x as i32) << 8 >> 8 } else { x as i32 & 0xffffff } as i128;
    let mask = |n: i128| (1i128 << n) - 1;
    Ok(match name {
        "abs" => x.abs(),
        "abs_diff" => (x - y).abs(),
        "min" => x.min(y),
        "max" => x.max(y),
        "min3" => x.min(y).min(z),
        "max3" => x.max(y).max(z),
        "median3" => x.min(y).max(x.max(y).min(z)),
        "clamp" => x.max(y).min(z),
        "add_sat" => (x + y).clamp(low, high),
        "sub_sat" => (x - y).clamp(low, high),
        "hadd" => (x + y) >> 1,
        "rhadd" => (x + y + 1) >> 1,
        "mul_hi" => (x * y) >> n,
        "mad_hi" => ((x * y) >> n) + z,
        "mad_sat" => (x * y + z).clamp(low, high),
        "mul24" => low24(x) * low24(y),
        "mad24" => low24(x) * low24(y) + z,
        "popcount" => x.count_ones() as i128,
        "clz" => n - (128 - x.leading_zeros() as i128),
        "ctz" => (x.trailing_zeros() as i128).min(n),
        "reverse_bits" => ((x as u64).reverse_bits() >> (64 - n)) as i128,
        "rotate" => {
            let by = y.rem_euclid(n);
            (x << by | x >> (n - by)) & mask(n)
        }
        "extract_bits" => {
            let field = (x >> y) & mask(z);
            if signed && z > 0 && field >> (z - 1) & 1 == 1 { field - (1 << z) } else { field }
        }
        "insert_bits" => x & !(mask(w) << z) | (y & mask(w)) << z,
        _ => return Err(format!("function {base}")),
    })
}

fn atomic(call: &Call, rest: &str) -> Result<(), String> {
    let what = rest.split('.').nth(1).unwrap_or("");
    let signed = rest.ends_with(".s");
    let float = is_float(&call.called.result) || rest.ends_with(".f");
    let place = call.pointer(0) as *mut u32;
    // SAFETY: the shader's own pointer; one thread runs at a time.
    unsafe {
        let old = place.read();
        let new = if call.called.types.len() > 1 && what != "load" { call.raw(1, 0) as u32 } else { 0 };
        if what == "cmpxchg" {
            let wanted = call.pointer(1) as *mut u32;
            if old == wanted.read() && counts() {
                place.write(call.raw(2, 0) as u32);
            }
            wanted.write(old);
            call.give(0, old as u64);
            return Ok(());
        }
        let (a, b) = (f32::from_bits(old), f32::from_bits(new));
        let value = match (what, float) {
            ("load", _) => old,
            ("store" | "xchg", _) => new,
            ("add", true) => (a + b).to_bits(),
            ("sub", true) => (a - b).to_bits(),
            ("min", true) => a.min(b).to_bits(),
            ("max", true) => a.max(b).to_bits(),
            ("add", _) => old.wrapping_add(new),
            ("sub", _) => old.wrapping_sub(new),
            ("and", _) => old & new,
            ("or", _) => old | new,
            ("xor", _) => old ^ new,
            ("min", _) => if signed { (old as i32).min(new as i32) as u32 } else { old.min(new) },
            ("max", _) => if signed { (old as i32).max(new as i32) as u32 } else { old.max(new) },
            _ => return Err(format!("atomic {rest}")),
        };
        if what != "load" && counts() {
            place.write(value);
        }
        if call.called.result != "void" {
            call.give(0, old as u64);
        }
    }
    Ok(())
}

fn picture(call: &Call) -> Result<(), String> {
    let base = call.called.base.split('.').next().unwrap();
    let types = &call.called.types;
    let result = call.called.result.as_str();
    let (what, form) = base.split_once("_texture_").or_else(|| base.split_once("_depth_")).unwrap();
    let depth = base.contains("_depth_");
    let of_result = |value: [u32; 4], ty: &str| {
        let (n, one) = vector(ty);
        for (i, x) in value.iter().take(n).enumerate() {
            match one {
                "half" => call.put(i * 2, &half::from(f32::from_bits(*x)).to_le_bytes()),
                "i16" => call.put(i * 2, &(*x as u16).to_le_bytes()),
                _ => call.put(i * 4, &x.to_le_bytes()),
            }
        }
        let size = n * bits(ty) as usize / 8;
        call.put(size, &[1]);
    };
    let inner = || air::split(&result[1..result.len() - 1])[0].to_string();
    let wholes = |i: usize| -> [i64; 3] { [0, 1, 2].map(|part| if part < vector(&types[i]).0 { call.raw(i, part) as u32 as i32 as i64 } else { 0 }) };
    let value_of = |i: usize| [0, 1, 2, 3].map(|part| match vector(&types[i]).1 {
        "half" => half::to(call.raw(i, part) as u16).to_bits(),
        _ => call.raw(i, part) as u32,
    });
    if what == "is_null" {
        call.give(0, (call.pointer(0) as usize == 0) as u64);
        return Ok(());
    }
    if call.pointer(0) as usize == 0 {
        // a picture that isn't there. The card's side stops at it, so nothing is compared
        if !matches!(what, "write" | "fence") && !what.starts_with("get_") {
            of_result([0; 4], &inner());
        } else if what.starts_with("get_") {
            call.give(0, 0);
        }
        return Ok(());
    }
    // SAFETY: the shader was given pointers to descriptions of pictures that exist.
    unsafe {
        if form == "buffer_1d" {
            let words = (call.pointer(0) as *const [u32; 4]).read();
            let (start, stride, number) = ((words[1] as u64 & 0xffff) << 32 | words[0] as u64, words[1] as u64 >> 16 & 0x3fff, words[3] >> 12 & 63);
            if what == "get_width" {
                call.give(0, words[2] as u64);
                return Ok(());
            }
            let index = call.raw(1, 0);
            let at = start + index * stride;
            if what == "read" {
                let mut data = [0u8; 16];
                if index < words[2] as u64 {
                    std::ptr::copy_nonoverlapping(at as *const u8, data.as_mut_ptr(), stride as usize);
                }
                of_result(if index < words[2] as u64 { texture::unpack(number, &data) } else { [0; 4] }, &inner());
                return Ok(());
            }
            if index < words[2] as u64 {
                let data = texture::pack(number, value_of(2));
                std::ptr::copy_nonoverlapping(data.as_ptr(), at as *mut u8, data.len());
            }
            return Ok(());
        }
        let picture = texture::Texture::read(&(call.pointer(0) as *const [u32; 8]).read()).ok_or("a picture without a description")?;
        let cube = form.starts_with("cube");
        let array = form.contains("_array");
        if let Some(what) = what.strip_prefix("get_") {
            let level = if types.len() > 1 { call.raw(1, 0) as u32 } else { 0 };
            let size = picture.extent(level);
            call.give(0, match what {
                "width" => size[0] as u64,
                "height" => size[1] as u64,
                "depth" => size[2] as u64,
                "array_size" => size[2] as u64 / if cube { 6 } else { 1 },
                "num_mip_levels" => picture.levels as u64,
                "num_samples" => 1 << (picture.levels - 1),
                _ => return Err(format!("texture function {what}")),
            });
            return Ok(());
        }
        if what == "read" || what == "write" {
            // a picture of depth has a 1 in front
            let from = 1 + depth as usize;
            let (mut at, mut next) = (wholes(from), from + 1);
            if form.starts_with("1d") {
                at[1] = 0;
            }
            if cube || array {
                at[2] = wholes(next)[0];
                next += 1;
                if cube && array {
                    at[2] += wholes(next)[0] * 6;
                    next += 1;
                }
            }
            if what == "write" {
                if counts() {
                    picture.store(at[0], at[1], at[2], call.raw(next + 1, 0) as u32, value_of(next));
                }
            } else {
                of_result(picture.load(at[0], at[1], at[2], call.raw(next, 0) as u32), &inner());
            }
            return Ok(());
        }
        let sampler = texture::Sampler::read(&(call.pointer(1) as *const [u32; 4]).read());
        let mut next = 2 + depth as usize;
        let mut take = || {
            next += 1;
            next - 1
        };
        let place = take();
        let mut at = [0, 1, 2].map(|part| if part < vector(&types[place]).0 { call.float(place, part) as f32 } else { 0.0 });
        let mut layer = 0.0;
        if array {
            layer = call.raw(take(), 0) as f32;
        }
        // in the shaky runs a hair to one side or the other: a place exactly between two pixels can become either
        let run = THREAD.with(|thread| thread.borrow().as_ref().unwrap().run);
        let hair = || match run {
            0 => 0.0,
            2 => -1e-6,
            1 | 3 => 1e-6,
            _ => 1e-6f32.copysign(wobble() as f32),
        };
        layer += layer * hair();
        let mut faces = None;
        if cube {
            let most = at.iter().fold(0f32, |most, x| most.max(x.abs()));
            for x in at.iter_mut().filter(|x| x.abs() == most) {
                *x += *x * hair();
            }
            let (side, s, t) = texture::cube(at);
            at = [s, t, 0.0];
            faces = Some(side as f32);
            layer = (layer + 0.5).floor().max(0.0) * 6.0 + side as f32;
        }
        at = at.map(|x| x + (x.abs() + 1.0) * hair() * 0.3);
        let compare = what.ends_with("_compare").then(|| call.float(take(), 0) as f32).map(|x| x + x * hair() * 0.2);
        let grad = form.ends_with("_grad");
        let slope = |i: usize| [0, 1, 2].map(|part| if part < vector(&types[i]).0 { call.float(i, part) as f32 } else { 0.0 });
        let given = grad.then(|| (slope(take()), slope(take()), call.float(take(), 0) as f32));
        let mut offset = [0; 3];
        if !cube {
            let used = call.raw(take(), 0) & 1 == 1;
            let i = take();
            if used {
                offset = wholes(i).map(|x| x as i32);
            }
        }
        if what.starts_with("gather") {
            let colour = if depth || compare.is_some() { 0 } else { call.raw(take(), 0) as usize };
            let ask = texture::Ask { at, layer, level: texture::Level::Given(0.0), offset, compare };
            of_result(picture.gather(&sampler, &ask, colour).map(f32::to_bits), &inner());
            return Ok(());
        }
        let level = if let Some((across, down, least)) = given {
            texture::Level::Slopes(across, down, 0.0, least)
        } else {
            let (exactly, level, least) = (call.raw(take(), 0) & 1 == 1, call.float(take(), 0) as f32, call.float(take(), 0) as f32);
            let pixels = THREAD.with(|thread| thread.borrow().as_ref().unwrap().group.is_some());
            if exactly {
                texture::Level::Given(level)
            } else if pixels && (*THREAD.with(|thread| thread.borrow().as_ref().unwrap().program)).shader.kind == air::Kind::Fragment {
                let [across, down] = slopes(200, at);
                // where a square of pixels lies on two sides of a cube, the card decides how fine a level it takes
                if faces.is_some_and(|face| slopes(201, [face, 0.0, 0.0]).concat().iter().any(|&x| x != 0.0)) {
                    THREAD.with(|thread| thread.borrow_mut().as_mut().unwrap().said.apart = true);
                }
                texture::Level::Slopes(across, down, level, least)
            } else {
                texture::Level::Given(0.0)
            }
        };
        let ask = texture::Ask { at, layer, level, offset, compare };
        of_result(picture.sample(&sampler, &ask).map(f32::to_bits), &inner());
    }
    Ok(())
}
