use std::ops::Range;

use crate::Error;

use super::{identifier_byte, valid_name};

const MAX_PATTERN_TOKENS: usize = 128;
const MAX_PATTERN_DEPTH: usize = 8;

#[derive(Clone, Copy)]
pub(super) struct Token<'a> {
    pub text: &'a str,
    pub start: usize,
}

impl Token<'_> {
    pub fn end(self) -> usize {
        self.start + self.text.len()
    }
}

pub(super) fn quoted_len(bytes: &[u8]) -> usize {
    bytes[1..]
        .iter()
        .position(|byte| *byte == bytes[0])
        .map_or(bytes.len(), |end| end + 2)
}

fn lex(source: &str) -> impl Iterator<Item = Token<'_>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let rest = &source[at..];
        let rest = rest.trim_ascii_start();
        let start = source.len() - rest.len();
        let first = *rest.as_bytes().first()?;
        let length = match first {
            b'\'' | b'"' => quoted_len(rest.as_bytes()),
            b'0'..=b'9' | b'.'
                if first.is_ascii_digit()
                    || rest.as_bytes().get(1).is_some_and(u8::is_ascii_digit) =>
            {
                let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
                let whole = digits(rest);
                match rest[whole..].strip_prefix('.') {
                    Some(fraction)
                        if fraction.as_bytes().first().is_some_and(u8::is_ascii_digit) =>
                    {
                        whole + 1 + digits(fraction)
                    }
                    _ => whole,
                }
            }
            byte if identifier_byte(byte) => rest
                .bytes()
                .take_while(|&byte| identifier_byte(byte))
                .count(),
            b'.' if rest.get(..3).is_some_and(|text| {
                text.eq_ignore_ascii_case(".T.") || text.eq_ignore_ascii_case(".F.")
            }) =>
            {
                3
            }
            _ if [
                "=>", ":=", "==", ">=", "<=", "<>", "!=", "->", "??", "&&", "//",
            ]
            .iter()
            .any(|prefix| rest.starts_with(prefix)) =>
            {
                2
            }
            _ => rest.chars().next()?.len_utf8(),
        };
        at = start + length;
        Some(Token {
            text: &source[start..at],
            start,
        })
    })
}

pub(super) fn inline_comment(source: &str) -> usize {
    if !source.contains("&&") && !source.contains("//") {
        return source.len();
    }
    lex(source)
        .find(|token| matches!(token.text, "&&" | "//"))
        .map_or(source.len(), |token| token.start)
}

pub(super) fn tokens(source: &str) -> Vec<Token<'_>> {
    lex(&source[..inline_comment(source)]).collect()
}

enum MatchPart {
    Literal(String),
    Capture { index: usize, list: bool },
    Options(Vec<Vec<Self>>),
}

enum ResultPart {
    Literal(String),
    Substitute { index: usize, style: Style },
    Optional(Vec<Self>),
}

#[derive(Clone, Copy)]
enum Style {
    Regular,
    Stringify,
    Smart,
    Block,
}

pub(super) struct Rule {
    pattern: Vec<MatchPart>,
    result: Vec<ResultPart>,
    captures: usize,
}

impl Rule {
    pub fn parse(source: &str, line: usize) -> Result<Self, Error> {
        let spans = tokens(source);
        if !source.is_ascii() || spans.len() > MAX_PATTERN_TOKENS {
            return Err(Error::new(
                line,
                "preprocessor rule must be ASCII and within the token limit",
            ));
        }
        let separator = spans
            .iter()
            .position(|token| token.text == "=>")
            .ok_or_else(|| Error::new(line, "preprocessor rule requires =>"))?;
        let mut names = Vec::new();
        let mut pattern = &spans[..separator];
        let pattern = parse_match(source, &mut pattern, &mut names, line, 0)?;
        if !matches!(pattern.first(), Some(MatchPart::Literal(first)) if !first.starts_with(['\'', '"']))
        {
            return Err(Error::new(
                line,
                "preprocessor rule requires a leading command or token",
            ));
        }
        let result = &source[spans[separator].end()..].trim_ascii();
        let result = parse_result(result, &names, line, 0)?;
        Ok(Self {
            pattern,
            result,
            captures: names.len(),
        })
    }

