use std::ops::RangeInclusive;
use std::rc::Rc;

use heritage_dos_console::{CodePage, decode_byte, encode_char};

use super::super::language::block_id;
use super::super::{Execution, logical, text};
use super::{Condition, Error, Filter, OpenMode, Runtime, Value, number};

#[derive(Clone, Copy)]
pub(in crate::runtime) enum DatabaseFunction {
    UseArea,
    CloseArea,
    CloseAll,
    SelectArea,
    GoTop,
    GoBottom,
    GoTo,
    Skip,
    Seek,
    Append,
    Delete,
    Recall,
    SetFilter,
    ClearFilter,
    FilterText,
    SetFocus,
    SetOrder,
    RecordLock,
    DbRecordLock,
    FileLock,
    Unlock,
    UnlockAll,
    UnlockRecord,
    RecordLocks,
    NetError,
}

impl DatabaseFunction {
    pub fn named(name: &str) -> Option<Self> {
        // The parser keeps the first ten bytes of a callable symbol.
        Some(match name {
            "DBUSEAREA" => Self::UseArea,
            "DBCLOSEARE" => Self::CloseArea,
            "DBCLOSEALL" => Self::CloseAll,
            "DBSELECTAR" => Self::SelectArea,
            "DBGOTOP" => Self::GoTop,
            "DBGOBOTTOM" => Self::GoBottom,
            "DBGOTO" => Self::GoTo,
            "DBSKIP" => Self::Skip,
            "DBSEEK" => Self::Seek,
            "DBAPPEND" => Self::Append,
            "DBDELETE" => Self::Delete,
            "DBRECALL" => Self::Recall,
            "DBSETFILTE" => Self::SetFilter,
            "DBCLEARFIL" => Self::ClearFilter,
            "DBFILTER" => Self::FilterText,
            "ORDSETFOCU" => Self::SetFocus,
            "DBSETORDER" => Self::SetOrder,
            "RLOCK" => Self::RecordLock,
            "DBRLOCK" => Self::DbRecordLock,
            "FLOCK" => Self::FileLock,
            "DBUNLOCK" => Self::Unlock,
            "DBUNLOCKAL" => Self::UnlockAll,
            "DBRUNLOCK" => Self::UnlockRecord,
            "DBRLOCKLIS" => Self::RecordLocks,
            "NETERR" => Self::NetError,
            _ => return None,
        })
    }

    fn arity(self) -> RangeInclusive<usize> {
        match self {
            Self::UseArea => 3..=6,
            Self::SelectArea | Self::GoTo | Self::SetOrder => 1..=1,
            Self::SetFilter | Self::Seek => 1..=2,
            Self::Skip
            | Self::SetFocus
            | Self::DbRecordLock
            | Self::UnlockRecord
            | Self::NetError => 0..=1,
            _ => 0..=0,
        }
    }
}

