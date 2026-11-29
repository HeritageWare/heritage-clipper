use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::rc::Rc;

use heritage_dos_console::{BoxStyle, ConsoleBackend, ScreenBuffer};

use crate::Error;
use crate::dialect::{
    Argument, Binary, BoxFrame, Command, Entry, Expression, Procedure, Program, ScreenCommand,
    Statement,
};

mod builtins;
mod controls;
mod date;
pub(crate) use date::DateFormat;
mod database;
mod debugger;
mod errors;
mod file_io;
mod language;
mod value;
pub(crate) use value::{Decimal, Value};
mod console;
mod picture;
mod stdlib;

use builtins::Builtin;
use console::{Console, Position, Rectangle};
use controls::{Browse, Column};
use database::{DatabaseFunction, WorkAreas};
use date::DateSettings;
use debugger::Debugger;
use errors::{DEFAULT_ERROR_HANDLER, Execution, Fault};
use file_io::{FileFunction, Files};
use language::Codeblock;

const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_CONCAT_BYTES: usize = 8 * 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 2 * 1024 * 1024;
const MAX_EXECUTION_NESTING: usize = 64;
const MAX_ACTIVE_EXPRESSIONS: usize = 256;
const MAX_EXECUTION_STEPS: usize = 100_000;

type Slot = Rc<RefCell<Value>>;
type Locals = HashMap<String, Slot>;

pub(crate) fn run(
    program: &Program,
    directory: &Path,
    output: &mut impl Write,
) -> Result<(), Error> {
    execute(program, directory, Output::Batch(output), false)
}

pub(crate) fn run_console(
    program: &Program,
    directory: &Path,
    backend: &mut impl ConsoleBackend,
    debug: bool,
) -> Result<ScreenBuffer, Error> {
    let mut console = Console::new(backend);
    execute(program, directory, Output::Console(&mut console), debug)?;
    console.present(1)?;
    Ok(console.buffer)
}

fn execute(
    program: &Program,
    directory: &Path,
    output: Output<'_, '_>,
    debug: bool,
) -> Result<(), Error> {
    let mut runtime = Runtime {
        procedures: &program.procedures,
        output,
        remaining_output: MAX_OUTPUT_BYTES,
        remaining_concat: MAX_CONCAT_BYTES,
        remaining_steps: MAX_EXECUTION_STEPS,
        active_expressions: 0,
        arrays: Vec::new(),
        array_slots: 0,
        codeblocks: vec![Codeblock::DefaultErrorHandler],
        captured_slots: 0,
        error_handler: DEFAULT_ERROR_HANDLER,
        handling_error: false,
        browses: Vec::new(),
        columns: Vec::new(),
        areas: WorkAreas::new(directory),
        files: Files::new(directory),
        dates: DateSettings::default(),
        exact: false,
        debugger: debug.then(|| Debugger::new(&program.entry)),
    };
    let result = match &program.entry {
        Entry::Inline(body) => runtime.block(body, &mut Locals::new(), 0).map(|_| ()),
        Entry::Main => runtime
            .call(&program.procedures["MAIN"], Vec::new(), 0)
            .map(|_| ()),
    };
    if runtime.debugger.is_some_and(|debugger| debugger.quit) {
        Ok(())
    } else {
        result.map_err(Fault::diagnostic)
    }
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
    arrays: Vec<Vec<Value>>,
    array_slots: usize,
    codeblocks: Vec<Codeblock>,
    captured_slots: usize,
    error_handler: usize,
    handling_error: bool,
    browses: Vec<Browse>,
    columns: Vec<Column>,
    areas: WorkAreas,
    files: Files,
    dates: DateSettings,
    exact: bool,
    debugger: Option<Debugger>,
}

