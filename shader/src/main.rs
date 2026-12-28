use shader::{llvm, translate};
use std::collections::BTreeMap;
use std::sync::{atomic::{AtomicUsize, Ordering}, Mutex};

fn main() {
    let list = std::env::args().skip(1).collect::<Vec<_>>();
    match list.first().map(String::as_str) {
        Some("translate") => translate(&list[1..]),
        Some("weak") => {
            for path in &list[1..] {
                let both = shader::compare::Both::new(&std::fs::read(path).unwrap(), &translate::Settings::default()).unwrap();
                let (tried, missed) = both.weak(12, 150);
                println!("{} left out {tried}, not noticed {}: {}", path.rsplit('/').next().unwrap(), missed.len(), missed.iter().take(8).cloned().collect::<Vec<_>>().join(" / "));
            }
        }
        Some("compare") => compare(&list[1..]),
        Some("pair") => pair(&list[1], list.get(2).and_then(|n| n.parse().ok()).unwrap_or(1), list.get(3).and_then(|n| n.parse().ok()).unwrap_or(4)),
        Some("one") => one(&list[1]),
        Some("show") => show(&list[1]),
        _ => {
            eprintln!("shader translate <file.bc>...   how many of them become code for the card\nshader compare <file.bc>...     runs the card's code here, and compares its numbers with the PC's own\nshader show <file.bc>           the card's code of one shader");
            std::process::exit(2);
        }
    }
}

fn show(path: &str) {
    let code = std::fs::read(path).map_err(|e| e.to_string()).and_then(|data| translate::card(&data, &translate::Settings { constant: std::env::var("SHADER_CONSTANT").map_or(0, |n| n.parse().unwrap_or(0)), ..Default::default() }));
    match code {
        Err(why) => println!("{path}: {why}"),
        Ok(code) => {
            println!("{:?}, {} bytes of code, {} of constants\n{:?}", code.shader.kind, code.text, code.bytes.len() - code.text, code.links);
            code.registers.iter().for_each(|(register, value)| println!("register {register:05x} = {value:08x}"));
            for (at, text) in read(&code) {
                println!("{at:6x}  {text}");
            }
        }
    }
}

fn read(code: &translate::Code) -> Vec<(usize, String)> {
    let reader = llvm::Reader::new();
    let (mut at, mut all) = (0, Vec::new());
    while at < code.text {
        let Some((text, size)) = reader.read(&code.bytes[at..code.text]) else { break };
        all.push((at, text));
        at += size;
    }
    all
}

/// LLVM ends the whole program when it can't go on, so each shader gets one of its own.
fn one(path: &str) {
    match std::fs::read(path).map_err(|e| e.to_string()).and_then(|data| translate::card(&data, &translate::Settings::default())) {
        Ok(code) => {
            if let Err(why) = shader::card::Program::new(&code) {
                println!("{why}");
                std::process::exit(1);
            }
            read(&code).iter().for_each(|(_, text)| println!("{text}"))
        }
        Err(why) => {
            println!("{why}");
            std::process::exit(1);
        }
    }
}

fn translate(list: &[String]) {
    let (next, good) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let (bad, words) = (Mutex::new(BTreeMap::<String, Vec<String>>::new()), Mutex::new(BTreeMap::<String, usize>::new()));
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                while let Some(path) = list.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let done = std::process::Command::new(std::env::current_exe().unwrap()).args(["one", path]).output().unwrap();
                    let said = String::from_utf8_lossy(&done.stdout);
                    if done.status.success() {
                        good.fetch_add(1, Ordering::Relaxed);
                        let mut words = words.lock().unwrap();
                        for part in said.lines().flat_map(|line| line.split(" :: ")) {
                            *words.entry(part.split_whitespace().next().unwrap_or("").to_string()).or_default() += 1;
                        }
                    } else {
                        let error = String::from_utf8_lossy(&done.stderr);
                        let why = said.lines().next().or(error.lines().find(|line| line.contains("rror"))).unwrap_or("stopped");
                        bad.lock().unwrap().entry(why.chars().take(170).collect()).or_default().push(path.rsplit('/').next().unwrap().to_string());
                    }
                }
            });
        }
    });
    println!("{} of {} became code", good.into_inner(), list.len());
    let mut bad = bad.into_inner().unwrap().into_iter().collect::<Vec<_>>();
    bad.sort_by_key(|(_, list)| std::cmp::Reverse(list.len()));
    bad.iter().for_each(|(why, list)| println!("{:5}  {why}  [{}]", list.len(), list[0]));
    if let Some(path) = std::env::var_os("SHADER_WORDS") {
        let _ = std::fs::write(path, words.into_inner().unwrap().iter().map(|(word, n)| format!("{n} {word}\n")).collect::<String>());
    }
}

/// One shader on both sides, with several sets of inputs. The last line says how it went.
fn pair(path: &str, first: u64, last: u64) {
    let go = |bitcode: Vec<u8>| -> Result<(), String> {
        // without switches of its own, one setting is enough
        let settings = if shader::llvm::text(&bitcode)?.contains("externally_initialized") { 6 } else { 1 };
        let mut failed = Vec::new();
        let only = std::env::var("SHADER_CONSTANT").ok().and_then(|n| n.parse::<i64>().ok());
        for constant in (0..settings).filter(|n| only.is_none_or(|only| only == *n)) {
            let both = match shader::compare::Both::new(&bitcode, &translate::Settings { constant, ..Default::default() }) {
                Ok(both) => both,
                Err(why) => {
                    failed.push(why);
                    continue;
                }
            };
            for seed in first..=last {
                let done = both.compare(seed);
                if done.as_ref().is_ok_and(|r| r.alone) {
                    println!("alone");
                }
                match done {
                    Ok(r) => println!("ok {} {} {} {} {} {} {:.1} {} {} {} {}", r.numbers, r.written, r.same, r.close, r.skipped, r.off, r.far, r.steps, r.telling, r.edge, if r.off > 0 { format!("inputs {seed}, constants {constant}: {}", r.first) } else { String::new() }),
                    Err(why) => println!("no {why}"),
                }
            }
            println!("reached {constant} {}", both.reached());
            if let Some(path) = std::env::var_os("SHADER_SEEN") {
                let _ = std::fs::write(path, both.told());
            }
        }
        // only if it became code with no setting at all
        if failed.len() as i64 == settings { Err(failed.swap_remove(0)) } else { Ok(()) }
    };
    if let Err(why) = std::fs::read(path).map_err(|e| e.to_string()).and_then(go) {
        println!("bad {why}");
    }
}

