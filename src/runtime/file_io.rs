use std::collections::HashMap;
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::rc::Rc;

use cap_std::fs::File;
use chrono::{DateTime, Datelike, Local};

use super::date::Date;
use super::language::arity;
use super::picture::change_case;
use super::{Runtime, Slot, Value, number, text};
use crate::Error;

mod workspace;

use workspace::{
    ARCHIVE, DIRECTORY, FileId, HIDDEN, READ_ONLY, SYSTEM, Workspace, encode_name, file_id,
    host_attributes, regular_file,
};

const MAX_HANDLES: usize = 32;
const MAX_READ_BYTES: usize = u16::MAX as usize;
const MAX_DIRECTORY_ROWS: usize = 4096;
const MAX_DIRECTORY_SCAN: usize = 65_536;

type DosResult<T> = Result<T, DosError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DosError {
    FileNotFound = 2,
    PathNotFound = 3,
    TooManyFiles = 4,
    AccessDenied = 5,
    InvalidHandle = 6,
    OutOfMemory = 8,
    CrossDevice = 17,
    WriteProtected = 19,
    Seek = 25,
    Write = 29,
    Read = 30,
    Sharing = 32,
    InvalidParameter = 87,
    DiskFull = 112,
}

impl DosError {
    fn io(error: io::Error) -> Self {
        Self::from_io(error, Self::AccessDenied)
    }