impl Runtime<'_, '_, '_> {
    fn call(
        &mut self,
        procedure: &Procedure,
        arguments: Vec<Slot>,
        nesting: usize,
    ) -> Execution<Value> {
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
    ) -> Execution<Value> {
        let procedure = self.procedures.get(name);
        let builtin = Builtin::named(name);
        let database = DatabaseFunction::named(name);
        let file = FileFunction::named(name);
        if procedure.is_none()
            && builtin.is_none()
            && database.is_none()
            && file.is_none()
            && !language::extension(name)
        {
            return Err(Error::new(line, format!("unknown procedure {name}")).into());
        }
        if procedure.is_none() && matches!(name, "IIF" | "IF") {
            let [condition, yes, no] = arguments else {
                return Err(Error::new(line, "incorrect number of function arguments").into());
            };
            let Value::Logical(condition) =
                self.argument_value(line, condition, locals, nesting)?
            else {
                return Err(Error::new(line, "expected a logical value").into());
            };
            return self.argument_value(line, if condition { yes } else { no }, locals, nesting);
        }
        let mut slots = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let slot = match argument {
                Argument::Value(expression) => Rc::new(RefCell::new(
                    self.evaluate(line, expression, locals, nesting)?,
                )),
                Argument::Reference(name) => {
                    if let Some(slot) = locals.get(name) {
                        slot.clone()
                    } else if let Some(value) = self.areas.field(line, None, name)? {
                        Rc::new(RefCell::new(value))
                    } else {
                        return Err(Error::new(line, format!("undeclared local {name}")).into());
                    }
                }
                Argument::Omitted => Rc::new(RefCell::new(Value::Nil)),
            };
            slots.push(slot);
        }
        if let Some(procedure) = procedure {
            if let Some(debugger) = &mut self.debugger {
                debugger.enter(name, line, locals);
            }
            let result = self.call(procedure, slots, nesting + 1);
            if let Some(debugger) = &mut self.debugger {
                debugger.leave();
            }
            result
        } else {
            let values: Vec<_> = slots.iter().map(|slot| slot.borrow().clone()).collect();
            if let Some(builtin) = builtin {
                builtin
                    .execute(line, &values, &mut self.output, self.dates)
                    .map_err(Fault::from)
            } else if let Some(database) = database {
                self.database_function(line, database, &values, nesting)
            } else if let Some(file) = file {
                let buffer = match arguments.get(1) {
                    Some(Argument::Reference(name)) if locals.contains_key(name) => Some(&slots[1]),
                    _ => None,
                };
                self.file_function(line, file, &values, buffer)
                    .map_err(Fault::from)
            } else if name == "ALTD" {
                language::arity(line, &values, 0, 0)?;
                if self.debugger.as_ref().is_some_and(Debugger::stops_at_altd) {
                    self.debug_pause(line, locals)?;
                }
                Ok(Value::Nil)
            } else {
                self.extension(line, name, &values, nesting)
            }
        }
    }

    fn argument_value(
        &mut self,
        line: usize,
        argument: &Argument,
        locals: &Locals,
        nesting: usize,
    ) -> Execution<Value> {
        match argument {
            Argument::Value(expression) => self.evaluate(line, expression, locals, nesting),
            Argument::Reference(name) => {
                self.evaluate(line, &Expression::Variable(name.clone()), locals, nesting)
            }
            Argument::Omitted => Ok(Value::Nil),
        }
    }

    fn debug_pause(&mut self, line: usize, locals: &Locals) -> Result<(), Error> {
        if let Some(debugger) = &mut self.debugger {
            debugger.pause(
                self.output.console(line)?,
                line,
                locals,
                self.dates,
                &mut self.remaining_steps,
            )?;
        }
        Ok(())
    }

    fn debug_statement(&mut self, line: usize, locals: &Locals) -> Result<(), Error> {
        if self
            .debugger
            .as_mut()
            .is_some_and(|debugger| debugger.before_statement(line))
        {
            self.debug_pause(line, locals)?;
        }
        Ok(())
    }

    fn block(
        &mut self,
        program: &[Statement],
        locals: &mut Locals,
        nesting: usize,
    ) -> Execution<Flow> {
        for statement in program {
            let line = statement.line;
            if nesting >= MAX_EXECUTION_NESTING {
                return Err(Error::new(line, "execution nesting limit exceeded").into());
            }
            step(line, &mut self.remaining_steps)?;
            self.debug_statement(line, locals)?;
            let flow = self
                .statement(line, &statement.command, locals, nesting)
                .map_err(|fault| self.handle_fault(fault, nesting))?;
            if !matches!(flow, Flow::Continue) {
                return Ok(flow);
            }
        }
        Ok(Flow::Continue)
    }

    fn statement(
        &mut self,
        line: usize,
        command: &Command,
        locals: &mut Locals,
        nesting: usize,
    ) -> Execution<Flow> {
        match command {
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
                self.assign(line, name, value, locals, nesting)?;
            }
            Command::Evaluate(expression) => {
                self.evaluate(line, expression, locals, nesting)?;
            }
            Command::Database(command) => self.database(line, command, locals, nesting)?,
            Command::DateFormat(format) => self.dates.format = *format,
            Command::Century(enabled) => self.dates.century = *enabled,
            Command::Exact(enabled) => self.exact = *enabled,
            Command::For {
                name,
                start,
                end,
                step: increment,
                body,
            } => {
                let start = self.evaluate(line, start, locals, nesting)?;
                let end = self.evaluate(line, end, locals, nesting)?;
                let increment = increment
                    .as_ref()
                    .map(|expr| self.evaluate(line, expr, locals, nesting))
                    .transpose()?
                    .unwrap_or(Value::Integer(1));
                let end = numeric(line, &end)?;
                let descending = numeric(line, &increment)? < 0.into();
                if numeric(line, &increment)? == 0.into() {
                    return Err(Error::new(line, "FOR requires a nonzero STEP").into());
                }
                numeric(line, &start)?;
                let slot = locals
                    .entry(name.clone())
                    .or_insert_with(|| Rc::new(RefCell::new(Value::Nil)))
                    .clone();
                *slot.borrow_mut() = start;
                loop {
                    step(line, &mut self.remaining_steps)?;
                    let current = numeric(line, &slot.borrow())?;
                    if (!descending && current > end) || (descending && current < end) {
                        break;
                    }
                    match self.block(body, locals, nesting + 1)? {
                        Flow::Continue | Flow::Loop => {}
                        Flow::Exit => break,
                        flow @ Flow::Return(_) => return Ok(flow),
                    }
                    let next = numeric_binary(line, Binary::Add, &slot.borrow(), &increment)?;
                    *slot.borrow_mut() = next;
                    self.debug_statement(line, locals)?;
                }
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
                    self.write(line, &display(&value, self.dates))?;
                }
            }
            Command::If(condition, yes, no) => {
                let branch = match self.evaluate(line, condition, locals, nesting)? {
                    Value::Logical(true) => yes,
                    Value::Logical(false) => no,
                    _ => return Err(Error::new(line, "IF requires a logical condition").into()),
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
                    _ => {
                        return Err(
                            Error::new(line, "DO WHILE requires a logical condition").into()
                        );
                    }
                }
                match self.block(body, locals, nesting + 1)? {
                    Flow::Continue | Flow::Loop => {}
                    Flow::Exit => break,
                    flow @ Flow::Return(_) => return Ok(flow),
                }
                self.debug_statement(line, locals)?;
            },
            Command::Sequence { body, recover } => match self.block(body, locals, nesting + 1) {
                Err(Fault::Break { value, .. }) => {
                    if let Some(recover) = recover {
                        if let Some(target) = &recover.target {
                            self.assign(
                                recover.line,
                                &Expression::Variable(target.clone()),
                                *value,
                                locals,
                                nesting,
                            )?;
                        }
                        return self.block(&recover.body, locals, nesting + 1);
                    }
                }
                result => return result,
            },
            Command::Break(value) => {
                let value = value
                    .as_ref()
                    .map(|expression| self.evaluate(line, expression, locals, nesting))
                    .transpose()?
                    .unwrap_or(Value::Nil);
                return Err(Fault::break_with(line, value));
            }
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
        Ok(Flow::Continue)
    }

    fn screen_command(
        &mut self,
        line: usize,
        command: &ScreenCommand,
        locals: &mut Locals,
        nesting: usize,
    ) -> Execution<()> {
        match command {
            ScreenCommand::Prompt {
                row,
                col,
                text: prompt,
                message,
            } => {
                let position = Position::new(
                    line,
                    &self.evaluate(line, row, locals, nesting)?,
                    &self.evaluate(line, col, locals, nesting)?,
                )?;
                let prompt = self.evaluate(line, prompt, locals, nesting)?;
                let message = self.optional_text(line, message.as_ref(), locals, nesting)?;
                self.output.console(line)?.add_prompt(
                    line,
                    position,
                    text(line, &prompt)?,
                    message.as_deref(),
                )?;
            }
            ScreenCommand::Menu(name) => {
                let initial = locals
                    .get(name)
                    .and_then(|slot| slot.borrow().numeric())
                    .and_then(|value| value.truncate().integer())
                    .unwrap_or(1);
                let selection =
                    self.output
                        .console(line)?
                        .menu(line, initial, &mut self.remaining_steps)?;
                let slot = locals
                    .entry(name.clone())
                    .or_insert_with(|| Rc::new(RefCell::new(Value::Nil)));
                *slot.borrow_mut() = Value::Integer(selection);
            }
            ScreenCommand::Message(row, center) => {
                let row = row
                    .as_ref()
                    .map(|row| self.evaluate(line, row, locals, nesting))
                    .transpose()?
                    .map_or(Ok(0), |row| number(line, &row))?;
                self.output.console(line)?.set_message(line, row, *center)?;
            }
            ScreenCommand::Wrap(wrap) => self.output.console(line)?.set_wrap(*wrap),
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
                        &display(&value, self.dates),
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
                        self.dates,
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
    ) -> Execution<Option<Rc<[u8]>>> {
        expression
            .map(
                |expression| match self.evaluate(line, expression, locals, nesting)? {
                    Value::Text(value) | Value::Memo(value) => Ok(value),
                    _ => Err(Error::new(line, "expected a character value").into()),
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
    ) -> Execution<Value> {
        // A callee can evaluate expressions while its caller still has operands on the stack.
        if self.active_expressions >= MAX_ACTIVE_EXPRESSIONS {
            return Err(Error::new(line, "expression execution nesting limit exceeded").into());
        }
        step(line, &mut self.remaining_steps)?;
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
    ) -> Execution<Value> {
        match expression {
            Expression::Literal(value) => Ok(value.clone()),
            Expression::Variable(name) => {
                if let Some(slot) = locals.get(name) {
                    Ok(slot.borrow().clone())
                } else {
                    self.areas
                        .field(line, None, name)?
                        .ok_or_else(|| Error::new(line, format!("undeclared local {name}")).into())
                }
            }
            Expression::Field(alias, name) => self
                .areas
                .field(line, Some(alias), name)?
                .ok_or_else(|| Error::new(line, format!("unknown field {name}")).into()),
            Expression::Array(items) => {
                let values = items
                    .iter()
                    .map(|item| self.evaluate(line, item, locals, nesting))
                    .collect::<Result<Vec<_>, _>>()?;
                self.new_array(line, values).map_err(Fault::from)
            }
            Expression::Subscript(array, index) => {
                let array = self.evaluate(line, array, locals, nesting)?;
                let index = self.evaluate(line, index, locals, nesting)?;
                let (array, index) = self.subscript(line, &array, &index)?;
                Ok(self.arrays[array][index].clone())
            }
            Expression::Block(parameters, expression) => self
                .new_codeblock(line, parameters, expression, locals)
                .map_err(Fault::from),
            Expression::Member(object, name, arguments) => {
                let object = self.evaluate(line, object, locals, nesting)?;
                self.evaluate_member(line, &object, name, arguments.as_deref(), locals, nesting)
            }
            Expression::Call(name, arguments) => {
                self.invoke(line, name, arguments, locals, nesting)
            }
            Expression::Assign(target, expression) => {
                let value = self.evaluate(line, expression, locals, nesting)?;
                self.assign(line, target, value.clone(), locals, nesting)?;
                Ok(value)
            }
            Expression::Not(expression) => {
                let value = self.evaluate(line, expression, locals, nesting)?;
                Ok(Value::Logical(!logical(line, &value)?))
            }
            Expression::Negate(value) => match self.evaluate(line, value, locals, nesting)? {
                Value::Integer(value) => integer(line, value.checked_neg()).map_err(Fault::from),
                Value::Decimal(value) => decimal(line, value.negate()).map_err(Fault::from),
                _ => Err(Error::new(line, "unary minus requires a numeric value").into()),
            },
            Expression::Binary(operator, left, right) => {
                let left = self.evaluate(line, left, locals, nesting)?;
                if matches!(operator, Binary::And | Binary::Or) {
                    if logical(line, &left)? == matches!(operator, Binary::Or) {
                        return Ok(left);
                    }
                    let right = self.evaluate(line, right, locals, nesting)?;
                    logical(line, &right)?;
                    return Ok(right);
                }
                let right = self.evaluate(line, right, locals, nesting)?;
                if let (
                    Binary::Add,
                    Value::Text(left) | Value::Memo(left),
                    Value::Text(right) | Value::Memo(right),
                ) = (operator, &left, &right)
                {
                    self.remaining_concat = self
                        .remaining_concat
                        .checked_sub(left.len() + right.len())
                        .ok_or_else(|| Error::new(line, "concatenation limit exceeded"))?;
                }
                binary(line, *operator, &left, &right, self.exact).map_err(Fault::from)
            }
        }
    }

    fn evaluate_member(
        &mut self,
        line: usize,
        object: &Value,
        name: &str,
        arguments: Option<&[Argument]>,
        locals: &Locals,
        nesting: usize,
    ) -> Execution<Value> {
        let values = arguments
            .map(|arguments| {
                arguments
                    .iter()
                    .map(|argument| self.argument_value(line, argument, locals, nesting))
                    .collect::<Execution<Vec<_>>>()
            })
            .transpose()?;
        match object {
            Value::Error(error) => errors::error_member(line, error, name, values.as_deref()),
            _ => self.browse_member(line, object, name, values.as_deref(), nesting),
        }
    }
}

fn binary(
    line: usize,
    operator: Binary,
    left: &Value,
    right: &Value,
    exact: bool,
) -> Result<Value, Error> {
    match (operator, left, right) {
        (
            Binary::Add,
            Value::Text(left) | Value::Memo(left),
            Value::Text(right) | Value::Memo(right),
        ) => {
            if left.len() + right.len() > MAX_TEXT_BYTES {
                return Err(Error::new(line, "character value size limit exceeded"));
            }
            let mut value = Vec::with_capacity(left.len() + right.len());
            value.extend_from_slice(left);
            value.extend_from_slice(right);
            Ok(Value::Text(Rc::from(value)))
        }
        (Binary::Equal | Binary::ExactEqual | Binary::NotEqual, Value::Nil, _)
        | (Binary::Equal | Binary::ExactEqual | Binary::NotEqual, _, Value::Nil) => {
            Ok(Value::Logical(
                matches!((left, right), (Value::Nil, Value::Nil))
                    != matches!(operator, Binary::NotEqual),
            ))
        }
        (operator, Value::Text(a) | Value::Memo(a), Value::Text(b) | Value::Memo(b)) => {
            let ordering = if matches!(operator, Binary::ExactEqual) {
                a.cmp(b)
            } else {
                compare_text(a, b, exact)
            };
            compare(line, operator, ordering)
        }
        (
            Binary::Equal | Binary::ExactEqual | Binary::NotEqual,
            Value::Logical(a),
            Value::Logical(b),
        ) => compare(line, operator, a.cmp(b)),
        (Binary::Subtract, Value::Date(a), Value::Date(b)) => Ok(Value::Integer(a.difference(*b))),
        (operator, Value::Date(a), Value::Date(b)) => compare(line, operator, a.cmp(b)),
        (Binary::Add | Binary::Subtract, Value::Date(date), days)
        | (Binary::Add, days, Value::Date(date)) => date
            .offset(number(line, days)?, matches!(operator, Binary::Subtract))
            .map(Value::Date)
            .ok_or_else(|| Error::new(line, "date is outside the supported range")),
        _ => numeric_binary(line, operator, left, right),
    }
}

fn compare_text(left: &[u8], right: &[u8], exact: bool) -> std::cmp::Ordering {
    let shared = left.len().min(right.len());
    if exact {
        let without_padding = |bytes: &[u8]| {
            bytes[shared..]
                .iter()
                .rposition(|&byte| byte != b' ')
                .map_or(shared, |index| shared + index + 1)
        };
        left[..without_padding(left)].cmp(&right[..without_padding(right)])
    } else {
        left[..shared].cmp(right)
    }
}

fn numeric_binary(
    line: usize,
    operator: Binary,
    left: &Value,
    right: &Value,
) -> Result<Value, Error> {
    if let (Value::Integer(a), Value::Integer(b)) = (left, right) {
        return match operator {
            Binary::Add => integer(line, a.checked_add(*b)),
            Binary::Subtract => integer(line, a.checked_sub(*b)),
            Binary::Multiply => integer(line, a.checked_mul(*b)),
            _ => compare(line, operator, a.cmp(b)),
        };
    }
    let (Some(a), Some(b)) = (left.numeric(), right.numeric()) else {
        return Err(Error::new(line, "unsupported operand types"));
    };
    match operator {
        Binary::Add => decimal(line, a.add(b, false)),
        Binary::Subtract => decimal(line, a.add(b, true)),
        Binary::Multiply => decimal(line, a.multiply(b)),
        _ => compare(line, operator, a.cmp(&b)),
    }
}

fn compare(line: usize, operator: Binary, ordering: std::cmp::Ordering) -> Result<Value, Error> {
    Ok(Value::Logical(match operator {
        Binary::Equal | Binary::ExactEqual => ordering.is_eq(),
        Binary::NotEqual => ordering.is_ne(),
        Binary::Less => ordering.is_lt(),
        Binary::LessEqual => ordering.is_le(),
        Binary::Greater => ordering.is_gt(),
        Binary::GreaterEqual => ordering.is_ge(),
        _ => return Err(Error::new(line, "unsupported operand types")),
    }))
}

fn integer(line: usize, result: Option<i64>) -> Result<Value, Error> {
    result
        .map(Value::Integer)
        .ok_or_else(|| Error::new(line, "integer overflow"))
}

fn decimal(line: usize, result: Option<Decimal>) -> Result<Value, Error> {
    result
        .map(Value::Decimal)
        .ok_or_else(|| Error::new(line, "decimal overflow"))
}

fn numeric(line: usize, value: &Value) -> Result<Decimal, Error> {
    value
        .numeric()
        .ok_or_else(|| Error::new(line, "expected a numeric value"))
}

fn step(line: usize, remaining: &mut usize) -> Result<(), Error> {
    *remaining = remaining
        .checked_sub(1)
        .ok_or_else(|| Error::new(line, "execution step limit exceeded"))?;
    Ok(())
}

fn display(value: &Value, dates: DateSettings) -> Cow<'_, [u8]> {
    match value {
        Value::Text(value) | Value::Memo(value) => Cow::Borrowed(value),
        Value::Integer(value) => Cow::Owned(value.to_string().into_bytes()),
        Value::Logical(true) => Cow::Borrowed(b".T."),
        Value::Logical(false) => Cow::Borrowed(b".F."),
        Value::Nil => Cow::Borrowed(b"NIL"),
        Value::Decimal(value) => Cow::Owned(value.to_string().into_bytes()),
        Value::Date(value) => Cow::Owned(dates.format(*value)),
        Value::Array(_) => Cow::Borrowed(b"{...}"),
        Value::Block(_) => Cow::Borrowed(b"{|| ...}"),
        Value::Browse(_) => Cow::Borrowed(b"TBrowse"),
        Value::Column(_) => Cow::Borrowed(b"TBColumn"),
        Value::Error(_) => Cow::Borrowed(b"Error"),
    }
}

fn text(line: usize, value: &Value) -> Result<&[u8], Error> {
    match value {
        Value::Text(text) | Value::Memo(text) => Ok(text),
        _ => Err(Error::new(line, "expected a character value")),
    }
}

fn logical(line: usize, value: &Value) -> Result<bool, Error> {
    match value {
        Value::Logical(value) => Ok(*value),
        _ => Err(Error::new(line, "expected a logical value")),
    }
}

fn number(line: usize, value: &Value) -> Result<i64, Error> {
    match value {
        Value::Integer(number) => Ok(*number),
        Value::Decimal(value) => value
            .integer()
            .ok_or_else(|| Error::new(line, "expected an integer value")),
        _ => Err(Error::new(line, "expected an integer value")),
    }
}
