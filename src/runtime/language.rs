use std::cell::RefCell;
use std::rc::Rc;

use super::value::date;
use super::{Locals, Runtime, Value, number, text};
use crate::Error;
use crate::dialect::Expression;

const MAX_ARRAY_ITEMS: usize = 65_536;
const MAX_ARRAY_SLOTS: usize = 262_144;
const MAX_CAPTURED_SLOTS: usize = 262_144;

#[derive(Clone)]
pub(super) struct Codeblock {
    pub parameters: Vec<String>,
    pub expression: Rc<Expression>,
    pub locals: Locals,
}

pub(super) fn extension(name: &str) -> bool {
    matches!(
        name,
        "ARRAY"
            | "AADD"
            | "ALEN"
            | "ADEL"
            | "ASIZE"
            | "EVAL"
            | "ACHOICE"
            | "TBROWSEDB"
            | "TBCOLUMNNE"
            | "RECNO"
            | "RECCOUNT"
            | "EOF"
            | "BOF"
            | "DELETED"
            | "ALIAS"
            | "FOUND"
            | "STOD"
            | "DTOS"
            | "CTOD"
    )
}

pub(super) fn arity(
    line: usize,
    args: &[Value],
    minimum: usize,
    maximum: usize,
) -> Result<(), Error> {
    if !(minimum..=maximum).contains(&args.len()) {
        return Err(Error::new(line, "incorrect number of function arguments"));
    }
    Ok(())
}

