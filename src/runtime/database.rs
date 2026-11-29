use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::Error;
use crate::dialect::{DatabaseCommand, Expression, FieldTarget, Navigation};

use super::language::arity;
use super::{Locals, Runtime, Value, number};

mod index;
mod storage;

use index::Index;
use storage::{Table, with_extension};

const MAX_AREAS: usize = 32;

pub(super) struct WorkAreas {
    directory: PathBuf,
    areas: Vec<Option<Area>>,
    pub(super) current: usize,
    hide_deleted: bool,
    preview: Option<(usize, Table)>,
}

struct Area {
    alias: String,
    table: Table,
    record: Option<usize>,
    bof: bool,
    found: bool,
    index: Option<Index>,
}

#[derive(Clone, Copy)]
pub(super) struct Position {
    record: Option<usize>,
    bof: bool,
    found: bool,
}

impl WorkAreas {
    pub fn new(directory: &Path) -> Self {
        Self {
            directory: directory.into(),
            areas: (0..MAX_AREAS).map(|_| None).collect(),
            current: 0,
            hide_deleted: false,
            preview: None,
        }
    }

    fn open(
        &mut self,
        line: usize,
        name: &str,
        alias: Option<&str>,
        new: bool,
    ) -> Result<(), Error> {
        let area = if new {
            self.areas
                .iter()
                .position(Option::is_none)
                .ok_or_else(|| Error::new(line, "work area limit exceeded"))?
        } else {
            self.current
        };
        let path = self.path(line, name, "dbf")?;
        let path = fs::canonicalize(&path)
            .map_err(|error| Error::new(line, format!("{}: {error}", path.display())))?;
        let alias = alias.map(str::to_owned).unwrap_or_else(|| {
            path.file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_ascii_uppercase()
        });
        if alias.is_empty() || self.find_alias(&alias).is_some_and(|other| other != area) {
            return Err(Error::new(
                line,
                format!("invalid or duplicate work area alias {alias}"),
            ));
        }
        let mut opened = Area {
            alias,
            table: Table::open(line, path)?,
            record: None,
            bof: true,
            found: false,
            index: None,
        };
        opened.edge(false, self.hide_deleted);
        self.areas[area] = Some(opened);
        self.current = area;
        Ok(())
    }

    fn path(&self, line: usize, name: &str, extension: &str) -> Result<PathBuf, Error> {
        let normalized = name.replace('\\', "/");
        let path = self.directory.join(normalized);
        let path = match path.extension() {
            None => with_extension(&path, extension),
            Some(suffix) if suffix.eq_ignore_ascii_case(extension) => path,
            _ => return Err(Error::new(line, format!("expected .{extension} filename"))),
        };
        // Resolve the directory without requiring the file to exist yet.
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let parent = fs::canonicalize(parent)
            .map_err(|error| Error::new(line, format!("{}: {error}", parent.display())))?;
        Ok(parent.join(
            path.file_name()
                .ok_or_else(|| Error::new(line, "expected a data filename"))?,
        ))
    }

    fn find_alias(&self, name: &str) -> Option<usize> {
        self.areas.iter().position(|area| {
            area.as_ref()
                .is_some_and(|area| area.alias.eq_ignore_ascii_case(name))
        })
    }

    fn alias_index(&self, line: usize, alias: &str) -> Result<usize, Error> {
        self.find_alias(alias)
            .ok_or_else(|| Error::new(line, format!("unknown work area {alias}")))
    }

    fn select(&mut self, line: usize, area: &Value) -> Result<(), Error> {
        let index = match area {
            Value::Text(bytes) => self.alias_index(line, &String::from_utf8_lossy(bytes))?,
            _ => {
                let number = number(line, area)?;
                if number == 0 {
                    self.areas
                        .iter()
                        .position(Option::is_none)
                        .ok_or_else(|| Error::new(line, "work area limit exceeded"))?
                } else if (1..=MAX_AREAS as i64).contains(&number) {
                    number as usize - 1
                } else {
                    return Err(Error::new(line, "work area number out of range"));
                }
            }
        };
        self.current = index;
        Ok(())
    }

    fn active(&self, line: usize) -> Result<&Area, Error> {
        self.areas[self.current]
            .as_ref()
            .ok_or_else(|| Error::new(line, "no open table in the selected work area"))
    }