    fn from_io(error: io::Error, fallback: Self) -> Self {
        #[cfg(unix)]
        if let Some(raw) = error.raw_os_error() {
            let errno = rustix::io::Errno::from_raw_os_error(raw);
            if matches!(errno, rustix::io::Errno::MFILE | rustix::io::Errno::NFILE) {
                return Self::TooManyFiles;
            }
            if errno == rustix::io::Errno::BADF {
                return Self::InvalidHandle;
            }
        }
        #[cfg(windows)]
        match error.raw_os_error() {
            Some(4) => return Self::TooManyFiles,
            Some(6) => return Self::InvalidHandle,
            Some(32) => return Self::Sharing,
            _ => {}
        }
        match error.kind() {
            ErrorKind::NotFound => Self::FileNotFound,
            ErrorKind::NotADirectory => Self::PathNotFound,
            ErrorKind::PermissionDenied | ErrorKind::AlreadyExists | ErrorKind::IsADirectory => {
                Self::AccessDenied
            }
            ErrorKind::ReadOnlyFilesystem => Self::WriteProtected,
            ErrorKind::OutOfMemory => Self::OutOfMemory,
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Self::DiskFull,
            ErrorKind::CrossesDevices => Self::CrossDevice,
            ErrorKind::InvalidInput => Self::InvalidParameter,
            _ => fallback,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Read,
    Write,
    ReadWrite,
}

struct Handle {
    file: File,
    id: FileId,
    access: Access,
    make_read_only: bool,
}

impl Handle {
    fn close(&mut self) -> DosResult<()> {
        if self.make_read_only {
            let metadata = self.file.metadata().map_err(DosError::io)?;
            regular_file(&metadata)?;
            let mut permissions = metadata.permissions();
            permissions.set_readonly(true);
            self.file
                .set_permissions(permissions)
                .map_err(DosError::io)?;
            self.make_read_only = false;
        }
        if self.access != Access::Read {
            self.file
                .sync_all()
                .map_err(|error| DosError::from_io(error, DosError::Write))?;
        }
        Ok(())
    }
}

pub(super) struct Files {
    workspace: Workspace,
    handles: [Option<Handle>; MAX_HANDLES],
    special_attributes: HashMap<FileId, u8>,
    error: i64,
}

impl Files {
    pub(super) fn new(directory: &Path) -> Self {
        Self {
            workspace: Workspace::new(directory),
            handles: std::array::from_fn(|_| None),
            special_attributes: HashMap::new(),
            error: 0,
        }
    }

    fn status<T>(&mut self, result: DosResult<T>, failure: T) -> T {
        match result {
            Ok(value) => {
                self.error = 0;
                value
            }
            Err(error) => {
                self.error = error as i64;
                failure
            }
        }
    }

    fn set_integer(&mut self, result: DosResult<i64>, failure: i64) -> Value {
        Value::Integer(self.status(result, failure))
    }

    fn file_is_open(&self, id: FileId) -> bool {
        self.handles.iter().flatten().any(|handle| handle.id == id)
    }

    fn open(&mut self, name: &[u8], access: Access, attributes: Option<u8>) -> DosResult<i64> {
        let index = self
            .handles
            .iter()
            .position(Option::is_none)
            .ok_or(DosError::TooManyFiles)?;
        let target = self.workspace.target(name)?;
        let create = attributes.is_some();
        match target.metadata() {
            Ok(metadata) if access != Access::Read && metadata.permissions().readonly() => {
                return Err(DosError::AccessDenied);
            }
            Ok(metadata) if create && self.file_is_open(file_id(&metadata)) => {
                return Err(DosError::Sharing);
            }
            Ok(_) => {}
            Err(DosError::FileNotFound) if create => {}
            Err(error) => return Err(error),
        }
        let file = target.open(access, create)?;
        let metadata = file.metadata().map_err(DosError::io)?;
        regular_file(&metadata)?;
        let id = file_id(&metadata);
        if access != Access::Read && metadata.permissions().readonly() {
            return Err(DosError::AccessDenied);
        }
        if let Some(attributes) = attributes {
            if self.file_is_open(id) {
                return Err(DosError::Sharing);
            }
            file.set_len(0)
                .map_err(|error| DosError::from_io(error, DosError::Write))?;
            let special = attributes & (HIDDEN | SYSTEM);
            if special == 0 {
                self.special_attributes.remove(&id);
            } else {
                self.special_attributes.insert(id, special);
            }
        }
        self.handles[index] = Some(Handle {
            file,
            id,
            access,
            make_read_only: attributes.is_some_and(|attr| attr & READ_ONLY != 0),
        });
        Ok(index as i64)
    }

    fn handle_slot(&mut self, handle: i64) -> DosResult<&mut Option<Handle>> {
        usize::try_from(handle)
            .ok()
            .and_then(|handle| self.handles.get_mut(handle))
            .ok_or(DosError::InvalidHandle)
    }

    fn handle(&mut self, handle: i64) -> DosResult<&mut Handle> {
        self.handle_slot(handle)?
            .as_mut()
            .ok_or(DosError::InvalidHandle)
    }

    fn close(&mut self, handle: i64) -> DosResult<bool> {
        let mut handle = self
            .handle_slot(handle)?
            .take()
            .ok_or(DosError::InvalidHandle)?;
        handle.close()?;
        Ok(true)
    }

    fn read(&mut self, handle: i64, buffer: &mut [u8]) -> DosResult<usize> {
        let handle = self.handle(handle)?;
        if handle.access == Access::Write {
            return Err(DosError::AccessDenied);
        }
        regular_file(&handle.file.metadata().map_err(DosError::io)?)?;
        retry_interrupted(|| handle.file.read(buffer))
            .map_err(|error| DosError::from_io(error, DosError::Read))
    }

    fn write(&mut self, handle: i64, bytes: &[u8]) -> DosResult<i64> {
        let handle = self.handle(handle)?;
        if handle.access == Access::Read {
            return Err(DosError::AccessDenied);
        }
        regular_file(&handle.file.metadata().map_err(DosError::io)?)?;
        let written = if bytes.is_empty() {
            // A zero-byte DOS write truncates or extends the file at the cursor.
            handle
                .file
                .stream_position()
                .and_then(|position| handle.file.set_len(position))
                .map_err(|error| DosError::from_io(error, DosError::Write))?;
            0
        } else {
            retry_interrupted(|| handle.file.write(bytes))
                .map_err(|error| DosError::from_io(error, DosError::Write))?
        };
        Ok(written as i64)
    }

    fn seek(&mut self, handle: i64, offset: i64, origin: i64) -> DosResult<i64> {
        let file = &mut self.handle(handle)?.file;
        let current = match origin {
            0 => 0,
            1 => file.stream_position().map_err(|_| DosError::Seek)?,
            2 => file.metadata().map_err(|_| DosError::Seek)?.len(),
            _ => return Err(DosError::InvalidParameter),
        };
        let position = i64::try_from(current)
            .ok()
            .and_then(|base| base.checked_add(offset))
            .filter(|&position| position >= 0)
            .ok_or(DosError::Seek)?;
        file.seek(SeekFrom::Start(position as u64))
            .map_err(|_| DosError::Seek)?;
        Ok(position)
    }

    fn erase(&mut self, name: &[u8]) -> DosResult<i64> {
        let target = self.workspace.target(name)?;
        let metadata = target.metadata()?;
        let id = file_id(&metadata);
        if self.file_is_open(id) {
            return Err(DosError::Sharing);
        }
        if metadata.permissions().readonly() {
            return Err(DosError::AccessDenied);
        }
        target.erase()?;
        self.special_attributes.remove(&id);
        Ok(0)
    }

    fn rename(&self, from: &[u8], to: &[u8]) -> DosResult<i64> {
        let source = self.workspace.target(from)?;
        let destination = self.workspace.target(to)?;
        if self.file_is_open(file_id(&source.metadata()?)) {
            return Err(DosError::Sharing);
        }
        source.rename(&destination)?;
        Ok(0)
    }

    fn directory(&self, specification: &[u8], attributes: &[u8]) -> DosResult<Vec<DirectoryEntry>> {
        let (directory, pattern) = self.workspace.search(specification)?;
        if attributes
            .iter()
            .any(|&attr| attr.eq_ignore_ascii_case(&b'V'))
        {
            return Ok(Vec::new());
        }
        let include = attributes.iter().fold(0, |flags, attr| {
            flags
                | match attr.to_ascii_uppercase() {
                    b'H' => HIDDEN,
                    b'S' => SYSTEM,
                    b'D' => DIRECTORY,
                    _ => 0,
                }
        });
        let mut rows = Vec::new();
        for (index, entry) in directory.entries().map_err(DosError::io)?.enumerate() {
            if index == MAX_DIRECTORY_SCAN {
                return Err(DosError::OutOfMemory);
            }
            let entry = entry.map_err(DosError::io)?;
            let filename = entry.file_name();
            let Some(name) = filename.to_str().and_then(encode_name) else {
                continue;
            };
            if !wildcard(pattern, &name) {
                continue;
            }
            // Keep metadata resolution under the same directory capability.
            let Ok(metadata) = directory.symlink_metadata(filename) else {
                continue;
            };
            if !metadata.is_dir() && regular_file(&metadata).is_err() {
                continue;
            }
            let mut flags = host_attributes(&metadata, &name);
            flags |= self
                .special_attributes
                .get(&file_id(&metadata))
                .copied()
                .unwrap_or(0);
            if flags & (HIDDEN | SYSTEM | DIRECTORY) & !include != 0 {
                continue;
            }
            if rows.len() == MAX_DIRECTORY_ROWS {
                return Err(DosError::OutOfMemory);
            }
            let (date, time) = metadata
                .modified()
                .ok()
                .map(|modified| {
                    let timestamp = DateTime::<Local>::from(modified.into_std());
                    let date = u16::try_from(timestamp.year()).ok().and_then(|year| {
                        Date::from_parts(year, timestamp.month() as u16, timestamp.day() as u16)
                    });
                    (
                        date.unwrap_or_default(),
                        timestamp.format("%H:%M:%S").to_string(),
                    )
                })
                .unwrap_or_default();
            let attributes = [
                (READ_ONLY, b'R'),
                (HIDDEN, b'H'),
                (SYSTEM, b'S'),
                (DIRECTORY, b'D'),
                (ARCHIVE, b'A'),
            ]
            .into_iter()
            .filter_map(|(bit, byte)| (flags & bit != 0).then_some(byte))
            .collect();
            rows.push(DirectoryEntry {
                name,
                size: if metadata.is_dir() {
                    0
                } else {
                    metadata.len() as i64
                },
                date,
                time,
                attributes,
            });
        }
        rows.sort_unstable_by(|left, right| left.name.cmp(&right.name));
        Ok(rows)
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        for handle in self.handles.iter_mut().flatten() {
            let _ = handle.close();
        }
    }
}

struct DirectoryEntry {
    name: Vec<u8>,
    size: i64,
    date: Date,
    time: String,
    attributes: Vec<u8>,
}

#[derive(Clone, Copy)]
pub(super) enum FileFunction {
    Create,
    Open,
    Read,
    ReadStr,
    Write,
    Seek,
    Close,
    Error,
    Erase,
    Rename,
    Directory,
    CurrentDirectory,
}

impl FileFunction {
    pub(super) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "FCREATE" => Self::Create,
            "FOPEN" => Self::Open,
            "FREAD" => Self::Read,
            "FREADSTR" => Self::ReadStr,
            "FWRITE" => Self::Write,
            "FSEEK" => Self::Seek,
            "FCLOSE" => Self::Close,
            "FERROR" => Self::Error,
            "FERASE" => Self::Erase,
            "FRENAME" => Self::Rename,
            "DIRECTORY" => Self::Directory,
            "CURDIR" => Self::CurrentDirectory,
            _ => return None,
        })
    }

    fn arity(self) -> (usize, usize) {
        match self {
            Self::Error => (0, 0),
            Self::CurrentDirectory => (0, 1),
            Self::Directory => (0, 2),
            Self::Close | Self::Erase => (1, 1),
            Self::Create | Self::Open => (1, 2),
            Self::ReadStr | Self::Rename => (2, 2),
            Self::Seek | Self::Write => (2, 3),
            Self::Read => (3, 3),
        }
    }
}