    pub fn apply(
        &self,
        source: &str,
        spans: &[Token<'_>],
        start: usize,
        complete: bool,
        line: usize,
        work: &mut usize,
    ) -> Result<Option<(Range<usize>, String)>, Error> {
        *work = work
            .checked_sub(1)
            .ok_or_else(|| Error::new(line, "preprocessor match limit exceeded"))?;
        let Some(first) = spans.get(start) else {
            return Ok(None);
        };
        let MatchPart::Literal(anchor) = &self.pattern[0] else {
            unreachable!()
        };
        if !literal_matches(anchor, first.text) {
            return Ok(None);
        }
        let mut matcher = Matcher {
            source,
            spans,
            line,
            complete,
            work,
            found: vec![None; self.captures],
        };
        let Some(end) = matcher.advance(start + 1, &Tail::Parts(&self.pattern[1..], None))? else {
            return Ok(None);
        };
        let mut result = String::new();
        render(&self.result, &matcher.found, &mut result, line)?;
        Ok(Some((first.start..spans[end - 1].end(), result)))
    }
}

fn parse_match<'a>(
    source: &'a str,
    spans: &mut &[Token<'a>],
    names: &mut Vec<&'a str>,
    line: usize,
    depth: usize,
) -> Result<Vec<MatchPart>, Error> {
    if depth > MAX_PATTERN_DEPTH {
        return Err(Error::new(line, "optional match nesting limit exceeded"));
    }
    let mut parts = Vec::new();
    while let Some((token, rest)) = spans.split_first() {
        *spans = rest;
        let part = match token.text {
            "]" if depth > 0 => return Ok(parts),
            "]" => return Err(Error::new(line, "unexpected ] in match pattern")),
            "[" => {
                let option = parse_match(source, spans, names, line, depth + 1)?;
                if option.is_empty() {
                    return Err(Error::new(line, "empty optional match in rule"));
                }
                if let Some(MatchPart::Options(options)) = parts.last_mut() {
                    options.push(option);
                    continue;
                }
                MatchPart::Options(vec![option])
            }
            "<" => {
                let Some(end) = spans.iter().position(|token| token.text == ">") else {
                    return Err(Error::new(line, "unclosed match marker"));
                };
                let content = source[token.end()..spans[end].start].trim_ascii();
                let (name, list) = content
                    .split_once(',')
                    .map_or((content, false), |(name, suffix)| {
                        (name.trim_ascii_end(), suffix.trim_ascii() == "...")
                    });
                if !valid_name(name) || (content.contains(',') && !list) || names.contains(&name) {
                    return Err(Error::new(line, "invalid or duplicate match marker"));
                }
                let index = names.len();
                names.push(name);
                *spans = &spans[end + 1..];
                MatchPart::Capture { index, list }
            }
            "\\" if spans
                .first()
                .is_some_and(|token| matches!(token.text, "[" | "]" | "<")) =>
            {
                let text = spans[0].text.to_owned();
                *spans = &spans[1..];
                MatchPart::Literal(text)
            }
            _ => MatchPart::Literal(token.text.into()),
        };
        parts.push(part);
    }
    if depth > 0 {
        Err(Error::new(line, "unclosed optional match in rule"))
    } else {
        Ok(parts)
    }
}

fn parse_result(
    source: &str,
    names: &[&str],
    line: usize,
    depth: usize,
) -> Result<Vec<ResultPart>, Error> {
    if depth > MAX_PATTERN_DEPTH {
        return Err(Error::new(line, "optional result nesting limit exceeded"));
    }
    let spans = tokens(source);
    let mut parts = Vec::new();
    let mut position = 0;
    let mut start = 0;
    while let Some(token) = spans.get(position).copied() {
        let (end, part) = match token.text {
            "\\" if spans
                .get(position + 1)
                .is_some_and(|token| matches!(token.text, "[" | "]" | "<")) =>
            {
                (
                    position + 1,
                    ResultPart::Literal(spans[position + 1].text.into()),
                )
            }
            "<" => {
                let Some(offset) = spans[position + 1..]
                    .iter()
                    .position(|token| token.text == ">")
                else {
                    position += 1;
                    continue;
                };
                let end = position + 1 + offset;
                let inner = source[token.end()..spans[end].start].trim_ascii();
                let (name, style) = if let Some(name) = delimited(inner, '"', '"') {
                    (name, Style::Stringify)
                } else if let Some(name) = delimited(inner, '(', ')') {
                    (name, Style::Smart)
                } else if let Some(name) = delimited(inner, '{', '}') {
                    (name, Style::Block)
                } else {
                    (inner, Style::Regular)
                };
                let name = name.trim_ascii();
                if !valid_name(name) {
                    position += 1;
                    continue;
                }
                let index = names
                    .iter()
                    .position(|&known| known == name)
                    .ok_or_else(|| Error::new(line, "unknown result marker"))?;
                (end, ResultPart::Substitute { index, style })
            }
            "[" => {
                let mut nested = 0;
                let mut escaped = false;
                let end = spans
                    .iter()
                    .enumerate()
                    .skip(position + 1)
                    .find_map(|(at, token)| {
                        if escaped {
                            escaped = false;
                            return None;
                        }
                        match token.text {
                            "\\" => escaped = true,
                            "[" => nested += 1,
                            "]" if nested == 0 => return Some(at),
                            "]" => nested -= 1,
                            _ => {}
                        }
                        None
                    })
                    .ok_or_else(|| Error::new(line, "unclosed optional result in rule"))?;
                let clauses = parse_result(
                    &source[token.end()..spans[end].start],
                    names,
                    line,
                    depth + 1,
                )?;
                let part = if clauses
                    .iter()
                    .all(|part| matches!(part, ResultPart::Literal(_)))
                {
                    ResultPart::Literal(source[token.start..spans[end].end()].into())
                } else {
                    ResultPart::Optional(clauses)
                };
                (end, part)
            }
            _ => {
                position += 1;
                continue;
            }
        };
        if start < token.start {
            parts.push(ResultPart::Literal(source[start..token.start].into()));
        }
        parts.push(part);
        start = spans[end].end();
        position = end + 1;
    }
    if start < source.len() {
        parts.push(ResultPart::Literal(source[start..].into()));
    }
    Ok(parts)
}

fn delimited(text: &str, open: char, close: char) -> Option<&str> {
    text.strip_prefix(open)?.strip_suffix(close)
}

#[derive(Clone, Copy)]
struct Capture<'a> {
    text: &'a str,
    list: bool,
}

