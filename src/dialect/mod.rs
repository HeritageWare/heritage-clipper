use std::collections::HashMap;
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
    Call(String),
    Return,
}

#[derive(Debug)]
pub(crate) struct Statement {
    pub line: usize,
    pub command: Command,
}

pub(crate) enum Entry {
    Inline(Vec<Statement>),
    Main,
}

pub(crate) struct Program {
    pub entry: Entry,
    pub procedures: HashMap<String, Vec<Statement>>,
}

pub(crate) fn parse(source: &str) -> Result<Program, Error> {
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
    let entry = if let Some((line, tokens)) = lines.first()
        && leading(tokens, "PROCEDURE")
    {
        if procedure_name(tokens, *line)? != "MAIN" {
            return Err(Error::new(
                *line,
                "expected PROCEDURE Main without parameters",
            ));
        }
        Entry::Main
    } else {
        Entry::Inline(block(&lines, &mut position, 0)?)
    };
    let mut procedures = HashMap::new();
    while let Some((line, tokens)) = lines.get(position) {
        if !leading(tokens, "PROCEDURE") {
            return Err(Error::new(*line, "unexpected ELSE or ENDIF"));
        }
        let name = procedure_name(tokens, *line)?;
        position += 1;
        let body = block(&lines, &mut position, 0)?;
        if procedures.insert(name.clone(), body).is_some() {
            return Err(Error::new(*line, format!("duplicate procedure {name}")));
        }
    }
    Ok(Program { entry, procedures })
}

fn procedure_name(tokens: &[Token<'_>], line: usize) -> Result<String, Error> {
    match &tokens[1..] {
        [Token::Word(name)] | [Token::Word(name), Token::Open, Token::Close] => {
            Ok(procedure_symbol(name))
        }
        _ => Err(Error::new(
            line,
            "expected a procedure name without parameters",
        )),
    }
}

fn procedure_symbol(name: &str) -> String {
    const SIGNIFICANT_BYTES: usize = 10;
    // The lexer recognizes only ASCII identifiers.
    name[..name.len().min(SIGNIFICANT_BYTES)].to_ascii_uppercase()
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
        if leading(tokens, "ELSE") || leading(tokens, "ENDIF") || leading(tokens, "PROCEDURE") {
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
        } else if leading(tokens, "DO") && matches!(tokens.get(1), Some(Token::Word(_))) {
            Command::Call(procedure_symbol(&cursor.name()?))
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
            if cursor.take(&Token::Assign) {
                Command::Assign(name, cursor.expression(0, 0)?)
            } else if cursor.take(&Token::Open) && cursor.take(&Token::Close) {
                Command::Call(procedure_symbol(&name))
            } else {
                return Err(Error::new(
                    *line,
                    "expected supported command, := assignment, or argumentless procedure call",
                ));
            }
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
