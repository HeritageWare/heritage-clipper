use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::{Error, MAX_SOURCE_BYTES};

mod rules;

use rules::{Rule, inline_comment, tokens};

const MAX_INCLUDES: usize = 128;
const MAX_DEPTH: usize = 16;
const MAX_EXPANSIONS: usize = 256;
const MAX_RULES: usize = 256;
const MAX_MATCH_WORK: usize = 100_000;

pub(crate) struct Expanded {
    pub text: String,
    pub lines: Vec<usize>,
}

pub(crate) fn expand(source: &str, directory: &Path) -> Result<Expanded, Error> {
    let mut processor = Processor {
        root: directory,
        definitions: HashMap::new(),
        commands: Vec::new(),
        translations: Vec::new(),
        active: Vec::new(),
        count: 0,
        bytes: MAX_SOURCE_BYTES,
        output: Expanded {
            text: String::new(),
            lines: Vec::new(),
        },
    };
    processor.source(source, directory)?;
    Ok(processor.output)
}

struct Conditional {
    line: usize,
    parent: bool,
    enabled: bool,
    had_else: bool,
}

struct Processor<'a> {
    root: &'a Path,
    definitions: HashMap<String, String>,
    commands: Vec<Rule>,
    translations: Vec<Rule>,
    active: Vec<PathBuf>,
    count: usize,
    bytes: usize,
    output: Expanded,
}

