use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use heritage_dos_console::{CodePage, decode_byte};

use crate::Error;
use crate::dialect::{DatabaseCommand, Expression, FieldTarget, Navigation};

use super::language::arity;
use super::{Execution, Locals, Runtime, Value, number};

mod bulk;
mod functions;
mod index;
mod locking;
mod schema;
mod storage;

pub(super) use functions::DatabaseFunction;
use index::Index;
use locking::Locks;
use storage::{Table, with_extension};

const MAX_AREAS: usize = 32;
const MAX_INDEXES: usize = 15;

pub(super) struct WorkAreas {
    directory: PathBuf,
    areas: Vec<Option<Area>>,
    pub(super) current: usize,
    hide_deleted: bool,
    soft_seek: bool,
    net_error: bool,
    preview: Option<(usize, Table)>,
    evaluating_relation: bool,
    evaluating_scope: bool,
    evaluating_dbeval: bool,
}

struct Area {
    alias: String,
    table: Table,
    mode: OpenMode,
    record: Option<usize>,
    bof: bool,
    found: bool,
    indexes: Vec<Index>,
    order: usize,
    relation: Option<Relation>,
    filter: Option<Filter>,
    locate: Option<bulk::Selection>,
    locks: Locks,
}

#[derive(Clone)]
struct Filter {
    condition: Condition,
    description: Rc<[u8]>,
}

#[derive(Clone)]
enum Condition {
    Expression {
        expression: Rc<Expression>,
        locals: Rc<Locals>,
    },
    Block(usize),
}

impl Condition {
    fn capture(expression: &Expression, locals: &Locals) -> Self {
        Self::Expression {
            expression: Rc::new(expression.clone()),
            locals: Rc::new(locals.clone()),
        }
    }
}

#[derive(Clone, Copy)]
struct OpenMode {
    shared: bool,
    read_only: bool,
}

