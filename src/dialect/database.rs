use super::{Cursor, Expression, Token, leading, tokenize};
use crate::Error;

#[derive(Debug)]
pub(crate) enum DatabaseCommand {
    Use(Option<(String, Option<String>, bool)>),
    Select(Expression),
    Navigate(Navigation),
    SetDeleted(bool),
    Append,
    Replace(Vec<(FieldTarget, Expression)>),
    MarkDeleted(bool),
    Index(String, String),
    SetIndex(Vec<String>),
    SetOrder(Expression),
    SetRelation(Option<(Expression, String)>),
    Seek(Expression),
}

#[derive(Debug)]
pub(crate) struct FieldTarget {
    pub alias: Option<String>,
    pub name: String,
}

#[derive(Debug)]
pub(crate) enum Navigation {
    Top,
    Bottom,
    Go(Expression),
    Skip(Option<Expression>),
}

impl Cursor<'_> {
    pub(super) fn database_command(&mut self) -> Result<Option<DatabaseCommand>, Error> {
        use DatabaseCommand::*;
        let tokens = self.tokens;
        if matches!(
            tokens.get(1),
            Some(Token::Assign | Token::Open | Token::Bracket | Token::Arrow | Token::Colon)
        ) {
            return Ok(None);
        }
        let command = if leading(tokens, "USE") {
            if tokens.len() == 1 {
                Use(None)
            } else {
                let path = self.filename(&["ALIAS", "NEW"])?;
                let mut alias = None;
                let mut new = false;
                loop {
                    if alias.is_none() && self.take_word("ALIAS") {
                        alias = Some(self.name()?);
                    } else if !new && self.take_word("NEW") {
                        new = true;
                    } else {
                        break;
                    }
                }
                Use(Some((path, alias, new)))
            }
        } else if leading(tokens, "SELECT") {
            Select(self.expression(0, 0)?)
        } else if leading(tokens, "GO") || leading(tokens, "GOTO") {
            Navigate(if self.take_word("TOP") {
                Navigation::Top
            } else if self.take_word("BOTTOM") {
                Navigation::Bottom
            } else {
                Navigation::Go(self.expression(0, 0)?)
            })
        } else if leading(tokens, "SKIP") {
            Navigate(Navigation::Skip(
                (tokens.len() > 1)
                    .then(|| self.expression(0, 0))
                    .transpose()?,
            ))
        } else if leading(tokens, "APPEND") && self.take_word("BLANK") {
            Append
        } else if leading(tokens, "REPLACE") {
            let mut pairs = Vec::new();
            loop {
                let first = self.name()?;
                let (alias, name) = if self.take(&Token::Arrow) {
                    (Some(first), self.name()?)
                } else {
                    (None, first)
                };
                self.require_word("WITH")?;
                pairs.push((FieldTarget { alias, name }, self.expression(0, 0)?));
                if !self.take(&Token::Comma) {
                    break;
                }
            }
            Replace(pairs)
        } else if leading(tokens, "DELETE") {
            MarkDeleted(true)
        } else if leading(tokens, "RECALL") {
            MarkDeleted(false)
        } else if leading(tokens, "INDEX") && self.take_word("ON") {
            let start = self.position;
            self.expression(0, 0)?;
            let expression = tokens[start..self.position]
                .iter()
                .map(token_source)
                .collect::<Vec<_>>()
                .join(" ");
            self.require_word("TO")?;
            Index(expression, self.filename(&[])?)
        } else if leading(tokens, "SET") && self.take_word("DELETED") {
            SetDeleted(if self.take_word("ON") {
                true
            } else {
                self.require_word("OFF")?;
                false
            })
        } else if leading(tokens, "SET") && self.take_word("INDEX") {
            self.require_word("TO")?;
            let mut paths = Vec::new();
            if self.position < tokens.len() {
                loop {
                    paths.push(self.filename(&[])?);
                    if !self.take(&Token::Comma) {
                        break;
                    }
                }
            }
            SetIndex(paths)
        } else if leading(tokens, "SET") && self.take_word("ORDER") {
            self.require_word("TO")?;
            SetOrder(self.expression(0, 0)?)
        } else if leading(tokens, "SET") && self.take_word("RELATION") {
            self.require_word("TO")?;
            if self.position == tokens.len() {
                SetRelation(None)
            } else {
                let expression = self.expression(0, 0)?;
                self.require_word("INTO")?;
                SetRelation(Some((expression, self.name()?)))
            }
        } else if leading(tokens, "SEEK") {
            Seek(self.expression(0, 0)?)
        } else {
            return Ok(None);
        };
        Ok(Some(command))
    }

    fn filename(&mut self, clauses: &[&str]) -> Result<String, Error> {
        if let Some(Token::Text(path)) = self.tokens.get(self.position) {
            self.position += 1;
            if !path.is_empty() {
                return Ok((*path).to_owned());
            }
        } else {
            let mut path = String::new();
            while let Some(token) = self.tokens.get(self.position) {
                let part = match token {
                    Token::Word(word)
                        if !clauses
                            .iter()
                            .any(|clause| word.eq_ignore_ascii_case(clause)) =>
                    {
                        (*word).to_owned()
                    }
                    Token::Integer(_, lexeme) | Token::Decimal(_, lexeme) => (*lexeme).to_owned(),
                    Token::Dot => ".".into(),
                    Token::Slash | Token::Backslash => "/".into(),
                    Token::Colon => ":".into(),
                    Token::Minus => "-".into(),
                    _ => break,
                };
                path.push_str(&part);
                self.position += 1;
            }
            if !path.is_empty() {
                return Ok(path);
            }
        }
        Err(Error::new(self.line, "expected a table or index filename"))
    }
}

pub(crate) fn parse_index_expression(source: &str, line: usize) -> Result<Expression, Error> {
    let tokens = tokenize(source, line)?;
    let mut cursor = Cursor {
        line,
        tokens: &tokens,
        position: 0,
    };
    let expression = cursor.expression(0, 0)?;
    cursor.finish()?;
    Ok(expression)
}

fn token_source(token: &Token<'_>) -> String {
    match token {
        Token::Text(text) if text.contains('"') => format!("'{text}'"),
        Token::Text(text) => format!("\"{text}\""),
        Token::Word(word) => (*word).into(),
        Token::Integer(_, lexeme) | Token::Decimal(_, lexeme) => (*lexeme).into(),
        Token::Logical(true) => ".T.".into(),
        Token::Logical(false) => ".F.".into(),
        Token::Nil => "NIL".into(),
        Token::Arrow => "->".into(),
        Token::Colon => ":".into(),
        Token::Brace => "{".into(),
        Token::EndBrace => "}".into(),
        Token::Pipe => "|".into(),
        Token::Bracket => "[".into(),
        Token::EndBracket => "]".into(),
        Token::Equal => "==".into(),
        Token::NotEqual => "<>".into(),
        Token::Less => "<".into(),
        Token::LessEqual => "<=".into(),
        Token::Greater => ">".into(),
        Token::GreaterEqual => ">=".into(),
        Token::Plus => "+".into(),
        Token::Minus => "-".into(),
        Token::Times => "*".into(),
        Token::Open => "(".into(),
        Token::Close => ")".into(),
        Token::Comma => ",".into(),
        _ => unreachable!("token outside a parsed expression"),
    }
}
