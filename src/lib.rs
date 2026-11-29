//! A bounded interpreter for an initial Clipper source profile.

#![forbid(unsafe_code)]

use std::fmt;
use std::io::Write;
use std::path::Path;

use heritage_dos_console::{ConsoleBackend, ScreenBuffer};

pub mod bundle;
mod dialect;
mod runtime;

/// Maximum ASCII source size accepted by the interpreter.
pub const MAX_SOURCE_BYTES: usize = 256 * 1024;

/// A syntax or runtime diagnostic with a one-based source line.
#[derive(Debug)]
pub struct Error {
    pub line: usize,
    pub message: String,
}

impl Error {
    fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, writer: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(writer, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for Error {}

/// Parse a source program and execute it with a fresh local scope.
pub fn run(source: &str, output: &mut impl Write) -> Result<(), Error> {
    run_in(source, Path::new("."), output)
}

/// Execute a program using the supplied directory for relative includes and data files.
pub fn run_in(source: &str, directory: &Path, output: &mut impl Write) -> Result<(), Error> {
    let expanded = dialect::preprocessor::expand(source, directory)?;
    let program = dialect::parse(&expanded)?;
    runtime::run(&program, directory, output)
}

/// Parse and execute a program with an 80×25 CP437 screen and a keyboard backend.
pub fn run_console(source: &str, backend: &mut impl ConsoleBackend) -> Result<ScreenBuffer, Error> {
    run_console_in(source, Path::new("."), backend)
}

/// Execute a console program using the supplied directory for relative includes and data files.
pub fn run_console_in(
    source: &str,
    directory: &Path,
    backend: &mut impl ConsoleBackend,
) -> Result<ScreenBuffer, Error> {
    let expanded = dialect::preprocessor::expand(source, directory)?;
    let program = dialect::parse(&expanded)?;
    runtime::run_console(&program, directory, backend, false)
}

/// Execute a console program with an interactive source-level debugger.
pub fn debug_console_in(
    source: &str,
    directory: &Path,
    backend: &mut impl ConsoleBackend,
) -> Result<ScreenBuffer, Error> {
    let expanded = dialect::preprocessor::expand(source, directory)?;
    let program = dialect::parse(&expanded)?;
    runtime::run_console(&program, directory, backend, true)
}
