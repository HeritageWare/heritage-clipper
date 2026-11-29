use std::rc::Rc;

use super::super::language::{arity, block_id};
use super::super::{
    Decimal, Locals, Runtime, Value, decimal, display, logical, number, numeric, text,
};
use super::{Condition, DatabaseCommand, Expression};
use crate::Error;
use crate::dialect::{RecordScope, ScopeRange, TransferFormat};

mod transfer;

#[derive(Clone)]
pub(super) struct Selection {
    condition: Option<Test>,
    stop: Option<Test>,
    range: Range,
}

#[derive(Clone)]
enum Test {
    Expression(Condition),
    Block(usize),
}

#[derive(Clone, Copy)]
enum Range {
    All,
    Rest,
    Next(usize),
    Record(i64),
}

impl Runtime<'_, '_, '_> {
    pub(super) fn filtered_seek(
        &mut self,
        line: usize,
        key: &Value,
        nesting: usize,
    ) -> Result<(), Error> {
        let hide_deleted = self.areas.hide_deleted;
        let soft = self.areas.soft_seek;
        let area = self.areas.active_mut(line)?;
        let Some(filter) = area.filter.clone() else {
            return area.seek(line, key, hide_deleted, soft);
        };
        let candidates: Vec<_> = area.seek_candidates(line, key, soft)?.collect();
        let bof = area.visible(hide_deleted).next().is_none();
        for (record, matched) in candidates {
            if self.record_passes(line, record, &filter, nesting)? {
                return self.scanned_position(line, Some(record), false, matched);
            }
        }
        self.scanned_position(line, None, bof, false)
    }

    pub(super) fn filtered_edge(
        &mut self,
        line: usize,
        bottom: bool,
        nesting: usize,
    ) -> Result<(), Error> {
        let area = self.areas.active(line)?;
        let Some(filter) = area.filter.clone() else {
            return self.areas.top(line, bottom);
        };
        let count = area.table.records.len();
        for offset in 0..count {
            let ordinal = if bottom { count - 1 - offset } else { offset };
            let record = self.areas.active(line)?.ordered_record(ordinal);
            if self.record_passes(line, record, &filter, nesting)? {
                return Ok(());
            }
        }
        self.scanned_position(line, None, true, false)
    }

    pub(super) fn filtered_skip(
        &mut self,
        line: usize,
        delta: i64,
        nesting: usize,
    ) -> Result<(), Error> {
        let area = self.areas.active(line)?;
        let Some(filter) = area.filter.clone().filter(|_| delta != 0) else {
            return self.areas.skip(line, delta);
        };
        let count = area.table.records.len();
        let current = area.record;
        let position = area.ordinal().unwrap_or(count);
        let mut distance = delta.unsigned_abs();
        let candidates = if delta > 0 {
            count.saturating_sub(position + 1)
        } else {
            position
        };
        for offset in 0..candidates {
            let ordinal = if delta > 0 {
                position + 1 + offset
            } else {
                position - 1 - offset
            };
            let record = self.areas.active(line)?.ordered_record(ordinal);
            if self.record_passes(line, record, &filter, nesting)? {
                distance -= 1;
                if distance == 0 {
                    return Ok(());
                }
            }
        }
        if delta < 0 {
            self.filtered_edge(line, false, nesting)?;
            self.areas.active_mut(line)?.bof = true;
            return Ok(());
        }
        let bof = current.is_none() && self.areas.active(line)?.bof;
        self.scanned_position(line, None, bof, false)
    }

    fn record_passes(
        &mut self,
        line: usize,
        record: usize,
        condition: &Condition,
        nesting: usize,
    ) -> Result<bool, Error> {
        if self.areas.hide_deleted && self.areas.active(line)?.deleted(record) {
            return Ok(false);
        }
        self.scanned_position(line, Some(record), false, false)?;
        self.sync_relations(line, nesting)?;
        self.test_record(line, &Test::Expression(condition.clone()), nesting)
    }

    fn test_record(&mut self, line: usize, test: &Test, nesting: usize) -> Result<bool, Error> {
        let result = self.in_record_scope(|runtime| match test {
            Test::Expression(condition) => {
                runtime.evaluate(line, &condition.expression, &condition.locals, nesting)
            }
            Test::Block(block) => runtime.evaluate_block(line, *block, &[], nesting),
        })?;
        logical(line, &result)
    }

    fn in_record_scope<T>(
        &mut self,
        evaluate: impl FnOnce(&mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let previous = self.areas.evaluating_scope;
        self.areas.evaluating_scope = true;
        let result = evaluate(self);
        self.areas.evaluating_scope = previous;
        result
    }

    fn scanned_position(
        &mut self,
        line: usize,
        record: Option<usize>,
        bof: bool,
        found: bool,
    ) -> Result<(), Error> {
        let area = self.areas.active_mut(line)?;
        area.record = record;
        area.bof = bof;
        area.found = found;
        Ok(())
    }

    fn selection(
        &mut self,
        line: usize,
        scope: &RecordScope,
        locals: &Locals,
        nesting: usize,
    ) -> Result<Selection, Error> {
        let mut value = |expression| {
            self.evaluate(line, expression, locals, nesting)
                .and_then(|value| number(line, &value))
        };
        let range = match &scope.range {
            ScopeRange::Default if scope.stop.is_some() => Range::Rest,
            ScopeRange::All | ScopeRange::Default => Range::All,
            ScopeRange::Rest => Range::Rest,
            ScopeRange::Next(expression) => Range::Next(value(expression)?.max(0) as usize),
            ScopeRange::Record(expression) => Range::Record(value(expression)?),
        };
        let condition = |expression| Test::Expression(Condition::capture(expression, locals));
        Ok(Selection {
            condition: scope.condition.as_ref().map(condition),
            stop: scope.stop.as_ref().map(condition),
            range,
        })
    }

    fn scan(
        &mut self,
        line: usize,
        selection: &mut Selection,
        resume: bool,
        nesting: usize,
        mut visit: impl FnMut(&mut Self, usize) -> Result<bool, Error>,
    ) -> Result<bool, Error> {
        let area = self.areas.active(line)?;
        let filter = area.filter.clone().map(Test::Expression);
        let record_count = area.table.records.len();
        let original_bof = area.bof;
        let records: Vec<_> = match selection.range {
            Range::Record(record) => usize::try_from(record)
                .ok()
                .and_then(|record| record.checked_sub(1))
                .filter(|&record| record < record_count && !resume)
                .into_iter()
                .collect(),
            Range::All if !resume => area.order().collect(),
            _ => area.record.map_or_else(Vec::new, |current| {
                area.order()
                    .skip_while(|&record| record != current)
                    .skip(usize::from(resume))
                    .collect()
            }),
        };
        let mut visible = false;
        for record in records {
            if matches!(selection.range, Range::Next(0)) {
                return Ok(false);
            }
            if self.areas.hide_deleted && self.areas.active(line)?.deleted(record) {
                continue;
            }
            self.scanned_position(line, Some(record), false, false)?;
            self.sync_relations(line, nesting)?;
            if let Some(filter) = &filter
                && !self.test_record(line, filter, nesting)?
            {
                continue;
            }
            visible = true;
            if let Some(stop) = &selection.stop
                && !self.test_record(line, stop, nesting)?
            {
                return Ok(false);
            }
            if let Range::Next(remaining) = &mut selection.range {
                *remaining -= 1;
            }
            if let Some(condition) = &selection.condition
                && !self.test_record(line, condition, nesting)?
            {
                continue;
            }
            if visit(self, record)? {
                return Ok(true);
            }
        }
        if !matches!(selection.range, Range::Record(_) | Range::Next(0)) {
            let bof =
                !visible && (original_bof || !resume && matches!(selection.range, Range::All));
            self.scanned_position(line, None, bof, false)?;
            self.sync_relations(line, nesting)?;
        }
        Ok(false)
    }

    fn locate(
        &mut self,
        line: usize,
        scope: Option<&RecordScope>,
        locals: &Locals,
        nesting: usize,
    ) -> Result<(), Error> {
        let mut selection = if let Some(scope) = scope {
            self.selection(line, scope, locals, nesting)?
        } else if let Some(selection) = self.areas.active(line)?.locate.clone() {
            selection
        } else {
            return Ok(());
        };
        let resume = scope.is_none();
        let found = self.scan(line, &mut selection, resume, nesting, |_, _| Ok(true))?;
        let area = self.areas.active_mut(line)?;
        area.found = found;
        area.locate = found.then_some(selection);
        Ok(())
    }

    pub(in crate::runtime) fn dbeval(
        &mut self,
        line: usize,
        args: &[Value],
        nesting: usize,
    ) -> Result<Value, Error> {
        arity(line, args, 1, 6)?;
        self.areas.check_mutation(line)?;
        if self.areas.evaluating_dbeval || self.areas.preview.is_some() {
            return Err(Error::new(
                line,
                "DBEVAL cannot enter an active record scope",
            ));
        }
        let action = block_id(line, &args[0])?;
        let optional = |at| args.get(at).filter(|value| !matches!(value, Value::Nil));
        let test = |at| {
            optional(at)
                .map(|value| block_id(line, value).map(Test::Block))
                .transpose()
        };
        let condition = test(1)?;
        let stop = test(2)?;
        let rest = optional(5)
            .map(|value| logical(line, value))
            .transpose()?
            .unwrap_or(false);
        let range = if let Some(record) = optional(4) {
            Range::Record(number(line, record)?)
        } else if let Some(count) = optional(3) {
            Range::Next(number(line, count)?.max(0) as usize)
        } else if stop.is_some() || rest {
            Range::Rest
        } else {
            Range::All
        };
        let mut selection = Selection {
            condition,
            stop,
            range,
        };
        self.scan(line, &mut selection, false, nesting, |runtime, _| {
            runtime.areas.evaluating_dbeval = true;
            let result = runtime.evaluate_block(line, action, &[], nesting);
            runtime.areas.evaluating_dbeval = false;
            result.map(|_| false)
        })?;
        Ok(Value::Nil)
    }

    pub(super) fn bulk_command(
        &mut self,
        line: usize,
        command: &DatabaseCommand,
        locals: &mut Locals,
        nesting: usize,
    ) -> Result<(), Error> {
        match command {
            DatabaseCommand::Locate(scope) => self.locate(line, scope.as_ref(), locals, nesting),
            DatabaseCommand::Count { target, scope } => {
                let mut selection = self.selection(line, scope, locals, nesting)?;
                let mut count = 0;
                self.scan(line, &mut selection, false, nesting, |_, _| {
                    count += 1;
                    Ok(false)
                })?;
                store_result(locals, target, Value::Integer(count));
                Ok(())
            }
            DatabaseCommand::List {
                values,
                number,
                scope,
            } => {
                let mut selection = self.selection(line, scope, locals, nesting)?;
                self.scan(line, &mut selection, false, nesting, |runtime, record| {
                    let values = if values.is_empty() {
                        let area = runtime.areas.active(line)?;
                        area.table
                            .browse_columns()
                            .iter()
                            .map(|(name, _)| runtime.areas.browse_field(line, record, name))
                            .collect::<Result<Vec<_>, _>>()?
                    } else {
                        values
                            .iter()
                            .map(|value| runtime.record_value(line, value, locals, nesting))
                            .collect::<Result<Vec<_>, _>>()?
                    };
                    runtime.write(line, b"\r\n")?;
                    if *number {
                        let area = runtime.areas.active(line)?;
                        let marker = if area.deleted(record) { '*' } else { ' ' };
                        runtime.write(line, format!("{:>7}{marker}", record + 1).as_bytes())?;
                    }
                    for (index, value) in values.iter().enumerate() {
                        if index != 0 || *number {
                            runtime.write(line, b" ")?;
                        }
                        runtime.write(line, &display(value, runtime.dates))?;
                    }
                    Ok(false)
                })?;
                Ok(())
            }
            DatabaseCommand::Aggregate {
                values,
                targets,
                average,
                scope,
            } => {
                let mut selection = self.selection(line, scope, locals, nesting)?;
                let mut totals = vec![Decimal::from(0); values.len()];
                let mut count = 0;
                self.scan(line, &mut selection, false, nesting, |runtime, _| {
                    for (total, value) in totals.iter_mut().zip(values) {
                        let value =
                            numeric(line, &runtime.record_value(line, value, locals, nesting)?)?;
                        *total = total
                            .add(value, false)
                            .ok_or_else(|| Error::new(line, "decimal overflow"))?;
                    }
                    count += 1;
                    Ok(false)
                })?;
                for (total, target) in totals.into_iter().zip(targets) {
                    let value = if *average && count > 0 {
                        decimal(line, total.average(count))?
                    } else {
                        Value::Decimal(total)
                    };
                    store_result(locals, target, value);
                }
                Ok(())
            }
            DatabaseCommand::Compact { zap } => {
                let area = self.areas.active_mut(line)?;
                let mut updated = area.table.clone();
                if *zap {
                    updated.zap();
                } else {
                    updated.records.retain(|record| record[0] != b'*');
                }
                area.save(line, updated)?;
                area.locate = None;
                self.filtered_edge(line, false, nesting)?;
                self.sync_relations(line, nesting)
            }
            DatabaseCommand::Transfer {
                append,
                path,
                format,
                condition,
            } => {
                let path = self.evaluate(line, path, locals, nesting)?;
                let filename = self.areas.path(
                    line,
                    text(line, &path)?,
                    if matches!(format, TransferFormat::Dbf) {
                        "dbf"
                    } else {
                        "txt"
                    },
                )?;
                let condition = condition
                    .as_ref()
                    .map(|expr| Test::Expression(Condition::capture(expr, locals)));
                if *append {
                    self.append_from(line, &filename, format, condition, nesting)
                } else {
                    self.copy_to(line, &filename, format, condition, nesting)
                }
            }
            _ => unreachable!(),
        }
    }

    fn record_value(
        &mut self,
        line: usize,
        value: &Expression,
        locals: &Locals,
        nesting: usize,
    ) -> Result<Value, Error> {
        self.in_record_scope(|runtime| runtime.evaluate(line, value, locals, nesting))
    }
}

fn store_result(locals: &mut Locals, name: &str, value: Value) {
    if let Some(slot) = locals.get(name) {
        *slot.borrow_mut() = value;
    } else {
        locals.insert(name.to_owned(), Rc::new(std::cell::RefCell::new(value)));
    }
}