impl Runtime<'_, '_, '_> {
    pub(super) fn file_function(
        &mut self,
        line: usize,
        function: FileFunction,
        args: &[Value],
        buffer: Option<&Slot>,
    ) -> Result<Value, Error> {
        use FileFunction::*;
        let (minimum, maximum) = function.arity();
        arity(line, args, minimum, maximum)?;
        let optional = |index| args.get(index).filter(|value| !matches!(value, Value::Nil));
        let num = |index: usize| number(line, &args[index]);
        let string = |index: usize| text(line, &args[index]);
        let optional_number =
            |index, default| optional(index).map_or(Ok(default), |value| number(line, value));
        let optional_text = |index| optional(index).map_or(Ok(&[][..]), |value| text(line, value));
        let files = &mut self.files;
        Ok(match function {
            Create => {
                let name = string(0)?;
                let attributes = optional_number(1, 0)?;
                let allowed = i64::from(READ_ONLY | HIDDEN | SYSTEM | ARCHIVE);
                let result = if attributes & !allowed == 0 {
                    files.open(name, Access::ReadWrite, Some(attributes as u8))
                } else {
                    Err(DosError::InvalidParameter)
                };
                files.set_integer(result, -1)
            }
            Open => {
                let name = string(0)?;
                let result = match optional_number(1, 0)? {
                    0 => files.open(name, Access::Read, None),
                    1 => files.open(name, Access::Write, None),
                    2 => files.open(name, Access::ReadWrite, None),
                    _ => Err(DosError::InvalidParameter),
                };
                files.set_integer(result, -1)
            }
            Read => {
                let handle = num(0)?;
                let source = string(1)?;
                let count = num(2)?;
                let result = match (buffer, byte_count(count, source.len().min(MAX_READ_BYTES))) {
                    (Some(slot), Ok(count)) => {
                        let mut bytes = vec![0; count];
                        files.read(handle, &mut bytes).map(|read| {
                            if read > 0 {
                                bytes.truncate(read);
                                bytes.extend_from_slice(&source[read..]);
                                *slot.borrow_mut() = characters(bytes);
                            }
                            read as i64
                        })
                    }
                    _ => Err(DosError::InvalidParameter),
                };
                files.set_integer(result, 0)
            }
            ReadStr => {
                let handle = num(0)?;
                let count = num(1)?;
                let result = byte_count(count, MAX_READ_BYTES).and_then(|count| {
                    let mut bytes = vec![0; count];
                    let read = files.read(handle, &mut bytes)?;
                    bytes.truncate(read);
                    if let Some(nul) = bytes.iter().position(|&byte| byte == 0) {
                        bytes.truncate(nul);
                    }
                    Ok(bytes)
                });
                characters(files.status(result, Vec::new()))
            }
            Write => {
                let handle = num(0)?;
                let source = string(1)?;
                let count = optional_number(2, source.len() as i64)?;
                let result = usize::try_from(count)
                    .map_err(|_| DosError::InvalidParameter)
                    .and_then(|count| files.write(handle, &source[..count.min(source.len())]));
                files.set_integer(result, 0)
            }
            Seek => {
                let result = files.seek(num(0)?, num(1)?, optional_number(2, 0)?);
                files.set_integer(result, -1)
            }
            Close => {
                let result = files.close(num(0)?);
                Value::Logical(files.status(result, false))
            }
            Error => Value::Integer(files.error),
            Erase => {
                let result = files.erase(string(0)?);
                files.set_integer(result, -1)
            }
            Rename => {
                let result = files.rename(string(0)?, string(1)?);
                files.set_integer(result, -1)
            }
            Directory => {
                let entries = files.directory(optional_text(0)?, optional_text(1)?);
                let mut rows = Vec::new();
                match entries {
                    Ok(entries) => {
                        for entry in entries {
                            rows.push(self.new_array(
                                line,
                                vec![
                                    characters(entry.name),
                                    Value::Integer(entry.size),
                                    Value::Date(entry.date),
                                    characters(entry.time.as_bytes()),
                                    characters(entry.attributes),
                                ],
                            )?);
                        }
                    }
                    Err(DosError::OutOfMemory) => {
                        return Err(crate::Error::new(line, "directory size limit exceeded"));
                    }
                    Err(_) => {}
                }
                self.new_array(line, rows)?
            }
            CurrentDirectory => {
                optional_text(0)?;
                // The supplied workspace is the root of the interpreter's virtual drive.
                characters([])
            }
        })
    }
}

