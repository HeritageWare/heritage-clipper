use std::rc::Rc;

use crate::{Error, MAX_SOURCE_BYTES};

mod lexer;
use lexer::{Token, tokenize};

const MAX_STATEMENTS: usize = 4096;
const MAX_NESTING: usize = 32;
const MAX_EXPRESSION_NESTING: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Value {
    Text(Rc<str>),
    Integer(i64),
    Logical(bool),
    Nil,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Binary {
    Add,
    Subtract,
    Multiply,
    Equal,
    Less,
    Greater,
}

#[derive(Debug)]
pub(crate) enum Expression {
    Literal(Value),
    Variable(String),
    Negate(Box<Self>),
    Binary(Binary, Box<Self>, Box<Self>),
}

#[derive(Debug)]
pub(crate) enum Command {
    Local(Vec<(String, Option<Expression>)>),
    Assign(String, Expression),
    Print(bool, Vec<Expression>),
    If(Expression, Vec<Statement>, Vec<Statement>),
    Return,
}

#[derive(Debug)]
pub(crate) struct Statement {
    pub line: usize,
    pub command: Command,
}

pub(crate) fn parse(source: &str) -> Result<Vec<Statement>, Error> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(Error::new(1, "source size limit exceeded"));
    }
    let mut lines = Vec::new();
    for (index, line) in source.split('\n').enumerate() {
        let number = index + 1;
        let tokens = tokenize(line.strip_suffix('\r').unwrap_or(line), number)?;
        if !tokens.is_empty() {
            if lines.len() == MAX_STATEMENTS {
                return Err(Error::new(number, "statement limit exceeded"));
            }
            lines.push((number, tokens));
        }
    }
    let mut position = 0;
    if let Some((number, tokens)) = lines.first()
        && leading(tokens, "PROCEDURE")
    {
        let valid_main = matches!(&tokens[1..],
            [Token::Word(name)] | [Token::Word(name), Token::Open, Token::Close]
            if name.eq_ignore_ascii_case("MAIN"));
        if !valid_main {
            return Err(Error::new(
                *number,
                "expected PROCEDURE Main without parameters",
            ));
        }
        position += 1;
    }
    let result = block(&lines, &mut position, 0)?;
    if let Some((line, _)) = lines.get(position) {
        return Err(Error::new(*line, "unexpected ELSE or ENDIF"));
    }
    Ok(result)
}

