use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use xbase_core::records::RecordArea;

use super::super::date::Date;
use super::super::{Decimal, MAX_TEXT_BYTES, Value};
use crate::Error;

const HEADER: usize = 32;
const DESCRIPTOR: usize = 32;
const BLOCK: usize = 512;
const MAX_RECORDS: usize = 100_000;
const MAX_CHARACTER_WIDTH: usize = 64_000;
pub(super) const MAX_FILE: usize = 16 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct Table {
    pub path: PathBuf,
    pub records: Vec<Vec<u8>>,
    header: Vec<u8>,
    pub(super) fields: Vec<Field>,
    width: usize,
    eof_marker: bool,
    memo_path: PathBuf,
    memo: Option<Vec<u8>>,
}

#[derive(Clone)]
pub(super) struct Field {
    pub name: String,
    pub kind: u8,
    pub start: usize,
    pub length: usize,
    pub decimals: usize,
}

impl Field {
    pub fn bytes<'a>(&self, record: &'a [u8]) -> &'a [u8] {
        &record[self.start..self.start + self.length]
    }

    pub fn valid_width(kind: u8, length: usize, decimals: usize) -> bool {
        match kind {
            b'C' => (1..=MAX_CHARACTER_WIDTH).contains(&length) && decimals == 0,
            b'N' | b'F' => {
                length <= u8::MAX as usize
                    && length > decimals
                    && decimals <= 18
                    && (decimals == 0 || length > decimals + 1)
            }
            b'D' => length == 8 && decimals == 0,
            b'L' => length == 1 && decimals == 0,
            b'M' => length == 10 && decimals == 0,
            _ => false,
        }
    }
}