enum Tail<'a> {
    Parts(&'a [MatchPart], Option<&'a Self>),
    Options {
        clauses: &'a [Vec<MatchPart>],
        used: u64,
        next: &'a Self,
    },
}

struct Matcher<'a, 'work> {
    source: &'a str,
    spans: &'a [Token<'a>],
    line: usize,
    complete: bool,
    work: &'work mut usize,
    found: Vec<Option<Capture<'a>>>,
}

impl<'a> Matcher<'a, '_> {
    fn charge(&mut self, cost: usize) -> Result<(), Error> {
        *self.work = self
            .work
            .checked_sub(cost)
            .ok_or_else(|| Error::new(self.line, "preprocessor match limit exceeded"))?;
        Ok(())
    }

    fn advance(&mut self, at: usize, tail: &Tail<'_>) -> Result<Option<usize>, Error> {
        self.charge(1)?;
        let (parts, after) = match tail {
            Tail::Parts(parts, after) => (*parts, *after),
            Tail::Options {
                clauses,
                used,
                next,
            } => {
                for (index, clause) in clauses.iter().enumerate() {
                    let bit = 1_u64 << index;
                    if used & bit == 0 {
                        let tail = Tail::Options {
                            clauses,
                            used: used | bit,
                            next,
                        };
                        if let Some(end) = self.advance(at, &Tail::Parts(clause, Some(&tail)))? {
                            return Ok(Some(end));
                        }
                    }
                }
                return self.advance(at, next);
            }
        };
        let Some((part, rest)) = parts.split_first() else {
            return if let Some(after) = after {
                self.advance(at, after)
            } else {
                Ok((!self.complete || at == self.spans.len()).then_some(at))
            };
        };
        let next = Tail::Parts(rest, after);
        match part {
            MatchPart::Literal(expected)
                if self
                    .spans
                    .get(at)
                    .is_some_and(|token| literal_matches(expected, token.text)) =>
            {
                self.advance(at + 1, &next)
            }
            MatchPart::Literal(_) => Ok(None),
            MatchPart::Options(clauses) => self.advance(
                at,
                &Tail::Options {
                    clauses,
                    used: 0,
                    next: &next,
                },
            ),
            MatchPart::Capture { index, list } => {
                let endpoints = self.endpoints(at, *list)?;
                for end in endpoints.into_iter().rev() {
                    self.found[*index] = Some(Capture {
                        text: self.text(at..end),
                        list: *list,
                    });
                    if let Some(end) = self.advance(end, &next)? {
                        return Ok(Some(end));
                    }
                }
                self.found[*index] = None;
                Ok(None)
            }
        }
    }

    fn text(&self, range: Range<usize>) -> &'a str {
        &self.source[self.spans[range.start].start..self.spans[range.end - 1].end()]
    }

    fn endpoints(&mut self, start: usize, list: bool) -> Result<Vec<usize>, Error> {
        let mut ends = Vec::new();
        let mut delimiters = Vec::new();
        let mut item = start;
        for end in start..self.spans.len() {
            let token = self.spans[end].text;
            if delimiters.is_empty() && token == "," {
                if !list || ends.last() != Some(&end) {
                    break;
                }
                item = end + 1;
                continue;
            }
            if !update_groups(&mut delimiters, token) {
                break;
            }
            self.charge(1)?;
            if delimiters.is_empty() {
                let text = self.text(item..end + 1);
                self.charge(text.len())?;
                if super::super::is_expression(text, self.line) {
                    ends.push(end + 1);
                }
            }
        }
        Ok(ends)
    }
}

