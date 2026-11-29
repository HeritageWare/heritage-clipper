use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::rc::Rc;

use heritage_dos_console::{BoxStyle, ConsoleBackend, ScreenBuffer};

use crate::Error;
use crate::dialect::{
    Argument, Binary, BoxFrame, Command, Entry, Expression, Procedure, Program, ScreenCommand,
    Statement, Value,
};

mod builtins;
mod console;
mod picture;

use builtins::Builtin;
use console::{Console, Position, Rectangle};

const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_CONCAT_BYTES: usize = 8 * 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 2 * 1024 * 1024;
const MAX_EXECUTION_NESTING: usize = 64;
const MAX_ACTIVE_EXPRESSIONS: usize = 256;
const MAX_EXECUTION_STEPS: usize = 100_000;

type Slot = Rc<RefCell<Value>>;
type Locals = HashMap<String, Slot>;

pub(crate) fn run(program: &Program, output: &mut impl Write) -> Result<(), Error> {
    execute(program, Output::Batch(output))
}

pub(crate) fn run_console(
    program: &Program,
    backend: &mut impl ConsoleBackend,
) -> Result<ScreenBuffer, Error> {
    let mut console = Console::new(backend);
    execute(program, Output::Console(&mut console))?;
    console.present(1)?;
    Ok(console.buffer)
}

fn execute(program: &Program, output: Output<'_, '_>) -> Result<(), Error> {
    let mut runtime = Runtime {
        procedures: &program.procedures,
        output,
        remaining_output: MAX_OUTPUT_BYTES,
        remaining_concat: MAX_CONCAT_BYTES,
        remaining_steps: MAX_EXECUTION_STEPS,
        active_expressions: 0,
    };
    match &program.entry {
        Entry::Inline(body) => {
            runtime.block(body, &mut Locals::new(), 0)?;
        }
        Entry::Main => {
            runtime.call(&program.procedures["MAIN"], Vec::new(), 0)?;
        }
    }
    Ok(())
}

enum Output<'output, 'backend> {
    Batch(&'output mut dyn Write),
    Console(&'output mut Console<'backend>),
}

impl<'backend> Output<'_, 'backend> {
    fn console(&mut self, line: usize) -> Result<&mut Console<'backend>, Error> {
        match self {
            Self::Batch(_) => Err(Error::new(
                line,
                "command requires --tui or --headless-keys",
            )),
            Self::Console(console) => Ok(console),
        }
    }
}

enum Flow {
    Continue,
    Return(Value),
    Exit,
    Loop,
}

struct Runtime<'program, 'output, 'backend> {
    procedures: &'program HashMap<String, Procedure>,
    output: Output<'output, 'backend>,
    remaining_output: usize,
    remaining_concat: usize,
    remaining_steps: usize,
    active_expressions: usize,
}

