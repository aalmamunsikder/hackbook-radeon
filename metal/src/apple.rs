//! Carries out what macOS hands over: takes the commands of Apple's forwarding part, and turns each piece of work into orders for the card.
use crate::{
    draw::{self, Blend, Look, Pass, Placed, Table, Target},
    object::{self, byte, double, float, half, long, word, Kind, Level, Object},
    orders::Orders,
    own::{self, Number},
    pictures::{depth, pixel, Order, Picture},
    side::{Doing, Side},
    space::{apple_page, Space, ALL, CARD, PAGE},
};
use bench::{forward::Drawer, wire::Pc};
use shader::{entry, translate::{self, Settings}};
use std::{collections::{BTreeMap, HashMap, HashSet}, fs::File, io::Write as _, os::unix::fs::FileExt as _, path::PathBuf, sync::Arc, time::Instant};

const USER: u32 = 1;

struct Render {
    vertex: Arc<Placed>,
    fragment: Option<Arc<Placed>>,
    blends: [Blend; 8],
}
/// A texture, and where the card really has it.
struct Texture {
    picture: Picture,
    /// Not empty: the card draws in a copy of its own, and this is where the program's sizes stand, layer by layer.
    outside: Vec<Vec<Level>>,
}

struct Task {
    root: u64,
    /// The list of objects: where, and how many bytes.
    list: (u64, u64),
    space: Space,
    objects: HashMap<u32, ([u8; 12], Arc<Object>)>,
    pipelines: HashMap<u32, Doing<Arc<Render>>>,
    kernels: HashMap<u32, Doing<Arc<Placed>>>,
    textures: HashMap<u32, Texture>,
}
impl Task {
    fn forget(&mut self, id: u32, side: &mut Side) {
        self.objects.remove(&id);
        self.pipelines.remove(&id);
        self.kernels.remove(&id);
        if let Some(texture) = self.textures.remove(&id) {
            if !texture.outside.is_empty() || texture.picture.order == Order::Squares {
                side.give(texture.picture.at);
            }
        }
    }
}

pub struct Metal {
    side: Side,
    tasks: BTreeMap<u32, Task>,
    /// The pages that all share, by address.
    shared: BTreeMap<u64, u64>,
    /// Whose addresses the card has now.
    now: Option<u32>,
    log: File,
    folder: PathBuf,
    said: HashMap<String, u32>,
    count: u32,
    shown: HashMap<u32, Instant>,
    /// Set by SEEN=1: keeps every picture that a draw looks at, the first times.
    seen: Option<HashMap<(u32, u32), u32>>,
}

/// What stands on one of the two sides of a draw.
#[derive(Clone, Default)]
struct Bound {
    buffers: BTreeMap<u32, (u32, u64)>,
    textures: BTreeMap<u32, u32>,
    samplers: BTreeMap<u32, (u32, Option<[f32; 2]>)>,
    shared: BTreeMap<u32, u32>,
}
impl Bound {
    fn buffers(&mut self, b: &[u8]) {
        for i in 0..word(b, 4) as usize {
            self.buffers.insert(word(b, 0) + i as u32, (word(b, 8 + 12 * i), long(b, 12 + 12 * i)));
        }
    }
    fn move_buffer(&mut self, b: &[u8]) {
        if let Some(buffer) = self.buffers.get_mut(&word(b, 0)) {
            buffer.1 = long(b, 4);
        }
    }
    fn textures(&mut self, b: &[u8]) {
        for i in 0..word(b, 4) as usize {
            self.textures.insert(word(b, 0) + i as u32, word(b, 8 + 4 * i));
        }
    }
    fn samplers(&mut self, b: &[u8], levels: bool) {
        let count = word(b, 4) as usize;
        for i in 0..count {
            let range = levels.then(|| [float(b, 8 + 4 * (count + i)), float(b, 8 + 4 * (2 * count + i))]);
            self.samplers.insert(word(b, 0) + i as u32, (word(b, 8 + 4 * i), range));
        }
    }
}

/// A pass that is being drawn.
#[derive(Default)]
struct Drawing {
    pass: Pass,
    look: Look,
    pipeline: u32,
    vertex: Bound,
    fragment: Bound,
    /// From which picture to which one samples are joined at the end: number of the colour, target.
    joined: Vec<(usize, Target)>,
    drawn: bool,
}

/// One piece of work on its way.
struct Work<'a> {
    metal: &'a mut Metal,
    task: u32,
    pc: &'a Pc,
    orders: Orders,
    /// Textures that the card has a copy of, and those that it changed.
    fresh: HashSet<u32>,
    changed: HashSet<u32>,
    surfaces: HashSet<u32>,
    /// Pictures that this work's draws look at.
    seen: Vec<(u32, Picture)>,
}

impl Metal {
    pub fn new(side: Side, folder: PathBuf) -> std::io::Result<Metal> {
        std::fs::create_dir_all(&folder)?;
        let log = File::create(folder.join("metal.txt"))?;
        Ok(Metal { side, tasks: BTreeMap::new(), shared: BTreeMap::new(), now: None, log, folder, said: HashMap::new(), count: 0, shown: HashMap::new(), seen: std::env::var_os("SEEN").map(|_| HashMap::new()) })
    }
    fn say(&mut self, text: &str) {
        let _ = writeln!(self.log, "{text}");
    }
    /// Says what can't be done yet, a few times.
    fn missing(&mut self, text: String) {
        let times = self.said.entry(text.clone()).or_default();
        *times += 1;
        if *times <= 3 {
            let count = self.count;
            self.say(&format!("work {count}: MISSING {text}"));
        }
    }