fn literal_matches(expected: &str, actual: &str) -> bool {
    if !valid_name(expected) {
        return expected == actual;
    }
    expected.eq_ignore_ascii_case(actual)
        || (valid_name(actual)
            && actual.len() >= 4
            && expected
                .get(..actual.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(actual)))
}

fn update_groups<'a>(groups: &mut Vec<&'a str>, token: &'a str) -> bool {
    match token {
        "(" | "[" | "{" => groups.push(token),
        ")" if groups.pop() != Some("(") => return false,
        "]" if groups.pop() != Some("[") => return false,
        "}" if groups.pop() != Some("{") => return false,
        _ => {}
    }
    true
}

fn render(
    parts: &[ResultPart],
    found: &[Option<Capture<'_>>],
    output: &mut String,
    line: usize,
) -> Result<(), Error> {
    for part in parts {
        match part {
            ResultPart::Literal(text) => output.push_str(text),
            ResultPart::Optional(parts) if has_match(parts, found) => {
                render(parts, found, output, line)?
            }
            ResultPart::Optional(_) => {}
            ResultPart::Substitute { index, style } => {
                if let Some(capture) = found[*index] {
                    substitute(capture, *style, output);
                }
            }
        }
        if output.len() > super::super::lexer::MAX_LINE_BYTES {
            return Err(Error::new(line, "expanded line size limit exceeded"));
        }
    }
    Ok(())
}

fn has_match(parts: &[ResultPart], found: &[Option<Capture<'_>>]) -> bool {
    parts.iter().any(|part| match part {
        ResultPart::Literal(_) => false,
        ResultPart::Optional(parts) => has_match(parts, found),
        ResultPart::Substitute { index, .. } => found[*index].is_some(),
    })
}

fn substitute(capture: Capture<'_>, style: Style, output: &mut String) {
    if matches!(style, Style::Regular) {
        output.push_str(capture.text);
        return;
    }
    let mut start = 0;
    let mut groups = Vec::new();
    if capture.list {
        for token in lex(capture.text) {
            if groups.is_empty() && token.text == "," {
                render_item(capture.text[start..token.start].trim_ascii(), style, output);
                output.push_str(", ");
                start = token.end();
            }
            update_groups(&mut groups, token.text);
        }
    }
    render_item(capture.text[start..].trim_ascii(), style, output);
}

fn render_item(text: &str, style: Style, output: &mut String) {
    match style {
        Style::Smart
            if text.starts_with('(')
                || matches!(lex(text).next(), Some(token) if token.end() == text.len() && text.starts_with(['"', '\''])) =>
        {
            output.push_str(text);
        }
        Style::Smart | Style::Stringify => stringify(text, output),
        Style::Block if text.starts_with("{|") => output.push_str(text),
        Style::Block => {
            output.push_str("{|| ");
            output.push_str(text);
            output.push('}');
        }
        Style::Regular => unreachable!("regular markers are written directly"),
    }
}

fn stringify(text: &str, output: &mut String) {
    if !text.contains('"') {
        output.push('"');
        output.push_str(text);
        output.push('"');
    } else if !text.contains('\'') {
        output.push('\'');
        output.push_str(text);
        output.push('\'');
    } else {
        output.push('(');
        for (index, part) in text.split('"').enumerate() {
            if index > 0 {
                output.push_str(" + '\"' + ");
            }
            output.push('"');
            output.push_str(part);
            output.push('"');
        }
        output.push(')');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_comment_tokens_never_split_source_or_matches() {
        let source = r#"X("&&", '//', 1.25) && trailing"#;
        let texts: Vec<_> = tokens(source).iter().map(|token| token.text).collect();
        assert_eq!(texts, ["X", "(", r#""&&""#, ",", "'//'", ",", "1.25", ")"]);
        assert_eq!(&source[inline_comment(source)..], "&& trailing");
    }

    #[test]
    fn bounds_rule_matching_work() {
        let source = "APPLY (a + b) WITH 2";
        let rule = Rule::parse("APPLY <item> [ WITH <n> ] => ? <item> [, <n>]", 1).unwrap();
        let spans = tokens(source);
        let (_, result) = rule
            .apply(source, &spans, 0, true, 1, &mut 500)
            .unwrap()
            .unwrap();
        assert_eq!(result, "? (a + b) , 2");
        let error = rule.apply(source, &spans, 0, true, 5, &mut 1).unwrap_err();
        assert_eq!(error.line, 5);
        assert_eq!(error.message, "preprocessor match limit exceeded");
    }
}
