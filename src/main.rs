use std::env;
use std::error::Error;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::ExitCode;

use heritage_clipper::{MAX_SOURCE_BYTES, run_console_in, run_in};
use heritage_dos_console::{CrosstermBackend, HeadlessBackend, parse_scripted_keys};

const USAGE: &str = "Usage: heritage-clipper run <program.prg>\n       \
heritage-clipper run --tui <program.prg>\n       \
heritage-clipper run --headless-keys <keys.txt> <program.prg>";

enum Mode<'a> {
    Batch,
    Tui,
    Headless(&'a Path),
}

fn main() -> ExitCode {
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    let (mode, path) = match arguments.as_slice() {
        [argument] if argument == "--help" || argument == "-h" => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        [command, path] if command == "run" => (Mode::Batch, Path::new(path)),
        [command, flag, path] if command == "run" && flag == "--tui" => {
            (Mode::Tui, Path::new(path))
        }
        [command, flag, keys, path] if command == "run" && flag == "--headless-keys" => {
            (Mode::Headless(Path::new(keys)), Path::new(path))
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match execute(mode, path) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}: {error}", path.display());
            ExitCode::FAILURE
        }
    }
}

fn execute(mode: Mode<'_>, path: &Path) -> Result<(), Box<dyn Error>> {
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
    let source = std::str::from_utf8(&source)?;
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    match mode {
        Mode::Batch => run_in(source, directory, &mut io::stdout().lock())?,
        Mode::Tui => {
            run_console_in(source, directory, &mut CrosstermBackend::enter()?)?;
        }
        Mode::Headless(keys_path) => {
            let keys = load_keys(keys_path)
                .map_err(|error| format!("{}: {error}", keys_path.display()))?;
            let mut backend = HeadlessBackend::with_keys(keys);
            let buffer = run_console_in(source, directory, &mut backend)?;
            writeln!(io::stdout().lock(), "{}", buffer.render_snapshot())?;
        }
    }
    Ok(())
}

fn load_keys(path: &Path) -> Result<Vec<heritage_dos_console::KeyEvent>, Box<dyn Error>> {
    if !fs::metadata(path)?.is_file() {
        return Err("expected a regular key script file".into());
    }
    let mut script = String::new();
    File::open(path)?
        .take(MAX_SOURCE_BYTES as u64 + 1)
        .read_to_string(&mut script)?;
    if script.len() > MAX_SOURCE_BYTES {
        return Err("key script size limit exceeded".into());
    }
    Ok(parse_scripted_keys(&script)?)
}