    fn active_mut(&mut self, line: usize) -> Result<&mut Area, Error> {
        self.areas[self.current]
            .as_mut()
            .ok_or_else(|| Error::new(line, "no open table in the selected work area"))
    }

    pub fn field(
        &self,
        line: usize,
        alias: Option<&str>,
        name: &str,
    ) -> Result<Option<Value>, Error> {
        let index = match alias {
            Some(alias) if alias != "FIELD" => self.alias_index(line, alias)?,
            _ => self.current,
        };
        let Some(area) = self.areas[index].as_ref() else {
            return Ok(None);
        };
        let table = self
            .preview
            .as_ref()
            .filter(|(id, _)| *id == index)
            .map_or(&area.table, |(_, table)| table);
        if let Some(record) = area.record {
            table.field(line, &table.records[record], name)
        } else {
            table.field(line, &table.blank(), name)
        }
    }

    pub fn function(&self, line: usize, name: &str, args: &[Value]) -> Result<Value, Error> {
        arity(line, args, 0, usize::from(name == "ALIAS"))?;
        let area = self.areas[self.current].as_ref();
        let value = match name {
            "ALIAS" => {
                let area = if let Some(arg) = args.first().filter(|arg| !matches!(arg, Value::Nil))
                {
                    let index = number(line, arg)?;
                    if index == 0 {
                        area
                    } else if (1..=MAX_AREAS as i64).contains(&index) {
                        self.areas[index as usize - 1].as_ref()
                    } else {
                        None
                    }
                } else {
                    area
                };
                Value::Text(Rc::from(
                    area.map_or(b"".as_slice(), |area| area.alias.as_bytes()),
                ))
            }
            "RECNO" => Value::Integer(area.map_or(1, |area| {
                area.record.unwrap_or(area.table.records.len()) as i64 + 1
            })),
            "RECCOUNT" => Value::Integer(area.map_or(0, |area| area.table.records.len() as i64)),
            "BOF" => Value::Logical(area.is_none_or(|area| area.bof)),
            "EOF" => Value::Logical(area.is_none_or(|area| area.record.is_none())),
            "DELETED" => Value::Logical(
                area.is_some_and(|area| area.record.is_some_and(|record| area.deleted(record))),
            ),
            "FOUND" => Value::Logical(area.is_some_and(|area| area.found)),
            _ => unreachable!(),
        };
        Ok(value)
    }

    fn target(&self, line: usize, alias: Option<&str>) -> Result<usize, Error> {
        match alias {
            Some(alias) if alias != "FIELD" => self.alias_index(line, alias),
            _ => Ok(self.current),
        }
    }

    pub fn replace(
        &mut self,
        line: usize,
        alias: Option<&str>,
        name: &str,
        value: &Value,
    ) -> Result<(), Error> {
        if self.preview.is_some() {
            return Err(Error::new(
                line,
                "field assignment inside a REPLACE expression",
            ));
        }
        let index = self.target(line, alias)?;
        let area = self.areas[index]
            .as_mut()
            .ok_or_else(|| Error::new(line, "no open table in the selected work area"))?;
        if let Some(record) = area.record {
            let mut updated = area.table.clone();
            updated.replace(line, record, name, value)?;
            area.save(line, updated)?;
        }
        Ok(())
    }

    pub fn top(&mut self, line: usize, bottom: bool) -> Result<(), Error> {
        let hide_deleted = self.hide_deleted;
        self.active_mut(line)?.edge(bottom, hide_deleted);
        Ok(())
    }

    fn go(&mut self, line: usize, record: i64) -> Result<(), Error> {
        let area = self.active_mut(line)?;
        area.record = usize::try_from(record)
            .ok()
            .and_then(|record| record.checked_sub(1))
            .filter(|index| *index < area.table.records.len());
        area.bof = area.table.records.is_empty();
        area.found = false;
        Ok(())
    }

    fn skip(&mut self, line: usize, delta: i64) -> Result<(), Error> {
        let hide_deleted = self.hide_deleted;
        let area = self.active_mut(line)?;
        if delta == 0 {
            area.found = false;
            return Ok(());
        }
        let len = area.table.records.len();
        let position = area
            .record
            .and_then(|record| {
                if area.index.is_some() {
                    area.order().position(|row| row == record)
                } else {
                    Some(record)
                }
            })
            .unwrap_or(len);
        let visible = |record| !hide_deleted || !area.deleted(record);
        let distance = delta.unsigned_abs().saturating_sub(1).min(len as u64) as usize;
        let next = if delta > 0 {
            area.order()
                .skip(position.saturating_add(1))
                .filter(|record| visible(*record))
                .nth(distance)
        } else {
            area.order()
                .take(position)
                .rev()
                .filter(|record| visible(*record))
                .nth(distance)
        };
        let first = area.visible(hide_deleted).next();
        let bof = (delta < 0 && next.is_none()) || first.is_none();
        area.record = if bof { first } else { next };
        area.found = false;
        area.bof = bof;
        Ok(())
    }

