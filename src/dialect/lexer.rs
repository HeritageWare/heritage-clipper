use crate::Error;
use crate::runtime::Decimal;

pub(super) const MAX_LINE_BYTES: usize = 4096;
const MAX_TOKENS: usize = 256;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Token<'a> {
    Word(&'a str),
    Text(&'a str),
    Integer(i64, &'a str),
    Decimal(Decimal, &'a str),
    Arrow,
    Colon,
    Brace,
    EndBrace,
    Pipe,
    Bracket,
    EndBracket,
    Dot,
    Slash,
    Backslash,
    Logical(bool),
    Nil,
    And,
    Or,
    Not,
    Print(bool),
    At,
    Assign,
    Equal,
    ExactEqual,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Plus,
    Minus,
    Times,
    Open,
    Close,
    Comma,
}

pub(super) fn tokenize(mut line: &str, number: usize) -> Result<Vec<Token<'_>>, Error> {
    let invalid = |message| Error::new(number, message);
    if line.len() > MAX_LINE_BYTES {
        return Err(invalid("line size limit exceeded"));
    }
    if !line.is_ascii()
        || line
            .as_bytes()
            .iter()
            .any(|&byte| byte < 0x20 && byte != b'\t')
    {
        return Err(invalid(
            "source requires ASCII without control bytes below 0x20 except horizontal tabs",
        ));
    }
    let mut tokens = Vec::new();
    line = line.trim_ascii_start();
    if line.starts_with('*') {
        return Ok(tokens);
    }
    while !line.is_empty() && !line.starts_with("&&") && !line.starts_with("//") {
        if tokens.len() == MAX_TOKENS {
            return Err(invalid("token limit exceeded"));
        }
        let bytes = line.as_bytes();
        let first = bytes[0];
        let (token, length) = match first {
            b'\'' | b'"' => {
                let bare_delimiter = matches!(
                    tokens.as_slice(),
                    [.., Token::Word(format), Token::Word(with)]
                        if format.eq_ignore_ascii_case("DELIMITED")
                            && with.eq_ignore_ascii_case("WITH")
                ) && (line[1..].trim_ascii().is_empty()
                    || line[1..].trim_ascii_start().starts_with("&&"));
                if bare_delimiter {
                    tokens.push(Token::Text(&line[..1]));
                    break;
                }
                let end = bytes[1..]
                    .iter()
                    .position(|&byte| byte == first)
                    .map(|index| index + 1)
                    .ok_or_else(|| invalid("unterminated character literal"))?;
                (Token::Text(&line[1..end]), end + 1)
            }
            b'0'..=b'9' => numeric(line, number)?,
            b'.' if bytes.get(1).is_some_and(u8::is_ascii_digit) => numeric(line, number)?,
            b'A'..=b'Z' | b'a'..=b'z' | b'_' => {
                let length = bytes
                    .iter()
                    .take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'_')
                    .count();
                let word = &line[..length];
                if word.eq_ignore_ascii_case("NIL") {
                    (Token::Nil, length)
                } else {
                    (Token::Word(word), length)
                }
            }
            b'.' if line
                .get(..3)
                .is_some_and(|text| text.eq_ignore_ascii_case(".T.")) =>
            {
                (Token::Logical(true), 3)
            }
            b'.' if line
                .get(..3)
                .is_some_and(|text| text.eq_ignore_ascii_case(".F.")) =>
            {
                (Token::Logical(false), 3)
            }
            b'.' if line
                .get(..5)
                .is_some_and(|text| text.eq_ignore_ascii_case(".AND.")) =>
            {
                (Token::And, 5)
            }
            b'.' if line
                .get(..4)
                .is_some_and(|text| text.eq_ignore_ascii_case(".OR.")) =>
            {
                (Token::Or, 4)
            }
            b'.' if line
                .get(..5)
                .is_some_and(|text| text.eq_ignore_ascii_case(".NOT.")) =>
            {
                (Token::Not, 5)
            }
            b'?' if line.starts_with("??") => (Token::Print(false), 2),
            b'?' => (Token::Print(true), 1),
            b'@' => (Token::At, 1),
            b':' if line.starts_with(":=") => (Token::Assign, 2),
            b'=' if line.starts_with("==") => (Token::ExactEqual, 2),
            b'=' => (Token::Equal, 1),
            b'<' if line.starts_with("<=") => (Token::LessEqual, 2),
            b'>' if line.starts_with(">=") => (Token::GreaterEqual, 2),
            b'<' | b'!' if line.starts_with("<>") || line.starts_with("!=") => (Token::NotEqual, 2),
            b'!' => (Token::Not, 1),
            b'#' => (Token::NotEqual, 1),
            b'<' => (Token::Less, 1),
            b'>' => (Token::Greater, 1),
            b'+' => (Token::Plus, 1),
            b'-' if line.starts_with("->") => (Token::Arrow, 2),
            b':' => (Token::Colon, 1),
            b'{' => (Token::Brace, 1),
            b'}' => (Token::EndBrace, 1),
            b'|' => (Token::Pipe, 1),
            b'[' => (Token::Bracket, 1),
            b']' => (Token::EndBracket, 1),
            b'.' => (Token::Dot, 1),
            b'/' => (Token::Slash, 1),
            b'\\' => (Token::Backslash, 1),
            b'-' => (Token::Minus, 1),
            b'*' => (Token::Times, 1),
            b'(' => (Token::Open, 1),
            b')' => (Token::Close, 1),
            b',' => (Token::Comma, 1),
            _ => return Err(invalid("unsupported source token")),
        };
        tokens.push(token);
        line = line[length..].trim_ascii_start();
    }
    Ok(tokens)
}

fn numeric(source: &str, line: usize) -> Result<(Token<'_>, usize), Error> {
    let digits = |bytes: &[u8]| {
        bytes
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count()
    };
    let bytes = source.as_bytes();
    let whole = digits(bytes);
    if bytes.get(whole) == Some(&b'.') && bytes.get(whole + 1).is_some_and(u8::is_ascii_digit) {
        let length = whole + 1 + digits(&bytes[whole + 1..]);
        let value = Decimal::parse(&source[..length])
            .ok_or_else(|| Error::new(line, "decimal literal is outside the supported range"))?;
        Ok((Token::Decimal(value, &source[..length]), length))
    } else {
        let value = source[..whole]
            .parse()
            .map_err(|_| Error::new(line, "integer literal is outside the supported range"))?;
        Ok((Token::Integer(value, &source[..whole]), whole))
    }
}