fn leading(tokens: &[Token<'_>], word: &str) -> bool {
    matches!(tokens.first(), Some(Token::Word(actual)) if actual.eq_ignore_ascii_case(word))
}

fn block(
    lines: &[(usize, Vec<Token<'_>>)],
    position: &mut usize,
    depth: usize,
) -> Result<Vec<Statement>, Error> {
    let mut statements = Vec::new();
    while let Some((line, tokens)) = lines.get(*position) {
        if leading(tokens, "ELSE") || leading(tokens, "ENDIF") {
            break;
        }
        *position += 1;
        let mut cursor = Cursor {
            line: *line,
            tokens,
            position: 1,
        };
        let command = if leading(tokens, "IF") {
            if depth == MAX_NESTING {
                return Err(Error::new(*line, "statement nesting limit exceeded"));
            }
            let condition = cursor.expression(0, 0)?;
            cursor.finish()?;
            let yes = block(lines, position, depth + 1)?;
            let no = if consume(lines, position, "ELSE")? {
                block(lines, position, depth + 1)?
            } else {
                Vec::new()
            };
            if !consume(lines, position, "ENDIF")? {
                return Err(Error::new(*line, "IF requires ENDIF"));
            }
            Command::If(condition, yes, no)
        } else if leading(tokens, "LOCAL") {
            if depth != 0
                || statements.last().is_some_and(|statement: &Statement| {
                    !matches!(statement.command, Command::Local(_))
                })
            {
                return Err(Error::new(
                    *line,
                    "LOCAL must precede executable statements",
                ));
            }
            let mut locals = Vec::new();
            loop {
                let name = cursor.name()?;
                let initial = cursor
                    .take(&Token::Assign)
                    .then(|| cursor.expression(0, 0))
                    .transpose()?;
                locals.push((name, initial));
                if !cursor.take(&Token::Comma) {
                    break;
                }
            }
            Command::Local(locals)
        } else if leading(tokens, "RETURN") {
            Command::Return
        } else if let Token::Print(newline) = tokens[0] {
            let mut values = Vec::new();
            if cursor.position < tokens.len() {
                loop {
                    values.push(cursor.expression(0, 0)?);
                    if !cursor.take(&Token::Comma) {
                        break;
                    }
                }
            }
            Command::Print(newline, values)
        } else {
            cursor.position = 0;
            let name = cursor.name()?;
            if !cursor.take(&Token::Assign) {
                return Err(Error::new(
                    *line,
                    "expected supported command or := assignment",
                ));
            }
            Command::Assign(name, cursor.expression(0, 0)?)
        };
        cursor.finish()?;
        statements.push(Statement {
            line: *line,
            command,
        });
    }
    Ok(statements)
}

fn consume(
    lines: &[(usize, Vec<Token<'_>>)],
    position: &mut usize,
    word: &str,
) -> Result<bool, Error> {
    let Some((line, tokens)) = lines.get(*position) else {
        return Ok(false);
    };
    if !leading(tokens, word) {
        return Ok(false);
    }
    if tokens.len() != 1 {
        return Err(Error::new(
            *line,
            "unexpected tokens after block terminator",
        ));
    }
    *position += 1;
    Ok(true)
}

struct Cursor<'a> {
    line: usize,
    tokens: &'a [Token<'a>],
    position: usize,
}

impl Cursor<'_> {
    fn take(&mut self, expected: &Token<'_>) -> bool {
        if self.tokens.get(self.position) == Some(expected) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn name(&mut self) -> Result<String, Error> {
        if let Some(Token::Word(name)) = self.tokens.get(self.position) {
            self.position += 1;
            Ok(name.to_ascii_uppercase())
        } else {
            Err(Error::new(self.line, "expected local variable name"))
        }
    }

    fn finish(&self) -> Result<(), Error> {
        if self.position != self.tokens.len() {
            return Err(Error::new(
                self.line,
                "unexpected tokens at end of statement",
            ));
        }
        Ok(())
    }

    fn expression(&mut self, minimum: u8, depth: usize) -> Result<Expression, Error> {
        if depth == MAX_EXPRESSION_NESTING {
            return Err(Error::new(self.line, "expression nesting limit exceeded"));
        }
        let token = self.tokens.get(self.position);
        self.position += 1;
        let mut left = match token {
            Some(Token::Text(value)) => Expression::Literal(Value::Text(Rc::from(*value))),
            Some(Token::Integer(value)) => Expression::Literal(Value::Integer(*value)),
            Some(Token::Logical(value)) => Expression::Literal(Value::Logical(*value)),
            Some(Token::Nil) => Expression::Literal(Value::Nil),
            Some(Token::Word(name)) => Expression::Variable(name.to_ascii_uppercase()),
            Some(Token::Minus) => Expression::Negate(Box::new(self.expression(4, depth + 1)?)),
            Some(Token::Open) => {
                let value = self.expression(0, depth + 1)?;
                if !self.take(&Token::Close) {
                    return Err(Error::new(self.line, "missing closing parenthesis"));
                }
                value
            }
            _ => return Err(Error::new(self.line, "expected expression")),
        };
        loop {
            let (precedence, operator) = match self.tokens.get(self.position) {
                Some(Token::Equal) => (1, Binary::Equal),
                Some(Token::Less) => (1, Binary::Less),
                Some(Token::Greater) => (1, Binary::Greater),
                Some(Token::Plus) => (2, Binary::Add),
                Some(Token::Minus) => (2, Binary::Subtract),
                Some(Token::Times) => (3, Binary::Multiply),
                _ => break,
            };
            if precedence < minimum {
                break;
            }
            self.position += 1;
            let right = self.expression(precedence + 1, depth + 1)?;
            left = Expression::Binary(operator, Box::new(left), Box::new(right));
        }
        Ok(left)
    }
}