    fn attach(
        &mut self,
        line: usize,
        name: Option<&str>,
        expression: Option<&str>,
    ) -> Result<(), Error> {
        let Some(name) = name else {
            self.active_mut(line)?.index = None;
            return Ok(());
        };
        let path = self.path(line, name, "ntx")?;
        let area = self.active_mut(line)?;
        let (index, write) = if let Some(expression) = expression {
            (
                Index::build(line, &area.table, &area.alias, expression, path)?,
                true,
            )
        } else {
            Index::open(line, &area.table, &area.alias, path)?
        };
        if write {
            let _lock = area.table.lock_unchanged(line)?;
            index.stage(line)?.commit(line)?;
        }
        area.index = Some(index);
        area.found = false;
        let hide_deleted = self.hide_deleted;
        self.active_mut(line)?.edge(false, hide_deleted);
        Ok(())
    }

    fn seek(&mut self, line: usize, key: &Value) -> Result<(), Error> {
        let hide_deleted = self.hide_deleted;
        let area = self.active_mut(line)?;
        let index = area
            .index
            .as_ref()
            .ok_or_else(|| Error::new(line, "SEEK requires an active NTX index"))?;
        area.record = index
            .seek(line, key)?
            .find(|record| !hide_deleted || !area.deleted(*record));
        let empty = area.visible(hide_deleted).next().is_none();
        area.bof = empty;
        area.found = area.record.is_some();
        Ok(())
    }

    pub fn position(&self, line: usize) -> Result<Position, Error> {
        let area = self.active(line)?;
        Ok(Position {
            record: area.record,
            bof: area.bof,
            found: area.found,
        })
    }

    pub fn restore_position(&mut self, line: usize, position: Position) -> Result<(), Error> {
        let area = self.active_mut(line)?;
        area.record = position
            .record
            .filter(|record| *record < area.table.records.len());
        area.bof = position.bof;
        area.found = position.found;
        Ok(())
    }

    pub fn visible(&self, line: usize) -> Result<Vec<usize>, Error> {
        Ok(self.active(line)?.visible(self.hide_deleted).collect())
    }

    pub fn current_record(&self, line: usize) -> Result<Option<usize>, Error> {
        Ok(self.active(line)?.record)
    }

    pub fn browse_record(&mut self, line: usize, record: usize) -> Result<(), Error> {
        self.go(line, record as i64 + 1)
    }
}

impl Area {
    fn deleted(&self, record: usize) -> bool {
        self.table.records[record][0] == b'*'
    }

    fn order(&self) -> impl DoubleEndedIterator<Item = usize> + ExactSizeIterator + '_ {
        (0..self.table.records.len()).map(|record| {
            self.index
                .as_ref()
                .map_or(record, |index| index.entries[record].record)
        })
    }

    fn visible(&self, hide_deleted: bool) -> impl DoubleEndedIterator<Item = usize> + '_ {
        self.order()
            .filter(move |record| !hide_deleted || !self.deleted(*record))
    }

    fn edge(&mut self, bottom: bool, hide_deleted: bool) {
        self.record = if bottom {
            self.visible(hide_deleted).next_back()
        } else {
            self.visible(hide_deleted).next()
        };
        self.bof = self.record.is_none();
        self.found = false;
    }

    fn save(&mut self, line: usize, updated: Table) -> Result<(), Error> {
        let _lock = self.table.lock_unchanged(line)?;
        let index = self
            .index
            .as_ref()
            .map(|index| index.refresh(line, &updated, &self.alias))
            .transpose()?;
        let staged_index = index.as_ref().map(|index| index.stage(line)).transpose()?;
        let (dbf, memo) = updated.stage(line, &self.table)?;
        // Older DBF images still reference valid memo blocks. A stale index is
        // detectable and rebuilt against the committed table when attached.
        if let Some(memo) = memo {
            memo.commit(line)?;
        }
        if let Some(index) = staged_index {
            index.commit(line)?;
        }
        dbf.commit(line)?;
        self.table = updated;
        self.index = index;
        Ok(())
    }
}