impl Runtime<'_, '_, '_> {
    pub(in crate::runtime) fn database_function(
        &mut self,
        line: usize,
        function: DatabaseFunction,
        args: &[Value],
        nesting: usize,
    ) -> Execution<Value> {
        use DatabaseFunction::*;

        if !function.arity().contains(&args.len()) {
            return Err(Error::new(line, "incorrect number of function arguments").into());
        }
        let optional = |index| args.get(index).filter(|value| !matches!(value, Value::Nil));

        let query = matches!(function, FilterText | RecordLocks | NetError)
            || matches!(function, SetFocus) && optional(0).is_none();
        if !query {
            self.check_database_command(
                line,
                !matches!(
                    function,
                    Delete
                        | Recall
                        | RecordLock
                        | DbRecordLock
                        | FileLock
                        | Unlock
                        | UnlockAll
                        | UnlockRecord
                ),
            )?;
        }

        match function {
            UseArea => self.use_area(line, args)?,
            CloseArea => self.areas.close(self.areas.current),
            CloseAll => self.areas.close_all(),
            SelectArea => self.areas.select(line, &args[0])?,
            GoTop | GoBottom => {
                self.filtered_edge(line, matches!(function, GoBottom), nesting)?;
                self.sync_relations(line, nesting)?;
            }
            GoTo => {
                self.areas.go(line, number(line, &args[0])?)?;
                self.sync_relations(line, nesting)?;
            }
            Skip => {
                let delta = optional(0).map_or(Ok(1), |value| number(line, value))?;
                self.filtered_skip(line, delta, nesting)?;
                self.sync_relations(line, nesting)?;
            }
            Seek => {
                let soft =
                    optional(1).map_or(Ok(self.areas.soft_seek), |value| logical(line, value))?;
                if self.areas.active(line)?.controlling().is_none() {
                    return Ok(Value::Logical(false));
                }
                self.filtered_seek(line, &args[0], soft, nesting)?;
                self.sync_relations(line, nesting)?;
                return Ok(Value::Logical(self.areas.active(line)?.found));
            }
            Append => {
                self.areas.append(line)?;
                self.sync_relations(line, nesting)?;
            }
            Delete | Recall => self.areas.mark_deleted(line, matches!(function, Delete))?,
            SetFilter => {
                let condition = Condition::Block(block_id(line, &args[0])?);
                let description =
                    optional(1).map_or(Ok(b"".as_slice()), |value| text(line, value))?;
                self.areas.active_mut(line)?.filter = Some(Filter {
                    condition,
                    description: Rc::from(description),
                });
            }
            ClearFilter => self.areas.active_mut(line)?.filter = None,
            SetOrder => self.areas.set_order(line, number(line, &args[0])?)?,
            SetFocus => return Ok(self.order_focus(line, optional(0))?),
            FilterText => {
                let description = self.areas.areas[self.areas.current]
                    .as_ref()
                    .and_then(|area| area.filter.as_ref())
                    .map_or_else(
                        || Rc::from(b"".as_slice()),
                        |filter| filter.description.clone(),
                    );
                return Ok(Value::Text(description));
            }
            RecordLock | DbRecordLock => {
                let record = optional(0).map(|value| number(line, value)).transpose()?;
                return Ok(Value::Logical(
                    self.areas.active_mut(line)?.lock_record(record),
                ));
            }
            FileLock => {
                self.areas.active_mut(line)?.locks.lock_file();
                return Ok(Value::Logical(true));
            }
            Unlock | UnlockAll => self.areas.unlock(matches!(function, UnlockAll)),
            UnlockRecord => {
                let record = optional(0).map(|value| number(line, value)).transpose()?;
                self.areas.active_mut(line)?.locks.unlock_record(record);
            }
            RecordLocks => {
                let records = self
                    .areas
                    .active(line)?
                    .locks
                    .records()
                    .iter()
                    .copied()
                    .map(Value::Integer)
                    .collect();
                return Ok(self.new_array(line, records)?);
            }
            NetError => {
                let previous = self.areas.net_error;
                if let Some(value) = optional(0) {
                    self.areas.net_error = logical(line, value)?;
                }
                return Ok(Value::Logical(previous));
            }
        }
        Ok(Value::Nil)
    }

    fn use_area(&mut self, line: usize, args: &[Value]) -> Result<(), Error> {
        let optional = |index| args.get(index).filter(|value| !matches!(value, Value::Nil));
        let flag = |index| optional(index).map_or(Ok(false), |value| logical(line, value));
        let new = flag(0)?;
        if let Some(driver) = optional(1)
            && !text(line, driver)?
                .trim_ascii()
                .eq_ignore_ascii_case(b"DBFNTX")
        {
            return Err(Error::new(line, "DBUSEAREA requires the DBFNTX driver"));
        }
        let name = text(line, &args[2])?;
        if name.trim_ascii().is_empty() {
            return Err(Error::new(line, "expected a data filename"));
        }
        let alias = optional(3)
            .map(|value| text(line, value))
            .transpose()?
            .map(<[u8]>::trim_ascii)
            .filter(|alias| !alias.is_empty())
            .map(|alias| {
                if !alias[0].is_ascii_alphabetic()
                    || !alias
                        .iter()
                        .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
                {
                    return Err(Error::new(line, "invalid work area alias"));
                }
                Ok(String::from_utf8(alias.to_ascii_uppercase()).unwrap())
            })
            .transpose()?;
        self.areas.open(
            line,
            name,
            alias.as_deref(),
            new,
            OpenMode {
                shared: flag(4)?,
                read_only: flag(5)?,
            },
        )
    }

    fn order_focus(&mut self, line: usize, order: Option<&Value>) -> Result<Value, Error> {
        let area = self.areas.active_mut(line)?;
        let previous: Vec<_> = area
            .controlling()
            .into_iter()
            .flat_map(|index| index.name().chars())
            .map(|ch| encode_char(CodePage::Cp437, ch.to_ascii_uppercase()).unwrap_or(b'?'))
            .collect();
        match order {
            Some(Value::Text(bytes) | Value::Memo(bytes)) => {
                let name: String = bytes
                    .trim_ascii()
                    .iter()
                    .map(|&byte| decode_byte(CodePage::Cp437, byte))
                    .collect();
                if let Some(slot) = area
                    .indexes
                    .iter()
                    .position(|index| index.name().eq_ignore_ascii_case(&name))
                {
                    area.order = slot + 1;
                }
            }
            Some(value) => self.areas.set_order(line, number(line, value)?)?,
            None => {}
        }
        Ok(Value::Text(Rc::from(previous)))
    }
}
