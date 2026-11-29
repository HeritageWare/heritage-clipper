use std::fs;
use std::path::Path;
use std::rc::Rc;

use super::super::storage::{MAX_FILE, Staged, Table, read, with_extension};
use super::{Error, Range, Runtime, Selection, Test, TransferFormat, Value};
use crate::runtime::Decimal;
use crate::runtime::date::Date;

impl Runtime<'_, '_, '_> {
    pub(super) fn copy_to(
        &mut self,
        line: usize,
        path: &Path,
        format: &TransferFormat,
        condition: Option<Test>,
        nesting: usize,
    ) -> Result<(), Error> {
        let dbf = matches!(format, TransferFormat::Dbf);
        let check_destination = |path: &Path| {
            let canonical = fs::canonicalize(path).ok();
            for area in self.areas.areas.iter().flatten() {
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
                        "COPY TO cannot overwrite an open table or its files",
                    ));
                }
            }
            Ok(())
        };
        check_destination(path)?;
        if dbf {
            check_destination(&with_extension(path, "dbt"))?;
        }
        let _lock = dbf.then(|| Table::lock_path(line, path)).transpose()?;
        let mut selection = Selection {
            condition,
            stop: None,
            range: Range::All,
        };
        let original = self.areas.position(line)?;
        let result = if dbf {
            let source = &self.areas.active(line)?.table;
            let mut target = source.empty_copy(line, path)?;
            let fields = target.import_fields(line, source)?;
            self.scan(line, &mut selection, false, nesting, |runtime, record| {
                target.append_record(line, &runtime.areas.active(line)?.table, record, &fields)?;
                Ok(false)
            })
            .and_then(|_| {
                let (dbf, memo) = target.stage_copy(line)?;
                if let Some(memo) = memo {
                    memo.commit(line)?;
                }
                dbf.commit(line)
            })
        } else {
            let mut bytes = Vec::new();
            self.scan(line, &mut selection, false, nesting, |runtime, record| {
                let source = &runtime.areas.active(line)?.table;
                write_text_record(line, &mut bytes, source, record, format)?;
                if bytes.len() >= MAX_FILE {
                    return Err(Error::new(line, "text file size limit exceeded"));
                }
                Ok(false)
            })
            .and_then(|_| {
                bytes.push(0x1a);
                Staged::new(line, path, &bytes)?.commit(line)
            })
        };
        self.areas.restore_position(line, original)?;
        let synced = self.sync_relations(line, nesting);
        result.and(synced)
    }

    pub(super) fn append_from(
        &mut self,
        line: usize,
        path: &Path,
        format: &TransferFormat,
        condition: Option<Test>,
        nesting: usize,
    ) -> Result<(), Error> {
        let area = self.areas.active(line)?;
        let source = match format {
            TransferFormat::Dbf => Table::open(line, path.to_owned())?,
            _ => {
                let mut source = area.table.empty_records(path);
                read_text_table(line, &mut source, &read(line, path)?, format)?;
                source
            }
        };
        let fields = area.table.import_fields(line, &source)?;
        let hide_deleted = self.areas.hide_deleted;
        let starting_count = area.table.records.len();
        let mut updated = area.table.clone();
        if let Some(condition) = &condition {
            let selected = self.areas.current;
            let original = self.areas.position(line)?;
            self.areas.preview = Some((selected, source));
            let result = (|| {
                let length = self.areas.preview.as_ref().unwrap().1.records.len();
                for record in 0..length {
                    if hide_deleted
                        && self.areas.preview.as_ref().unwrap().1.records[record][0] == b'*'
                    {
                        continue;
                    }
                    self.scanned_position(line, Some(record), false, false)?;
                    self.sync_relations(line, nesting)?;
                    if self.test_record(line, condition, nesting)? {
                        let (_, source) = self.areas.preview.as_ref().unwrap();
                        updated.append_record(line, source, record, &fields)?;
                    }
                }
                Ok(())
            })();
            self.areas.preview = None;
            self.areas.restore_position(line, original)?;
            let synced = self.sync_relations(line, nesting);
            result.and(synced)?;
        } else {
            for record in 0..source.records.len() {
                if !hide_deleted || source.records[record][0] != b'*' {
                    updated.append_record(line, &source, record, &fields)?;
                }
            }
        }
        if updated.records.len() > starting_count {
            let last = updated.records.len() - 1;
            self.areas.active_mut(line)?.save(line, updated)?;
            self.scanned_position(line, Some(last), false, false)?;
            self.sync_relations(line, nesting)?;
        }
        Ok(())
    }
}