    /// Memory of a task comes or goes: its pages are laid at the same addresses for the card.
    fn memory(&mut self, id: u32, from: u64, size: u64, comes: bool, pc: &Pc) {
        let Some(root) = self.tasks.get(&id).map(|task| task.root) else { return };
        let mut lost = 0;
        for at in (from & !(PAGE - 1)..from + size).step_by(PAGE as usize) {
            let page = comes.then(|| apple_page(pc, root, at)).flatten();
            lost += (comes && page.is_none()) as u32;
            if id == 0 {
                match page {
                    Some(page) => drop(self.shared.insert(at, page)),
                    None => drop(self.shared.remove(&at)),
                }
                for task in self.tasks.values_mut() {
                    task.space.lay(&mut self.side.card, &mut self.side.heap, ALL + at, page);
                }
            } else if let Some(task) = self.tasks.get_mut(&id) {
                task.space.lay(&mut self.side.card, &mut self.side.heap, at, page);
            }
        }
        if lost > 0 {
            self.say(&format!("task {id}: {lost} pages at {from:#x} have no place"));
        }
        self.now = None;
    }

    fn bytes(&self, task: u32, at: u64, size: usize, pc: &Pc) -> Doing<Vec<u8>> {
        let root = self.tasks.get(&task).ok_or("no such task")?.root;
        let mut all = vec![0; size];
        let mut done = 0;
        while done < size {
            let place = at + done as u64;
            let step = ((PAGE - place % PAGE) as usize).min(size - done);
            let page = apple_page(pc, root, place).ok_or_else(|| format!("nothing stands at {place:#x} of task {task}"))?;
            if !pc.read(page + place % PAGE, &mut all[done..done + step]) {
                return Err("memory that the PC has not".into());
            }
            done += step;
        }
        Ok(all)
    }

    fn object(&mut self, task: u32, id: u32, pc: &Pc) -> Doing<Arc<Object>> {
        let list = self.tasks.get(&task).ok_or("no such task")?.list;
        if id as u64 * 12 + 12 > list.1 {
            return Err(format!("object {id} is not in the list"));
        }
        let entry: [u8; 12] = self.bytes(task, list.0 + id as u64 * 12, 12, pc)?.try_into().unwrap();
        let mine = self.tasks.get_mut(&task).unwrap();
        // a shared picture can become another one in the same place: it is read anew each time
        if let Some((_, object)) = mine.objects.get(&id).filter(|(old, object)| *old == entry && !matches!(**object, Object::Surface(_))) {
            return Ok(object.clone());
        }
        mine.forget(id, &mut self.side);
        let (kind, size) = (entry[0] as u32, word(&entry, 0) >> 8);
        if kind == 0 || size > 1 << 20 {
            return Err(format!("object {id} is not there"));
        }
        let description = self.bytes(task, long(&entry, 4), size as usize, pc)?;
        let object = Arc::new(object::read(kind, &description)?);
        self.tasks.get_mut(&task).unwrap().objects.insert(id, (entry, object.clone()));
        Ok(object)
    }

    fn function(&mut self, task: u32, id: u32, settings: Settings, pc: &Pc) -> Doing<Arc<Placed>> {
        let Object::Function { at, size } = *self.object(task, id, pc)? else { return Err(format!("object {id} is no shader")) };
        let library = self.bytes(task, at, size as usize, pc)?;
        let code = object::bitcode(&library).ok_or("a library without code")?;
        let mut key = code.clone();
        key.extend(format!("{:?}", settings.attributes).bytes());
        let start = Instant::now();
        let mut new = false;
        let done = self.side.shader(key, || {
            new = true;
            translate::card(&code, &settings)
        });
        if new {
            let name = done.as_ref().map_or_else(|why| format!("FAILED: {why}"), |shader| shader.name().to_string());
            if done.is_err() {
                let _ = std::fs::write(self.folder.join(format!("task{task}-shader{id}.bc")), &code);
            }
            self.say(&format!("work {}: shader {id} of task {task}: {name} ({} ms)", self.count, start.elapsed().as_millis()));
        }
        done
    }
    fn pipeline(&mut self, task: u32, id: u32, pc: &Pc) -> Doing<Arc<Render>> {
        let object = self.object(task, id, pc)?;
        if let Some(there) = self.tasks[&task].pipelines.get(&id) {
            return there.clone();
        }
        let done = self.make_pipeline(task, &object, pc);
        self.tasks.get_mut(&task).unwrap().pipelines.insert(id, done.clone());
        done
    }
    fn make_pipeline(&mut self, task: u32, object: &Object, pc: &Pc) -> Doing<Arc<Render>> {
        let Object::Render(render) = object else { return Err("this is no pipeline".into()) };
        if !render.unknown.is_empty() {
            self.missing(format!("entries of a pipeline: {:x?}", render.unknown));
        }
        let vertex = self.function(task, render.vertex, Settings { attributes: Some(render.attributes.clone()), constant: 0 }, pc)?;
        let fragment = if render.fragment == 0 { None } else { Some(self.function(task, render.fragment, Settings::default(), pc)?) };
        Ok(Arc::new(Render { vertex, fragment, blends: render.blends }))
    }
    fn kernel(&mut self, task: u32, id: u32, pc: &Pc) -> Doing<Arc<Placed>> {
        let object = self.object(task, id, pc)?;
        if let Some(there) = self.tasks[&task].kernels.get(&id) {
            return there.clone();
        }
        let done = match *object {
            Object::Compute { function } => self.function(task, function, Settings::default(), pc),
            _ => Err("this is no pipeline for a kernel".into()),
        };
        self.tasks.get_mut(&task).unwrap().kernels.insert(id, done.clone());
        done
    }