fn characters(bytes: impl Into<Rc<[u8]>>) -> Value {
    Value::Text(bytes.into())
}

fn retry_interrupted<T>(mut operation: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    loop {
        match operation() {
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            result => return result,
        }
    }
}

fn byte_count(count: i64, maximum: usize) -> DosResult<usize> {
    usize::try_from(count)
        .ok()
        .filter(|&count| count <= maximum)
        .ok_or(DosError::InvalidParameter)
}

fn wildcard(pattern: &[u8], name: &[u8]) -> bool {
    if pattern == b"*.*" {
        return true;
    }
    let pattern = if name.contains(&b'.') {
        pattern
    } else {
        pattern
            .strip_suffix(b".*")
            .or_else(|| pattern.strip_suffix(b"."))
            .unwrap_or(pattern)
    };
    let (mut needle, mut byte) = (0, 0);
    let mut retry = None;
    while byte < name.len() {
        match pattern.get(needle) {
            Some(b'*') => {
                needle += 1;
                retry = Some((needle, byte));
            }
            Some(&prefix)
                if prefix == b'?' || change_case(prefix, true) == change_case(name[byte], true) =>
            {
                needle += 1;
                byte += 1;
            }
            _ => {
                let Some((after_star, previous)) = retry else {
                    return false;
                };
                needle = after_star;
                byte = previous + 1;
                retry = Some((needle, byte));
            }
        }
    }
    pattern[needle..].iter().all(|&byte| byte == b'*')
}

#[cfg(test)]
mod tests {
    use super::wildcard;

    #[test]
    fn wildcard_matches_oem_case_and_optional_extensions() {
        for (pattern, name) in [
            (b"*.*".as_slice(), b"plain".as_slice()),
            (b"PLAIN.*", b"plain"),
            (b"*.", b"plain"),
            (b"AB?*.DBF", b"abc-123.dbf"),
            (b"*a*ab", b"aaaaab"),
            (b"\x90?.PRG", b"\x82x.prg"),
        ] {
            assert!(wildcard(pattern, name), "{pattern:?} with {name:?}");
        }
        for (pattern, name) in [
            (b"*.dbf".as_slice(), b"plain".as_slice()),
            (b"*.", b"plain.dbf"),
            (b"AB?.PRG", b"Ab.Prg"),
            (b"AB*.PRG", b"Aab.Prg"),
        ] {
            assert!(!wildcard(pattern, name), "{pattern:?} with {name:?}");
        }
    }
}
