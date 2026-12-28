use bench::{card::Card, drive, forward::Forward, table, wire::{Device, Wire}};
use std::{env, fs, os::unix::net::UnixListener, path::Path, process::ExitCode};

const HELP: &str = "bench table <file>          writes the table of a made-up RX 7600
bench forward <socket> <folder> [fact=value]...   is the other side of Apple's forwarding Metal part, and writes down
             what comes; facts and values in hexadecimal
bench drive <log> <program> [words]...   is that card for a program that runs beside it (see drive.rs)
bench card <socket> [log]   is that card until the virtual PC is switched off; QEMU connects with
                            -device '{\"driver\":\"vfio-user-pci\",\"socket\":{\"type\":\"unix\",\"path\":\"<socket>\"}}'";

fn serve(socket: &str, card: &mut dyn Device) -> std::io::Result<()> {
    let _ = fs::remove_file(socket);
    let (line, _) = UnixListener::bind(socket)?.accept()?;
    let end = Wire::new(line).serve(card);
    let _ = fs::remove_file(socket);
    end
}

fn run() -> std::io::Result<bool> {
    let words: Vec<String> = env::args().skip(1).collect();
    match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["table", file] => fs::write(file, table::rx7600())?,
        ["card", socket, ref log @ ..] if log.len() < 2 => {
            let mut card = Card::new(log.first().map(fs::File::create).transpose()?)?;
            let end = serve(socket, &mut card);
            card.unknown.sort_unstable();
            println!("registers that this card does not know: {:05x?}", card.unknown);
            end?;
        }
        ["drive", log, ref words @ ..] if !words.is_empty() => {
            let mut card = Card::new(Some(fs::File::create(log)?))?;
            return if drive::drive(&mut card, words)?.success() { Ok(true) } else { Err(std::io::Error::other("the program found something wrong")) };
        }
        ["forward", socket, folder, ref other @ ..] => {
            let number = |text: &str| u32::from_str_radix(text, 16).map_err(|_| std::io::Error::other(format!("{text} is not a number")));
            let other = other.iter().filter_map(|o| o.split_once('=')).map(|(n, v)| Ok((number(n)?, number(v)?))).collect::<std::io::Result<Vec<_>>>()?;
            serve(socket, &mut Forward::new(Path::new(folder).to_path_buf(), &other)?)?
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            eprintln!("{HELP}");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
