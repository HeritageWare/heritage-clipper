//! A bounded interpreter for an initial Clipper source profile.

#![forbid(unsafe_code)]

use std::fmt;
use std::io::Write;

use heritage_dos_console::{ConsoleBackend, ScreenBuffer};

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
    let program = dialect::parse(source)?;
    runtime::run(&program, output)
}

/// Parse and execute a program with an 80×25 CP437 screen and a keyboard backend.
pub fn run_console(source: &str, backend: &mut impl ConsoleBackend) -> Result<ScreenBuffer, Error> {
    let program = dialect::parse(source)?;
    runtime::run_console(&program, backend)
}
