//! What can be asked for on the command line.
use crate::{card::Card, drive, forward::{Drawer, Forward}, screens, table, wire::{Device, Pc, Wire}, work::Painter};
use std::{env, fs, os::unix::net::UnixListener, path::Path};

pub const HELP: &str = "bench table <file>          writes the table of a made-up RX 7600
bench forward <socket> <folder> [fact=value]...   is the other side of Apple's forwarding Metal part, and writes down
             what comes; facts and values in hexadecimal; SCREEN=1920x1080 plugs in a screen
bench drive <log> <program> [words]...   is that card for a program that runs beside it (see drive.rs)
bench card <socket> [log]   is that card until the virtual PC is switched off; QEMU connects with
                            -device '{\"driver\":\"vfio-user-pci\",\"socket\":{\"type\":\"unix\",\"path\":\"<socket>\"}}'
             SCREENS names what is plugged in, socket by socket: \"qhd+fhd,fhd+hd\" (sizes uhd, qhd, fhd, hd; - for nothing);
             PLUGS=\"90:2:-,100:2:fhd\" pulls out and plugs in later: seconds, socket, sizes or -;
             LIT=1: the PC's start left a picture on the first of them";

pub fn serve(socket: &str, card: &mut dyn Device) -> std::io::Result<()> {
    let _ = fs::remove_file(socket);
    let (line, _) = UnixListener::bind(socket)?.accept()?;
    let end = Wire::new(line).serve(card);
    let _ = fs::remove_file(socket);
    end
}

/// Makes the part that carries out Metal's work. It gets the folder for what it has to say.
pub type Maker = fn(&Path) -> std::io::Result<Box<dyn Drawer>>;

/// Does what the words say. `painter`: the part of the card that draws, if there is one; `drawer`: the one that does so for Metal.
/// False: nobody knows such words.
pub fn run(words: &[String], painter: Option<Box<dyn Painter>>, drawer: Option<Maker>) -> std::io::Result<bool> {
    match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["table", file] => fs::write(file, table::rx7600())?,
        ["card", socket, ref log @ ..] if log.len() < 2 => {
            let mut card = Card::new(log.first().map(fs::File::create).transpose()?)?;
            card.painter = painter;
            card.picture.album = log.first().map(Into::into);
            plug(&mut card, "qhd+fhd,fhd+hd");
            for word in env::var("PLUGS").iter().flat_map(|words| words.split(',')) {
                let parts: Vec<&str> = word.split(':').collect();
                let (Some(seconds), Some(socket)) = (parts[0].parse().ok(), parts[1].parse::<usize>().ok()) else { panic!("{word} is not a plug") };
                let sizes = vec!["-"; socket - 1].join(",") + if socket > 1 { "," } else { "" } + parts[2];
                card.later.push((std::time::Duration::from_secs(seconds), socket - 1, screens::from_words(&sizes).pop().unwrap()));
            }
            let end = serve(socket, &mut card);
            card.unknown.sort_unstable();
            println!("registers that this card does not know: {:05x?}", card.unknown);
            end?;
        }
        ["drive", log, ref words @ ..] if !words.is_empty() => {
            let mut card = Card::new(Some(fs::File::create(log)?))?;
            card.painter = painter;
            card.picture.album = Some(log.into());
            plug(&mut card, "-");
            return if drive::drive(&mut card, words)?.success() { Ok(true) } else { Err(std::io::Error::other("the program found something wrong")) };
        }
        ["forward", socket, folder, ref other @ ..] => {
            let number = |text: &str| u32::from_str_radix(text, 16).map_err(|_| std::io::Error::other(format!("{text} is not a number")));
            let other = other.iter().filter_map(|o| o.split_once('=')).map(|(n, v)| Ok((number(n)?, number(v)?))).collect::<std::io::Result<Vec<_>>>()?;
            // SCREEN=1920x1080 plugs one in
            let size = env::var("SCREEN").ok().and_then(|size| size.split_once('x').and_then(|(w, h)| Some([w.parse().ok()?, h.parse().ok()?])));
            let drawer = drawer.map(|make| make(Path::new(folder))).transpose()?;
            serve(socket, &mut Forward::new(Path::new(folder).to_path_buf(), &other, drawer, size)?)?
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// Plugs in the screens that SCREENS names, or the usual ones.
fn plug(card: &mut Card, usual: &str) {
    for (i, screen) in screens::from_words(&env::var("SCREENS").unwrap_or(usual.into())).into_iter().enumerate() {
        if screen.is_some() {
            card.plug(i, screen, &Pc::default());
        }
    }
    if let Some(socket) = env::var("LIT").ok().and_then(|socket| socket.parse::<usize>().ok()) {
        card.lit(socket - 1);
    }
}