#[derive(Clone)]
struct Relation {
    child: usize,
    key: Rc<Expression>,
    locals: Rc<Locals>,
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
            soft_seek: false,
            net_error: false,
            preview: None,
            evaluating_relation: false,
            evaluating_scope: false,
            evaluating_dbeval: false,
        }
    }

    fn open(
        &mut self,
        line: usize,
        name: &[u8],
        alias: Option<&str>,
        new: bool,
        mode: OpenMode,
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
        if self.areas.iter().enumerate().any(|(id, other)| {
            id != area
                && other.as_ref().is_some_and(|other| {
                    other.table.path == path && !(other.mode.shared && mode.shared)
                })
        }) {
            return Err(Error::new(
                line,
                "table is already open with incompatible sharing",
            ));
        }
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
            mode,
            record: None,
            bof: true,
            found: false,
            indexes: Vec::new(),
            order: 0,
            relation: None,
            filter: None,
            locate: None,
            locks: Locks::default(),
        };
        opened.edge(false, self.hide_deleted);
        self.close(area);
        self.areas[area] = Some(opened);
        self.current = area;
        Ok(())
    }

    fn close(&mut self, id: usize) {
        self.areas[id] = None;
        for area in self.areas.iter_mut().flatten() {
            if area.relation.as_ref().is_some_and(|link| link.child == id) {
                area.relation = None;
            }
        }
    }

    fn close_all(&mut self) {
        self.areas.fill_with(|| None);
        self.current = 0;
    }

    pub(super) fn check_mutation(&self, line: usize) -> Result<(), Error> {
        if self.evaluating_relation {
            return Err(Error::new(
                line,
                "database mutation inside a relation expression",
            ));
        }
        if self.evaluating_scope {
            return Err(Error::new(
                line,
                "database mutation inside a record condition",
            ));
        }
        Ok(())
    }

    pub(super) fn file_path(&self, name: &[u8]) -> PathBuf {
        let name: String = name
            .iter()
            .map(|&byte| {
                if byte == b'\\' {
                    '/'
                } else {
                    decode_byte(CodePage::Cp437, byte)
                }
            })
            .collect();
        self.directory.join(name)
    }

    fn path(&self, line: usize, name: &[u8], extension: &str) -> Result<PathBuf, Error> {
        let path = self.file_path(name);
        let path = match path.extension() {
            None => with_extension(&path, extension),
            Some(suffix) if suffix.eq_ignore_ascii_case(extension) || extension == "txt" => path,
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

    fn check_output_path(&self, line: usize, path: &Path, operation: &str) -> Result<(), Error> {
        let canonical = fs::canonicalize(path).ok();
        for area in self.areas.iter().flatten() {
            let memo = with_extension(&area.table.path, "dbt");
            let lock = area.table.path.with_extension("dbf.lock");
            let paths = [&area.table.path, &memo, &lock]
                .into_iter()
                .chain(area.indexes.iter().map(|index| &index.path));
            if paths
                .into_iter()
                .any(|open| open == path || canonical.as_ref() == Some(open))
            {
                return Err(Error::new(
                    line,
                    format!("{operation} cannot overwrite an open table or its files"),
                ));
            }
        }
        Ok(())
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
            Value::Text(bytes) | Value::Memo(bytes) => {
                self.alias_index(line, &String::from_utf8_lossy(bytes))?
            }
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
        if let Some(record) = area.record.filter(|record| *record < table.records.len()) {
            table.field(line, &table.records[record], name)
        } else {
            table.field(line, &table.blank(), name)
        }
    }

    pub fn function(&self, line: usize, name: &str, args: &[Value]) -> Result<Value, Error> {
        arity(line, args, 0, usize::from(name == "ALIAS"))?;
        let area = self.areas[self.current].as_ref();
        let table = area.map(|area| {
            self.preview
                .as_ref()
                .filter(|(id, _)| *id == self.current)
                .map_or(&area.table, |(_, table)| table)
        });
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
                area.record.unwrap_or(table.unwrap().records.len()) as i64 + 1
            })),
            "RECCOUNT" => Value::Integer(table.map_or(0, |table| table.records.len() as i64)),
            "BOF" => Value::Logical(area.is_none_or(|area| area.bof)),
            "EOF" => Value::Logical(area.is_none_or(|area| area.record.is_none())),
            "DELETED" => Value::Logical(
                area.and_then(|area| area.record)
                    .zip(table)
                    .is_some_and(|(record, table)| table.records[record][0] == b'*'),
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
        self.check_mutation(line)?;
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
        self.active_mut(line)?.go(record);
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
        let position = area.ordinal().unwrap_or(len);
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

    fn set_indexes(&mut self, line: usize, names: &[String]) -> Result<(), Error> {
        if names.len() > MAX_INDEXES {
            return Err(Error::new(line, "open NTX index limit exceeded"));
        }
        let area = self.active(line)?;
        let mut paths = HashSet::new();
        let mut indexes = Vec::with_capacity(names.len());
        let mut stale = Vec::new();
        for name in names {
            let path = self.path(line, name.as_bytes(), "ntx")?;
            let path = fs::canonicalize(&path)
                .map_err(|error| Error::new(line, format!("{}: {error}", path.display())))?;
            if !paths.insert(path.clone()) {
                return Err(Error::new(line, "duplicate NTX index"));
            }
            let (index, write) = Index::open(line, &area.table, &area.alias, path)?;
            if write {
                stale.push(indexes.len());
            }
            indexes.push(index);
        }
        if !stale.is_empty() && !area.mode.read_only {
            let _lock = area.table.lock_unchanged(line)?;
            let replacements = stale
                .into_iter()
                .map(|slot| indexes[slot].stage(line))
                .collect::<Result<Vec<_>, _>>()?;
            for replacement in replacements {
                replacement.commit(line)?;
            }
        }
        self.install_indexes(line, indexes)
    }

    fn create_index(&mut self, line: usize, name: &str, expression: &str) -> Result<(), Error> {
        let path = self.path(line, name.as_bytes(), "ntx")?;
        let area = self.active(line)?;
        area.check_writable(line)?;
        let index = Index::build(line, &area.table, &area.alias, expression, path)?;
        let _lock = area.table.lock_unchanged(line)?;
        index.stage(line)?.commit(line)?;
        self.install_indexes(line, vec![index])
    }

    fn install_indexes(&mut self, line: usize, indexes: Vec<Index>) -> Result<(), Error> {
        let hide_deleted = self.hide_deleted;
        let area = self.active_mut(line)?;
        area.indexes = indexes;
        area.order = usize::from(!area.indexes.is_empty());
        if area.order != 0 {
            area.edge(false, hide_deleted);
        }
        Ok(())
    }

    fn set_order(&mut self, line: usize, order: i64) -> Result<(), Error> {
        let area = self.active_mut(line)?;
        area.order = usize::try_from(order)
            .ok()
            .filter(|order| *order <= area.indexes.len())
            .ok_or_else(|| Error::new(line, "NTX order number out of range"))?;
        Ok(())
    }

    fn append(&mut self, line: usize) -> Result<(), Error> {
        let area = self.active_mut(line)?;
        area.check_writable(line)?;
        let mut updated = area.table.clone();
        let record = updated.append(line)?;
        area.save(line, updated)?;
        area.record = Some(record);
        area.bof = false;
        area.found = false;
        Ok(())
    }

    fn mark_deleted(&mut self, line: usize, deleted: bool) -> Result<(), Error> {
        let area = self.active_mut(line)?;
        area.check_writable(line)?;
        if let Some(record) = area.record
            && area.deleted(record) != deleted
        {
            let mut updated = area.table.clone();
            updated.records[record][0] = if deleted { b'*' } else { b' ' };
            area.save(line, updated)?;
        }
        Ok(())
    }

    fn set_relation(
        &mut self,
        line: usize,
        relation: Option<&(Expression, String)>,
        locals: &Locals,
    ) -> Result<(), Error> {
        let Some((key, alias)) = relation else {
            self.active_mut(line)?.relation = None;
            return Ok(());
        };
        let child = self.alias_index(line, alias)?;
        let mut next = Some(child);
        while let Some(id) = next {
            if id == self.current {
                return Err(Error::new(line, "cyclic work area relation"));
            }
            next = self.areas[id]
                .as_ref()
                .and_then(|area| area.relation.as_ref())
                .map(|relation| relation.child);
        }
        self.active_mut(line)?.relation = Some(Relation {
            child,
            key: Rc::new(key.clone()),
            locals: Rc::new(locals.clone()),
        });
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

    pub(super) fn browse_columns(&self, line: usize) -> Result<Vec<(String, usize)>, Error> {
        Ok(self.active(line)?.table.browse_columns())
    }

    pub(super) fn browse_field(
        &self,
        line: usize,
        record: usize,
        name: &str,
    ) -> Result<Value, Error> {
        let table = &self.active(line)?.table;
        Ok(table
            .field(line, &table.records[record], name)?
            .unwrap_or(Value::Nil))
    }
}

impl Area {
    fn check_writable(&self, line: usize) -> Result<(), Error> {
        if self.mode.read_only {
            return Err(Error::new(line, "table is open read-only"));
        }
        Ok(())
    }

    fn deleted(&self, record: usize) -> bool {
        self.table.records[record][0] == b'*'
    }

    fn controlling(&self) -> Option<&Index> {
        self.order.checked_sub(1).map(|slot| &self.indexes[slot])
    }

    fn order(&self) -> impl DoubleEndedIterator<Item = usize> + ExactSizeIterator + '_ {
        (0..self.table.records.len()).map(|ordinal| self.ordered_record(ordinal))
    }

    fn ordered_record(&self, ordinal: usize) -> usize {
        self.controlling()
            .map_or(ordinal, |index| index.entries[ordinal].record)
    }

    fn ordinal(&self) -> Option<usize> {
        let record = self.record?;
        if self.controlling().is_some() {
            self.order().position(|row| row == record)
        } else {
            Some(record)
        }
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

    fn go(&mut self, record: i64) {
        self.record = usize::try_from(record)
            .ok()
            .and_then(|record| record.checked_sub(1))
            .filter(|index| *index < self.table.records.len());
        self.bof = self.table.records.is_empty();
        self.found = false;
    }

    fn seek_candidates(
        &self,
        line: usize,
        key: &Value,
        soft: bool,
    ) -> Result<impl Iterator<Item = (usize, bool)> + '_, Error> {
        self.controlling()
            .ok_or_else(|| Error::new(line, "SEEK requires an active NTX index"))?
            .seek(line, key, soft)
    }

    fn seek(
        &mut self,
        line: usize,
        key: &Value,
        hide_deleted: bool,
        soft: bool,
    ) -> Result<(), Error> {
        let hit = self
            .seek_candidates(line, key, soft)?
            .find(|(record, _)| !hide_deleted || !self.deleted(*record));
        self.bof = hit.is_none() && self.visible(hide_deleted).next().is_none();
        self.record = hit.map(|(record, _)| record);
        self.found = hit.is_some_and(|(_, matched)| matched);
        Ok(())
    }

    fn save(&mut self, line: usize, updated: Table) -> Result<(), Error> {
        self.check_writable(line)?;
        let _lock = self.table.lock_unchanged(line)?;
        let indexes = self
            .indexes
            .iter()
            .map(|index| index.refresh(line, &updated, &self.alias))
            .collect::<Result<Vec<_>, _>>()?;
        let staged_indexes = indexes
            .iter()
            .map(|index| index.stage(line))
            .collect::<Result<Vec<_>, _>>()?;
        let (dbf, mut memo) = updated.stage(line, &self.table)?;
        // Older DBF images still reference valid memo blocks. A stale index is
        // detectable and rebuilt against the committed table when attached.
        if !updated.memo_shrank(&self.table)
            && let Some(memo) = memo.take()
        {
            memo.commit(line)?;
        }
        for index in staged_indexes {
            index.commit(line)?;
        }
        dbf.commit(line)?;
        // A ZAP can reclaim memo blocks after the empty DBF is committed.
        if let Some(memo) = memo {
            memo.commit(line)?;
        }
        self.table = updated;
        self.indexes = indexes;
        Ok(())
    }
}

