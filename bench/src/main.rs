use bench::{card::Card, table, wire::Wire};
use std::{env, fs, os::unix::net::UnixListener, process::ExitCode};

const HELP: &str = "bench table <file>          writes the table of a made-up RX 7600
bench card <socket> [log]   is that card until the virtual PC is switched off; QEMU connects with
                            -device '{\"driver\":\"vfio-user-pci\",\"socket\":{\"type\":\"unix\",\"path\":\"<socket>\"}}'";

fn run() -> std::io::Result<bool> {
    let words: Vec<String> = env::args().skip(1).collect();
    match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["table", file] => fs::write(file, table::rx7600())?,
        ["card", socket, ref log @ ..] if log.len() < 2 => {
            let _ = fs::remove_file(socket);
            let door = UnixListener::bind(socket)?;
            let mut card = Card::new(log.first().map(fs::File::create).transpose()?)?;
            let (line, _) = door.accept()?;
            let end = Wire::new(line).serve(&mut card);
            let _ = fs::remove_file(socket);
            card.unknown.sort_unstable();
            println!("registers that this card does not know: {:05x?}", card.unknown);
            end?;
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
