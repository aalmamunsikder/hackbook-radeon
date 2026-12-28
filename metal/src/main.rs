use bench::run::{run, HELP};
use bench::{card::Card, forward::Drawer};
use metal::{apple::Metal, paint::Painter, side::Side};
use std::{env, fs::File, io::Error, path::Path, process::ExitCode};

/// Our own drawing code in front of the made-up card.
fn drawer(folder: &Path) -> std::io::Result<Box<dyn Drawer>> {
    std::fs::create_dir_all(folder)?;
    let mut card = Card::new(env::var_os("CARD_LOG").map(|_| File::create(folder.join("card.txt"))).transpose()?)?;
    card.painter = Some(Box::new(Painter::new()));
    Ok(Box::new(Metal::new(Side::new(card).map_err(Error::other)?, folder.to_path_buf())?))
}

fn main() -> ExitCode {
    let words: Vec<String> = env::args().skip(1).collect();
    match run(&words, Some(Box::new(Painter::new())), Some(drawer)) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            eprintln!("The same as the program bench, but this card really draws:\n{HELP}");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