impl Runtime<'_, '_, '_> {
    pub(super) fn sync_relations(&mut self, line: usize, nesting: usize) -> Execution<()> {
        let selected = self.areas.current;
        let mut parent = selected;
        while let Some((at_eof, relation)) = self.areas.areas[parent]
            .as_ref()
            .and_then(|area| Some((area.record.is_none(), area.relation.clone()?)))
        {
            let key = if at_eof {
                Value::Nil
            } else {
                self.areas.current = parent;
                self.areas.evaluating_relation = true;
                let result = self.evaluate(line, &relation.key, &relation.locals, nesting);
                self.areas.evaluating_relation = false;
                self.areas.current = selected;
                result?
            };
            let child = self.areas.areas[relation.child]
                .as_mut()
                .expect("closing an area removes its incoming relations");
            if !matches!(key, Value::Nil) && child.controlling().is_some() {
                // A key outside the controlling index's type or width cannot match.
                if child
                    .seek(line, &key, self.areas.hide_deleted, false)
                    .is_err()
                {
                    child.go(0);
                }
            } else {
                let record = key.numeric().and_then(|key| key.integer()).unwrap_or(0);
                child.go(record);
            }
            parent = relation.child;
        }
        Ok(())
    }

    fn check_database_command(&self, line: usize, changes_scope: bool) -> Result<(), Error> {
        self.areas.check_mutation(line)?;
        if self.areas.preview.is_some() {
            return Err(Error::new(
                line,
                "database command inside a REPLACE expression",
            ));
        }
        if self.areas.evaluating_dbeval && changes_scope {
            return Err(Error::new(
                line,
                "database command changes the record scope inside DBEVAL",
            ));
        }
        Ok(())
    }

    pub(super) fn database(
        &mut self,
        line: usize,
        command: &DatabaseCommand,
        locals: &mut Locals,
        nesting: usize,
    ) -> Execution<()> {
        self.check_database_command(
            line,
            !matches!(
                command,
                DatabaseCommand::Replace(_)
                    | DatabaseCommand::MarkDeleted(_)
                    | DatabaseCommand::Unlock(_)
            ),
        )?;
        match command {
            DatabaseCommand::Use(None) => self.areas.close(self.areas.current),
            DatabaseCommand::Use(Some((path, alias, new))) => self.areas.open(
                line,
                path.as_bytes(),
                alias.as_deref(),
                *new,
                OpenMode {
                    shared: true,
                    read_only: false,
                },
            )?,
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
            DatabaseCommand::SetSoftSeek(enabled) => self.areas.soft_seek = *enabled,
            DatabaseCommand::SetFilter(filter) => {
                let area = self.areas.active_mut(line)?;
                area.filter = filter.as_ref().map(|(expression, source)| Filter {
                    condition: Condition::capture(expression, locals),
                    description: Rc::from(source.as_bytes()),
                });
            }
            DatabaseCommand::Navigate(navigation) => {
                match navigation {
                    Navigation::Top => self.filtered_edge(line, false, nesting)?,
                    Navigation::Bottom => self.filtered_edge(line, true, nesting)?,
                    Navigation::Go(record) => {
                        let record = self.evaluate(line, record, locals, nesting)?;
                        self.areas.go(line, number(line, &record)?)?;
                    }
                    Navigation::Skip(delta) => {
                        let delta = delta
                            .as_ref()
                            .map(|value| -> Execution<i64> {
                                let value = self.evaluate(line, value, locals, nesting)?;
                                Ok(number(line, &value)?)
                            })
                            .transpose()?
                            .unwrap_or(1);
                        self.filtered_skip(line, delta, nesting)?;
                    }
                }
                self.sync_relations(line, nesting)?;
            }
            DatabaseCommand::Append => {
                self.areas.append(line)?;
                self.sync_relations(line, nesting)?;
            }
            DatabaseCommand::Unlock(all) => self.areas.unlock(*all),
            DatabaseCommand::Replace(fields) => {
                self.replace_fields(line, fields, locals, nesting)?
            }
            DatabaseCommand::MarkDeleted(deleted) => {
                self.areas.mark_deleted(line, *deleted)?;
            }
            DatabaseCommand::Index(expression, path) => {
                self.areas.create_index(line, path, expression)?;
                self.sync_relations(line, nesting)?;
            }
            DatabaseCommand::SetIndex(paths) => {
                self.areas.set_indexes(line, paths)?;
                if !paths.is_empty() && self.areas.active(line)?.filter.is_some() {
                    self.filtered_edge(line, false, nesting)?;
                }
                self.sync_relations(line, nesting)?;
            }
            DatabaseCommand::SetOrder(order) => {
                let order = self.evaluate(line, order, locals, nesting)?;
                self.areas.set_order(line, number(line, &order)?)?;
            }
            DatabaseCommand::SetRelation(relation) => {
                self.areas.set_relation(line, relation.as_ref(), locals)?;
                self.sync_relations(line, nesting)?;
            }
            DatabaseCommand::Seek(expression) => {
                let key = self.evaluate(line, expression, locals, nesting)?;
                self.filtered_seek(line, &key, self.areas.soft_seek, nesting)?;
                self.sync_relations(line, nesting)?;
            }
            _ => self.bulk_command(line, command, locals, nesting)?,
        }
        Ok(())
    }
    fn replace_fields(
        &mut self,
        line: usize,
        fields: &[(FieldTarget, Expression)],
        locals: &Locals,
        nesting: usize,
    ) -> Execution<()> {
        let target = self.areas.target(line, fields[0].0.alias.as_deref())?;
        for (field, _) in &fields[1..] {
            if self.areas.target(line, field.alias.as_deref())? != target {
                return Err(Error::new(line, "REPLACE requires fields from one work area").into());
            }
        }
        let area = self.areas.areas[target]
            .as_ref()
            .ok_or_else(|| Error::new(line, "no open table in the selected work area"))?;
        let Some(record) = area.record else {
            return Ok(());
        };
        self.areas.preview = Some((target, area.table.clone()));
        let result: Execution<()> = (|| {
            for (field, expression) in fields {
                let value = self.evaluate(line, expression, locals, nesting)?;
                let (_, table) = self.areas.preview.as_mut().unwrap();
                table.replace(line, record, &field.name, &value)?;
            }
            Ok(())
        })();
        let (_, table) = self.areas.preview.take().unwrap();
        result?;
        Ok(self.areas.areas[target]
            .as_mut()
            .unwrap()
            .save(line, table)?)
    }
}
