use std::io::{self, ErrorKind};
use std::path::Path;

use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, File, Metadata, OpenOptions};
use heritage_dos_console::{CodePage, decode_byte, encode_char};

use super::{Access, DosError, DosResult};

pub(super) const READ_ONLY: u8 = 0x01;
pub(super) const HIDDEN: u8 = 0x02;
pub(super) const SYSTEM: u8 = 0x04;
pub(super) const DIRECTORY: u8 = 0x10;
pub(super) const ARCHIVE: u8 = 0x20;

pub(super) type FileId = (u64, u64);

pub(super) fn file_id(metadata: &Metadata) -> FileId {
    (metadata.dev(), metadata.ino())
}

pub(super) struct Workspace {
    root: DosResult<Dir>,
}

impl Workspace {
    pub(super) fn new(directory: &Path) -> Self {
        let directory = if directory.as_os_str().is_empty() {
            Path::new(".")
        } else {
            directory
        };
        Self {
            root: Dir::open_ambient_dir(directory, cap_std::ambient_authority())
                .map_err(directory_error),
        }
    }

    pub(super) fn target(&self, name: &[u8]) -> DosResult<Target> {
        let (parent, name) = split(name)?;
        if !valid_name(name, false) {
            return Err(DosError::AccessDenied);
        }
        Ok(Target {
            parent: self.directory(parent)?,
            name: decode(name),
        })
    }

    pub(super) fn search<'a>(&self, spec: &'a [u8]) -> DosResult<(Dir, &'a [u8])> {
        let (parent, pattern) = split(spec)?;
        let pattern = if pattern.is_empty() { b"*.*" } else { pattern };
        if !valid_name(pattern, true) {
            return Err(DosError::AccessDenied);
        }
        Ok((self.directory(parent)?, pattern))
    }

    fn directory(&self, path: &[u8]) -> DosResult<Dir> {
        let root = self.root.as_ref().map_err(|&error| error)?;
        let mut dir = root.try_clone().map_err(DosError::io)?;
        for part in path.split(|&byte| separator(byte)) {
            if part.is_empty() || part == b"." {
                continue;
            }
            if !valid_name(part, false) {
                return Err(DosError::AccessDenied);
            }
            let name = decode(part);
            dir = dir.open_dir_nofollow(&name).map_err(directory_error)?;
        }
        Ok(dir)
    }
}

fn directory_error(error: io::Error) -> DosError {
    match error.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => DosError::PathNotFound,
        _ => DosError::io(error),
    }
}

pub(super) struct Target {
    parent: Dir,
    name: String,
}

impl Target {
    pub(super) fn metadata(&self) -> DosResult<Metadata> {
        let metadata = self
            .parent
            .symlink_metadata(&self.name)
            .map_err(DosError::io)?;
        regular_file(&metadata)?;
        Ok(metadata)
    }

    pub(super) fn open(&self, access: Access, create: bool) -> DosResult<File> {
        let mut options = OpenOptions::new();
        options
            .follow(FollowSymlinks::No)
            .read(access != Access::Write)
            .write(access != Access::Read)
            .create(create);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            use rustix::fs::OFlags;
            // An entry replaced by a FIFO between metadata and open must not block.
            options.custom_flags(OFlags::NONBLOCK.bits() as i32);
        }
        self.parent
            .open_with(&self.name, &options)
            .map_err(DosError::io)
    }

    pub(super) fn erase(&self) -> DosResult<()> {
        self.parent.remove_file(&self.name).map_err(DosError::io)
    }

    pub(super) fn rename(&self, destination: &Self) -> DosResult<()> {
        match destination.parent.symlink_metadata(&destination.name) {
            Ok(_) => return Err(DosError::AccessDenied),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(DosError::io(error)),
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            use rustix::fs::{RenameFlags, renameat_with};
            renameat_with(
                &self.parent,
                self.name.as_str(),
                &destination.parent,
                destination.name.as_str(),
                RenameFlags::NOREPLACE,
            )
            .map_err(|error| DosError::io(error.into()))
        }
        #[cfg(windows)]
        {
            // cap-std holds both parent directories open without delete sharing.
            // Resolve their paths from those handles for the Windows move call.
            let source_path = self.windows_path()?;
            let destination_path = destination.windows_path()?;
            let source = source_path.to_str().ok_or(DosError::AccessDenied)?;
            let destination = destination_path.to_str().ok_or(DosError::AccessDenied)?;
            winsafe::MoveFileEx(
                source,
                Some(destination),
                winsafe::co::MOVEFILE::WRITE_THROUGH,
            )
            .map_err(|error| DosError::io(io::Error::from_raw_os_error(error.raw() as i32)))
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        {
            self.parent
                .rename(&self.name, &destination.parent, &destination.name)
                .map_err(DosError::io)
        }
    }

    #[cfg(windows)]
    fn windows_path(&self) -> DosResult<std::path::PathBuf> {
        let directory = self
            .parent
            .try_clone()
            .map_err(DosError::io)?
            .into_std_file();
        let path = winx::file::get_file_path(&directory).map_err(DosError::io)?;
        Ok(path.join(&self.name))
    }
}