fn write_text_record(
    line: usize,
    bytes: &mut Vec<u8>,
    table: &Table,
    record: usize,
    format: &TransferFormat,
) -> Result<(), Error> {
    let row = &table.records[record];
    let fields = table.fields.iter().filter(|field| field.kind != b'M');
    match *format {
        TransferFormat::Sdf => {
            for field in fields {
                if field.kind == b'L' {
                    let Value::Logical(value) = table.read_field(line, row, field)? else {
                        unreachable!()
                    };
                    bytes.push(if value { b'T' } else { b'F' });
                } else {
                    bytes.extend_from_slice(field.bytes(row));
                }
            }
        }
        TransferFormat::Delimited { quote, separator } => {
            for (index, field) in fields.enumerate() {
                if index != 0 {
                    bytes.push(separator);
                }
                let value = field.bytes(row);
                if field.kind == b'C' {
                    let end = value
                        .iter()
                        .rposition(|byte| *byte != b' ')
                        .map_or(0, |at| at + 1);
                    if quote != 0 {
                        bytes.push(quote);
                    }
                    for &byte in &value[..end] {
                        bytes.push(byte);
                        if byte == quote && quote != 0 {
                            bytes.push(byte);
                        }
                    }
                    if quote != 0 {
                        bytes.push(quote);
                    }
                } else {
                    let value = table.read_field(line, row, field)?;
                    match value {
                        Value::Logical(value) => bytes.push(if value { b'T' } else { b'F' }),
                        Value::Date(value) => bytes.extend_from_slice(&value.dbf()),
                        _ => bytes.extend_from_slice(
                            value.numeric().unwrap().fixed(field.decimals).as_bytes(),
                        ),
                    }
                }
            }
        }
        TransferFormat::Dbf => unreachable!(),
    }
    bytes.extend_from_slice(b"\r\n");
    Ok(())
}

fn read_text_table(
    line: usize,
    table: &mut Table,
    bytes: &[u8],
    format: &TransferFormat,
) -> Result<(), Error> {
    let bytes = bytes.strip_suffix(&[0x1a]).unwrap_or(bytes);
    let fields: Vec<_> = table
        .fields
        .iter()
        .filter(|field| field.kind != b'M')
        .cloned()
        .collect();
    match *format {
        TransferFormat::Sdf => {
            let width: usize = fields.iter().map(|field| field.length).sum();
            let mut bytes = bytes;
            while !bytes.is_empty() {
                let end = bytes
                    .iter()
                    .position(|byte| is_eol(*byte))
                    .unwrap_or(bytes.len());
                let row = &bytes[..end];
                bytes = next_line(&bytes[end..]);
                if row.len() > width {
                    return Err(Error::new(line, "SDF record exceeds the field widths"));
                }
                let record = table.append(line)?;
                let mut at = 0;
                for field in &fields {
                    let end = (at + field.length).min(row.len());
                    if let Some(value) = input_value(line, field.kind, &row[at..end])? {
                        table.write_field(line, record, field, &value)?;
                    }
                    at = end;
                }
            }
        }
        TransferFormat::Delimited { quote, separator } => {
            let mut reader = Delimited {
                bytes,
                quote,
                separator,
            };
            while !reader.bytes.is_empty() {
                let row = reader.record(line, fields.len())?;
                let record = table.append(line)?;
                for (field, bytes) in fields.iter().zip(row) {
                    if let Some(value) = input_value(line, field.kind, &bytes)? {
                        table.write_field(line, record, field, &value)?;
                    }
                }
            }
        }
        TransferFormat::Dbf => unreachable!(),
    }
    Ok(())
}