fn compare(list: &[String]) {
    use std::os::unix::process::ExitStatusExt;
    let next = AtomicUsize::new(0);
    let lines = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                while let Some(path) = list.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let go = |first: u64, last: u64| {
                        let done = std::process::Command::new("timeout").arg("900").arg(std::env::current_exe().unwrap()).args(["pair", path, &first.to_string(), &last.to_string()]).output().unwrap();
                        let said = String::from_utf8_lossy(&done.stdout).into_owned();
                        let error = String::from_utf8_lossy(&done.stderr).lines().find(|line| line.contains("panicked") || line.contains("rror")).unwrap_or("").to_string();
                        let end = done.status.signal().map(|n| format!("signal {n} {error}")).or(done.status.code().filter(|&n| n != 0).map(|n| format!("code {n} {error}")));
                        (said, end)
                    };
                    let (mut said, mut end) = (String::new(), None);
                    // four sets of inputs. Made-up ones can lead a shader out of its memory; then others are tried
                    let (mut seed, mut good) = (1, 0);
                    while seed <= 4 || good < 3 && seed < 25 {
                        let (more, how) = go(seed, seed);
                        let slow = how.as_ref().is_some_and(|how| how.starts_with("code 124"));
                        good += more.contains("ok ") as u32;
                        said += &more;
                        end = how.or(end);
                        if more.starts_with("bad ") || slow {
                            break;
                        }
                        seed += 1;
                    }
                    lines.lock().unwrap().push((path.rsplit('/').next().unwrap().trim_end_matches(".bc").to_string(), said, end));
                }
            });
        }
    });
    let mut lines = lines.into_inner().unwrap();
    lines.sort();
    let mut alone = 0;
    let (mut sum, mut far, mut seen, mut all, mut told, mut edge) = ([0u64; 6], 0f64, 0u64, 0u64, 0u64, 0u64);
    let mut kinds = BTreeMap::<String, Vec<String>>::new();
    for (name, said, end) in &lines {
        let (mut runs, mut wrong, mut why) = (0, 0, String::new());
        let (mut written, mut telling, mut ran) = (0, 0, BTreeMap::new());
        for line in said.lines() {
            if let Some(rest) = line.strip_prefix("ok ") {
                let words = rest.splitn(11, ' ').collect::<Vec<_>>();
                let n = |i: usize| words[i].parse::<u64>().unwrap_or(0);
                (0..6).for_each(|i| sum[i] += n(i));
                far = far.max(words[6].parse().unwrap_or(0.0));
                written += n(1);
                telling += n(8);
                edge += n(9);
                runs += 1;
                if n(5) > 0 {
                    wrong += 1;
                    why = format!("{} of {} wrong, {}", n(5), n(1), words[10]);
                }
            } else if let Some((constant, bits)) = line.strip_prefix("reached ").and_then(|rest| rest.split_once(' ')) {
                let before = ran.entry(constant).or_insert_with(|| vec![b'0'; bits.len()]);
                before.iter_mut().zip(bits.bytes()).for_each(|(a, b)| *a = (*a).max(b));
            } else if line == "alone" {
                alone += 1;
            } else if why.is_empty() {
                why = line.to_string();
            }
        }
        let kind = if wrong > 0 {
            println!("WRONG {name}: {why}");
            "wrong numbers".to_string()
        } else if runs > 0 {
            if telling > 0 { "right".into() } else if written > 0 { "right, but only 0, 1 or no number came out".into() } else { "right, but nothing came out".into() }
        } else if let Some(end) = end {
            format!("ended early: {end}")
        } else {
            why.split(['(', ';']).next().unwrap_or("").split(", at").next().unwrap().to_string()
        };
        if runs > 0 {
            let bits = ran.values().flatten();
            (seen, all) = (seen + bits.clone().filter(|&&bit| bit == b'1').count() as u64, all + bits.count() as u64);
        }
        told += telling;
        kinds.entry(kind).or_default().push(name.clone());
    }
    println!("{} shaders", lines.len());
    let mut kinds = kinds.into_iter().collect::<Vec<_>>();
    kinds.sort_by_key(|(_, list)| std::cmp::Reverse(list.len()));
    kinds.iter().for_each(|(kind, list)| println!("{:5}  {kind}  [{}]", list.len(), list.iter().take(3).cloned().collect::<Vec<_>>().join(" ")));
    println!("instructions that ran: {seen} of {all}; runs where the order of the threads matters, repeated with one alone: {alone}");
    println!("numbers {}, changed by a shader {} (neither 0 nor 1: {told}), the same to the last bit {}, close {}, decided by one last bit {edge}, no answer on the PC either {}, wrong {}; farthest {far} last bits", sum[0], sum[1], sum[2], sum[3], sum[4], sum[5]);
}