    fn work(&mut self, task: u32, what: &[u8], pc: &Pc) {
        self.count += 1;
        let count = self.count;
        let start = Instant::now();
        if self.now != Some(task) {
            let Some(mine) = self.tasks.get(&task) else { return self.say(&format!("work {count}: there is no task {task}")) };
            mine.space.give_to(&mut self.side.card, USER);
            self.now = Some(task);
        }
        let orders = self.side.begin();
        let mut work = Work { metal: self, task, pc, orders, fresh: HashSet::new(), changed: HashSet::new(), surfaces: HashSet::new(), seen: Vec::new() };
        // everything that the work names is made ready before
        for i in 0..word(what, 4) as usize {
            let id = word(what, 12 + 24 * i);
            if let Err(why) = work.metal.object(task, id, pc).and_then(|object| if matches!(*object, Object::Texture { .. } | Object::BufferTexture { .. }) { work.texture(id).map(drop) } else { Ok(()) }) {
                work.metal.missing(format!("resource {id} of task {task}: {why}"));
            }
        }
        let list = 12 + word(what, 4) as usize * 24;
        for i in 0..word(what, 8) as usize {
            let (at, size) = (long(what, list + 16 * i), long(what, list + 16 * i + 8) as usize);
            match work.metal.bytes(task, at, size, pc) {
                Ok(piece) => work.piece(&piece),
                Err(why) => work.metal.missing(why),
            }
        }
        let seen = std::mem::take(&mut work.seen);
        let surfaces = work.end();
        seen.into_iter().for_each(|(id, picture)| self.keep_seen(task, id, &picture, pc));
        for why in std::mem::take(&mut self.side.card.trouble) {
            self.say(&format!("work {count}: PAINTER {why}"));
        }
        self.say(&format!("work {count} of task {task}: {} ms", start.elapsed().as_millis()));
        for id in surfaces {
            self.show(id, false, pc);
        }
    }

    fn keep_seen(&mut self, task: u32, id: u32, picture: &Picture, pc: &Pc) {
        let count = self.count;
        let Some(times) = self.seen.as_mut().map(|seen| seen.entry((task, id)).or_default()) else { return };
        *times += 1;
        if *times > 4 {
            return;
        }
        let Some(whole) = picture.whole() else { return };
        let [w, h, _] = whole.extent(0);
        let mut file = format!("P6 {w} {h} 255\n").into_bytes();
        for y in 0..h as i64 {
            let mut row = vec![0; w as usize * whole.bytes() as usize];
            let Some(at) = whole.place(0, y, picture.first[1] as i64, 0) else { return };
            let there = match at {
                CARD.. => self.side.card.memory.read_exact_at(&mut row, at - CARD).is_ok(),
                _ => match self.bytes(if at >= ALL { 0 } else { task }, at % ALL, row.len(), pc) {
                    Ok(bytes) => {
                        row = bytes;
                        true
                    }
                    Err(_) => false,
                },
            };
            if !there {
                return;
            }
            for pixel in row.chunks_exact(whole.bytes() as usize) {
                let all = shader::texture::unpack(whole.format, pixel).map(|x| (f32::from_bits(x).clamp(0.0, 1.0) * 255.0) as u8);
                file.extend(if whole.bytes() == 1 { [all[0]; 3] } else { [all[0], all[1], all[2]] });
            }
        }
        let _ = std::fs::write(self.folder.join(format!("seen-{count:05}-task{task}-{id}-kind{}-{w}x{h}.ppm", picture.format)), file);
    }

    /// Keeps a shared picture that was drawn into, so that a person can look at it.
    fn show(&mut self, id: u32, screen: bool, pc: &Pc) {
        let key = if screen { u32::MAX } else { id };
        if self.shown.get(&key).is_some_and(|last| last.elapsed().as_millis() < 700) {
            return;
        }
        let Ok(object) = self.object(0, id, pc) else { return };
        let Object::Surface(planes) = &*object else { return };
        let &[object::Plane { at, size: [w, h], row, bytes: 4 }] = planes.as_slice() else { return };
        if w < 200 || h < 100 {
            return;
        }
        let Ok(data) = self.bytes(0, at, (row * h) as usize, pc) else { return };
        let mut file = format!("P6 {w} {h} 255\n").into_bytes();
        for y in 0..h {
            data[(row * y) as usize..][..w as usize * 4].chunks_exact(4).for_each(|p| file.extend([p[2], p[1], p[0]]));
        }
        let name = if screen { "screen.ppm".into() } else { format!("surface{id}-{w}x{h}.ppm") };
        let _ = std::fs::write(self.folder.join(name), file);
        self.shown.insert(key, Instant::now());
    }
}

impl Drawer for Metal {
    fn command(&mut self, command: u16, what: &[u8], pc: &Pc) {
        let task = word(what, 0);
        match command {
            0x38 => {
                let Ok(mut space) = self.side.space() else { return self.missing("room for the addresses of a task".into()) };
                for (&at, &page) in &self.shared {
                    space.lay(&mut self.side.card, &mut self.side.heap, ALL + at, Some(page));
                }
                let new = Task { root: (word(what, 12) as u64) << 12, list: (0, 0), space, objects: HashMap::new(), pipelines: HashMap::new(), kernels: HashMap::new(), textures: HashMap::new() };
                self.tasks.insert(task >> 1, new);
            }
            0x20 => {
                if let Some(mut gone) = self.tasks.remove(&task) {
                    gone.textures.keys().copied().collect::<Vec<_>>().into_iter().for_each(|id| gone.forget(id, &mut self.side));
                    gone.space.end(&mut self.side.heap);
                }
                self.now = None;
            }
            0x33 => {
                if let Some(mine) = self.tasks.get_mut(&task) {
                    mine.list = ((word(what, 4) as u64) << 12, word(what, 8) as u64);
                }
            }
            0x39 => self.memory(task, long(what, 4), long(what, 12), true, pc),
            0x22 => self.memory(task, long(what, 4), long(what, 12), false, pc),
            0x25 => {
                if let Some(mine) = self.tasks.get_mut(&task) {
                    mine.forget(word(what, 4), &mut self.side);
                }
            }
            // a shared picture goes
            0x36 => {
                if let Some(all) = self.tasks.get_mut(&0) {
                    all.forget(task, &mut self.side);
                }
            }
            0x37 => self.work(task, what, pc),
            // the screen shows a shared picture
            6 | 7 => self.show(word(what, if command == 6 { 4 } else { 8 }), true, pc),
            _ => {}
        }
    }
}

