//! Build and load standalone Heritage Clipper bundles.

use std::collections::HashSet;
use std::error::Error;
use std::fs::{self, File};
use std::io::{self, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use heritage_dos_console::{ConsoleBackend, ScreenBuffer};

use crate::dialect::{Program, parse, preprocessor};
use crate::{MAX_SOURCE_BYTES, runtime};

const PROGRAM: &str = "program.prg";
const MANIFEST: &str = "manifest.txt";
const HEADER: &str = "heritage-clipper-bundle 1\nprogram=program.prg\n";
const MAX_MANIFEST_BYTES: usize = 3 * 1024 * 1024;
const MAX_ASSET_BYTES: usize = 16 * 1024 * 1024;
const MAX_ASSETS: usize = 256;

/// The filename of the standalone launcher for the current platform.
pub const LAUNCHER: &str = if cfg!(windows) {
    "launch.exe"
} else {
    "launch"
};

/// Build a bundle using a copy of the current platform's Heritage Clipper executable.
pub fn build(
    source: &Path,
    destination: &Path,
    assets: &[PathBuf],
    executable: &Path,
) -> Result<(), Box<dyn Error>> {
    let directory = parent(source);
    let expanded = preprocessor::expand(&read_program(source)?, directory)?;
    parse(&expanded)?;
    let assets = prepare_assets(&directory.canonicalize()?, assets)?;
    let manifest = create_manifest(&expanded, &assets)?;
    let permissions = match fs::symlink_metadata(destination) {
        Ok(metadata) if metadata.is_dir() && fs::read_dir(destination)?.next().is_none() => {
            Some(metadata.permissions())
        }
        Ok(_) => return Err("bundle output must be absent or an empty directory".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let output_parent = parent(destination);
    fs::create_dir_all(output_parent)?;
    let staging = StagingDirectory::new(output_parent)?;
    let staged = staging.0.as_ref().unwrap();
    fs::write(staged.join(PROGRAM), expanded.text)?;
    fs::write(staged.join(MANIFEST), manifest)?;
    fs::copy(executable, staged.join(LAUNCHER))?;
    for asset in assets {
        let path = staged.join(asset.relative);
        fs::create_dir_all(parent(&path))?;
        let mut input = File::open(&asset.source)?.take(MAX_ASSET_BYTES as u64 + 1);
        if io::copy(&mut input, &mut File::create(path)?)? > MAX_ASSET_BYTES as u64 {
            return Err(format!(
                "{}: bundle asset size limit exceeded",
                asset.source.display()
            )
            .into());
        }
    }
    let existing = permissions.is_some();
    if let Some(permissions) = permissions {
        fs::set_permissions(staged, permissions)?;
    }
    staging.publish(destination, existing)?;
    Ok(())
}

/// A validated bundle with its own directory for data access.
pub struct Bundle {
    program: Program,
    directory: PathBuf,
}

impl Bundle {
    /// Read and validate a bundle's manifest and normalized program.
    pub fn open(directory: &Path) -> Result<Self, Box<dyn Error>> {
        let directory = directory.canonicalize()?;
        let manifest = read_text(&directory.join(MANIFEST), MAX_MANIFEST_BYTES)?;
        let (lines, assets) = manifest
            .strip_prefix(HEADER)
            .and_then(|data| data.strip_prefix("lines="))
            .and_then(|data| data.split_once('\n'))
            .ok_or("invalid or unsupported bundle manifest")?;
        if assets.lines().count() > MAX_ASSETS
            || !assets.lines().all(|asset| {
                asset
                    .strip_prefix("asset=")
                    .is_some_and(|path| valid_asset_name(path) && asset_extension(Path::new(path)))
            })
        {
            return Err("invalid bundle asset list".into());
        }
        let source = read_program(&directory.join(PROGRAM))?;
        let lines = lines
            .split_ascii_whitespace()
            .map(str::parse::<usize>)
            .collect::<Result<Vec<_>, _>>()?;
        if (lines.len() != source.split('\n').count() && !(lines.is_empty() && source.is_empty()))
            || lines
                .iter()
                .any(|&line| !(1..=MAX_SOURCE_BYTES).contains(&line))
        {
            return Err("invalid bundle source line map".into());
        }
        let program = parse(&preprocessor::Expanded {
            text: source,
            lines,
        })?;
        Ok(Self { program, directory })
    }

    /// Execute the prepared program in batch mode.
    pub fn run(&self, output: &mut impl Write) -> Result<(), crate::Error> {
        runtime::run(&self.program, &self.directory, output)
    }

    /// Execute the prepared program on an 80×25 console.
    pub fn run_console(
        &self,
        backend: &mut impl ConsoleBackend,
    ) -> Result<ScreenBuffer, crate::Error> {
        runtime::run_console(&self.program, &self.directory, backend, false)
    }
}

/// Read a regular program file within the interpreter's source size limit.
pub fn read_program(path: &Path) -> Result<String, Box<dyn Error>> {
    read_text(path, MAX_SOURCE_BYTES)
}

fn read_text(path: &Path, max: usize) -> Result<String, Box<dyn Error>> {
    if !fs::metadata(path)?.is_file() {
        return Err("expected a regular program or manifest file".into());
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err(if max == MAX_SOURCE_BYTES {
            "source size limit exceeded"
        } else {
            "bundle manifest size limit exceeded"
        }
        .into());
    }
    Ok(String::from_utf8(bytes)?)
}

fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

struct Asset {
    source: PathBuf,
    relative: String,
}

fn prepare_assets(root: &Path, assets: &[PathBuf]) -> Result<Vec<Asset>, Box<dyn Error>> {
    if assets.len() > MAX_ASSETS {
        return Err("bundle asset count limit exceeded".into());
    }
    let mut names = HashSet::new();
    assets
        .iter()
        .map(|path| {
            let source = match fs::metadata(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound && path.is_relative() => {
                    root.join(path)
                }
                _ => path.clone(),
            };
            let metadata =
                fs::metadata(&source).map_err(|error| format!("{}: {error}", source.display()))?;
            if !asset_extension(&source)
                || !metadata.is_file()
                || metadata.len() > MAX_ASSET_BYTES as u64
            {
                return Err(format!(
                    "{}: expected a regular .dbf, .dbt or .ntx file up to 16 MiB",
                    source.display()
                )
                .into());
            }
            let filename = source
                .file_name()
                .ok_or("expected a bundle asset filename")?;
            let directory = parent(&source).canonicalize()?;
            let relative = directory
                .strip_prefix(root)
                .unwrap_or(Path::new(""))
                .join(filename);
            let name = relative
                .iter()
                .map(|component| component.to_str().ok_or("bundle asset paths must be UTF-8"))
                .collect::<Result<Vec<_>, _>>()?
                .join("/");
            if !valid_asset_name(&name) || !names.insert(name.to_ascii_lowercase()) {
                return Err(format!("invalid or duplicate bundle asset path {name}").into());
            }
            Ok(Asset {
                source,
                relative: name,
            })
        })
        .collect()
}

fn valid_asset_name(path: &str) -> bool {
    let root = path.split('/').next().unwrap_or_default();
    !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
        && ![PROGRAM, MANIFEST, LAUNCHER]
            .iter()
            .any(|name| root.eq_ignore_ascii_case(name))
}

fn asset_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["dbf", "dbt", "ntx"]
                .iter()
                .any(|kind| ext.eq_ignore_ascii_case(kind))
        })
}