pub(super) fn regular_file(metadata: &Metadata) -> DosResult<()> {
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(DosError::AccessDenied);
    }
    Ok(())
}

pub(super) fn host_attributes(metadata: &Metadata, name: &[u8]) -> u8 {
    let mut attributes = if metadata.is_dir() {
        DIRECTORY
    } else {
        ARCHIVE
    };
    if metadata.permissions().readonly() {
        attributes |= READ_ONLY;
    }
    if name.starts_with(b".") {
        attributes |= HIDDEN;
    }
    attributes
}

pub(super) fn encode_name(name: &str) -> Option<Vec<u8>> {
    let bytes = name
        .chars()
        .map(|ch| encode_char(CodePage::Cp437, ch))
        .collect::<Option<Vec<_>>>()?;
    valid_name(&bytes, false).then_some(bytes)
}

fn decode(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&byte| decode_byte(CodePage::Cp437, byte))
        .collect()
}

fn separator(byte: u8) -> bool {
    matches!(byte, b'/' | b'\\')
}

fn split(path: &[u8]) -> DosResult<(&[u8], &[u8])> {
    if path.len() > 4096 || path.first().is_some_and(|&byte| separator(byte)) {
        return Err(DosError::AccessDenied);
    }
    Ok(path
        .iter()
        .rposition(|&byte| separator(byte))
        .map_or((&[], path), |index| (&path[..index], &path[index + 1..])))
}

fn valid_name(name: &[u8], pattern: bool) -> bool {
    if name.is_empty()
        || name.len() > 255
        || matches!(name, b"." | b"..")
        || (!pattern && name.ends_with(b"."))
        || name.ends_with(b" ")
        || name.iter().any(|&byte| {
            matches!(
                byte,
                0..=31 | b':' | b'<' | b'>' | b'"' | b'|' | b'/' | b'\\'
            ) || (!pattern && matches!(byte, b'*' | b'?'))
        })
    {
        return false;
    }
    // DOS device names also have special meanings under Windows path resolution.
    let stem = name.split(|&byte| byte == b'.').next().unwrap();
    let stem = stem.trim_ascii_end().to_ascii_uppercase();
    !matches!(
        stem.as_slice(),
        b"CON" | b"PRN" | b"AUX" | b"NUL" | b"CONIN$" | b"CONOUT$"
    ) && !matches!(
        &stem[..],
        [b'C', b'O', b'M', b'1'..=b'9' | 0xfd] | [b'L', b'P', b'T', b'1'..=b'9' | 0xfd]
    )
}

#[cfg(test)]
mod tests {
    use super::{DosError, split, valid_name};

    #[test]
    fn restricts_dos_path_components_before_host_resolution() {
        for path in [b"/file".as_slice(), b"\\file", b"\\\\host\\share"] {
            assert_eq!(split(path), Err(DosError::AccessDenied));
        }
        assert_eq!(
            split(b"dir\\sub/file"),
            Ok((b"dir\\sub".as_slice(), b"file".as_slice()))
        );
        for name in [
            b"..".as_slice(),
            b"NUL.txt",
            b"com1",
            b"C:foo",
            b"a\0b",
            b"foo.",
            b"foo ",
        ] {
            assert!(!valid_name(name, false), "{name:?}");
        }
        assert!(!valid_name(b"*.dbf", false));
        assert!(valid_name(b"*.dbf", true));
        assert!(valid_name(b"notes.dbf", false));
    }
}