fn wide(b: &[u8], at: usize, long_form: bool) -> u64 {
    if long_form { long(b, at * 4) } else { half(b, at) as u64 }
}
fn range(b: &[u8], at: usize) -> [u32; 3] {
    [0, 8, 16].map(|i| long(b, at + i) as u32)
}

impl Work<'_> {
    fn buffer(&mut self, id: u32) -> Doing<(u64, u64)> {
        match *self.metal.object(self.task, id, self.pc)? {
            Object::Buffer { at, size } => Ok((at, size)),
            _ => Err(format!("object {id} is no buffer")),
        }
    }

    fn picture(kind: &Kind) -> Picture {
        let layers = kind.layers * if matches!(kind.shape, 5 | 6) { 6 } else { 1 };
        let order = draw::order(kind.format, kind.samples);
        Picture { format: kind.format, shape: kind.shape, size: kind.size, levels: kind.levels, all: kind.levels, layers, samples: kind.samples, order, at: 0, stencil: 0, row: 0, first: [0; 2], swizzle: [2, 3, 4, 5] }
    }
    /// The picture behind an object, with all that the card needs of it in its place.
    fn texture(&mut self, id: u32) -> Doing<Picture> {
        let object = self.metal.object(self.task, id, self.pc)?;
        match &*object {
            Object::View { of, format, shape, levels, layers, swizzle } => {
                let mut picture = self.texture(*of)?;
                if picture.order == Order::Squares && picture.format != *format && !matches!(format, 260 | 261) && pixel(*format).map(|p| p.draw.0) != pixel(picture.format).map(|p| p.draw.0) {
                    return Err(format!("a view of depth as {format}"));
                }
                if matches!(format, 253 | 261) && picture.stencil != 0 {
                    picture.at = picture.stencil;
                }
                picture.format = *format;
                picture.shape = shape.unwrap_or(picture.shape);
                if let Some([first, count]) = *levels {
                    picture.first[0] += first;
                    picture.levels = count;
                }
                if let Some([first, count]) = *layers {
                    picture.first[1] += first;
                    picture.layers = count;
                }
                if let Some(how) = swizzle {
                    picture.swizzle = how.map(|part| if part < 2 { part } else { picture.swizzle[(part as usize - 2).min(3)] });
                }
                Ok(picture)
            }
            Object::SurfaceTexture { surface, kind, plane } => {
                let there = self.metal.object(0, *surface, self.pc)?;
                let Object::Surface(planes) = &*there else { return Err("a shared picture that is none".into()) };
                let &object::Plane { at, row, .. } = planes.get(*plane as usize).ok_or("a part that a shared picture has not")?;
                let mut picture = Self::picture(kind);
                let bytes = picture.whole().ok_or_else(|| format!("pictures of kind {}", kind.format))?.bytes() as u32;
                self.surfaces.insert(*surface);
                if row % 256 != 0 || row % bytes != 0 || at % 256 != 0 {
                    // the card can't use such rows: it gets a copy
                    let outside = vec![vec![Level { at: ALL + at, image: 0, row: row as u64, size: kind.size }]];
                    let mine = self.metal.tasks.get_mut(&self.task).unwrap();
                    if mine.textures.get(&id).is_some_and(|old| old.outside != outside) {
                        let old = mine.textures.remove(&id).unwrap();
                        self.metal.side.give(old.picture.at);
                        self.fresh.remove(&id);
                    }
                    return self.stored(id, kind, outside);
                }
                (picture.at, picture.row) = (ALL + at, row / bytes);
                Ok(picture)
            }
            Object::Texture { kind, levels } => self.stored(id, kind, vec![levels.clone()]),
            Object::BufferTexture { buffer, at, row, kind } => {
                let (start, _) = self.buffer(*buffer)?;
                self.stored(id, kind, vec![vec![Level { at: start + at, image: row * kind.size[1] as u64, row: *row, size: kind.size }]])
            }
            _ => Err(format!("object {id} is no texture")),
        }
    }
    fn stored(&mut self, id: u32, kind: &Kind, outside: Vec<Vec<Level>>) -> Doing<Picture> {
        if !self.metal.tasks[&self.task].textures.contains_key(&id) {
            let new = self.place(kind, outside)?;
            self.metal.tasks.get_mut(&self.task).unwrap().textures.insert(id, new);
        }
        let texture = &self.metal.tasks[&self.task].textures[&id];
        let picture = texture.picture.clone();
        if !texture.outside.is_empty() && self.fresh.insert(id) {
            self.carry(id, true);
        }
        Ok(picture)
    }
    /// Decides where the card has a texture: in place, if its rows are as the card needs them, or in a copy.
    fn place(&mut self, kind: &Kind, outside: Vec<Vec<Level>>) -> Doing<Texture> {
        let mut picture = Self::picture(kind);
        let whole = picture.whole().ok_or_else(|| format!("pictures of kind {}", kind.format))?;
        if picture.order == Order::Squares {
            picture.at = self.metal.side.keep(picture.bytes(), 1 << 16)?;
            if depth(kind.format) == Some((3, true)) {
                // the stencil stands behind the depth
                let extra = Picture { format: 253, ..picture.clone() };
                self.metal.side.give(picture.at);
                let first = picture.bytes().next_multiple_of(1 << 16);
                picture.at = self.metal.side.keep(first + extra.bytes(), 1 << 16)?;
                picture.stencil = picture.at + first;
            }
            return Ok(Texture { picture, outside: Vec::new() });
        }
        let first = &outside[0][0];
        if kind.levels == 1 && picture.layers == 1 && kind.shape == 2 && first.row % 256 == 0 && first.at % 256 == 0 && first.row % whole.bytes() == 0 {
            (picture.at, picture.row) = (first.at, (first.row / whole.bytes()) as u32);
            return Ok(Texture { picture, outside: Vec::new() });
        }
        picture.at = self.metal.side.keep(picture.bytes(), 1 << 12)?;
        Ok(Texture { picture, outside })
    }
    /// Copies a texture between the program's memory and the card's.
    fn carry(&mut self, id: u32, inwards: bool) {
        let texture = &self.metal.tasks[&self.task].textures[&id];
        let Some(whole) = texture.picture.whole() else { return };
        let deep = texture.picture.shape == 7;
        self.orders.wait();
        for (number, level) in texture.outside[0].iter().enumerate().take(whole.levels as usize) {
            let layers = if deep { level.size[2] } else { texture.picture.layers };
            for layer in 0..layers {
                let Some(inside) = whole.place(0, 0, layer as i64, number as u32) else { continue };
                let outside = level.at + level.image * layer as u64;
                let (row, size) = (whole.rows(number as u32).0, level.size[0] as u64 * whole.bytes());
                if row == level.row {
                    let all = row * (level.size[1] as u64 - 1) + size;
                    let (from, to) = if inwards { (outside, inside) } else { (inside, outside) };
                    self.orders.copy(Ok(from), to, all);
                    continue;
                }
                for y in 0..level.size[1] as u64 {
                    let (inside, outside) = (inside + row * y, outside + level.row * y);
                    let (from, to) = if inwards { (outside, inside) } else { (inside, outside) };
                    self.orders.copy(Ok(from), to, size);
                }
            }
        }
        self.orders.copied();
        self.orders.wait();
    }
    /// The object that a texture really is, behind all views.
    fn behind(&mut self, id: u32) -> u32 {
        match self.metal.object(self.task, id, self.pc).as_deref() {
            Ok(Object::View { of, .. }) => {
                let of = *of;
                self.behind(of)
            }
            _ => id,
        }
    }
    fn target(&mut self, id: u32, level: u32, slice: u32, plane: u32) -> Doing<Target> {
        let picture = self.texture(id)?;
        let behind = self.behind(id);
        self.changed.insert(behind);
        let layer = if picture.shape == 7 { plane } else { slice };
        Ok((picture, level, layer))
    }

    /// Lets the card do what is written so far, and goes on with an empty list.
    fn flush(&mut self) {
        self.orders.wait();
        self.metal.side.run(USER, &self.orders, self.pc);
        self.orders = self.metal.side.begin();
    }
    fn end(mut self) -> HashSet<u32> {
        let changed = self.changed.iter().copied().filter(|id| self.fresh.contains(id)).collect::<Vec<_>>();
        changed.into_iter().for_each(|id| self.carry(id, false));
        self.orders.wait();
        self.metal.side.run(USER, &self.orders, self.pc);
        self.surfaces
    }

    fn piece(&mut self, all: &[u8]) {
        let (mut at, mut drawing, mut kernel) = (8, None::<Drawing>, (0u32, Bound::default()));
        while at + 8 <= all.len() {
            let (op, size) = (word(all, at), word(all, at + 4) as usize);
            if size < 8 || at + size > all.len() {
                self.metal.missing(format!("a command {op:#x} of {size} bytes"));
                break;
            }
            let b = &all[at + 8..at + size];
            at += size;
            let done = match op {
                0x1a => {
                    self.finish(drawing.take());
                    self.start(b).map(|new| drawing = Some(new))
                }
                0..=199 => match &mut drawing {
                    Some(drawing) => self.draw(drawing, op, b),
                    None => Ok(()), // what comes before a pass begins
                },
                200..=299 => {
                    self.finish(drawing.take());
                    self.calculate(&mut kernel, op, b)
                }
                300..=399 => {
                    self.finish(drawing.take());
                    kernel = Default::default();
                    self.copy(op, b)
                }
                _ => Ok(()),
            };
            if let Err(why) = done {
                self.metal.missing(format!("task {}, command {op:#x}: {why}", self.task));
            }
        }
        self.finish(drawing);
    }

    fn start(&mut self, b: &[u8]) -> Doing<Drawing> {
        let mut new = Drawing::default();
        let layers = long(b, 0x230).max(1) as u32;
        let mut clear = Vec::new();
        let mut plain = [0u8; 128];
        for i in 0..8 {
            let c = &b[0x4c + 0x3c * i..];
            if word(c, 0) == 0 {
                continue;
            }
            new.pass.colours[i] = Some(self.target(word(c, 0), half(c, 8), half(c, 10), half(c, 12))?);
            let (load, store) = (half(c, 0x14), half(c, 0x16));
            if store >= 2 && word(c, 4) != 0 {
                new.joined.push((i, self.target(word(c, 4), half(c, 14), half(c, 16), half(c, 18))?));
            }
            if load == 2 {
                let kind = Number::of(new.pass.colours[i].as_ref().unwrap().0.format);
                clear.push((i, kind));
                for part in 0..4 {
                    let x = double(c, 0x1c + 8 * part);
                    let word = match kind {
                        Number::Float => (x as f32).to_bits(),
                        Number::Uint => x as u32,
                        Number::Int => x as i32 as u32,
                    };
                    plain[16 * i + 4 * part..][..4].copy_from_slice(&word.to_le_bytes());
                }
            }
        }
        let (mut z, mut s) = (None, None);
        for (start, stencil) in [(0, false), (0x28, true)] {
            let d = &b[start..];
            if word(d, 0) == 0 {
                continue;
            }
            let target = self.target(word(d, 0), half(d, 8), half(d, 10), half(d, 12))?;
            if stencil {
                s = (half(d, 0x14) == 2).then(|| word(d, 0x1c));
                new.pass.stencil = Some(target);
            } else {
                z = (half(d, 0x14) == 2).then(|| double(d, 0x1c) as f32);
                new.pass.depth = Some(target);
            }
            if half(d, 0x16) >= 2 {
                self.metal.missing("joining the samples of depth".into());
            }
        }
        self.orders.wait();
        draw::pass(&new.pass, &mut self.orders)?;
        if !clear.is_empty() || z.is_some() || s.is_some() {
            let mut look = Look { depth: draw::Depth { compare: 7, write: z.is_some(), sides: [None; 2] }, clamp: true, ..Look::default() };
            if let Some(value) = s {
                look.stencil = [value; 2];
                look.depth.sides = [Some(draw::Stencil { compare: 7, act: [0, 0, 2], read: 0xff, write: 0xff }); 2];
            }
            // pictures that keep what they have are left alone
            (0..8).for_each(|i| look.blends[i].write = if clear.iter().any(|one| one.0 == i) { 15 } else { 0 });
            self.everywhere(&new.pass, &look, z.unwrap_or(0.0), if clear.is_empty() { None } else { Some(own::colours(&clear)) }, &plain, None, layers)?;
        }
        Ok(new)
    }

    /// Draws over a whole picture with one of our own shaders. `plain`: its buffer 0.
    #[allow(clippy::too_many_arguments)]
    fn everywhere(&mut self, pass: &Pass, look: &Look, deep: f32, shader: Option<String>, plain: &[u8], seen: Option<Picture>, layers: u32) -> Doing<()> {
        let side = &mut self.metal.side;
        let all = side.from_text(&own::everything())?;
        let shader = shader.map(|text| side.from_text(&text)).transpose()?;
        let (mut a, mut b) = (Table::default(), Table::default());
        a.slot(0, side.small(&deep.to_le_bytes())?);
        b.slot(0, side.small(plain)?);
        if let Some(picture) = seen {
            let words = picture.words().ok_or("a picture that can't be read")?;
            b.slot(entry::TEXTURES, side.small(&words.map(u32::to_le_bytes).concat())?);
            // the nearest pixels are mixed, and beyond the edge the last one counts
            b.slot(entry::SAMPLERS, side.small(&[2 | 2 << 3 | 2 << 6, 0, 1 << 20 | 1 << 22, 0].map(u32::to_le_bytes).concat())?);
        }
        let tables = [side.table(&mut a)?, side.table(&mut b)?];
        draw::shaders(&all, shader.as_deref(), tables, 3, pass, &mut self.orders)?;
        draw::look(look, pass, &mut self.orders);
        self.orders.draw(4, layers, 3);
        Ok(())
    }

    fn finish(&mut self, drawing: Option<Drawing>) {
        let Some(drawing) = drawing else { return };
        self.orders.wait();
        for (i, target) in drawing.joined {
            let from = drawing.pass.colours[i].clone().unwrap().0;
            if let Err(why) = self.join(from, target) {
                self.metal.missing(format!("joining samples: {why}"));
            }
        }
        if drawing.drawn && self.metal.side.nearly_full() {
            self.flush();
        }
    }
    fn join(&mut self, from: Picture, target: Target) -> Doing<()> {
        let mut pass = Pass::default();
        pass.colours[0] = Some(target);
        draw::pass(&pass, &mut self.orders)?;
        self.everywhere(&pass, &Look::default(), 0.0, Some(own::join(from.samples)), &[0; 16], Some(from), 1)?;
        self.orders.wait();
        Ok(())
    }

    /// Writes down what a shader finds through its table.
    fn table(&mut self, bound: &Bound, shader: &Placed, changes: bool) -> Doing<Table> {
        let mut table = Table::default();
        for (&number, &(id, offset)) in &bound.buffers {
            if id != 0 {
                let (at, _) = self.buffer(id)?;
                table.slot(entry::BUFFERS + number as u64, at + offset);
            }
        }
        for item in &shader.code.shader.inputs {
            for i in 0..item.count.max(1) as u32 {
                let number = item.place as u32 + i;
                match item.kind.as_str() {
                    "texture" => {
                        let Some(&id) = bound.textures.get(&number).filter(|&&id| id != 0) else { continue };
                        let picture = self.texture(id)?;
                        if item.words.iter().any(|word| word.contains("write")) && changes {
                            let behind = self.behind(id);
                            self.changed.insert(behind);
                        }
                        if self.metal.seen.is_some() && picture.order == Order::Flat {
                            self.seen.push((id, picture.clone()));
                        }
                        let words = picture.words().ok_or("a picture that can't be read")?;
                        table.slot(entry::TEXTURES + number as u64, self.metal.side.small(&words.map(u32::to_le_bytes).concat())?);
                    }
                    "sampler" => {
                        let Some(&(id, range)) = bound.samplers.get(&number).filter(|one| one.0 != 0) else { continue };
                        let Object::Sampler(mut words) = *self.metal.object(self.task, id, self.pc)? else { return Err(format!("object {id} is no sampler")) };
                        if let Some(range) = range {
                            let [low, high] = range.map(|level| (level.clamp(0.0, 15.99) * 256.0) as u32);
                            words[1] = low | high << 12;
                        }
                        table.slot(entry::SAMPLERS + number as u64, self.metal.side.small(&words.map(u32::to_le_bytes).concat())?);
                    }
                    _ => {}
                }
            }
        }
        Ok(table)
    }

    fn draw(&mut self, drawing: &mut Drawing, op: u32, b: &[u8]) -> Doing<()> {
        let look = &mut drawing.look;
        let rect = |b: &[u8]| [0, 8, 16, 24].map(|at| long(b, at).min(16384) as u32);
        let port = |b: &[u8]| [0, 8, 16, 24, 32, 40].map(|at| double(b, at));
        // kind, indices (kind, buffer, offset), start, count, instances, first corner, first instance
        let (kind, indices, start, count, instances, corner, instance) = match op {
            0 => (word(b, 0), None, long(b, 4), long(b, 12), 1, 0, 0),
            1 => (word(b, 0), None, half(b, 4) as u64, half(b, 6) as u64, 1, 0, 0),
            2 | 4 => (half(b, if op == 2 { 0x18 } else { 0x20 }), None, long(b, 0), long(b, 8), long(b, 16), 0, if op == 4 { long(b, 24) } else { 0 }),
            3 | 5 => (half(b, if op == 3 { 6 } else { 8 }), None, half(b, 0) as u64, half(b, 2) as u64, half(b, 4) as u64, 0, if op == 5 { half(b, 6) as u64 } else { 0 }),
            6..=9 => {
                let far = op % 2 == 0;
                let more = if op >= 8 { wide(&b[8..], 4, far) } else { 1 };
                (half(b, 0), Some((half(b, 2), word(b, 4), wide(&b[8..], 2, far))), 0, wide(&b[8..], 0, far), more, 0, 0)
            }
            0xa | 0xb | 0x1c | 0x1d => {
                let far = op & 1 == 0;
                let get = |at| wide(&b[8..], at, far);
                (half(b, 0), Some((half(b, 2), word(b, 4), get(0))), 0, get(2), get(4), if far { get(6) as i64 } else { get(6) as i16 as i64 }, get(8))
            }
            _ => {
                match op {
                    0x74 => drawing.pipeline = word(b, 0),
                    0x7d => drawing.vertex.buffers(b),
                    0x6e => drawing.fragment.buffers(b),
                    0x7e => drawing.vertex.move_buffer(b),
                    0x6f => drawing.fragment.move_buffer(b),
                    0x7f | 0x80 => drawing.vertex.samplers(b, op == 0x80),
                    0x70 | 0x71 => drawing.fragment.samplers(b, op == 0x71),
                    0x81 => drawing.vertex.textures(b),
                    0x72 => drawing.fragment.textures(b),
                    0x82 => look.ports = vec![port(b)],
                    0x83 => look.ports = (0..word(b, 0) as usize).map(|i| port(&b[b.len() - 48 * (word(b, 0) as usize - i)..])).collect(),
                    0x75 => look.cuts = vec![rect(b)],
                    0x76 => look.cuts = (0..word(b, 0) as usize).map(|i| rect(&b[8 + 32 * i..])).collect(),
                    0x68 => {
                        let id = word(b, 0);
                        look.depth = match &*self.metal.object(self.task, id, self.pc)? {
                            Object::Depth(depth) => *depth,
                            _ => return Err(format!("object {id} is no state of depth")),
                        };
                    }
                    0x6b => look.cull = word(b, 0),
                    0x6c => look.bias = [float(b, 0), float(b, 4), float(b, 8)],
                    0x6d => look.clamp = word(b, 0) == 1,
                    0x73 => look.front = word(b, 0),
                    0x7c => look.lines = word(b, 0) == 1,
                    0x77 => look.stencil = [word(b, 0), word(b, 4)],
                    0x65 => look.colour = [0, 4, 8, 12].map(|at| float(b, at)),
                    // how samples are stored, which memory is used, names for debugging
                    0x66 | 0x67 | 0x15 | 0x1e..=0x24 => {}
                    0x16 | 0x17 => self.orders.wait(),
                    _ => return Err("not known yet".into()),
                }
                return Ok(());
            }
        };
        if count == 0 || instances == 0 {
            return Ok(());
        }
        let pipeline = self.metal.pipeline(self.task, drawing.pipeline, self.pc).map_err(|why| format!("no pipeline {}: {why}", drawing.pipeline))?;
        let kind_there = draw::shape(kind).ok_or_else(|| format!("shapes of kind {kind}"))?;
        let mut a = self.table(&drawing.vertex, &pipeline.vertex, true)?;
        a.fact(48, &[(start as i64 + corner) as u32, instance as u32]);
        let mut b = match &pipeline.fragment {
            Some(fragment) => self.table(&drawing.fragment, fragment, true)?,
            None => Table::default(),
        };
        let side = &mut self.metal.side;
        let tables = [side.table(&mut a)?, side.table(&mut b)?];
        draw::shaders(&pipeline.vertex, pipeline.fragment.as_deref(), tables, kind, &drawing.pass, &mut self.orders)?;
        drawing.look.blends = pipeline.blends;
        draw::look(&drawing.look, &drawing.pass, &mut self.orders);
        match indices {
            None => self.orders.draw(kind_there, instances as u32, count as u32),
            Some((wide, buffer, offset)) => {
                let at = self.buffer(buffer)?.0 + offset;
                self.orders.draw_indexed(kind_there, instances as u32, count as u32, at, wide == 1);
            }
        }
        drawing.drawn = true;
        if self.metal.side.nearly_full() {
            self.flush();
            draw::pass(&drawing.pass, &mut self.orders)?;
        }
        Ok(())
    }

    fn calculate(&mut self, (kernel, bound): &mut (u32, Bound), op: u32, b: &[u8]) -> Doing<()> {
        match op {
            0xd0 => *kernel = word(b, 0),
            0xcb => bound.buffers(b),
            0xcf => bound.move_buffer(b),
            0xcc | 0xcd => bound.samplers(b, op == 0xcd),
            0xce => bound.textures(b),
            0xd3 => drop(bound.shared.insert(word(b, 0), long(b, 4) as u32)),
            0xc8 | 0xca => {
                let shader = self.metal.kernel(self.task, *kernel, self.pc)?;
                let (groups, size) = (range(b, 0), range(b, 24));
                if groups.contains(&0) || size.contains(&0) {
                    return Ok(());
                }
                let mut table = self.table(bound, &shader, true)?;
                let own = draw::own_shared(&shader);
                let mut shared = 0;
                for (&number, &bytes) in &bound.shared {
                    table.slot(entry::SHARED + number as u64, (own + shared) as u64);
                    shared += bytes.next_multiple_of(16);
                }
                let (whole, threads) = if op == 0xc8 { (groups, [0, 1, 2].map(|i| groups[i] * size[i])) } else { ([0, 1, 2].map(|i| groups[i].div_ceil(size[i])), groups) };
                table.fact(0, &size);
                table.fact(16, &whole);
                table.fact(32, &threads);
                let table = self.metal.side.table(&mut table)?;
                self.orders.wait();
                draw::kernel(&shader, table, size, shared, &mut self.orders);
                if op == 0xc8 {
                    self.orders.dispatch(groups);
                } else {
                    self.orders.dispatch_threads(threads);
                }
                self.orders.wait();
                if self.metal.side.nearly_full() {
                    self.flush();
                }
            }
            _ => return Err("not known yet".into()),
        }
        Ok(())
    }

    /// Bytes from one row to the next, and the place of a pixel, in a picture of rows.
    fn rows(&mut self, id: u32, origin: [u32; 3], slice: u32, level: u32) -> Doing<(u64, u64, u64, u64)> {
        let picture = self.texture(id)?;
        if picture.order == Order::Squares {
            return Err(format!("copies of pictures of kind {} with {} samples", picture.format, picture.samples));
        }
        let whole = picture.whole().ok_or("an unknown kind of picture")?;
        let layer = if picture.shape == 7 { origin[2] } else { slice + picture.first[1] };
        let level = level + picture.first[0];
        let at = whole.place(origin[0] as i64, origin[1] as i64, layer as i64, level).ok_or("a place outside of a picture")?;
        Ok((at, whole.rows(level).0, whole.step(), whole.bytes()))
    }
    fn blocks(&mut self, from: [u64; 3], to: [u64; 3], size: [u32; 3], bytes: u64) {
        self.orders.wait();
        for z in 0..size[2] as u64 {
            for y in 0..size[1] as u64 {
                self.orders.copy(Ok(from[0] + from[1] * y + from[2] * z), to[0] + to[1] * y + to[2] * z, size[0] as u64 * bytes);
            }
        }
        self.orders.copied();
        self.orders.wait();
    }
    fn change(&mut self, id: u32) {
        let behind = self.behind(id);
        self.changed.insert(behind);
    }
    fn copy(&mut self, op: u32, b: &[u8]) -> Doing<()> {
        match op {
            0x12c => {
                let (at, row, step, bytes) = self.rows(word(b, 4), range(b, 0x38), half(b, 0x50), half(b, 0x52))?;
                let from = self.buffer(word(b, 0))?.0 + long(b, 8);
                self.blocks([from, long(b, 16), long(b, 24)], [at, row, step], range(b, 0x20), bytes);
                self.change(word(b, 4));
            }
            0x12e => {
                let (at, row, step, bytes) = self.rows(word(b, 0), range(b, 8), half(b, 0x50), half(b, 0x52))?;
                let to = self.buffer(word(b, 4))?.0 + long(b, 0x38);
                self.blocks([at, row, step], [to, long(b, 0x40), long(b, 0x48)], range(b, 0x20), bytes);
            }
            0x12f | 0x130 => {
                let (from, row, step, bytes) = self.rows(word(b, 0), range(b, 8), half(b, 0x50), half(b, 0x52))?;
                let (to, other, far, _) = self.rows(word(b, 4), range(b, 0x38), half(b, 0x54), half(b, 0x56))?;
                self.blocks([from, row, step], [to, other, far], range(b, 0x20), bytes);
                self.change(word(b, 4));
            }
            0x12d => {
                let (from, to) = (self.buffer(word(b, 0))?.0 + long(b, 8), self.buffer(word(b, 4))?.0 + long(b, 16));
                self.orders.wait();
                self.orders.copy(Ok(from), to, long(b, 24));
                self.orders.copied();
                self.orders.wait();
            }
            0x132 => {
                let (at, size) = (self.buffer(word(b, 0))?.0 + long(b, 4), long(b, 12));
                self.orders.wait();
                self.orders.copy(Err(byte(b, 20) * 0x0101_0101), at, size);
                self.orders.copied();
                self.orders.wait();
            }
            0x133 => {
                let id = word(b, 0);
                let picture = self.texture(id)?;
                for level in 1..picture.levels {
                    for layer in 0..if picture.shape == 7 { (picture.size[2] >> level).max(1) } else { picture.layers } {
                        if picture.shape == 7 {
                            return Err("smaller sizes of a deep picture".into());
                        }
                        let mut pass = Pass::default();
                        pass.colours[0] = Some((picture.clone(), level, layer));
                        let [w, h] = pass.size().map(|n| 1.0 / n as f32);
                        let mut seen = picture.clone();
                        seen.shape = 2;
                        seen.first = [picture.first[0] + level - 1, picture.first[1] + layer];
                        seen.levels = 1;
                        self.orders.wait();
                        draw::pass(&pass, &mut self.orders)?;
                        let plain = [w, h, 0.0, 0.0].map(f32::to_le_bytes).concat();
                        self.everywhere(&pass, &Look::default(), 0.0, Some(own::smaller()), &plain, Some(seen), 1)?;
                    }
                }
                self.orders.wait();
                self.change(id);
            }
            0x13a | 0x13b => {} // everything stands in the PC's memory at the end of the work anyway
            _ => return Err("not known yet".into()),
        }
        Ok(())
    }
}
