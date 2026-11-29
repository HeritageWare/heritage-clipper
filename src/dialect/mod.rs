use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::runtime::{DateFormat, Value};
use crate::{Error, MAX_SOURCE_BYTES};

mod database;
mod lexer;
pub(crate) mod preprocessor;
pub(crate) use database::{
    DatabaseCommand, FieldTarget, Navigation, RecordScope, ScopeRange, TransferFormat,
    parse_index_expression,
};
use lexer::{Token, tokenize};

const MAX_STATEMENTS: usize = 4096;
const MAX_NESTING: usize = 32;
const MAX_EXPRESSION_NESTING: usize = 64;
const MAX_PROCEDURE_ARGUMENTS: usize = 64;

#[derive(Debug, Clone, Copy)]
pub(crate) enum Binary {
    And,
    Or,
    Add,
    Subtract,
    Multiply,
    Equal,
    ExactEqual,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

#[derive(Debug, Clone)]
pub(crate) enum Expression {
    Literal(Value),
    Variable(String),
    Field(String, String),
    Array(Vec<Self>),
    Subscript(Box<Self>, Box<Self>),
    Block(Vec<String>, Rc<Self>),
    Member(Box<Self>, String, Option<Vec<Argument>>),
    Call(String, Vec<Argument>),
    Assign(Box<Self>, Box<Self>),
    Negate(Box<Self>),
    Not(Box<Self>),
    Binary(Binary, Box<Self>, Box<Self>),
}

#[derive(Debug)]
pub(crate) enum Command {
    Local(Vec<(String, Option<Expression>)>),
    Assign(Expression, Expression),
    Evaluate(Expression),
    For {
        name: String,
        start: Expression,
        end: Expression,
        step: Option<Expression>,
        body: Vec<Statement>,
    },
    Database(Box<DatabaseCommand>),
    DateFormat(DateFormat),
    Century(bool),
    Exact(bool),
    Print(bool, Vec<Expression>),
    If(Expression, Vec<Statement>, Vec<Statement>),
    While(Expression, Vec<Statement>),
    Sequence {
        body: Vec<Statement>,
        recover: Option<Recovery>,
    },
    Break(Option<Expression>),
    Exit,
    Loop,
    Screen(Box<ScreenCommand>),
    Call(String, Vec<Argument>),
    Return(Option<Expression>),
}

#[derive(Debug)]
pub(crate) enum ScreenCommand {
    Prompt {
        row: Expression,
        col: Expression,
        text: Expression,
        message: Option<Expression>,
    },
    Menu(String),
    Message(Option<Expression>, bool),
    Wrap(bool),
    Position {
        row: Expression,
        col: Expression,
        say: Option<Say>,
        get: Option<Get>,
    },
    Box {
        top: Expression,
        left: Expression,
        bottom: Expression,
        right: Expression,
        frame: BoxFrame,
    },
    Clear,
    Read,
    Cursor(bool),
}

#[derive(Debug)]
pub(crate) struct Say {
    pub value: Expression,
    pub color: Option<Expression>,
}

#[derive(Debug)]
pub(crate) struct Get {
    pub name: String,
    pub picture: Option<Expression>,
    pub color: Option<Expression>,
}

#[derive(Debug)]
pub(crate) enum BoxFrame {
    Single,
    Double,
    Custom(Expression),
}

#[derive(Debug, Clone)]
pub(crate) enum Argument {
    Value(Expression),
    Reference(String),
    Omitted,
}

#[derive(Debug)]
pub(crate) struct Statement {
    pub line: usize,
    pub command: Command,
}

#[derive(Debug)]
pub(crate) struct Recovery {
    pub line: usize,
    pub target: Option<String>,
    pub body: Vec<Statement>,
}

pub(crate) enum Entry {
    Inline(Vec<Statement>),
    Main,
}

pub(crate) struct Program {
    pub entry: Entry,
    pub procedures: HashMap<String, Procedure>,
}

pub(crate) struct Procedure {
    pub parameters: Vec<String>,
    pub body: Vec<Statement>,
}

pub(crate) fn parse(source: &preprocessor::Expanded) -> Result<Program, Error> {
    if source.text.len() > MAX_SOURCE_BYTES {
        return Err(Error::new(1, "source size limit exceeded"));
    }
    let mut lines = Vec::new();
    for (line, &number) in source.text.split('\n').zip(&source.lines) {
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
        && declaration(tokens)
    {
        if !matches!(tokens.get(1), Some(Token::Word(name)) if name.eq_ignore_ascii_case("MAIN")) {
            return Err(Error::new(
                *line,
                "expected PROCEDURE Main or FUNCTION Main",
            ));
        }
        Entry::Main
    } else {
        Entry::Inline(routine_body(&lines, &mut position, &[])?)
    };
    let mut procedures = HashMap::new();
    while let Some((line, tokens)) = lines.get(position) {
        if !declaration(tokens) {
            if sequence_boundary(tokens) {
                return Err(Error::new(*line, "unexpected RECOVER or END"));
            }
            return Err(Error::new(*line, "unexpected ELSE or ENDIF"));
        }
        let (name, parameters) = procedure_header(tokens, *line)?;
        position += 1;
        let body = routine_body(&lines, &mut position, &parameters)?;
        if procedures
            .insert(name.clone(), Procedure { parameters, body })
            .is_some()
        {
            let kind = if leading(tokens, "FUNCTION") {
                "function"
            } else {
                "procedure"
            };
            return Err(Error::new(*line, format!("duplicate {kind} {name}")));
        }
    }
    Ok(Program { entry, procedures })
}

fn routine_body(
    lines: &[(usize, Vec<Token<'_>>)],
    position: &mut usize,
    parameters: &[String],
) -> Result<Vec<Statement>, Error> {
    let body = block(lines, position, 0, BlockContext::default())?;
    let mut names: HashSet<_> = parameters.iter().map(String::as_str).collect();
    for statement in &body {
        let Command::Local(declarations) = &statement.command else {
            break;
        };
        for (name, _) in declarations {
            if !names.insert(name.as_str()) {
                return Err(Error::new(
                    statement.line,
                    format!("duplicate local {name}"),
                ));
            }
        }
    }
    Ok(body)
}

fn procedure_header(tokens: &[Token<'_>], line: usize) -> Result<(String, Vec<String>), Error> {
    let mut cursor = Cursor {
        line,
        tokens,
        position: 1,
    };
    let name = procedure_symbol(&cursor.name()?);
    let mut parameters = Vec::new();
    if cursor.take(&Token::Open) && !cursor.take(&Token::Close) {
        loop {
            if parameters.len() == MAX_PROCEDURE_ARGUMENTS {
                return Err(Error::new(line, "procedure parameter limit exceeded"));
            }
            let parameter = cursor.name()?;
            if parameters.contains(&parameter) {
                return Err(Error::new(line, format!("duplicate parameter {parameter}")));
            }
            parameters.push(parameter);
            if !cursor.take(&Token::Comma) {
                break;
            }
        }
        cursor.close_parenthesis()?;
    }
    cursor.finish()?;
    Ok((name, parameters))
}

fn procedure_symbol(name: &str) -> String {
    const SIGNIFICANT_BYTES: usize = 10;
    // The lexer recognizes only ASCII identifiers.
    name[..name.len().min(SIGNIFICANT_BYTES)].to_ascii_uppercase()
}

fn is_expression(source: &str, line: usize) -> bool {
    parse_index_expression(source, line).is_ok()
}

fn leading(tokens: &[Token<'_>], word: &str) -> bool {
    matches!(tokens.first(), Some(Token::Word(actual)) if actual.eq_ignore_ascii_case(word))
}

fn declaration(tokens: &[Token<'_>]) -> bool {
    leading(tokens, "PROCEDURE") || leading(tokens, "FUNCTION")
}

fn keyword_statement(tokens: &[Token<'_>], word: &str) -> bool {
    leading(tokens, word)
        && !matches!(
            tokens.get(1),
            Some(Token::Assign | Token::Open | Token::Bracket | Token::Arrow | Token::Colon)
        )
}

fn sequence_boundary(tokens: &[Token<'_>]) -> bool {
    keyword_statement(tokens, "RECOVER") || keyword_statement(tokens, "END")
}

#[derive(Clone, Copy, Default)]
struct BlockContext {
    loop_block: Option<(&'static str, usize)>,
    sequence_depth: usize,
}

impl BlockContext {
    fn in_loop(self, end: &'static str) -> Self {
        Self {
            loop_block: Some((end, self.sequence_depth)),
            ..self
        }
    }
}

fn block(
    lines: &[(usize, Vec<Token<'_>>)],
    position: &mut usize,
    depth: usize,
    context: BlockContext,
) -> Result<Vec<Statement>, Error> {
    let mut statements = Vec::new();
    while let Some((line, tokens)) = lines.get(*position) {
        if leading(tokens, "ELSE")
            || leading(tokens, "ENDIF")
            || (context
                .loop_block
                .is_some_and(|(word, _)| leading(tokens, word))
                && !matches!(tokens.get(1), Some(Token::Assign | Token::Open)))
            || sequence_boundary(tokens)
            || declaration(tokens)
        {
            break;
        }
        *position += 1;
        let mut cursor = Cursor {
            line: *line,
            tokens,
            position: 1,
        };
        let command = if leading(tokens, "IF") && !inline_if(tokens) {
            if depth == MAX_NESTING {
                return Err(Error::new(*line, "statement nesting limit exceeded"));
            }
            let condition = cursor.expression(0, 0)?;
            cursor.finish()?;
            let yes = block(lines, position, depth + 1, context)?;
            let no = if consume(lines, position, "ELSE")? {
                block(lines, position, depth + 1, context)?
            } else {
                Vec::new()
            };
            if !consume(lines, position, "ENDIF")? {
                return Err(Error::new(*line, "IF requires ENDIF"));
            }
            Command::If(condition, yes, no)
        } else if leading(tokens, "DO")
            && leading(&tokens[1..], "WHILE")
            && tokens.len() > 2
            && !leading(&tokens[2..], "WITH")
        {
            if depth == MAX_NESTING {
                return Err(Error::new(*line, "statement nesting limit exceeded"));
            }
            cursor.position += 1;
            let condition = cursor.expression(0, 0)?;
            cursor.finish()?;
            let body = block(lines, position, depth + 1, context.in_loop("ENDDO"))?;
            if !consume(lines, position, "ENDDO")? {
                return Err(Error::new(*line, "DO WHILE requires ENDDO"));
            }
            Command::While(condition, body)
        } else if leading(tokens, "FOR") && matches!(tokens.get(1), Some(Token::Word(_))) {
            if depth == MAX_NESTING {
                return Err(Error::new(*line, "statement nesting limit exceeded"));
            }
            let name = cursor.name()?;
            cursor.require(&Token::Assign, "FOR requires :=")?;
            let start = cursor.expression(0, 0)?;
            cursor.require_word("TO")?;
            let end = cursor.expression(0, 0)?;
            let step = cursor.optional_clause("STEP")?;
            cursor.finish()?;
            let body = block(lines, position, depth + 1, context.in_loop("NEXT"))?;
            let Some((next_line, next)) = lines
                .get(*position)
                .filter(|(_, tokens)| leading(tokens, "NEXT"))
            else {
                return Err(Error::new(*line, "FOR requires NEXT"));
            };
            if !matches!(next.as_slice(), [_])
                && !matches!(next.as_slice(), [_, Token::Word(var)] if var.eq_ignore_ascii_case(&name))
            {
                return Err(Error::new(*next_line, "NEXT variable must match FOR"));
            }
            *position += 1;
            Command::For {
                name,
                start,
                end,
                step,
                body,
            }
        } else if leading(tokens, "BEGIN") && cursor.take_word("SEQUENCE") {
            if depth == MAX_NESTING {
                return Err(Error::new(*line, "statement nesting limit exceeded"));
            }
            cursor.finish()?;
            sequence(lines, position, depth, context, *line)?
        } else if keyword_statement(tokens, "BREAK") {
            let value = (tokens.len() > 1)
                .then(|| cursor.expression(0, 0))
                .transpose()?;
            Command::Break(value)
        } else if tokens.len() == 1 && (leading(tokens, "EXIT") || leading(tokens, "LOOP")) {
            let Some((_, loop_sequence_depth)) = context.loop_block else {
                return Err(Error::new(*line, "EXIT and LOOP require DO WHILE"));
            };
            if loop_sequence_depth != context.sequence_depth {
                return Err(Error::new(
                    *line,
                    "EXIT and LOOP cannot leave a BEGIN SEQUENCE body",
                ));
            }
            if leading(tokens, "EXIT") {
                Command::Exit
            } else {
                Command::Loop
            }
        } else if leading(tokens, "SET") && leading(&tokens[1..], "DATE") {
            cursor.position += 1;
            cursor.take_word("TO");
            let format = DateFormat::named(&cursor.name()?)
                .ok_or_else(|| Error::new(*line, "unknown SET DATE format"))?;
            Command::DateFormat(format)
        } else if leading(tokens, "SET") && leading(&tokens[1..], "CENTURY") {
            cursor.position += 1;
            Command::Century(match cursor.name()?.as_str() {
                "ON" => true,
                "OFF" => false,
                _ => return Err(Error::new(*line, "SET CENTURY requires ON or OFF")),
            })
        } else if leading(tokens, "SET") && cursor.take_word("EXACT") {
            Command::Exact(cursor.toggle()?)
        } else if let Some(screen) = cursor.screen_command()? {
            Command::Screen(Box::new(screen))
        } else if let Some(database) = cursor.database_command()? {
            Command::Database(Box::new(database))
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
            if context.sequence_depth != 0 {
                return Err(Error::new(
                    *line,
                    "RETURN cannot leave a BEGIN SEQUENCE body",
                ));
            }
            let value = (cursor.position < tokens.len())
                .then(|| cursor.expression(0, 0))
                .transpose()?;
            Command::Return(value)
        } else if leading(tokens, "DO") && matches!(tokens.get(1), Some(Token::Word(_))) {
            let name = procedure_symbol(&cursor.name()?);
            let arguments = if cursor.take_word("WITH") {
                cursor.arguments(ArgumentStyle::Command, 0)?
            } else {
                Vec::new()
            };
            Command::Call(name, arguments)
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
            let target = cursor.expression(0, 0)?;
            if cursor.take(&Token::Assign) {
                if !matches!(
                    target,
                    Expression::Variable(_) | Expression::Field(..) | Expression::Subscript(..)
                ) {
                    return Err(Error::new(*line, "expected an assignable expression"));
                }
                Command::Assign(target, cursor.expression(0, 0)?)
            } else if let Expression::Call(name, arguments) = target {
                Command::Call(name, arguments)
            } else if matches!(target, Expression::Member(_, _, Some(_))) {
                Command::Evaluate(target)
            } else {
                return Err(Error::new(
                    *line,
                    "expected supported command, := assignment, or procedure call",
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

fn sequence(
    lines: &[(usize, Vec<Token<'_>>)],
    position: &mut usize,
    depth: usize,
    context: BlockContext,
    start_line: usize,
) -> Result<Command, Error> {
    let body = block(
        lines,
        position,
        depth + 1,
        BlockContext {
            sequence_depth: context.sequence_depth + 1,
            ..context
        },
    )?;
    let recover = if let Some((line, tokens)) = lines
        .get(*position)
        .filter(|(_, tokens)| keyword_statement(tokens, "RECOVER"))
    {
        let mut cursor = Cursor {
            line: *line,
            tokens,
            position: 1,
        };
        let target = cursor
            .take_word("USING")
            .then(|| cursor.name())
            .transpose()?;
        cursor.finish()?;
        *position += 1;
        Some(Recovery {
            line: *line,
            target,
            body: block(lines, position, depth + 1, context)?,
        })
    } else {
        None
    };
    let Some((line, tokens)) = lines
        .get(*position)
        .filter(|(_, tokens)| leading(tokens, "END"))
    else {
        return Err(Error::new(
            start_line,
            "BEGIN SEQUENCE requires END [SEQUENCE]",
        ));
    };
    let mut cursor = Cursor {
        line: *line,
        tokens,
        position: 1,
    };
    cursor.take_word("SEQUENCE");
    cursor.finish()?;
    *position += 1;
    Ok(Command::Sequence { body, recover })
}

fn inline_if(tokens: &[Token<'_>]) -> bool {
    if !matches!(tokens.get(1), Some(Token::Open)) {
        return false;
    }
    let mut depth = 0;
    for token in &tokens[2..] {
        match token {
            Token::Open | Token::Brace | Token::Bracket => depth += 1,
            Token::Close if depth == 0 => break,
            Token::Close | Token::EndBrace | Token::EndBracket => depth -= 1,
            Token::Comma if depth == 0 => return true,
            _ => {}
        }
    }
    false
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

#[derive(Clone, Copy)]
enum ArgumentStyle {
    Command,
    Function,
    Method,
}

struct Cursor<'a> {
    line: usize,
    tokens: &'a [Token<'a>],
    position: usize,
}

impl Cursor<'_> {
    fn screen_command(&mut self) -> Result<Option<ScreenCommand>, Error> {
        let tokens = self.tokens;
        let command = match tokens {
            [Token::At, ..] => self.at_command()?,
            [Token::Word(word)] if word.eq_ignore_ascii_case("CLS") => ScreenCommand::Clear,
            [Token::Word(word)] if word.eq_ignore_ascii_case("READ") => ScreenCommand::Read,
            tokens if leading(tokens, "CLEAR") && self.take_word("SCREEN") => ScreenCommand::Clear,
            tokens if leading(tokens, "MENU") && self.take_word("TO") => {
                ScreenCommand::Menu(self.name()?)
            }
            tokens if leading(tokens, "SET") && self.take_word("MESSAGE") => {
                self.require_word("TO")?;
                let row = (self.position < tokens.len())
                    .then(|| self.expression(0, 0))
                    .transpose()?;
                ScreenCommand::Message(row, self.take_word("CENTER") || self.take_word("CENTRE"))
            }
            tokens if leading(tokens, "SET") && self.take_word("WRAP") => {
                ScreenCommand::Wrap(self.toggle()?)
            }
            tokens if leading(tokens, "SET") && self.take_word("CURSOR") => {
                if self.take_word("ON") {
                    ScreenCommand::Cursor(true)
                } else if self.take_word("OFF") {
                    ScreenCommand::Cursor(false)
                } else {
                    return Err(Error::new(self.line, "SET CURSOR requires ON or OFF"));
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(command))
    }

    fn at_command(&mut self) -> Result<ScreenCommand, Error> {
        let (row, col) = self.coordinate_pair()?;
        if self.take_word("PROMPT") {
            return Ok(ScreenCommand::Prompt {
                row,
                col,
                text: self.expression(0, 0)?,
                message: self.optional_clause("MESSAGE")?,
            });
        }
        if self.take_word("TO") {
            let (bottom, right) = self.coordinate_pair()?;
            let frame = if self.take_word("DOUBLE") {
                BoxFrame::Double
            } else {
                BoxFrame::Single
            };
            return Ok(ScreenCommand::Box {
                top: row,
                left: col,
                bottom,
                right,
                frame,
            });
        }
        if self.take(&Token::Comma) {
            let (bottom, right) = self.coordinate_pair()?;
            if !self.take_word("BOX") {
                return Err(Error::new(self.line, "expected BOX after coordinates"));
            }
            return Ok(ScreenCommand::Box {
                top: row,
                left: col,
                bottom,
                right,
                frame: BoxFrame::Custom(self.expression(0, 0)?),
            });
        }
        let say = if self.take_word("SAY") {
            let value = self.expression(0, 0)?;
            let color = self.optional_clause("COLOR")?;
            Some(Say { value, color })
        } else {
            None
        };
        let get = if self.take_word("GET") {
            let name = self.name()?;
            let picture = self.optional_clause("PICTURE")?;
            let color = self.optional_clause("COLOR")?;
            Some(Get {
                name,
                picture,
                color,
            })
        } else {
            None
        };
        if say.is_none() && get.is_none() {
            return Err(Error::new(
                self.line,
                "expected SAY, GET, PROMPT, BOX, or TO",
            ));
        }
        Ok(ScreenCommand::Position { row, col, say, get })
    }

    fn optional_clause(&mut self, word: &str) -> Result<Option<Expression>, Error> {
        self.take_word(word)
            .then(|| self.expression(0, 0))
            .transpose()
    }

    fn toggle(&mut self) -> Result<bool, Error> {
        if self.take_word("ON") {
            Ok(true)
        } else {
            self.require_word("OFF")?;
            Ok(false)
        }
    }

    fn coordinate_pair(&mut self) -> Result<(Expression, Expression), Error> {
        let first = self.expression(0, 0)?;
        if !self.take(&Token::Comma) {
            return Err(Error::new(self.line, "expected comma between coordinates"));
        }
        Ok((first, self.expression(0, 0)?))
    }

    fn take(&mut self, expected: &Token<'_>) -> bool {
        if self.tokens.get(self.position) == Some(expected) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn require(&mut self, token: &Token<'_>, message: &str) -> Result<(), Error> {
        self.take(token)
            .then_some(())
            .ok_or_else(|| Error::new(self.line, message))
    }

    fn require_word(&mut self, word: &str) -> Result<(), Error> {
        self.take_word(word)
            .then_some(())
            .ok_or_else(|| Error::new(self.line, format!("expected {word}")))
    }

    fn name(&mut self) -> Result<String, Error> {
        if let Some(Token::Word(name)) = self.tokens.get(self.position) {
            self.position += 1;
            Ok(name.to_ascii_uppercase())
        } else {
            Err(Error::new(self.line, "expected local variable name"))
        }
    }

    fn take_word(&mut self, word: &str) -> bool {
        if leading(&self.tokens[self.position..], word) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn parenthesized_arguments(
        &mut self,
        style: ArgumentStyle,
        depth: usize,
    ) -> Result<Vec<Argument>, Error> {
        if self.take(&Token::Close) {
            return Ok(Vec::new());
        }
        let arguments = self.arguments(style, depth)?;
        self.close_parenthesis()?;
        Ok(arguments)
    }

    fn arguments(&mut self, style: ArgumentStyle, depth: usize) -> Result<Vec<Argument>, Error> {
        if self.position == self.tokens.len() {
            return Err(Error::new(self.line, "expected procedure argument"));
        }
        let mut arguments = Vec::new();
        loop {
            if arguments.len() == MAX_PROCEDURE_ARGUMENTS {
                return Err(Error::new(self.line, "procedure argument limit exceeded"));
            }
            let argument = match self.tokens.get(self.position) {
                None | Some(Token::Comma | Token::Close) => Argument::Omitted,
                Some(Token::At) if matches!(style, ArgumentStyle::Function) => {
                    self.position += 1;
                    Argument::Reference(self.name()?)
                }
                _ => {
                    let start = self.position;
                    match self.expression(0, depth)? {
                        Expression::Variable(name)
                            if matches!(style, ArgumentStyle::Command)
                                && self.position == start + 1 =>
                        {
                            Argument::Reference(name)
                        }
                        expression => Argument::Value(expression),
                    }
                }
            };
            arguments.push(argument);
            if !self.take(&Token::Comma) {
                break;
            }
        }
        Ok(arguments)
    }

    fn close_parenthesis(&mut self) -> Result<(), Error> {
        if self.take(&Token::Close) {
            Ok(())
        } else {
            Err(Error::new(self.line, "missing closing parenthesis"))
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
            Some(Token::Text(value)) => {
                Expression::Literal(Value::Text(Rc::from(value.as_bytes())))
            }
            Some(Token::Integer(value, _)) => Expression::Literal(Value::Integer(*value)),
            Some(Token::Decimal(value, _)) => Expression::Literal(Value::Decimal(*value)),
            Some(Token::Logical(value)) => Expression::Literal(Value::Logical(*value)),
            Some(Token::Nil) => Expression::Literal(Value::Nil),
            Some(Token::Word(name)) => {
                if self.take(&Token::Open) {
                    let arguments =
                        self.parenthesized_arguments(ArgumentStyle::Function, depth + 1)?;
                    Expression::Call(procedure_symbol(name), arguments)
                } else if self.take(&Token::Arrow) {
                    Expression::Field(name.to_ascii_uppercase(), self.name()?)
                } else {
                    Expression::Variable(name.to_ascii_uppercase())
                }
            }
            Some(Token::Brace) => self.brace_expression(depth + 1)?,
            Some(Token::Minus) => Expression::Negate(Box::new(self.expression(6, depth + 1)?)),
            Some(Token::Not) => Expression::Not(Box::new(self.expression(3, depth + 1)?)),
            Some(Token::Open) => {
                let value = self.expression(0, depth + 1)?;
                self.close_parenthesis()?;
                value
            }
            _ => return Err(Error::new(self.line, "expected expression")),
        };
        loop {
            if self.take(&Token::Bracket) {
                let index = self.expression(0, depth + 1)?;
                self.require(&Token::EndBracket, "missing closing bracket")?;
                left = Expression::Subscript(Box::new(left), Box::new(index));
                continue;
            }
            if self.take(&Token::Colon) {
                let name = self.name()?;
                let args = self
                    .take(&Token::Open)
                    .then(|| self.parenthesized_arguments(ArgumentStyle::Method, depth + 1))
                    .transpose()?;
                left = Expression::Member(Box::new(left), name, args);
                continue;
            }
            let (precedence, operator) = match self.tokens.get(self.position) {
                Some(Token::Or) => (1, Binary::Or),
                Some(Token::And) => (2, Binary::And),
                Some(Token::Equal) => (3, Binary::Equal),
                Some(Token::ExactEqual) => (3, Binary::ExactEqual),
                Some(Token::NotEqual) => (3, Binary::NotEqual),
                Some(Token::Less) => (3, Binary::Less),
                Some(Token::LessEqual) => (3, Binary::LessEqual),
                Some(Token::Greater) => (3, Binary::Greater),
                Some(Token::GreaterEqual) => (3, Binary::GreaterEqual),
                Some(Token::Plus) => (4, Binary::Add),
                Some(Token::Minus) => (4, Binary::Subtract),
                Some(Token::Times) => (5, Binary::Multiply),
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
    fn brace_expression(&mut self, depth: usize) -> Result<Expression, Error> {
        let result = if self.take(&Token::Pipe) {
            let mut params = Vec::new();
            if !self.take(&Token::Pipe) {
                loop {
                    let name = self.name()?;
                    if params.contains(&name) {
                        return Err(Error::new(
                            self.line,
                            format!("duplicate codeblock parameter {name}"),
                        ));
                    }
                    params.push(name);
                    if !self.take(&Token::Comma) {
                        break;
                    }
                }
                self.require(&Token::Pipe, "missing closing codeblock pipe")?;
            }
            let mut expression = self.expression(0, depth)?;
            if self.take(&Token::Assign) {
                if !matches!(
                    expression,
                    Expression::Variable(_) | Expression::Field(..) | Expression::Subscript(..)
                ) {
                    return Err(Error::new(self.line, "expected an assignable expression"));
                }
                expression =
                    Expression::Assign(Box::new(expression), Box::new(self.expression(0, depth)?));
            }
            Expression::Block(params, Rc::new(expression))
        } else {
            let mut items = Vec::new();
            if self.take(&Token::EndBrace) {
                return Ok(Expression::Array(items));
            }
            loop {
                items.push(self.expression(0, depth)?);
                if !self.take(&Token::Comma) {
                    break;
                }
            }
            Expression::Array(items)
        };
        self.require(&Token::EndBrace, "missing closing brace")?;
        Ok(result)
    }
}