impl Runtime<'_, '_, '_> {
    pub(super) fn database(
        &mut self,
        line: usize,
        command: &DatabaseCommand,
        locals: &Locals,
        nesting: usize,
    ) -> Result<(), Error> {
        if self.areas.preview.is_some() {
            return Err(Error::new(
                line,
                "database command inside a REPLACE expression",
            ));
        }
        match command {
            DatabaseCommand::Use(None) => self.areas.areas[self.areas.current] = None,
            DatabaseCommand::Use(Some((path, alias, new))) => {
                self.areas.open(line, path, alias.as_deref(), *new)?
            }
            DatabaseCommand::Select(expr) => {
                let value = match expr {
                    Expression::Variable(alias)
                        if self.areas.find_alias(alias).is_some()
                            || !locals.contains_key(alias) =>
                    {
                        Value::Text(Rc::from(alias.as_bytes()))
                    }
                    _ => self.evaluate(line, expr, locals, nesting)?,
                };
                self.areas.select(line, &value)?;
            }
            DatabaseCommand::SetDeleted(hide) => self.areas.hide_deleted = *hide,
            DatabaseCommand::Navigate(Navigation::Top) => self.areas.top(line, false)?,
            DatabaseCommand::Navigate(Navigation::Bottom) => self.areas.top(line, true)?,
            DatabaseCommand::Navigate(Navigation::Go(record)) => {
                let record = self.evaluate(line, record, locals, nesting)?;
                self.areas.go(line, number(line, &record)?)?;
            }
            DatabaseCommand::Navigate(Navigation::Skip(delta)) => {
                let delta = delta
                    .as_ref()
                    .map(|value| {
                        self.evaluate(line, value, locals, nesting)
                            .and_then(|value| number(line, &value))
                    })
                    .transpose()?
                    .unwrap_or(1);
                self.areas.skip(line, delta)?;
            }
            DatabaseCommand::Append => {
                let area = self.areas.active_mut(line)?;
                let mut updated = area.table.clone();
                let record = updated.append(line)?;
                area.save(line, updated)?;
                area.record = Some(record);
                area.bof = false;
                area.found = false;
            }
            DatabaseCommand::Replace(fields) => {
                self.replace_fields(line, fields, locals, nesting)?
            }
            DatabaseCommand::MarkDeleted(deleted) => {
                let area = self.areas.active_mut(line)?;
                if let Some(record) = area.record
                    && area.deleted(record) != *deleted
                {
                    let mut updated = area.table.clone();
                    updated.records[record][0] = if *deleted { b'*' } else { b' ' };
                    area.save(line, updated)?;
                }
            }
            DatabaseCommand::Index(expression, path) => {
                self.areas.attach(line, Some(path), Some(expression))?
            }
            DatabaseCommand::SetIndex(path) => self.areas.attach(line, path.as_deref(), None)?,
            DatabaseCommand::Seek(expression) => {
                let key = self.evaluate(line, expression, locals, nesting)?;
                self.areas.seek(line, &key)?;
            }
        }
        Ok(())
    }
    fn replace_fields(
        &mut self,
        line: usize,
        fields: &[(FieldTarget, Expression)],
        locals: &Locals,
        nesting: usize,
    ) -> Result<(), Error> {
        let target = self.areas.target(line, fields[0].0.alias.as_deref())?;
        for (field, _) in &fields[1..] {
            if self.areas.target(line, field.alias.as_deref())? != target {
                return Err(Error::new(
                    line,
                    "REPLACE requires fields from one work area",
                ));
            }
        }
        let area = self.areas.areas[target]
            .as_ref()
            .ok_or_else(|| Error::new(line, "no open table in the selected work area"))?;
        let Some(record) = area.record else {
            return Ok(());
        };
        self.areas.preview = Some((target, area.table.clone()));
        let result = (|| {
            for (field, expression) in fields {
                let value = self.evaluate(line, expression, locals, nesting)?;
                let (_, table) = self.areas.preview.as_mut().unwrap();
                table.replace(line, record, &field.name, &value)?;
            }
            Ok(())
        })();
        let (_, table) = self.areas.preview.take().unwrap();
        result?;
        self.areas.areas[target].as_mut().unwrap().save(line, table)
    }
}
