//! Reads what an Apple shader says about itself: its kind, what goes in and what comes out.
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Vertex,
    Fragment,
    Kernel,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    Text(String),
    Number(i64),
    Name(String),
    List(Vec<Note>),
    Nothing,
}
impl Note {
    fn text(&self) -> &str {
        match self {
            Note::Text(text) => text,
            _ => "",
        }
    }
    fn number(&self) -> i64 {
        match self {
            Note::Number(number) => *number,
            _ => 0,
        }
    }
    fn list(&self) -> &[Note] {
        match self {
            Note::List(list) => list,
            _ => &[],
        }
    }
}

/// One thing that goes in or comes out.
#[derive(Clone, Debug, Default)]
pub struct Item {
    /// Its type in LLVM's words.
    pub ty: String,
    /// "buffer", "texture", "position"... without "air."
    pub kind: String,
    /// Its place: number of the buffer, texture, colour...
    pub place: i64,
    /// How many places it takes.
    pub count: i64,
    /// The name by which a vertex shader's output finds the fragment shader's input.
    pub link: String,
    /// "flat", "center", "read_write"...
    pub words: Vec<String>,
    /// The type in Metal's words.
    pub metal: String,
    pub size: i64,
    /// For a buffer with a known form: place in bytes, size, count, type in Metal's words, and what stands there if it is a buffer, texture...
    pub fields: Vec<Field>,
}
#[derive(Clone, Debug)]
pub struct Field {
    pub at: i64,
    pub size: i64,
    pub count: i64,
    pub metal: String,
    pub item: Option<Item>,
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug)]
pub struct Shader {
    pub kind: Kind,
    pub name: String,
    pub result: String,
    pub inputs: Vec<Item>,
    pub outputs: Vec<Item>,
    /// Where the line with "define" stands in the text.
    pub line: usize,
    pub fast: bool,
}

/// Takes one type from the front of a text.
pub fn take_type(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    let mut depth = 0;
    let mut end = text.len();
    for (at, c) in text.char_indices() {
        match c {
            '<' | '{' | '[' | '(' => depth += 1,
            '>' | '}' | ']' | ')' if depth == 0 => {
                end = at;
                break;
            }
            '>' | '}' | ']' | ')' => {
                depth -= 1;
                if depth == 0 {
                    end = at + 1;
                    // "<{ ... }>" closes only with the last sign
                    if !text.starts_with("ptr") {
                        break;
                    }
                }
            }
            ' ' | ',' if depth == 0 => {
                end = at;
                if text[..at] == *"ptr" && text[at..].starts_with(" addrspace(") {
                    end = at + 1 + text[at + 1..].find(')').unwrap_or(0) + 1;
                }
                break;
            }
            _ => {}
        }
    }
    (&text[..end], &text[end..])
}