impl Runtime<'_, '_, '_> {
    fn call(
        &mut self,
        procedure: &Procedure,
        arguments: Vec<Slot>,
        nesting: usize,
    ) -> Result<Value, Error> {
        let arguments = arguments
            .into_iter()
            .chain(std::iter::repeat_with(|| Rc::new(RefCell::new(Value::Nil))));
        let mut locals = procedure
            .parameters
            .iter()
            .cloned()
            .zip(arguments)
            .collect();
        match self.block(&procedure.body, &mut locals, nesting)? {
            Flow::Return(value) => Ok(value),
            _ => Ok(Value::Nil),
        }
    }

    fn invoke(
        &mut self,
        line: usize,
        name: &str,
        arguments: &[Argument],
        locals: &Locals,
        nesting: usize,
    ) -> Result<Value, Error> {
        let procedure = self.procedures.get(name);
        let builtin = if procedure.is_none() {
            Some(
                Builtin::named(name)
                    .ok_or_else(|| Error::new(line, format!("unknown procedure {name}")))?,
            )
        } else {
            None
        };
        let mut slots = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let slot = match argument {
                Argument::Value(expression) => Rc::new(RefCell::new(
                    self.evaluate(line, expression, locals, nesting)?,
                )),
                Argument::Reference(name) => locals
                    .get(name)
                    .cloned()
                    .ok_or_else(|| Error::new(line, format!("undeclared local {name}")))?,
                Argument::Omitted => Rc::new(RefCell::new(Value::Nil)),
            };
            slots.push(slot);
        }
        if let Some(procedure) = procedure {
            self.call(procedure, slots, nesting + 1)
        } else {
            let values: Vec<_> = slots
                .into_iter()
                .map(|slot| slot.borrow().clone())
                .collect();
            builtin.unwrap().execute(line, &values, &mut self.output)
        }
    }

    fn block(
        &mut self,
        program: &[Statement],
        locals: &mut Locals,
        nesting: usize,
    ) -> Result<Flow, Error> {
        for statement in program {
            let line = statement.line;
            if nesting >= MAX_EXECUTION_NESTING {
                return Err(Error::new(line, "execution nesting limit exceeded"));
            }
            step(line, &mut self.remaining_steps)?;
            match &statement.command {
                Command::Local(declarations) => {
                    for (name, initial) in declarations {
                        let value = initial
                            .as_ref()
                            .map(|expression| self.evaluate(line, expression, locals, nesting))
                            .transpose()?
                            .unwrap_or(Value::Nil);
                        locals.insert(name.clone(), Rc::new(RefCell::new(value)));
                    }
                }
                Command::Assign(name, expression) => {
                    let value = self.evaluate(line, expression, locals, nesting)?;
                    let local = locals
                        .get(name)
                        .ok_or_else(|| Error::new(line, format!("undeclared local {name}")))?;
                    *local.borrow_mut() = value;
                }
                Command::Print(newline, values) => {
                    let values = values
                        .iter()
                        .map(|expression| self.evaluate(line, expression, locals, nesting))
                        .collect::<Result<Vec<_>, _>>()?;
                    if *newline {
                        self.write(line, b"\r\n")?;
                    }
                    for (index, value) in values.into_iter().enumerate() {
                        if index > 0 {
                            self.write(line, b" ")?;
                        }
                        self.write(line, &display(&value))?;
                    }
                }
                Command::If(condition, yes, no) => {
                    let branch = match self.evaluate(line, condition, locals, nesting)? {
                        Value::Logical(true) => yes,
                        Value::Logical(false) => no,
                        _ => return Err(Error::new(line, "IF requires a logical condition")),
                    };
                    match self.block(branch, locals, nesting + 1)? {
                        Flow::Continue => {}
                        flow => return Ok(flow),
                    }
                }
                Command::While(condition, body) => loop {
                    match self.evaluate(line, condition, locals, nesting)? {
                        Value::Logical(true) => {}
                        Value::Logical(false) => break,
                        _ => return Err(Error::new(line, "DO WHILE requires a logical condition")),
                    }
                    match self.block(body, locals, nesting + 1)? {
                        Flow::Continue | Flow::Loop => {}
                        Flow::Exit => break,
                        flow @ Flow::Return(_) => return Ok(flow),
                    }
                },
                Command::Exit => return Ok(Flow::Exit),
                Command::Loop => return Ok(Flow::Loop),
                Command::Screen(command) => {
                    self.screen_command(line, command, locals, nesting)?;
                }
                Command::Call(name, arguments) => {
                    self.invoke(line, name, arguments, locals, nesting)?;
                }
                Command::Return(value) => {
                    let value = value
                        .as_ref()
                        .map(|expression| self.evaluate(line, expression, locals, nesting))
                        .transpose()?
                        .unwrap_or(Value::Nil);
                    return Ok(Flow::Return(value));
                }
            }
        }
        Ok(Flow::Continue)
    }

    fn screen_command(
        &mut self,
        line: usize,
        command: &ScreenCommand,
        locals: &Locals,
        nesting: usize,
    ) -> Result<(), Error> {
        match command {
            ScreenCommand::Clear => self.output.console(line)?.clear(),
            ScreenCommand::Read => {
                self.output
                    .console(line)?
                    .read_fields(line, &mut self.remaining_steps)?;
            }
            ScreenCommand::Cursor(visible) => {
                self.output
                    .console(line)?
                    .buffer
                    .set_cursor_visible(*visible);
            }
            ScreenCommand::Position { row, col, say, get } => {
                let mut position = Position::new(
                    line,
                    &self.evaluate(line, row, locals, nesting)?,
                    &self.evaluate(line, col, locals, nesting)?,
                )?;
                if let Some(say) = say {
                    let value = self.evaluate(line, &say.value, locals, nesting)?;
                    let color = self.optional_text(line, say.color.as_ref(), locals, nesting)?;
                    position = self.output.console(line)?.say(
                        line,
                        position,
                        &display(&value),
                        color.as_deref(),
                    )?;
                    if get.is_some() {
                        position.col = position.col.saturating_add(1);
                    }
                }
                if let Some(get) = get {
                    let slot = locals.get(&get.name).cloned().ok_or_else(|| {
                        Error::new(line, format!("undeclared local {}", get.name))
                    })?;
                    let picture =
                        self.optional_text(line, get.picture.as_ref(), locals, nesting)?;
                    let color = self.optional_text(line, get.color.as_ref(), locals, nesting)?;
                    self.output.console(line)?.add_field(
                        line,
                        position,
                        slot,
                        picture.as_deref(),
                        color.as_deref(),
                    )?;
                }
            }
            ScreenCommand::Box {
                top,
                left,
                bottom,
                right,
                frame,
            } => {
                let start = Position::new(
                    line,
                    &self.evaluate(line, top, locals, nesting)?,
                    &self.evaluate(line, left, locals, nesting)?,
                )?;
                let end = Position::new(
                    line,
                    &self.evaluate(line, bottom, locals, nesting)?,
                    &self.evaluate(line, right, locals, nesting)?,
                )?;
                let rect = Rectangle { start, end };
                let (style, fill) = match frame {
                    BoxFrame::Single => (BoxStyle::Single, None),
                    BoxFrame::Double => (BoxStyle::Double, None),
                    BoxFrame::Custom(expression) => {
                        let value = self.evaluate(line, expression, locals, nesting)?;
                        console::custom_box(line, text(line, &value)?)?
                    }
                };
                self.output.console(line)?.draw_box(rect, style, fill);
            }
        }
        Ok(())
    }

    fn optional_text(
        &mut self,
        line: usize,
        expression: Option<&Expression>,
        locals: &Locals,
        nesting: usize,
    ) -> Result<Option<Rc<[u8]>>, Error> {
        expression
            .map(
                |expression| match self.evaluate(line, expression, locals, nesting)? {
                    Value::Text(value) => Ok(value),
                    _ => Err(Error::new(line, "expected a character value")),
                },
            )
            .transpose()
    }

    fn write(&mut self, line: usize, bytes: &[u8]) -> Result<(), Error> {
        self.remaining_output = self
            .remaining_output
            .checked_sub(bytes.len())
            .ok_or_else(|| Error::new(line, "output limit exceeded"))?;
        match &mut self.output {
            Output::Batch(output) => output
                .write_all(bytes)
                .map_err(|error| Error::new(line, format!("could not write output: {error}"))),
            Output::Console(console) => {
                console.write(bytes);
                Ok(())
            }
        }
    }

    fn evaluate(
        &mut self,
        line: usize,
        expression: &Expression,
        locals: &Locals,
        nesting: usize,
    ) -> Result<Value, Error> {
        // A callee can evaluate expressions while its caller still has operands on the stack.
        if self.active_expressions >= MAX_ACTIVE_EXPRESSIONS {
            return Err(Error::new(
                line,
                "expression execution nesting limit exceeded",
            ));
        }
        self.active_expressions += 1;
        let result = self.evaluate_value(line, expression, locals, nesting);
        self.active_expressions -= 1;
        result
    }

    fn evaluate_value(
        &mut self,
        line: usize,
        expression: &Expression,
        locals: &Locals,
        nesting: usize,
    ) -> Result<Value, Error> {
        step(line, &mut self.remaining_steps)?;
        match expression {
            Expression::Literal(value) => Ok(value.clone()),
            Expression::Variable(name) => locals
                .get(name)
                .map(|slot| slot.borrow().clone())
                .ok_or_else(|| Error::new(line, format!("undeclared local {name}"))),
            Expression::Call(name, arguments) => {
                self.invoke(line, name, arguments, locals, nesting)
            }
            Expression::Negate(value) => match self.evaluate(line, value, locals, nesting)? {
                Value::Integer(value) => self.integer(line, value.checked_neg()),
                _ => Err(Error::new(line, "unary minus requires an integer")),
            },
            Expression::Binary(operator, left, right) => {
                let left = self.evaluate(line, left, locals, nesting)?;
                let right = self.evaluate(line, right, locals, nesting)?;
                match (operator, left, right) {
                    (Binary::Add, Value::Text(left), Value::Text(right)) => {
                        let size = left.len() + right.len();
                        if size > MAX_TEXT_BYTES {
                            return Err(Error::new(line, "character value size limit exceeded"));
                        }
                        self.remaining_concat = self
                            .remaining_concat
                            .checked_sub(size)
                            .ok_or_else(|| Error::new(line, "concatenation limit exceeded"))?;
                        let mut value = Vec::with_capacity(size);
                        value.extend_from_slice(&left);
                        value.extend_from_slice(&right);
                        Ok(Value::Text(Rc::from(value)))
                    }
                    (Binary::Add, Value::Integer(a), Value::Integer(b)) => {
                        self.integer(line, a.checked_add(b))
                    }
                    (Binary::Subtract, Value::Integer(a), Value::Integer(b)) => {
                        self.integer(line, a.checked_sub(b))
                    }
                    (Binary::Multiply, Value::Integer(a), Value::Integer(b)) => {
                        self.integer(line, a.checked_mul(b))
                    }
                    (Binary::Less, Value::Integer(a), Value::Integer(b)) => {
                        Ok(Value::Logical(a < b))
                    }
                    (Binary::Greater, Value::Integer(a), Value::Integer(b)) => {
                        Ok(Value::Logical(a > b))
                    }
                    (Binary::Equal, Value::Integer(a), Value::Integer(b)) => {
                        Ok(Value::Logical(a == b))
                    }
                    (Binary::Equal, Value::Text(a), Value::Text(b)) => Ok(Value::Logical(a == b)),
                    (Binary::Equal, Value::Logical(a), Value::Logical(b)) => {
                        Ok(Value::Logical(a == b))
                    }
                    _ => Err(Error::new(line, "unsupported operand types")),
                }
            }
        }
    }

    fn integer(&self, line: usize, result: Option<i64>) -> Result<Value, Error> {
        result
            .map(Value::Integer)
            .ok_or_else(|| Error::new(line, "integer overflow"))
    }
}

fn step(line: usize, remaining: &mut usize) -> Result<(), Error> {
    *remaining = remaining
        .checked_sub(1)
        .ok_or_else(|| Error::new(line, "execution step limit exceeded"))?;
    Ok(())
}

fn display(value: &Value) -> Cow<'_, [u8]> {
    match value {
        Value::Text(value) => Cow::Borrowed(value),
        Value::Integer(value) => Cow::Owned(value.to_string().into_bytes()),
        Value::Logical(true) => Cow::Borrowed(b".T."),
        Value::Logical(false) => Cow::Borrowed(b".F."),
        Value::Nil => Cow::Borrowed(b"NIL"),
    }
}

fn text(line: usize, value: &Value) -> Result<&[u8], Error> {
    match value {
        Value::Text(text) => Ok(text),
        _ => Err(Error::new(line, "expected a character value")),
    }
}

fn number(line: usize, value: &Value) -> Result<i64, Error> {
    match value {
        Value::Integer(number) => Ok(*number),
        _ => Err(Error::new(line, "expected an integer value")),
    }
}