impl Runtime<'_, '_, '_> {
    pub(super) fn extension(
        &mut self,
        line: usize,
        name: &str,
        args: &[Value],
        nesting: usize,
    ) -> Result<Value, Error> {
        match name {
            "ARRAY" => {
                arity(line, args, 1, 1)?;
                self.new_array(line, vec![Value::Nil; array_size(line, &args[0])?])
            }
            "AADD" | "ALEN" | "ADEL" | "ASIZE" => self.array_function(line, name, args),
            "EVAL" => {
                arity(line, args, 1, 64)?;
                let id = block_id(line, &args[0])?;
                self.evaluate_block(line, id, &args[1..], nesting)
            }
            "ACHOICE" => self.achoice(line, args, nesting),
            "TBROWSEDB" | "TBCOLUMNNE" => self.new_control(line, name, args),
            "STOD" | "DTOS" | "CTOD" => date_function(line, name, args),
            _ => self.areas.function(line, name, args),
        }
    }

    pub(super) fn new_codeblock(
        &mut self,
        line: usize,
        parameters: &[String],
        expression: &Rc<Expression>,
        locals: &Locals,
    ) -> Result<Value, Error> {
        if self.captured_slots + locals.len() > MAX_CAPTURED_SLOTS {
            return Err(Error::new(line, "codeblock capture limit exceeded"));
        }
        self.captured_slots += locals.len();
        let id = self.codeblocks.len();
        self.codeblocks.push(Codeblock {
            parameters: parameters.to_vec(),
            expression: Rc::clone(expression),
            locals: locals.clone(),
        });
        Ok(Value::Block(id))
    }

    pub(super) fn evaluate_block(
        &mut self,
        line: usize,
        id: usize,
        args: &[Value],
        nesting: usize,
    ) -> Result<Value, Error> {
        let Codeblock {
            parameters,
            expression,
            mut locals,
        } = self.codeblocks[id].clone();
        for (index, parameter) in parameters.into_iter().enumerate() {
            let value = args.get(index).cloned().unwrap_or(Value::Nil);
            locals.insert(parameter, Rc::new(RefCell::new(value)));
        }
        self.evaluate(line, &expression, &locals, nesting + 1)
    }

    pub(super) fn new_array(&mut self, line: usize, elements: Vec<Value>) -> Result<Value, Error> {
        self.resize_array_budget(line, 0, elements.len())?;
        let id = self.arrays.len();
        self.arrays.push(elements);
        Ok(Value::Array(id))
    }

    fn resize_array_budget(
        &mut self,
        line: usize,
        previous: usize,
        length: usize,
    ) -> Result<(), Error> {
        let total = self.array_slots - previous + length;
        if length > MAX_ARRAY_ITEMS || total > MAX_ARRAY_SLOTS {
            return Err(Error::new(line, "array size limit exceeded"));
        }
        self.array_slots = total;
        Ok(())
    }

    pub(super) fn subscript(
        &self,
        line: usize,
        array: &Value,
        index: &Value,
    ) -> Result<(usize, usize), Error> {
        let id = array_id(line, array)?;
        let index = index_at(line, index, self.arrays[id].len())?;
        Ok((id, index))
    }

    fn array_function(&mut self, line: usize, name: &str, args: &[Value]) -> Result<Value, Error> {
        let count = if name == "ALEN" { 1 } else { 2 };
        arity(line, args, count, count)?;
        let id = array_id(line, &args[0])?;
        let previous = self.arrays[id].len();
        match name {
            "ALEN" => Ok(Value::Integer(previous as i64)),
            "AADD" => {
                self.resize_array_budget(line, previous, previous + 1)?;
                self.arrays[id].push(args[1].clone());
                Ok(args[1].clone())
            }
            "ADEL" => {
                let position = number(line, &args[1])?;
                if (1..=previous as i64).contains(&position) {
                    self.arrays[id].remove(position as usize - 1);
                    self.arrays[id].push(Value::Nil);
                }
                Ok(args[0].clone())
            }
            "ASIZE" => {
                let length = array_size(line, &args[1])?;
                self.resize_array_budget(line, previous, length)?;
                self.arrays[id].resize(length, Value::Nil);
                Ok(args[0].clone())
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn assign(
        &mut self,
        line: usize,
        target: &Expression,
        value: Value,
        locals: &Locals,
        nesting: usize,
    ) -> Result<(), Error> {
        match target {
            Expression::Variable(name) => {
                if let Some(slot) = locals.get(name) {
                    *slot.borrow_mut() = value;
                } else if self.areas.field(line, None, name)?.is_some() {
                    self.areas.replace(line, None, name, &value)?;
                } else {
                    return Err(Error::new(line, format!("undeclared local {name}")));
                }
            }
            Expression::Field(alias, name) => {
                self.areas.replace(line, Some(alias), name, &value)?
            }
            Expression::Subscript(array, index) => {
                let array = self.evaluate(line, array, locals, nesting)?;
                let index = self.evaluate(line, index, locals, nesting)?;
                let (id, position) = self.subscript(line, &array, &index)?;
                self.arrays[id][position] = value;
            }
            _ => unreachable!("parser checks assignment targets"),
        }
        Ok(())
    }
}

pub(super) fn array_id(line: usize, value: &Value) -> Result<usize, Error> {
    match value {
        Value::Array(id) => Ok(*id),
        _ => Err(Error::new(line, "expected an array")),
    }
}

pub(super) fn block_id(line: usize, value: &Value) -> Result<usize, Error> {
    match value {
        Value::Block(id) => Ok(*id),
        _ => Err(Error::new(line, "expected a codeblock")),
    }
}

fn array_size(line: usize, value: &Value) -> Result<usize, Error> {
    usize::try_from(number(line, value)?)
        .ok()
        .filter(|size| *size <= MAX_ARRAY_ITEMS)
        .ok_or_else(|| Error::new(line, "array size limit exceeded"))
}

fn index_at(line: usize, value: &Value, length: usize) -> Result<usize, Error> {
    let index = number(line, value)?;
    if (1..=length as i64).contains(&index) {
        Ok(index as usize - 1)
    } else {
        Err(Error::new(line, "array subscript out of range"))
    }
}

pub(super) fn date_function(line: usize, name: &str, args: &[Value]) -> Result<Value, Error> {
    arity(line, args, 1, 1)?;
    match name {
        "DTOS" => match &args[0] {
            Value::Date(bytes) => Ok(Value::Text(Rc::from(*bytes))),
            _ => Err(Error::new(line, "expected a date")),
        },
        "CTOD" => {
            let input = text(line, &args[0])?.trim_ascii();
            let mut parts = input.split(|byte| *byte == b'/');
            let converted = match (parts.next(), parts.next(), parts.next(), parts.next()) {
                (Some(month), Some(day), Some(year), None)
                    if month.len() == 2 && day.len() == 2 =>
                {
                    let mut value = Vec::with_capacity(8);
                    if year.len() == 2 {
                        value.extend_from_slice(b"19");
                    }
                    value.extend_from_slice(year);
                    value.extend_from_slice(month);
                    value.extend_from_slice(day);
                    date(&value)
                }
                _ => None,
            };
            Ok(Value::Date(converted.unwrap_or(*b"        ")))
        }
        _ => Ok(Value::Date(
            date(text(line, &args[0])?).unwrap_or(*b"        "),
        )),
    }
}