fn input_value(line: usize, kind: u8, bytes: &[u8]) -> Result<Option<Value>, Error> {
    if kind == b'C' {
        return Ok(Some(Value::Text(Rc::from(bytes))));
    }
    let bytes = bytes.trim_ascii();
    if bytes.is_empty() {
        return Ok(None);
    }
    let value = match kind {
        b'N' | b'F' => str::from_utf8(bytes)
            .ok()
            .and_then(Decimal::parse)
            .map(Value::Decimal),
        b'D' => Date::from_dbf(bytes).map(Value::Date),
        b'L' => match bytes {
            [b'T' | b't' | b'Y' | b'y'] | b".T." | b".t." => Some(Value::Logical(true)),
            [b'F' | b'f' | b'N' | b'n' | b'?'] | b".F." | b".f." => Some(Value::Logical(false)),
            _ => None,
        },
        _ => unreachable!(),
    };
    value.map(Some).ok_or_else(|| {
        Error::new(
            line,
            format!("invalid {} value in text record", char::from(kind)),
        )
    })
}

fn is_eol(byte: u8) -> bool {
    matches!(byte, b'\r' | b'\n')
}

fn next_line(bytes: &[u8]) -> &[u8] {
    if let Some(rest) = bytes.strip_prefix(b"\r\n") {
        rest
    } else if bytes.first().is_some_and(|&byte| is_eol(byte)) {
        &bytes[1..]
    } else {
        bytes
    }
}

struct Delimited<'a> {
    bytes: &'a [u8],
    quote: u8,
    separator: u8,
}

impl Delimited<'_> {
    fn record(&mut self, line: usize, limit: usize) -> Result<Vec<Vec<u8>>, Error> {
        if limit == 0 && self.bytes.first().is_some_and(|&byte| is_eol(byte)) {
            self.bytes = next_line(self.bytes);
            return Ok(Vec::new());
        }
        let mut fields = Vec::new();
        loop {
            if fields.len() >= limit {
                return Err(Error::new(line, "delimited record has too many fields"));
            }
            let field = self.field(line)?;
            fields.push(field);
            if self.bytes.first() == Some(&self.separator) {
                self.bytes = &self.bytes[1..];
            } else {
                self.bytes = next_line(self.bytes);
                return Ok(fields);
            }
        }
    }

    fn field(&mut self, line: usize) -> Result<Vec<u8>, Error> {
        if self.quote == 0 || self.bytes.first() != Some(&self.quote) {
            let end = self
                .bytes
                .iter()
                .position(|&byte| is_eol(byte) || byte == self.separator)
                .unwrap_or(self.bytes.len());
            let (value, remaining) = self.bytes.split_at(end);
            self.bytes = remaining;
            return Ok(value.to_vec());
        }
        let mut bytes = &self.bytes[1..];
        let mut field = Vec::new();
        while let Some(end) = bytes.iter().position(|&byte| byte == self.quote) {
            field.extend_from_slice(&bytes[..end]);
            bytes = &bytes[end + 1..];
            if bytes.first() == Some(&self.quote) {
                field.push(self.quote);
                bytes = &bytes[1..];
            } else {
                while matches!(bytes.first(), Some(b' ' | b'\t'))
                    && bytes.first() != Some(&self.separator)
                {
                    bytes = &bytes[1..];
                }
                if bytes
                    .first()
                    .is_none_or(|&byte| is_eol(byte) || byte == self.separator)
                {
                    self.bytes = bytes;
                    return Ok(field);
                }
                break;
            }
        }
        Err(Error::new(line, "invalid quoted field in delimited record"))
    }
}
