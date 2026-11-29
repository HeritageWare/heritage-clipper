use std::collections::HashSet;
use std::io;
use std::path::PathBuf;

use super::super::builtins::Builtin;
use super::super::language::date_function;
use super::super::{Output, Value, binary, decimal, integer};
use super::storage::{MAX_FILE, Staged, Table, le16, le32, read};
use crate::Error;
use crate::dialect::{Argument, Expression, parse_index_expression};

const PAGE: usize = 1024;
const MAX_KEY: usize = 256;
const MAX_EXPRESSION: usize = 256;
const EXPRESSION_AT: usize = 22;

#[derive(Clone)]
pub(super) struct Index {
    pub path: PathBuf,
    expression: String,
    spec: KeySpec,
    pub entries: Vec<Entry>,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Entry {
    key: Vec<u8>,
    pub record: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyKind {
    Text,
    Numeric,
    Date,
}

#[derive(Clone, Copy)]
struct KeySpec {
    kind: KeyKind,
    width: usize,
    decimals: usize,
}

impl KeySpec {
    fn from_value(line: usize, value: &Value) -> Result<Self, Error> {
        let (kind, width, decimals) = match value {
            Value::Text(bytes) | Value::Memo(bytes) => (KeyKind::Text, bytes.len().max(1), 0),
            Value::Date(_) => (KeyKind::Date, 8, 0),
            value => {
                let numeric = value.numeric().ok_or_else(|| {
                    Error::new(line, "NTX keys require character, numeric, or date values")
                })?;
                let decimals = numeric.scale();
                let width = numeric
                    .fixed(decimals)
                    .len()
                    .max(20 + decimals + usize::from(decimals > 0));
                (KeyKind::Numeric, width, decimals)
            }
        };
        if width > MAX_KEY {
            return Err(Error::new(line, "NTX key exceeds 256 bytes"));
        }
        Ok(Self {
            kind,
            width,
            decimals,
        })
    }

    fn encode(self, line: usize, value: &Value, prefix: bool) -> Result<Vec<u8>, Error> {
        match (self.kind, value) {
            (KeyKind::Text, Value::Text(text) | Value::Memo(text)) => {
                if prefix {
                    return Ok(text.to_vec());
                }
                if text.len() > self.width {
                    return Err(Error::new(
                        line,
                        "character value exceeds the NTX key width",
                    ));
                }
                let mut key = text.to_vec();
                key.resize(self.width, b' ');
                Ok(key)
            }
            (KeyKind::Date, Value::Date(date)) if self.width == 8 => Ok(date.dbf().to_vec()),
            (KeyKind::Numeric, _) => {
                let value = value
                    .numeric()
                    .ok_or_else(|| Error::new(line, "expected a numeric NTX key"))?;
                let text = value.fixed(self.decimals);
                let start = self
                    .width
                    .checked_sub(text.len())
                    .ok_or_else(|| Error::new(line, "numeric value exceeds the NTX key width"))?;
                let mut key = vec![b'0'; self.width];
                key[start..].copy_from_slice(text.as_bytes());
                if text.starts_with('-') {
                    key[start] = b'0';
                    for byte in &mut key {
                        if byte.is_ascii_digit() {
                            *byte = b'0' - 4 - (*byte - b'0');
                        }
                    }
                }
                Ok(key)
            }
            _ => Err(Error::new(line, "value does not match the NTX key type")),
        }
    }
}

impl Index {
    pub fn name(&self) -> &str {
        self.path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
    }

    pub fn build(
        line: usize,
        table: &Table,
        alias: &str,
        expression: &str,
        path: PathBuf,
    ) -> Result<Self, Error> {
        if expression.is_empty() || expression.len() >= MAX_EXPRESSION {
            return Err(Error::new(line, "NTX expression exceeds the header limit"));
        }
        let expr = parse_index_expression(expression, line)?;
        let blank = table.blank();
        let sample = key_value(line, &expr, table, alias, &blank)?;
        let mut spec = KeySpec::from_value(line, &sample)?;
        let mut values = Vec::with_capacity(table.records.len());
        for record in &table.records {
            let value = key_value(line, &expr, table, alias, record)?;
            let row = KeySpec::from_value(line, &value)?;
            if row.kind != spec.kind {
                return Err(Error::new(line, "inconsistent NTX key types"));
            }
            spec.decimals = spec.decimals.max(row.decimals);
            spec.width = spec.width.max(row.width);
            values.push(value);
        }
        if spec.kind == KeyKind::Numeric {
            for value in &values {
                spec.width = spec
                    .width
                    .max(value.numeric().unwrap().fixed(spec.decimals).len());
            }
        }
        let entries = entries(line, spec, &values)?;
        Ok(Self {
            path,
            expression: expression.into(),
            spec,
            entries,
        })
    }

    pub fn open(
        line: usize,
        table: &Table,
        alias: &str,
        path: PathBuf,
    ) -> Result<(Self, bool), Error> {
        let bytes = read(line, &path)?;
        let invalid = || Error::new(line, "invalid or unsupported NTX layout");
        if bytes.len() < PAGE * 2
            || !bytes.len().is_multiple_of(PAGE)
            || !matches!(le16(&bytes, 0), 0x0003 | 0x0006)
            || bytes[278] != 0
            || bytes[280] != 0
            || bytes[282] != 0
            || bytes[550] != 0
        {
            return Err(invalid());
        }
        let header = &bytes[EXPRESSION_AT..EXPRESSION_AT + MAX_EXPRESSION];
        let end = header
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(header.len());
        let expression = str::from_utf8(&header[..end])
            .map_err(|_| invalid())?
            .trim_ascii();
        let width = le16(&bytes, 14) as usize;
        let decimals = le16(&bytes, 16) as usize;
        let capacity = le16(&bytes, 18) as usize;
        if !(1..=MAX_KEY).contains(&width)
            || decimals > 18
            || decimals >= width
            || le16(&bytes, 12) as usize != width + 8
            || capacity < 2
            || capacity > (PAGE - 2) / (width + 10) - 1
        {
            return Err(invalid());
        }
        let mut tree = TreeReader {
            bytes: &bytes,
            width,
            capacity,
            visited: HashSet::new(),
            entries: Vec::new(),
        };
        tree.read_page(le32(&bytes, 4) as usize, 0)
            .ok_or_else(invalid)?;
        if !tree
            .entries
            .windows(2)
            .all(|pair| pair[0].key <= pair[1].key)
        {
            return Err(invalid());
        }
        let rebuilt = Self::build(line, table, alias, expression, path)?;
        let spec = KeySpec {
            kind: rebuilt.spec.kind,
            width,
            decimals,
        };
        let expression = parse_index_expression(expression, line)?;
        let values = table
            .records
            .iter()
            .map(|record| key_value(line, &expression, table, alias, record))
            .collect::<Result<Vec<_>, _>>()?;
        if let Ok(expected) = entries(line, spec, &values) {
            let mut disk = tree.entries.clone();
            disk.sort_unstable_by(|left, right| {
                left.key
                    .cmp(&right.key)
                    .then(left.record.cmp(&right.record))
            });
            if disk == expected {
                return Ok((
                    Self {
                        spec,
                        entries: tree.entries,
                        ..rebuilt
                    },
                    false,
                ));
            }
        }
        Ok((rebuilt, true))
    }

    pub fn refresh(&self, line: usize, table: &Table, alias: &str) -> Result<Self, Error> {
        let mut new = Self::build(line, table, alias, &self.expression, self.path.clone())?;
        let spec = KeySpec {
            kind: self.spec.kind,
            width: self.spec.width.max(new.spec.width),
            decimals: self.spec.decimals.max(new.spec.decimals),
        };
        if (spec.width, spec.decimals) != (new.spec.width, new.spec.decimals) {
            let expr = parse_index_expression(&self.expression, line)?;
            let values = table
                .records
                .iter()
                .map(|record| key_value(line, &expr, table, alias, record))
                .collect::<Result<Vec<_>, _>>()?;
            new.entries = entries(line, spec, &values)?;
            new.spec = spec;
        }
        Ok(new)
    }

    pub fn seek(
        &self,
        line: usize,
        value: &Value,
        soft: bool,
    ) -> Result<impl Iterator<Item = (usize, bool)> + '_, Error> {
        let key = self.spec.encode(line, value, true)?;
        let prefix = self.spec.kind == KeyKind::Text;
        let first = self.entries.partition_point(|entry| entry.key < key);
        Ok(self.entries[first..]
            .iter()
            .map(move |entry| {
                let matched = if prefix {
                    entry.key.starts_with(&key)
                } else {
                    entry.key == key
                };
                (entry.record, matched)
            })
            .take_while(move |(_, matched)| soft || *matched))
    }

    pub fn stage(&self, line: usize) -> Result<Staged, Error> {
        let size = self.spec.width;
        let mut capacity = (PAGE - 2) / (size + 10) - 1;
        if capacity > 2 && capacity % 2 == 1 {
            capacity -= 1;
        }
        let mut bytes = vec![0; PAGE];
        let mut maxima = vec![capacity];
        while self.entries.len() > *maxima.last().unwrap() {
            maxima.push((maxima.last().unwrap() + 1) * (capacity + 1) - 1);
        }
        let root = write_page(&self.entries, &maxima, capacity, size, &mut bytes)
            .ok_or_else(|| Error::new(line, "NTX size limit exceeded"))?;
        put16(&mut bytes, 0, 6);
        put16(&mut bytes, 2, 1);
        put32(&mut bytes, 4, root);
        put16(&mut bytes, 12, size + 8);
        put16(&mut bytes, 14, size);
        put16(&mut bytes, 16, self.spec.decimals);
        put16(&mut bytes, 18, capacity);
        put16(&mut bytes, 20, capacity / 2);
        bytes[EXPRESSION_AT..EXPRESSION_AT + self.expression.len()]
            .copy_from_slice(self.expression.as_bytes());
        Staged::new(line, &self.path, &bytes)
    }
}

fn entries(line: usize, spec: KeySpec, values: &[Value]) -> Result<Vec<Entry>, Error> {
    if values.len().saturating_mul(spec.width + 10) > MAX_FILE {
        return Err(Error::new(line, "NTX size limit exceeded"));
    }
    let mut entries = values
        .iter()
        .enumerate()
        .map(|(record, value)| {
            Ok(Entry {
                key: spec.encode(line, value, false)?,
                record,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    entries.sort_unstable_by(|left, right| {
        left.key
            .cmp(&right.key)
            .then(left.record.cmp(&right.record))
    });
    Ok(entries)
}

fn key_value(
    line: usize,
    expr: &Expression,
    table: &Table,
    alias: &str,
    record: &[u8],
) -> Result<Value, Error> {
    let field = |name| {
        table
            .field(line, record, name)?
            .ok_or_else(|| Error::new(line, format!("unknown NTX field {name}")))
    };
    match expr {
        Expression::Variable(name) => field(name),
        Expression::Field(area, name) if area == alias || area == "FIELD" => field(name),
        Expression::Literal(value) => Ok(value.clone()),
        Expression::Negate(value) => match key_value(line, value, table, alias, record)? {
            Value::Integer(value) => integer(line, value.checked_neg()),
            Value::Decimal(value) => decimal(line, value.negate()),
            _ => Err(Error::new(line, "NTX minus requires a numeric value")),
        },
        Expression::Binary(operator, left, right) => {
            let left = key_value(line, left, table, alias, record)?;
            let right = key_value(line, right, table, alias, record)?;
            binary(line, *operator, &left, &right, false)
        }
        Expression::Call(name, args)
            if matches!(
                name.as_str(),
                "UPPER"
                    | "LOWER"
                    | "TRIM"
                    | "ALLTRIM"
                    | "PADR"
                    | "STR"
                    | "VAL"
                    | "DTOS"
                    | "STOD"
                    | "CTOD"
            ) =>
        {
            let values = args
                .iter()
                .map(|arg| match arg {
                    Argument::Value(expr) => key_value(line, expr, table, alias, record),
                    _ => Ok(Value::Nil),
                })
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(builtin) = Builtin::named(name) {
                builtin.execute(
                    line,
                    &values,
                    &mut Output::Batch(&mut io::sink()),
                    Default::default(),
                )
            } else {
                date_function(line, name, &values, Default::default())
            }
        }
        _ => Err(Error::new(line, "unsupported NTX key expression")),
    }
}

struct TreeReader<'a> {
    bytes: &'a [u8],
    width: usize,
    capacity: usize,
    visited: HashSet<usize>,
    entries: Vec<Entry>,
}

impl TreeReader<'_> {
    fn read_page(&mut self, address: usize, depth: usize) -> Option<()> {
        if address < PAGE
            || !address.is_multiple_of(PAGE)
            || depth >= 32
            || !self.visited.insert(address)
        {
            return None;
        }
        let page = self.bytes.get(address..address.checked_add(PAGE)?)?;
        let count = le16(page, 0) as usize;
        if count > self.capacity {
            return None;
        }
        let mut offsets = HashSet::new();
        let item_size = self.width + 8;
        let start = (self.capacity + 2) * 2;
        let mut has_child = None;
        for slot in 0..=count {
            let offset = le16(page, 2 + slot * 2) as usize;
            if offset < start
                || !(offset - start).is_multiple_of(item_size)
                || !offsets.insert(offset)
            {
                return None;
            }
            let item = page.get(offset..offset + item_size)?;
            let child = le32(item, 0) as usize;
            if has_child.is_some_and(|previous| previous != (child != 0)) {
                return None;
            }
            has_child = Some(child != 0);
            if child != 0 {
                self.read_page(child, depth + 1)?;
            }
            if slot < count {
                let record = (le32(item, 4) as usize).checked_sub(1)?;
                self.entries.push(Entry {
                    key: item[8..].to_vec(),
                    record,
                });
            }
        }
        Some(())
    }
}

fn write_page(
    entries: &[Entry],
    maxima: &[usize],
    capacity: usize,
    width: usize,
    bytes: &mut Vec<u8>,
) -> Option<usize> {
    let address = bytes.len();
    if address + PAGE > MAX_FILE {
        return None;
    }
    bytes.resize(address + PAGE, 0);
    let item_size = width + 8;
    for slot in 0..=capacity {
        put16(
            &mut bytes[address..],
            2 + slot * 2,
            (capacity + 2) * 2 + slot * item_size,
        );
    }
    let (count, child_count) = if maxima.len() == 1 {
        (entries.len(), 0)
    } else {
        let children = (entries.len() + 1).div_ceil(maxima[maxima.len() - 2] + 1);
        (children - 1, children)
    };
    put16(&mut bytes[address..], 0, count);
    let mut index = 0;
    for slot in 0..=count {
        let offset = address + (capacity + 2) * 2 + slot * item_size;
        let total = entries.len() - count;
        if let Some(length) = total.checked_div(child_count) {
            let length = length + usize::from(slot < total % child_count);
            let child = write_page(
                &entries[index..index + length],
                &maxima[..maxima.len() - 1],
                capacity,
                width,
                bytes,
            )?;
            put32(bytes, offset, child);
            index += length;
        }
        if slot < count {
            let entry = &entries[index];
            put32(bytes, offset + 4, entry.record + 1);
            bytes[offset + 8..offset + item_size].copy_from_slice(&entry.key);
            index += 1;
        }
    }
    Some(address)
}

fn put16(bytes: &mut [u8], offset: usize, value: usize) {
    bytes[offset..offset + 2].copy_from_slice(&(value as u16).to_le_bytes());
}

fn put32(bytes: &mut [u8], offset: usize, value: usize) {
    bytes[offset..offset + 4].copy_from_slice(&(value as u32).to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_pages_keep_every_key_in_order_across_three_levels() {
        let width = 256;
        let capacity = 2;
        let entries = (0..18)
            .map(|record| Entry {
                key: vec![record as u8; width],
                record,
            })
            .collect::<Vec<_>>();
        let mut bytes = vec![0; PAGE];
        let root = write_page(&entries, &[2, 8, 26], capacity, width, &mut bytes).unwrap();
        let mut tree = TreeReader {
            bytes: &bytes,
            width,
            capacity,
            visited: HashSet::new(),
            entries: Vec::new(),
        };
        assert_eq!(tree.read_page(root, 0), Some(()));
        assert_eq!(tree.entries.len(), entries.len());
        assert!(tree.entries == entries);
        assert!(tree.visited.len() > 3);
        assert_eq!(tree.read_page(root, 0), None);
    }
}