/// Splits at commas that are not inside brackets or quotes.
pub fn split(text: &str) -> Vec<&str> {
    let (mut parts, mut depth, mut quoted, mut start) = (Vec::new(), 0, false, 0);
    for (at, c) in text.char_indices() {
        match c {
            '"' => quoted = !quoted,
            _ if quoted => {}
            '<' | '{' | '[' | '(' => depth += 1,
            '>' | '}' | ']' | ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(text[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    if !text[start..].trim().is_empty() {
        parts.push(text[start..].trim());
    }
    parts
}

/// Names in the notes that stand for a number: the shader's switches, or worked out from them.
pub type Switches = HashMap<String, i64>;

struct Notes<'a>(HashMap<&'a str, &'a str>, &'a Switches);
impl Notes<'_> {
    fn read(&self, text: &str, depth: u32) -> Note {
        if let Some(rest) = text.strip_prefix("!\"") {
            return Note::Text(rest.trim_end_matches('"').to_string());
        }
        if let Some(number) = text.strip_prefix('!') {
            return match self.0.get(number) {
                Some(list) if depth < 12 => Note::List(split(list).into_iter().map(|part| self.read(part, depth + 1)).collect()),
                _ => Note::Nothing,
            };
        }
        match text.rsplit_once(' ') {
            Some((ty, value)) if ty.starts_with('i') => Note::Number(if value == "true" { 1 } else { value.parse().unwrap_or(0) }),
            Some((_, value)) if value.starts_with('@') => {
                let name = value.trim_matches(['@', '"']);
                self.1.get(name).map_or_else(|| Note::Name(name.to_string()), |&number| Note::Number(number))
            }
            _ => Note::Nothing,
        }
    }
}

/// What a struct in a struct is made of stands before it; what an argument in a buffer is stands behind it.
fn fields(list: &[Note]) -> Vec<Field> {
    let (mut all, mut at, mut inside) = (Vec::new(), 0, Vec::new());
    while at < list.len() {
        if let Note::Text(word) = &list[at] {
            match (word.as_str(), list.get(at + 1), all.last_mut()) {
                ("air.struct_type_info", Some(inner), _) => inside = fields(inner.list()),
                ("air.indirect_argument", Some(inner), Some(Field { item, .. })) => *item = Some(self::item(inner.list(), String::new(), 1)),
                _ => {}
            }
            at += 2;
            continue;
        }
        if at + 5 > list.len() {
            break;
        }
        all.push(Field { at: list[at].number(), size: list[at + 1].number(), count: list[at + 2].number(), metal: list[at + 3].text().to_string(), item: None, fields: std::mem::take(&mut inside) });
        at += 5;
    }
    all
}

fn item(list: &[Note], ty: String, start: usize) -> Item {
    let mut item = Item { ty, count: 1, ..Item::default() };
    let mut at = start;
    let mut off = false;
    if list.get(at).is_some_and(|word| word.text() == "air.function_constant") {
        // the switch says whether it is there at all
        off = list.get(at + 1).and_then(|switch| switch.list().first()) == Some(&Note::Number(0));
        at += 2;
    }
    item.kind = list.get(at).map_or("", Note::text).trim_start_matches("air.").to_string();
    at += 1;
    if item.kind == "render_target" {
        item.place = list.get(at).map_or(0, Note::number);
    }
    while at < list.len() {
        let next = list.get(at + 1);
        match list[at].text() {
            "air.location_index" => {
                item.place = next.map_or(0, Note::number);
                item.count = list.get(at + 2).map_or(1, Note::number);
                at += 2;
            }
            "air.arg_type_size" => (item.size, at) = (next.map_or(0, Note::number), at + 1),
            "air.buffer_size" => at += 1,
            "air.arg_type_name" => (item.metal, at) = (next.map_or("", Note::text).to_string(), at + 1),
            "air.arg_name" => at += 1,
            "air.struct_type_info" => (item.fields, at) = (fields(next.map_or(&[], Note::list)), at + 1),
            word if word.starts_with("air.") => item.words.push(word[4..].to_string()),
            word if !word.is_empty() && item.link.is_empty() => item.link = word.to_string(),
            _ => {}
        }
        at += 1;
    }
    if off {
        item.kind = "nothing".into();
    }
    item
}

/// The names that the notes about inputs and outputs use for numbers, with their types.
pub fn switches(text: &str) -> Vec<(&str, &str)> {
    let mut all = Vec::new();
    for line in text.lines().filter(|line| line.starts_with('!') && line.contains("ptr addrspace(")) {
        for part in line.split("ptr addrspace(").skip(1) {
            let Some(name) = part.split_once(") ").map(|(_, rest)| rest.split([',', '}']).next().unwrap()) else { continue };
            let Some(line) = text.lines().find(|line| line.strip_prefix(name).is_some_and(|rest| rest.starts_with(" = "))) else { continue };
            let Some(at) = line.find(" global ").map(|at| at + 8).or_else(|| line.find(" constant ").map(|at| at + 10)) else { continue };
            let ty = take_type(&line[at..]).0;
            if ty.starts_with('i') && !all.contains(&(name, ty)) {
                all.push((name, ty));
            }
        }
    }
    all
}

pub fn read(text: &str, switches: &Switches) -> Result<Shader, String> {
    let mut lists = HashMap::new();
    let mut kinds = Vec::new();
    for line in text.lines().filter(|line| line.starts_with('!')) {
        let Some((name, list)) = line[1..].split_once(" = ") else { continue };
        let list = list.trim_start_matches("distinct ").trim_start_matches("!{").trim_end_matches('}');
        match name {
            "air.vertex" => kinds.push((Kind::Vertex, list)),
            "air.fragment" => kinds.push((Kind::Fragment, list)),
            "air.kernel" => kinds.push((Kind::Kernel, list)),
            _ => drop(lists.insert(name, list)),
        }
    }
    let notes = Notes(lists, switches);
    let &[(kind, node)] = kinds.as_slice() else { return Err("not one vertex, fragment or calculation shader".into()) };
    let whole = notes.read(node, 0);
    let [Note::Name(name), outputs, inputs, rest @ ..] = whole.list() else { return Err("no list of inputs and outputs".into()) };
    if rest.iter().any(|note| note.list().first().is_some_and(|word| word.text() == "air.patch")) {
        return Err("tessellation".into());
    }
    let sign = [format!("@{name}("), format!("@\"{name}\"(")];
    let (line, define) = text.lines().enumerate().find(|(_, line)| line.starts_with("define") && sign.iter().any(|sign| line.contains(sign))).ok_or("the function itself is missing")?;
    let at = sign.iter().find_map(|sign| define.find(sign).map(|at| at + sign.len())).unwrap();
    let before = define["define".len()..define[..at].rfind('@').unwrap()].trim();
    let result = ["void", "<", "{", "[", "ptr"].iter().find_map(|start| before.find(start)).map_or(before.rsplit(' ').next().unwrap(), |at| &before[at..]).to_string();
    let mut depth = 1;
    let end = define[at..].char_indices().find(|&(_, c)| {
        depth += (c == '(') as i32 - (c == ')') as i32;
        depth == 0
    });
    let types = split(&define[at..at + end.ok_or("the function's line has no end")?.0]).into_iter().map(|part| take_type(part).0.to_string()).collect::<Vec<_>>();
    let mut all = types.iter().map(|ty| Item { ty: ty.clone(), kind: "nothing".into(), ..Item::default() }).collect::<Vec<_>>();
    for input in inputs.list() {
        let number = input.list().first().map_or(-1, Note::number) as usize;
        if let Some(place) = all.get_mut(number) {
            *place = item(input.list(), place.ty.clone(), 1);
        }
    }
    let parts = match result.as_str() {
        "void" => Vec::new(),
        text if text.starts_with("<{") => split(&text[2..text.len() - 2]).into_iter().map(str::to_string).collect(),
        text if text.starts_with('{') => split(&text[1..text.len() - 1]).into_iter().map(str::to_string).collect(),
        text => vec![text.to_string()],
    };
    let outputs = outputs.list();
    if outputs.len() != parts.len() && !(kind == Kind::Kernel) {
        return Err(format!("{} outputs with {} types", outputs.len(), parts.len()));
    }
    let outputs = outputs.iter().zip(parts).map(|(output, ty)| item(output.list(), ty, 0)).collect();
    Ok(Shader { kind, name: name.clone(), result, inputs: all, outputs, line, fast: text.contains("\"air.compile.fast_math_enable\"") })
}
