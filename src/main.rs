use std::env;
use std::error::Error;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use heritage_clipper::bundle::{self, Bundle, LAUNCHER};
use heritage_clipper::{MAX_SOURCE_BYTES, debug_console_in, run_console_in, run_in};
use heritage_dos_console::{
    ConsoleBackend, CrosstermBackend, HeadlessBackend, KeyCode, KeyEvent, ScreenBuffer,
    parse_scripted_key, parse_scripted_keys,
};

const USAGE: &str = "Usage: heritage-clipper run [--debug] [--tui | --headless-keys <keys.txt>] <program.prg>\n       \
heritage-clipper build <main.prg> --output <bundle-dir> [--asset <file> ...]\n       \
heritage-clipper run-bundle [--tui | --headless-keys <keys.txt>] <bundle-dir>\n       \
heritage-clipper debug [--tui | --headless-keys <keys.txt>] <program.prg>";
const LAUNCH_USAGE: &str = "Usage: launch [--tui | --headless-keys <keys.txt>]";

enum Mode<'a> {
    Batch,
    Tui,
    Headless(&'a Path),
}

enum Input<'a> {
    Source { path: &'a Path, debug: bool },
    Bundle(&'a Path),
}

enum Command<'a> {
    Run(Mode<'a>, Input<'a>),
    Build {
        path: &'a Path,
        output: &'a Path,
        assets: Vec<PathBuf>,
    },
}

fn main() -> ExitCode {
    let executable = env::current_exe().ok();
    let launch = executable
        .as_deref()
        .filter(|path| path.file_name().is_some_and(|name| name == LAUNCHER));
    let usage = if launch.is_some() {
        LAUNCH_USAGE
    } else {
        USAGE
    };
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    if matches!(&arguments[..], [argument] if argument == "--help" || argument == "-h") {
        println!("{usage}");
        return ExitCode::SUCCESS;
    }
    let command = if let Some(path) = launch {
        parse_mode(&arguments, false)
            .map(|mode| Command::Run(mode, Input::Bundle(path.parent().unwrap())))
    } else {
        parse_command(&arguments)
    };
    let Some(command) = command else {
        eprintln!("{usage}");
        return ExitCode::from(2);
    };
    let (path, result) = match command {
        Command::Run(mode, input) => {
            let path = match input {
                Input::Source { path, .. } | Input::Bundle(path) => path,
            };
            (path, execute(mode, input))
        }
        Command::Build {
            path,
            output,
            assets,
        } => (
            path,
            executable
                .as_deref()
                .ok_or_else(|| "could not locate Heritage Clipper executable".into())
                .and_then(|executable| bundle::build(path, output, &assets, executable)),
        ),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}: {error}", path.display());
            ExitCode::FAILURE
        }
    }
}

fn parse_command(arguments: &[OsString]) -> Option<Command<'_>> {
    let (command, args) = arguments.split_first()?;
    if command == "build" {
        let (path, flags) = args.split_first()?;
        let mut output = None;
        let mut assets = Vec::new();
        let (pairs, remainder) = flags.as_chunks::<2>();
        if !remainder.is_empty() {
            return None;
        }
        for [flag, value] in pairs {
            if flag == "--output" && output.is_none() {
                output = Some(Path::new(value));
            } else if flag == "--asset" {
                assets.push(PathBuf::from(value));
            } else {
                return None;
            }
        }
        return Some(Command::Build {
            path: Path::new(path),
            output: output?,
            assets,
        });
    }
    let (path, flags) = args.split_last()?;
    let mut debug = command == "debug" || command == "--debug";
    let flags = if command == "run" && flags.first().is_some_and(|flag| flag == "--debug") {
        debug = true;
        &flags[1..]
    } else {
        flags
    };
    let path = Path::new(path);
    let input = if command == "run-bundle" {
        Input::Bundle(path)
    } else if command == "run" || debug {
        Input::Source { path, debug }
    } else {
        return None;
    };
    Some(Command::Run(parse_mode(flags, debug)?, input))
}

fn parse_mode(flags: &[OsString], debug: bool) -> Option<Mode<'_>> {
    match flags {
        [] if debug => Some(Mode::Tui),
        [] => Some(Mode::Batch),
        [flag] if flag == "--tui" => Some(Mode::Tui),
        [flag, keys] if flag == "--headless-keys" => Some(Mode::Headless(Path::new(keys))),
        _ => None,
    }
}

enum Program<'a> {
    Source {
        source: String,
        directory: &'a Path,
        debug: bool,
    },
    Bundle(Bundle),
}

impl Program<'_> {
    fn console(
        &self,
        backend: &mut impl ConsoleBackend,
    ) -> Result<ScreenBuffer, heritage_clipper::Error> {
        match self {
            Self::Source {
                source,
                directory,
                debug: true,
            } => debug_console_in(source, directory, backend),
            Self::Source {
                source,
                directory,
                debug: false,
            } => run_console_in(source, directory, backend),
            Self::Bundle(bundle) => bundle.run_console(backend),
        }
    }
}

fn execute(mode: Mode<'_>, input: Input<'_>) -> Result<(), Box<dyn Error>> {
    let program = match input {
        Input::Source { path, debug } => Program::Source {
            source: bundle::read_program(path)?,
            directory: path
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
            debug,
        },
        Input::Bundle(directory) => Program::Bundle(Bundle::open(directory)?),
    };
    match mode {
        Mode::Batch => {
            let mut output = io::stdout().lock();
            match program {
                Program::Source {
                    source, directory, ..
                } => run_in(&source, directory, &mut output)?,
                Program::Bundle(bundle) => bundle.run(&mut output)?,
            }
        }
        Mode::Tui => {
            program.console(&mut CrosstermBackend::enter()?)?;
        }
        Mode::Headless(keys_path) => {
            let debug = matches!(program, Program::Source { debug: true, .. });
            let keys = load_keys(keys_path, debug)
                .map_err(|error| format!("{}: {error}", keys_path.display()))?;
            let mut backend = HeadlessBackend::with_keys(keys);
            let buffer = program.console(&mut backend)?;
            writeln!(io::stdout().lock(), "{}", buffer.render_snapshot())?;
        }
    }
    Ok(())
}

fn load_keys(path: &Path, debug: bool) -> Result<Vec<KeyEvent>, Box<dyn Error>> {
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
    if !debug {
        return Ok(parse_scripted_keys(&script)?);
    }
    let mut keys = Vec::new();
    for token in script.lines().filter(|line| !line.trim().is_empty()) {
        if let Some((command, line)) = token.trim().split_once(char::is_whitespace)
            && command.eq_ignore_ascii_case("B")
        {
            keys.push(KeyEvent::char('b'));
            keys.extend(line.trim().chars().map(KeyEvent::char));
            keys.push(KeyEvent::key(KeyCode::Enter));
        } else {
            keys.extend(parse_scripted_key(token)?);
        }
    }
    Ok(keys)
}