fn create_manifest(
    expanded: &preprocessor::Expanded,
    assets: &[Asset],
) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut manifest = HEADER.as_bytes().to_vec();
    write!(manifest, "lines=")?;
    for line in &expanded.lines {
        write!(manifest, "{line} ")?;
    }
    writeln!(manifest)?;
    for asset in assets {
        writeln!(manifest, "asset={}", asset.relative)?;
    }
    if manifest.len() > MAX_MANIFEST_BYTES {
        return Err("bundle manifest size limit exceeded".into());
    }
    Ok(manifest)
}

struct StagingDirectory(Option<PathBuf>);

impl StagingDirectory {
    fn new(parent: &Path) -> io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let mut builder = fs::DirBuilder::new();
        builder.recursive(false);
        #[cfg(unix)]
        builder.mode(0o700);
        loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(
                ".heritage-clipper-bundle-{}-{serial}",
                std::process::id()
            ));
            match builder.create(&path) {
                Ok(()) => return Ok(Self(Some(path))),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }

    fn publish(mut self, destination: &Path, existing: bool) -> io::Result<()> {
        if existing {
            fs::remove_dir(destination)?;
        }
        if let Err(error) = fs::rename(self.0.as_ref().unwrap(), destination) {
            if existing {
                let _ = fs::create_dir(destination);
            }
            return Err(error);
        }
        self.0 = None;
        Ok(())
    }
}

impl Drop for StagingDirectory {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = fs::remove_dir_all(path);
        }
    }
}