impl Table {
    pub fn open(line: usize, path: PathBuf) -> Result<Self, Error> {
        let bytes = read(line, &path)?;
        let invalid = || Error::new(line, format!("invalid DBF layout in {}", path.display()));
        let Some(fixed) = bytes.get(..HEADER) else {
            return Err(invalid());
        };
        if !matches!(fixed[0], 0x03 | 0x83) {
            return Err(Error::new(line, "DBFNTX requires DBF version 0x03 or 0x83"));
        }
        let count = le32(fixed, 4) as usize;
        if count > MAX_RECORDS {
            return Err(Error::new(line, "DBF record limit exceeded"));
        }
        let header_len = le16(fixed, 8) as usize;
        let width = le16(fixed, 10) as usize;
        let header = bytes
            .get(..header_len)
            .filter(|header| header.len() > HEADER && header[header.len() - 1] == 0x0d)
            .ok_or_else(invalid)?;
        let descriptors = &header[HEADER..header_len - 1];
        if descriptors.is_empty() || !descriptors.len().is_multiple_of(DESCRIPTOR) {
            return Err(invalid());
        }
        let descriptors = descriptors.as_chunks::<DESCRIPTOR>().0;
        // Some DBF writers leave the character field decimal byte unused.
        // Use extended widths when they account for the declared record size.
        let extended_width = 1 + descriptors
            .iter()
            .map(|descriptor| {
                if descriptor[11] == b'C' {
                    le16(descriptor, 16) as usize
                } else {
                    descriptor[16] as usize
                }
            })
            .sum::<usize>();
        let mut fields: Vec<Field> = Vec::new();
        let mut start = 1;
        for descriptor in descriptors {
            let name_end = descriptor[..11]
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(11);
            let name = str::from_utf8(&descriptor[..name_end])
                .map_err(|_| invalid())?
                .trim_ascii()
                .to_ascii_uppercase();
            let kind = descriptor[11];
            if !matches!(kind, b'C' | b'N' | b'F' | b'D' | b'L' | b'M') {
                return Err(Error::new(
                    line,
                    format!("unsupported DBF field type {}", char::from(kind)),
                ));
            }
            let (length, decimals) = match kind {
                b'C' if extended_width == width => (le16(descriptor, 16) as usize, 0),
                b'N' | b'F' => (descriptor[16] as usize, descriptor[17] as usize),
                _ => (descriptor[16] as usize, 0),
            };
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                || !Field::valid_width(kind, length, decimals)
                || fields.iter().any(|field| field.name == name)
            {
                return Err(invalid());
            }
            fields.push(Field {
                name,
                kind,
                start,
                length,
                decimals,
            });
            start += length;
        }
        if start != width {
            return Err(invalid());
        }
        let data = &bytes[header_len..];
        let payload_len = width.checked_mul(count).ok_or_else(invalid)?;
        let (payload, eof_marker) = match data.get(payload_len..) {
            Some([]) => (data, false),
            Some([0x1a]) => (&data[..payload_len], true),
            _ => return Err(invalid()),
        };
        let records = RecordArea::new(payload, width, count)
            .map_err(|error| Error::new(line, error.to_string()))?
            .iter()
            .map(|record| {
                if matches!(record[0], b' ' | b'*') {
                    Ok(record.to_vec())
                } else {
                    Err(invalid())
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let memo_path = with_extension(&path, "dbt");
        let memo = if fields.iter().any(|field| field.kind == b'M')
            && memo_path
                .try_exists()
                .map_err(|error| io_error(line, &memo_path, error))?
        {
            let memo = read(line, &memo_path)?;
            if memo.len() < BLOCK || !memo.len().is_multiple_of(BLOCK) {
                return Err(Error::new(line, "invalid 512-byte DBT block layout"));
            }
            Some(memo)
        } else {
            None
        };
        Ok(Self {
            path,
            records,
            header: header.to_vec(),
            fields,
            width,
            eof_marker,
            memo_path,
            memo,
        })
    }

    pub fn create(line: usize, path: PathBuf, mut fields: Vec<Field>) -> Result<(), Error> {
        let header_len = HEADER + fields.len() * DESCRIPTOR + 1;
        let width = 1 + fields.iter().map(|field| field.length).sum::<usize>();
        let (Ok(header_size), Ok(record_size)) = (u16::try_from(header_len), u16::try_from(width))
        else {
            return Err(Error::new(line, "DBF schema exceeds the layout limits"));
        };
        let mut header = vec![0; header_len];
        let mut offset = 1;
        for (field, descriptor) in fields.iter_mut().zip(
            header[HEADER..header_len - 1]
                .as_chunks_mut::<DESCRIPTOR>()
                .0,
        ) {
            field.start = offset;
            descriptor[..field.name.len()].copy_from_slice(field.name.as_bytes());
            descriptor[11] = field.kind;
            descriptor[12..16].copy_from_slice(&(offset as u32).to_le_bytes());
            if field.kind == b'C' {
                descriptor[16..18].copy_from_slice(&(field.length as u16).to_le_bytes());
            } else {
                descriptor[16] = field.length as u8;
                descriptor[17] = field.decimals as u8;
            }
            offset += field.length;
        }
        header[8..10].copy_from_slice(&header_size.to_le_bytes());
        header[10..12].copy_from_slice(&record_size.to_le_bytes());
        header[header_len - 1] = 0x0d;
        let _lock = Self::lock_path(line, &path)?;
        let memo_path = with_extension(&path, "dbt");
        let memo = output_memo(line, &memo_path, &fields)?;
        header[0] = if memo.is_some() { 0x83 } else { 0x03 };
        let table = Self {
            path,
            records: Vec::new(),
            header,
            fields,
            width,
            eof_marker: true,
            memo_path,
            memo,
        };
        let (dbf, memo) = table.stage_copy(line)?;
        if let Some(memo) = memo {
            memo.commit(line)?;
        }
        dbf.commit(line)
    }

    pub fn blank(&self) -> Vec<u8> {
        vec![b' '; self.width]
    }

    pub fn empty_copy(&self, line: usize, path: &Path) -> Result<Self, Error> {
        let memo_path = with_extension(path, "dbt");
        let memo = output_memo(line, &memo_path, &self.fields)?;
        Ok(Self {
            memo_path,
            memo,
            ..self.empty_records(path)
        })
    }

    pub fn empty_records(&self, path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            records: Vec::new(),
            header: self.header.clone(),
            fields: self.fields.clone(),
            width: self.width,
            eof_marker: self.eof_marker,
            memo_path: path.with_extension("dbt"),
            memo: None,
        }
    }

    pub fn append_record(
        &mut self,
        line: usize,
        source: &Self,
        record: usize,
        fields: &[(usize, usize)],
    ) -> Result<(), Error> {
        let row = self.append(line)?;
        let original = &source.records[record];
        self.records[row][0] = original[0];
        for &(target, from) in fields {
            let field = &self.fields[target];
            let from = &source.fields[from];
            if field.kind != b'M' && field.length == from.length && field.decimals == from.decimals
            {
                let at = field.start;
                self.records[row][at..at + field.length].copy_from_slice(from.bytes(original));
            } else {
                let value = source.read_field(line, original, from)?;
                self.write_field(line, row, &field.clone(), &value)?;
            }
        }
        Ok(())
    }

    pub fn import_fields(&self, line: usize, source: &Self) -> Result<Vec<(usize, usize)>, Error> {
        let mut fields = Vec::new();
        for (target, field) in self.fields.iter().enumerate() {
            let Some((index, from)) = source
                .fields
                .iter()
                .enumerate()
                .find(|(_, from)| from.name == field.name)
            else {
                continue;
            };
            if field.kind != from.kind
                && !matches!((field.kind, from.kind), (b'N', b'F') | (b'F', b'N'))
            {
                return Err(Error::new(
                    line,
                    format!("incompatible import field {}", field.name),
                ));
            }
            fields.push((target, index));
        }
        Ok(fields)
    }

    pub fn browse_columns(&self) -> Vec<(String, usize)> {
        self.fields
            .iter()
            .map(|field| (field.name.clone(), field.length))
            .collect()
    }

    pub fn append(&mut self, line: usize) -> Result<usize, Error> {
        if self.records.len() >= MAX_RECORDS
            || self.header.len() + (self.records.len() + 1) * self.width + 1 > MAX_FILE
        {
            return Err(Error::new(line, "DBF size limit exceeded"));
        }
        let index = self.records.len();
        self.records.push(self.blank());
        Ok(index)
    }

    pub fn field(&self, line: usize, record: &[u8], name: &str) -> Result<Option<Value>, Error> {
        self.fields
            .iter()
            .find(|field| field.name == name)
            .map(|field| self.read_field(line, record, field))
            .transpose()
    }

    pub fn read_field(&self, line: usize, record: &[u8], field: &Field) -> Result<Value, Error> {
        let bytes = field.bytes(record);
        let invalid = || Error::new(line, format!("invalid value for DBF field {}", field.name));
        let value = match field.kind {
            b'C' => Value::Text(Rc::from(bytes)),
            b'N' | b'F' => {
                let value = bytes.trim_ascii();
                if field.decimals == 0
                    && (value.is_empty()
                        || str::from_utf8(value).is_ok_and(|text| text.parse::<i64>().is_ok()))
                {
                    Value::Integer(if value.is_empty() {
                        0
                    } else {
                        str::from_utf8(value).unwrap().parse().unwrap()
                    })
                } else if value.is_empty() {
                    Value::Decimal(
                        Decimal::parse(&format!("0.{:0<width$}", "", width = field.decimals))
                            .unwrap(),
                    )
                } else {
                    Value::Decimal(
                        str::from_utf8(value)
                            .ok()
                            .and_then(Decimal::parse)
                            .ok_or_else(invalid)?,
                    )
                }
            }
            b'D' => Value::Date(Date::from_dbf(bytes).ok_or_else(invalid)?),
            b'L' => match bytes[0].to_ascii_uppercase() {
                b'T' | b'Y' => Value::Logical(true),
                b'F' | b'N' | b'?' | b' ' => Value::Logical(false),
                _ => return Err(invalid()),
            },
            b'M' => Value::Memo(Rc::from(self.memo_value(line, bytes)?)),
            _ => unreachable!(),
        };
        Ok(value)
    }

    pub fn replace(
        &mut self,
        line: usize,
        record: usize,
        name: &str,
        value: &Value,
    ) -> Result<(), Error> {
        let field = self
            .fields
            .iter()
            .find(|field| field.name == name)
            .cloned()
            .ok_or_else(|| Error::new(line, format!("unknown DBF field {name}")))?;
        self.write_field(line, record, &field, value)
    }

    pub fn write_field(
        &mut self,
        line: usize,
        record: usize,
        field: &Field,
        value: &Value,
    ) -> Result<(), Error> {
        let name = &field.name;
        let bad_type = || Error::new(line, format!("incompatible value for DBF field {name}"));
        let mut storage = vec![b' '; field.length];
        match (field.kind, value) {
            (b'C', Value::Text(value) | Value::Memo(value)) => {
                let length = value.len().min(field.length);
                storage[..length].copy_from_slice(&value[..length]);
            }
            (b'N' | b'F', value) => {
                let numeric = value.numeric().ok_or_else(bad_type)?;
                let formatted = numeric.fixed(field.decimals);
                let start = field.length.checked_sub(formatted.len()).ok_or_else(|| {
                    Error::new(line, format!("numeric overflow in DBF field {name}"))
                })?;
                storage[start..].copy_from_slice(formatted.as_bytes());
            }
            (b'D', Value::Date(value)) => storage.copy_from_slice(&value.dbf()),
            (b'L', Value::Logical(value)) => storage[0] = if *value { b'T' } else { b'F' },
            (b'M', Value::Text(value) | Value::Memo(value)) => {
                if self.memo_value(
                    line,
                    &self.records[record][field.start..field.start + field.length],
                )? == value.as_ref()
                {
                    return Ok(());
                }
                if !value.is_empty() {
                    let block = self.append_memo(line, value)?.to_string();
                    storage[field.length - block.len()..].copy_from_slice(block.as_bytes());
                }
            }
            _ => return Err(bad_type()),
        }
        self.records[record][field.start..field.start + field.length].copy_from_slice(&storage);
        Ok(())
    }

    fn memo_value(&self, line: usize, pointer: &[u8]) -> Result<&[u8], Error> {
        let pointer = pointer.trim_ascii();
        if pointer.is_empty() || pointer.iter().all(|byte| *byte == b'0') {
            return Ok(b"");
        }
        let invalid = || Error::new(line, "invalid DBT memo pointer or terminator");
        let block = str::from_utf8(pointer)
            .ok()
            .and_then(|text| text.parse::<usize>().ok())
            .and_then(|block| block.checked_mul(BLOCK))
            .filter(|start| *start >= BLOCK)
            .ok_or_else(invalid)?;
        let bytes = self
            .memo
            .as_deref()
            .and_then(|memo| memo.get(block..))
            .ok_or_else(invalid)?;
        let end = bytes
            .windows(2)
            .take(MAX_TEXT_BYTES + 1)
            .position(|pair| pair == [0x1a, 0x1a])
            .ok_or_else(invalid)?;
        Ok(&bytes[..end])
    }

    fn append_memo(&mut self, line: usize, value: &[u8]) -> Result<usize, Error> {
        if value.len() > MAX_TEXT_BYTES
            || value.ends_with(&[0x1a])
            || value.windows(2).any(|pair| pair == [0x1a, 0x1a])
        {
            return Err(Error::new(
                line,
                "DBT memo exceeds the limit or contains a terminator byte",
            ));
        }
        let memo = self.memo.get_or_insert_with(|| vec![0; BLOCK]);
        let start = memo.len();
        let end = (start + value.len() + 2).next_multiple_of(BLOCK);
        if end > MAX_FILE {
            return Err(Error::new(line, "DBT size limit exceeded"));
        }
        memo.extend_from_slice(value);
        memo.extend_from_slice(&[0x1a, 0x1a]);
        memo.resize(end, 0);
        memo[..4].copy_from_slice(&((end / BLOCK) as u32).to_le_bytes());
        Ok(start / BLOCK)
    }

    fn image(&self) -> Vec<u8> {
        let mut bytes = self.header.clone();
        bytes[4..8].copy_from_slice(&(self.records.len() as u32).to_le_bytes());
        bytes.extend(self.records.iter().flatten());
        if self.eof_marker {
            bytes.push(0x1a);
        }
        bytes
    }

    pub fn lock_unchanged(&self, line: usize) -> Result<TableLock, Error> {
        let guard = Self::lock_path(line, &self.path)?;
        if read(line, &self.path)? != self.image()
            || self
                .memo
                .as_ref()
                .is_some_and(|memo| !read(line, &self.memo_path).is_ok_and(|bytes| bytes == *memo))
            || self.memo.is_none()
                && self.fields.iter().any(|field| field.kind == b'M')
                && self
                    .memo_path
                    .try_exists()
                    .map_err(|error| io_error(line, &self.memo_path, error))?
        {
            return Err(Error::new(
                line,
                "table changed on disk; reopen it before writing",
            ));
        }
        Ok(guard)
    }

    pub fn lock_path(line: usize, path: &Path) -> Result<TableLock, Error> {
        // The lock stays on a stable inode while the table is atomically replaced.
        let lock = path.with_extension("dbf.lock");
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock)
            .map_err(|error| io_error(line, &lock, error))?;
        file.try_lock().map_err(|error| {
            Error::new(line, format!("could not lock {}: {error}", path.display()))
        })?;
        Ok(TableLock(file))
    }

    pub fn stage(&self, line: usize, previous: &Self) -> Result<(Staged, Option<Staged>), Error> {
        self.stage_with_memo(line, self.memo != previous.memo)
    }

    pub fn stage_copy(&self, line: usize) -> Result<(Staged, Option<Staged>), Error> {
        self.stage_with_memo(line, self.memo.is_some())
    }

    pub fn zap(&mut self) {
        self.records.clear();
        if let Some(memo) = &mut self.memo {
            memo.truncate(BLOCK);
            memo[..4].copy_from_slice(&1_u32.to_le_bytes());
        }
    }

    pub fn memo_shrank(&self, previous: &Self) -> bool {
        self.memo.as_ref().map_or(0, Vec::len) < previous.memo.as_ref().map_or(0, Vec::len)
    }

    fn stage_with_memo(
        &self,
        line: usize,
        changed: bool,
    ) -> Result<(Staged, Option<Staged>), Error> {
        let dbf = Staged::new(line, &self.path, &self.image())?;
        let memo = changed
            .then(|| Staged::new(line, &self.memo_path, self.memo.as_deref().unwrap()))
            .transpose()?;
        Ok((dbf, memo))
    }
}

fn output_memo(line: usize, path: &Path, fields: &[Field]) -> Result<Option<Vec<u8>>, Error> {
    if !fields.iter().any(|field| field.kind == b'M') {
        return Ok(None);
    }
    // Retain existing blocks until the replacement DBF has been committed.
    let mut memo = if path
        .try_exists()
        .map_err(|error| io_error(line, path, error))?
    {
        let bytes = read(line, path)?;
        if bytes.len() < BLOCK || !bytes.len().is_multiple_of(BLOCK) {
            return Err(Error::new(line, "invalid 512-byte DBT block layout"));
        }
        bytes
    } else {
        vec![0; BLOCK]
    };
    let blocks = (memo.len() / BLOCK) as u32;
    memo[..4].copy_from_slice(&blocks.to_le_bytes());
    Ok(Some(memo))
}

pub(super) struct TableLock(File);

impl Drop for TableLock {
    fn drop(&mut self) {
        // A subprocess can briefly inherit the descriptor before exec.
        let _ = self.0.unlock();
    }
}

pub(super) fn with_extension(path: &Path, extension: &str) -> PathBuf {
    let lower = path.with_extension(extension);
    let upper = path.with_extension(extension.to_ascii_uppercase());
    if !lower.exists() && upper.exists() {
        upper
    } else {
        lower
    }
}

pub(super) fn read(line: usize, path: &Path) -> Result<Vec<u8>, Error> {
    let open = || -> io::Result<Vec<u8>> {
        if !fs::metadata(path)?.is_file() {
            return Err(io::Error::other("expected a regular file"));
        }
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_FILE as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_FILE {
            return Err(io::Error::other("file size limit exceeded"));
        }
        Ok(bytes)
    };
    open().map_err(|error| io_error(line, path, error))
}

pub(super) fn le16(buffer: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(buffer[at..at + 2].try_into().unwrap())
}

pub(super) fn le32(buffer: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(buffer[at..at + 4].try_into().unwrap())
}

fn io_error(line: usize, path: &Path, error: io::Error) -> Error {
    Error::new(line, format!("{}: {error}", path.display()))
}

pub(super) struct Staged {
    temporary: PathBuf,
    destination: PathBuf,
}

impl Staged {
    pub fn new(line: usize, destination: &Path, bytes: &[u8]) -> Result<Self, Error> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = destination.parent().unwrap_or_else(|| Path::new("."));
        let permissions = match fs::metadata(destination) {
            Ok(metadata) if metadata.is_file() => Some(metadata.permissions()),
            Ok(_) => {
                return Err(Error::new(
                    line,
                    format!("{}: expected a regular data file", destination.display()),
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(io_error(line, destination, error)),
        };
        loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let temporary = parent.join(format!(
                ".heritage-clipper-{}-{serial}.tmp",
                std::process::id()
            ));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
            {
                Ok(mut file) => {
                    let staged = Self {
                        temporary,
                        destination: destination.to_owned(),
                    };
                    if let Some(permissions) = permissions {
                        file.set_permissions(permissions)
                            .map_err(|error| io_error(line, destination, error))?;
                    }
                    file.write_all(bytes)
                        .and_then(|()| file.sync_all())
                        .map_err(|error| io_error(line, destination, error))?;
                    return Ok(staged);
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(io_error(line, destination, error)),
            }
        }
    }

    pub fn commit(self, line: usize) -> Result<(), Error> {
        fs::rename(&self.temporary, &self.destination)
            .map_err(|error| io_error(line, &self.destination, error))?;
        #[cfg(unix)]
        if let Some(parent) = self.destination.parent() {
            File::open(parent)
                .and_then(|file| file.sync_all())
                .map_err(|error| io_error(line, &self.destination, error))?;
        }
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.temporary);
    }
}
