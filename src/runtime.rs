use std::collections::HashMap;
use std::io::Write;
use std::rc::Rc;

use crate::Error;
use crate::dialect::{Binary, Command, Entry, Expression, Program, Statement, Value};

const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_CONCAT_BYTES: usize = 8 * 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 2 * 1024 * 1024;
const MAX_EXECUTION_NESTING: usize = 64;
const MAX_EXECUTION_STEPS: usize = 100_000;

type Locals = HashMap<String, Value>;

pub(crate) fn run(program: &Program, output: &mut impl Write) -> Result<(), Error> {
    let mut runtime = Runtime {
        procedures: &program.procedures,
        output,
        remaining_output: MAX_OUTPUT_BYTES,
        remaining_concat: MAX_CONCAT_BYTES,
        remaining_steps: MAX_EXECUTION_STEPS,
    };
    let entry = match &program.entry {
        Entry::Inline(body) => body,
        Entry::Main => &program.procedures["MAIN"],
    };
    runtime.block(entry, &mut Locals::new(), 0)?;
    Ok(())
}

struct Runtime<'a, W> {
    procedures: &'a HashMap<String, Vec<Statement>>,
    output: &'a mut W,
    remaining_output: usize,
    remaining_concat: usize,
    remaining_steps: usize,
}

impl<W: Write> Runtime<'_, W> {
    /// Returns true when a RETURN stopped execution.
    fn block(
        &mut self,
        program: &[Statement],
        locals: &mut Locals,
        nesting: usize,
    ) -> Result<bool, Error> {
        for statement in program {
            let line = statement.line;
            if nesting >= MAX_EXECUTION_NESTING {
                return Err(Error::new(line, "execution nesting limit exceeded"));
            }
            self.step(line)?;
            match &statement.command {
                Command::Local(declarations) => {
                    for (name, initial) in declarations {
                        if locals.contains_key(name) {
                            return Err(Error::new(line, format!("duplicate local {name}")));
                        }
                        let value = initial
                            .as_ref()
                            .map(|expression| self.evaluate(line, expression, locals))
                            .transpose()?
                            .unwrap_or(Value::Nil);
                        locals.insert(name.clone(), value);
                    }
                }
                Command::Assign(name, expression) => {
                    let value = self.evaluate(line, expression, locals)?;
                    let local = locals
                        .get_mut(name)
                        .ok_or_else(|| Error::new(line, format!("undeclared local {name}")))?;
                    *local = value;
                }
                Command::Print(newline, values) => {
                    if *newline {
                        self.write(line, b"\r\n")?;
                    }
                    for (index, expression) in values.iter().enumerate() {
                        let value = self.evaluate(line, expression, locals)?;
                        if index > 0 {
                            self.write(line, b" ")?;
                        }
                        match value {
                            Value::Text(value) => self.write(line, value.as_bytes())?,
                            Value::Integer(value) => {
                                self.write(line, value.to_string().as_bytes())?
                            }
                            Value::Logical(true) => self.write(line, b".T.")?,
                            Value::Logical(false) => self.write(line, b".F.")?,
                            Value::Nil => self.write(line, b"NIL")?,
                        }
                    }
                }
                Command::If(condition, yes, no) => {
                    let branch = match self.evaluate(line, condition, locals)? {
                        Value::Logical(true) => yes,
                        Value::Logical(false) => no,
                        _ => return Err(Error::new(line, "IF requires a logical condition")),
                    };
                    if self.block(branch, locals, nesting + 1)? {
                        return Ok(true);
                    }
                }
                Command::Call(name) => {
                    let body = self
                        .procedures
                        .get(name)
                        .ok_or_else(|| Error::new(line, format!("unknown procedure {name}")))?;
                    self.block(body, &mut Locals::new(), nesting + 1)?;
                }
                Command::Return => return Ok(true),
            }
        }
        Ok(false)
    }

    fn step(&mut self, line: usize) -> Result<(), Error> {
        self.remaining_steps = self
            .remaining_steps
            .checked_sub(1)
            .ok_or_else(|| Error::new(line, "execution step limit exceeded"))?;
        Ok(())
    }

    fn write(&mut self, line: usize, bytes: &[u8]) -> Result<(), Error> {
        self.remaining_output = self
            .remaining_output
            .checked_sub(bytes.len())
            .ok_or_else(|| Error::new(line, "output limit exceeded"))?;
        self.output
            .write_all(bytes)
            .map_err(|error| Error::new(line, format!("could not write output: {error}")))
    }

    fn evaluate(
        &mut self,
        line: usize,
        expression: &Expression,
        locals: &Locals,
    ) -> Result<Value, Error> {
        self.step(line)?;
        match expression {
            Expression::Literal(value) => Ok(value.clone()),
            Expression::Variable(name) => locals
                .get(name)
                .cloned()
                .ok_or_else(|| Error::new(line, format!("undeclared local {name}"))),
            Expression::Negate(value) => match self.evaluate(line, value, locals)? {
                Value::Integer(value) => self.integer(line, value.checked_neg()),
                _ => Err(Error::new(line, "unary minus requires an integer")),
            },
            Expression::Binary(operator, left, right) => {
                let left = self.evaluate(line, left, locals)?;
                let right = self.evaluate(line, right, locals)?;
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
                        let mut value = String::with_capacity(size);
                        value.push_str(&left);
                        value.push_str(&right);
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
