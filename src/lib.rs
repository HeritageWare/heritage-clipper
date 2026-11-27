//! A bounded interpreter for an initial Clipper source profile.

use std::fmt;
use std::io::Write;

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
