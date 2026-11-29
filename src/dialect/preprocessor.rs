use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::{Error, MAX_SOURCE_BYTES};

const MAX_INCLUDES: usize = 128;
const MAX_DEPTH: usize = 16;

pub(crate) fn expand(source: &str, directory: &Path) -> Result<String, Error> {
    let mut processor = Processor {
        root: directory,
        definitions: HashMap::new(),
        active: Vec::new(),
        count: 0,
        bytes: MAX_SOURCE_BYTES,
        output: String::new(),
        line: 1,
    };
    processor.source(source, directory)?;
    Ok(processor.output)
}

struct Processor<'a> {
    root: &'a Path,
    definitions: HashMap<String, String>,
    active: Vec<PathBuf>,
    count: usize,
    bytes: usize,
    output: String,
    line: usize,
}

impl Processor<'_> {
    fn source(&mut self, source: &str, directory: &Path) -> Result<(), Error> {
        self.bytes = self
            .bytes
            .checked_sub(source.len())
            .ok_or_else(|| Error::new(1, "source size limit exceeded"))?;
        for raw in source.split_inclusive('\n') {
            let line = self.line;
            let content = raw.trim_end_matches(['\n', '\r']);
            if let Some(directive) = content.trim_ascii_start().strip_prefix('#') {
                let (keyword, rest) = split_word(without_comment(directive).trim_ascii_start());
                if keyword.eq_ignore_ascii_case("define") {
                    let (name, value) = split_word(rest.trim_ascii_end());
                    if !valid_name(name) || value.is_empty() || !content.is_ascii() {
                        return Err(Error::new(line, "#define requires an ASCII name and value"));
                    }
                    self.definitions.insert(name.into(), value.into());
                    self.output.push('\n');
                    self.line += 1;
                } else if keyword.eq_ignore_ascii_case("include") {
                    let path = rest
                        .trim_ascii_end()
                        .strip_prefix('"')
                        .and_then(|path| path.strip_suffix('"'))
                        .filter(|path| !path.contains('"') && !path.is_empty())
                        .ok_or_else(|| Error::new(line, "#include requires a quoted filename"))?;
                    self.include(line, directory, path)?;
                } else {
                    return Err(Error::new(line, "unsupported preprocessor directive"));
                }
            } else {
                let expanded =
                    if self.definitions.is_empty() || content.trim_ascii_start().starts_with('*') {
                        raw.to_owned()
                    } else {
                        let mut expanded = String::new();
                        self.replace(raw, &mut expanded, 0, line)?;
                        expanded
                    };
                self.line += expanded.bytes().filter(|byte| *byte == b'\n').count();
                self.output.push_str(&expanded);
            }
            if self.output.len() > MAX_SOURCE_BYTES {
                return Err(Error::new(line, "source size limit exceeded"));
            }
        }
        Ok(())
    }

    fn include(&mut self, line: usize, directory: &Path, name: &str) -> Result<(), Error> {
        if self.count >= MAX_INCLUDES || self.active.len() >= MAX_DEPTH {
            return Err(Error::new(line, "include limit exceeded"));
        }
        let root = fs::canonicalize(self.root).map_err(|error| {
            Error::new(
                line,
                format!("could not resolve include directory: {error}"),
            )
        })?;
        let path = Path::new(name);
        if path.is_absolute() {
            return Err(Error::new(
                line,
                "include must be inside the program directory",
            ));
        }
        let path = fs::canonicalize(directory.join(path)).map_err(|error| {
            Error::new(line, format!("could not resolve include {name}: {error}"))
        })?;
        if !path.starts_with(root) {
            return Err(Error::new(
                line,
                "include must be inside the program directory",
            ));
        }
        if self.active.contains(&path) {
            return Err(Error::new(line, format!("recursive include {name}")));
        }
        let mut source = String::new();
        let file = fs::metadata(&path)
            .and_then(|metadata| {
                if metadata.is_file() {
                    File::open(&path)
                } else {
                    Err(std::io::Error::other("expected a regular file"))
                }
            })
            .map_err(|error| Error::new(line, format!("could not open include {name}: {error}")))?;
        file.take(self.bytes as u64 + 1)
            .read_to_string(&mut source)
            .map_err(|error| Error::new(line, format!("could not read include {name}: {error}")))?;
        self.active.push(path.clone());
        self.count += 1;
        self.source(&source, path.parent().unwrap())?;
        self.active.pop();
        if !self.output.ends_with('\n') {
            self.output.push('\n');
            self.line += 1;
        }
        Ok(())
    }

    fn replace(
        &self,
        source: &str,
        output: &mut String,
        depth: usize,
        line: usize,
    ) -> Result<(), Error> {
        if depth >= MAX_DEPTH {
            return Err(Error::new(line, "macro expansion limit exceeded"));
        }
        let mut rest = source;
        while !rest.is_empty() {
            let bytes = rest.as_bytes();
            let length = match bytes[0] {
                b'&' if rest.starts_with("&&") => rest.len(),
                quote @ (b'\'' | b'"') => bytes[1..]
                    .iter()
                    .position(|byte| *byte == quote)
                    .map_or(bytes.len(), |end| end + 2),
                first if identifier_byte(first) => {
                    let length = bytes
                        .iter()
                        .take_while(|&&byte| identifier_byte(byte))
                        .count();
                    let name = &rest[..length];
                    if let Some(value) = self.definitions.get(name) {
                        self.replace(value, output, depth + 1, line)?;
                        rest = &rest[length..];
                        continue;
                    }
                    length
                }
                _ => rest.chars().next().unwrap().len_utf8(),
            };
            output.push_str(&rest[..length]);
            if output.len() > MAX_SOURCE_BYTES {
                return Err(Error::new(line, "source size limit exceeded"));
            }
            rest = &rest[length..];
        }
        Ok(())
    }
}

fn split_word(text: &str) -> (&str, &str) {
    let end = text
        .find(|ch: char| ch.is_ascii_whitespace())
        .unwrap_or(text.len());
    (&text[..end], text[end..].trim_ascii_start())
}

fn valid_name(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
        && name.bytes().all(identifier_byte)
}

fn identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn without_comment(source: &str) -> &str {
    let mut quote = None;
    for (index, byte) in source.bytes().enumerate() {
        match quote {
            Some(start) if start == byte => quote = None,
            None if matches!(byte, b'\'' | b'"') => quote = Some(byte),
            None if byte == b'&' && source.as_bytes().get(index + 1) == Some(&b'&') => {
                return &source[..index];
            }
            _ => {}
        }
    }
    source
}
