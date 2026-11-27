use std::env;
use std::error::Error;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;
use std::process::ExitCode;

use heritage_clipper::{MAX_SOURCE_BYTES, run};

const USAGE: &str = "Usage: heritage-clipper run <program.prg>";

fn main() -> ExitCode {
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    let path = match arguments.as_slice() {
        [argument] if argument == "--help" || argument == "-h" => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        [command, path] if command == "run" => Path::new(path),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match execute(path) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}: {error}", path.display());
            ExitCode::FAILURE
        }
    }
}

fn execute(path: &Path) -> Result<(), Box<dyn Error>> {
    if !fs::metadata(path)?.is_file() {
        return Err("expected a regular program file".into());
    }
    let mut source = Vec::new();
    File::open(path)?
        .take(MAX_SOURCE_BYTES as u64 + 1)
        .read_to_end(&mut source)?;
    if source.len() > MAX_SOURCE_BYTES {
        return Err("source size limit exceeded".into());
    }
    run(std::str::from_utf8(&source)?, &mut io::stdout().lock())?;
    Ok(())
}
