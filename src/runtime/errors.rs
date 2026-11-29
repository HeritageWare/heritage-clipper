use std::rc::Rc;

use super::language::{arity, block_id};
use super::{Runtime, Value};
use crate::Error;

pub(super) const DEFAULT_ERROR_HANDLER: usize = 0;

pub(super) type Execution<T> = Result<T, Fault>;

// Keep evaluator results small even when a diagnostic or break carries a payload.
pub(super) enum Fault {
    Runtime(Rc<Error>),
    Reported(Rc<Error>),
    Break { line: usize, value: Box<Value> },
}

impl From<Error> for Fault {
    fn from(error: Error) -> Self {
        Self::Runtime(Rc::new(error))
    }
}

impl Fault {
    pub(super) fn break_with(line: usize, value: Value) -> Self {
        Self::Break {
            line,
            value: Box::new(value),
        }
    }

    pub(super) fn diagnostic(self) -> Error {
        match self {
            Self::Runtime(error) | Self::Reported(error) => Rc::try_unwrap(error)
                .unwrap_or_else(|error| Error::new(error.line, error.message.clone())),
            Self::Break { line, .. } => Error::new(line, "BREAK requires an active BEGIN SEQUENCE"),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ErrorObject(Rc<Error>);

impl PartialEq for ErrorObject {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for ErrorObject {}

impl Runtime<'_, '_, '_> {
    pub(super) fn error_block(&mut self, line: usize, args: &[Value]) -> Result<Value, Error> {
        arity(line, args, 0, 1)?;
        let previous = self.error_handler;
        if let Some(handler) = args.first().filter(|value| !matches!(value, Value::Nil)) {
            self.error_handler = block_id(line, handler)?;
        }
        Ok(Value::Block(previous))
    }

    pub(super) fn handle_fault(&mut self, fault: Fault, nesting: usize) -> Fault {
        let Fault::Runtime(error) = fault else {
            return fault;
        };
        if self.handling_error || self.error_handler == DEFAULT_ERROR_HANDLER {
            return Fault::Runtime(error);
        }
        let line = error.line;
        let argument = Value::Error(ErrorObject(Rc::clone(&error)));
        self.handling_error = true;
        let result = self.evaluate_block(
            line,
            self.error_handler,
            std::slice::from_ref(&argument),
            nesting,
        );
        self.handling_error = false;
        match result {
            Ok(_) => Fault::Reported(error),
            Err(Fault::Runtime(error)) => Fault::Reported(error),
            Err(fault) => fault,
        }
    }
}

pub(super) fn default_error(line: usize, args: &[Value]) -> Fault {
    match args.first() {
        Some(Value::Error(error)) => Fault::Reported(Rc::clone(&error.0)),
        _ => Error::new(line, "expected an error object").into(),
    }
}

pub(super) fn error_member(
    line: usize,
    error: &ErrorObject,
    name: &str,
    arguments: Option<&[Value]>,
) -> Execution<Value> {
    if arguments.is_some_and(|arguments| !arguments.is_empty()) {
        return Err(Error::new(line, "error properties take no arguments").into());
    }
    match name {
        "DESCRIPTION" => Ok(Value::Text(Rc::from(error.0.message.as_bytes()))),
        "CANDEFAULT" | "CANRETRY" | "CANSUBSTITUTE" => Ok(Value::Logical(false)),
        _ => Err(Error::new(line, format!("unknown error property {name}")).into()),
    }
}