impl Processor<'_> {
    fn source(&mut self, source: &str, directory: &Path) -> Result<(), Error> {
        self.bytes = self
            .bytes
            .checked_sub(source.len())
            .ok_or_else(|| Error::new(1, "source size limit exceeded"))?;
        let mut conditionals = Vec::<Conditional>::new();
        let mut block_comment = None;
        for (index, raw) in source.split_terminator('\n').enumerate() {
            let line = index + 1;
            let raw = raw.strip_suffix('\r').unwrap_or(raw);
            let content = mask_block_comments(raw, &mut block_comment, line);
            let enabled = conditionals.last().is_none_or(|state| state.enabled);
            if let Some(directive) = content.trim_ascii_start().strip_prefix('#') {
                let directive = &directive[..inline_comment(directive)];
                let (keyword, rest) = split_word(directive.trim_ascii());
                let keyword = keyword.to_ascii_lowercase();
                match keyword.as_str() {
                    "ifdef" | "ifndef" => {
                        if conditionals.len() == MAX_DEPTH {
                            return Err(Error::new(line, "conditional nesting limit exceeded"));
                        }
                        if !valid_name(rest) {
                            return Err(Error::new(line, "conditional requires a macro name"));
                        }
                        let defined = self.definitions.contains_key(rest);
                        conditionals.push(Conditional {
                            line,
                            parent: enabled,
                            enabled: enabled && (defined == (keyword == "ifdef")),
                            had_else: false,
                        });
                    }
                    "else" => {
                        let state = conditionals
                            .last_mut()
                            .filter(|state| !state.had_else && rest.is_empty())
                            .ok_or_else(|| Error::new(line, "unexpected #else"))?;
                        state.had_else = true;
                        state.enabled = state.parent && !state.enabled;
                    }
                    "endif" if rest.is_empty() && conditionals.pop().is_some() => {}
                    "endif" => return Err(Error::new(line, "unexpected #endif")),
                    _ if !enabled => {}
                    _ => self.directive(line, directory, &keyword, rest)?,
                }
            } else if enabled {
                let expanded = self.expand_line(&content, line)?;
                if !self.output.lines.is_empty() {
                    self.output.text.push('\n');
                }
                self.output.text.push_str(&expanded);
                self.output.lines.push(line);
                if self.output.text.len() > MAX_SOURCE_BYTES {
                    return Err(Error::new(line, "source size limit exceeded"));
                }
            }
        }
        if let Some(state) = conditionals.last() {
            return Err(Error::new(state.line, "conditional requires #endif"));
        }
        if let Some(line) = block_comment {
            return Err(Error::new(line, "unterminated block comment"));
        }
        Ok(())
    }

    fn directive(
        &mut self,
        line: usize,
        directory: &Path,
        keyword: &str,
        rest: &str,
    ) -> Result<(), Error> {
        match keyword {
            "define" => {
                let (name, value) = split_word(rest);
                if !valid_name(name) || !rest.is_ascii() {
                    return Err(Error::new(line, "#define requires an ASCII macro name"));
                }
                self.definitions.insert(name.into(), value.into());
            }
            "undef" if valid_name(rest) => {
                self.definitions.remove(rest);
            }
            "undef" => return Err(Error::new(line, "#undef requires a macro name")),
            "include" => {
                let path = rest
                    .strip_prefix('"')
                    .and_then(|path| path.strip_suffix('"'))
                    .filter(|path| !path.contains('"') && !path.is_empty())
                    .ok_or_else(|| Error::new(line, "#include requires a quoted filename"))?;
                self.include(line, directory, path)?;
            }
            "command" | "translate" => {
                if self.commands.len() + self.translations.len() == MAX_RULES {
                    return Err(Error::new(line, "preprocessor rule limit exceeded"));
                }
                let rule = Rule::parse(rest, line)?;
                if keyword == "command" {
                    self.commands.push(rule);
                } else {
                    self.translations.push(rule);
                }
            }
            _ => return Err(Error::new(line, "unsupported preprocessor directive")),
        }
        Ok(())
    }

    fn expand_line(&self, source: &str, line: usize) -> Result<String, Error> {
        if source.trim_ascii_start().starts_with('*')
            || (self.commands.is_empty()
                && self.translations.is_empty()
                && self.definitions.is_empty())
        {
            return Ok(source.into());
        }
        let comment = inline_comment(source);
        let mut code = source[..comment].to_owned();
        let mut work = MAX_MATCH_WORK;
        for expansions in 0..=MAX_EXPANSIONS {
            if !self.definitions.is_empty() {
                let mut defined = String::new();
                self.replace(&code, &mut defined, 0, line)?;
                code = defined;
            }
            let rewrite = if code.trim_ascii_start().starts_with('*') {
                None
            } else {
                self.rewrite(&code, line, &mut work)?
            };
            let Some((range, result)) = rewrite else {
                code.push_str(&source[comment..]);
                return Ok(code);
            };
            if expansions == MAX_EXPANSIONS {
                break;
            }
            code.replace_range(range, &result);
            if code.len() > super::lexer::MAX_LINE_BYTES {
                return Err(Error::new(line, "expanded line size limit exceeded"));
            }
        }
        Err(Error::new(line, "macro expansion limit exceeded"))
    }

    fn rewrite(
        &self,
        code: &str,
        line: usize,
        work: &mut usize,
    ) -> Result<Option<(std::ops::Range<usize>, String)>, Error> {
        if self.commands.is_empty() && self.translations.is_empty() {
            return Ok(None);
        }
        let spans = tokens(code);
        for start in 0..spans.len() {
            for rule in self.translations.iter().rev() {
                if let Some(rewrite) = rule.apply(code, &spans, start, false, line, work)? {
                    return Ok(Some(rewrite));
                }
            }
        }
        for rule in self.commands.iter().rev() {
            if let Some(rewrite) = rule.apply(code, &spans, 0, true, line, work)? {
                return Ok(Some(rewrite));
            }
        }
        Ok(None)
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
        let mut start = 0;
        for token in tokens(source) {
            output.push_str(&source[start..token.start]);
            if let Some(value) = self.definitions.get(token.text) {
                self.replace(value, output, depth + 1, line)?;
            } else {
                output.push_str(token.text);
            }
            if output.len() > super::lexer::MAX_LINE_BYTES {
                return Err(Error::new(line, "expanded line size limit exceeded"));
            }
            start = token.end();
        }
        output.push_str(&source[start..]);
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

fn mask_block_comments<'a>(
    source: &'a str,
    comment: &mut Option<usize>,
    line: usize,
) -> std::borrow::Cow<'a, str> {
    use std::borrow::Cow;

    if comment.is_none() && (!source.contains("/*") || source.trim_ascii_start().starts_with('*')) {
        return Cow::Borrowed(source);
    }
    let bytes = source.as_bytes();
    let mut masked = bytes.to_vec();
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        if comment.is_some() {
            let end = rest.windows(2).position(|pair| pair == b"*/");
            let width = end.map_or(rest.len(), |index| index + 2);
            masked[at..at + width].fill(b' ');
            at += width;
            if end.is_some() {
                *comment = None;
            }
        } else if rest.starts_with(b"/*") {
            *comment = Some(line);
            masked[at..at + 2].fill(b' ');
            at += 2;
        } else if rest.starts_with(b"&&") || rest.starts_with(b"//") {
            break;
        } else if matches!(rest[0], b'\'' | b'"') {
            at += rules::quoted_len(rest);
        } else {
            at += 1;
        }
    }
    Cow::Owned(String::from_utf8(masked).expect("masking whole comments preserves UTF-8"))
}
