use std::fs::{self, File, FileTimes};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Local};
use heritage_clipper::run_in;

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
        fs::create_dir_all(&root).unwrap();
        loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = root.join(format!("stage-7g-{}-{serial}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{error}"),
            }
        }
    }

    fn run(&self, source: &str) -> Vec<u8> {
        run(source, &self.0)
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        fs::write(self.0.join(name), bytes).unwrap();
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.0.join(name)).unwrap()
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn run(source: &str, directory: &Path) -> Vec<u8> {
    let mut output = Vec::new();
    run_in(source, directory, &mut output).unwrap();
    output
}

#[test]
fn binary_io_respects_byte_counts_cursor_origins_and_reference_buffers() {
    let workspace = Workspace::new();
    let output = workspace.run(
        r#"
LOCAL h := FCREATE("bytes.bin"), buffer := "0123456789"
?? h >= 0, FERROR()
? FWRITE(h, "A" + CHR(0) + CHR(218) + "Xignored", 4), FWRITE(h, "tail")
? FSEEK(h, 0, 2), FSEEK(h, -4, 1), FREADSTR(h, 8), FERROR()
? FSEEK(h, 0), FREADSTR(h, 4), FSEEK(h, 0, 1)
? FSEEK(h, 0), FREAD(h, @buffer, 8), LEN(buffer)
?? "[" + buffer + "]"
? FREAD(h, @buffer, 2), FERROR(), FREADSTR(h, 2) == ""
? FCLOSE(h), FERROR()
"#,
    );
    assert_eq!(
        output,
        b".T. 0\r\n4 4\r\n8 4 tail 0\r\n0 A 4\r\n0 8 10[A\0\xdaXtail89]\r\n0 0 .T.\r\n.T. 0"
    );
    assert_eq!(workspace.read("bytes.bin"), b"A\0\xdaXtail");
}

#[test]
fn partial_reads_preserve_the_buffer_tail_through_procedure_arguments() {
    let workspace = Workspace::new();
    workspace.write("short.bin", b"ab");
    assert_eq!(
        workspace.run(
            r#"
FUNCTION Main
LOCAL h := FOPEN("short.bin"), buffer := "xxxxx", copy := buffer
?? FREAD(h, buffer, 5), FERROR(), FSEEK(h, 0, 1)
? FREAD(h, @buffer, 6), FERROR(), FSEEK(h, 0, 1)
? Take(h, @buffer), FERROR(), buffer, copy
? FREAD(h, @buffer, 5), FERROR(), buffer, FCLOSE(h)
RETURN NIL

FUNCTION Take(h, buffer)
RETURN FREAD(h, @buffer, 5)
"#,
        ),
        b"0 87 0\r\n0 87 0\r\n2 0 abxxx xxxxx\r\n0 0 abxxx .T."
    );
}

#[test]
fn reports_dos_errors_and_resets_status_after_successful_low_level_operations() {
    let workspace = Workspace::new();
    workspace.write("seed.bin", b"data");
    assert_eq!(
        workspace.run(
            r#"
LOCAL h, buffer := SPACE(4)
?? FERROR(), FOPEN("absent.bin"), FERROR(), FERROR()
? LEN(DIRECTORY("absent.*")), CURDIR() == "", FERROR()
? FOPEN("absent/seed.bin"), FERROR()
? FOPEN("seed.bin", 9), FERROR()
? FREAD(-1, @buffer, 4), FERROR(), FREADSTR(98, 1) == "", FERROR()
? FWRITE(-1, "x"), FERROR(), FSEEK(99, 0), FERROR()
? FCLOSE(-1), FERROR(), FERASE("absent.bin"), FERROR()
h := FOPEN("seed.bin", 0)
? h >= 0, FERROR(), FWRITE(h, "x"), FERROR()
? FSEEK(h, -1), FERROR(), FSEEK(h, 0, 7), FERROR()
? FREADSTR(h, 65536) == "", FERROR(), FREADSTR(h, 4), FERROR()
? FCLOSE(h), FERROR(), FCLOSE(h), FERROR()
"#,
        ),
        b"0 -1 2 2\r\n0 .T. 2\r\n-1 3\r\n-1 87\r\n0 6 .T. 6\r\n0 6 -1 6\r\n.F. 6 -1 2\r\n.T. 0 0 5\r\n-1 25 -1 87\r\n.T. 87 data 0\r\n.T. 0 .F. 6"
    );
    assert_eq!(workspace.run("?? FERROR()"), b"0");
}

#[test]
fn open_modes_preserve_existing_bytes_and_create_truncates_existing_files() {
    let workspace = Workspace::new();
    workspace.write("seed.bin", b"abcde");
    assert_eq!(
        workspace.run(
            r#"
LOCAL h := FOPEN("seed.bin", 1)
?? h >= 0, FREADSTR(h, 1) == "", FERROR()
? FSEEK(h, 2), FWRITE(h, "XY", 99), FCLOSE(h)
h := FOPEN("seed.bin", 2)
? FREADSTR(h, 9)
? FSEEK(h, -1, 2), FWRITE(h, "ignored", 0), FERROR(), FSEEK(h, 0, 2)
? FCLOSE(h), FOPEN("new.bin", 1), FERROR()
"#,
        ),
        b".T. .T. 5\r\n2 2 .T.\r\nabXYe\r\n4 0 0 4\r\n.T. -1 2"
    );
    assert_eq!(workspace.read("seed.bin"), b"abXY");
    assert!(!workspace.0.join("new.bin").exists());
    assert_eq!(
        workspace.run(
            r#"
LOCAL h := FCREATE("seed.bin")
?? h >= 0, FSEEK(h, 0, 2), FREADSTR(h, 1) == "", FCLOSE(h)
"#,
        ),
        b".T. 0 .T. .T."
    );
    assert!(workspace.read("seed.bin").is_empty());
}

#[test]
fn handle_table_stops_at_its_limit_before_mutating_files_and_reuses_closed_slots() {
    let workspace = Workspace::new();
    workspace.write("seed.bin", b"seed");
    workspace.write("preserve.bin", b"preserve");
    assert_eq!(
        workspace.run(
            r#"
LOCAL handles := ARRAY(32), i, reused
FOR i := 1 TO LEN(handles)
    handles[i] := FOPEN("seed.bin")
NEXT
?? handles[1] >= 0, handles[32] >= 0, FERROR()
? FOPEN("seed.bin"), FERROR(), FCREATE("preserve.bin"), FERROR()
? FCREATE("new.bin"), FERROR(), FCLOSE(handles[17]), FERROR()
reused := FOPEN("seed.bin")
? reused == handles[17], FERROR(), FREADSTR(reused, 4)
"#,
        ),
        b".T. .T. 0\r\n-1 4 -1 4\r\n-1 4 .T. 0\r\n.T. 0 seed"
    );
    assert_eq!(workspace.read("preserve.bin"), b"preserve");
    assert!(!workspace.0.join("new.bin").exists());
    assert_eq!(workspace.run(r#"?? FOPEN("seed.bin") >= 0"#), b".T.");
}

#[test]
fn rename_and_erase_preserve_open_files_and_existing_destinations() {
    let workspace = Workspace::new();
    fs::create_dir(workspace.0.join("sub")).unwrap();
    workspace.write("source.bin", b"source");
    workspace.write("exists.bin", b"destination");
    assert_eq!(
        workspace.run(
            r#"
LOCAL h := FOPEN("source.bin")
?? FCREATE("source.bin"), FERROR(), FRENAME("source.bin", "moved.bin"), FERROR()
? FERASE("source.bin"), FERROR(), FCLOSE(h)
? FRENAME("source.bin", "exists.bin"), FERROR()
? FRENAME("source.bin", "missing/dest.bin"), FERROR()
? FRENAME("source.bin", "sub\moved.bin"), FERROR(), FOPEN("source.bin"), FERROR()
h := FOPEN("sub/moved.bin")
? FREADSTR(h, 6), FCLOSE(h), FERASE("sub\moved.bin"), FERROR()
? FERASE("sub"), FERROR(), FERASE("sub/moved.bin"), FERROR()
"#,
        ),
        b"-1 32 -1 32\r\n-1 32 .T.\r\n-1 5\r\n-1 3\r\n0 0 -1 2\r\nsource .T. 0 0\r\n-1 5 -1 2"
    );
    assert!(!workspace.0.join("source.bin").exists());
    assert!(!workspace.0.join("sub/moved.bin").exists());
    assert!(workspace.0.join("sub").is_dir());
    assert_eq!(workspace.read("exists.bin"), b"destination");
}

#[test]
fn rejects_absolute_paths_and_parent_components_in_all_path_operations() {
    let fixture = Workspace::new();
    fixture.write("outside.bin", b"protected");
    let work = fixture.0.join("work");
    fs::create_dir_all(work.join("sub")).unwrap();
    fs::write(work.join("local.bin"), b"local").unwrap();
    let absolute = fixture.0.join("outside.bin");
    let output = run(
        &format!(
            r#"
?? FOPEN("../outside.bin"), FERROR(), FOPEN("{absolute}"), FERROR()
? FCREATE("..\outside.bin"), FERROR(), FCREATE("../new.bin"), FERROR()
? FERASE("../outside.bin"), FERROR(), FERASE("sub/../local.bin"), FERROR()
? FRENAME("../outside.bin", "taken.bin"), FERROR()
? FRENAME("local.bin", "..\outside.bin"), FERROR()
? FOPEN("NUL"), FERROR(), FOPEN("C:local.bin"), FERROR()
? LEN(DIRECTORY("../*.bin", "DHS")), LEN(DIRECTORY("{absolute}"))
"#,
            absolute = absolute.display(),
        ),
        &work,
    );
    assert_eq!(
        output,
        b"-1 5 -1 5\r\n-1 5 -1 5\r\n-1 5 -1 5\r\n-1 5\r\n-1 5\r\n-1 5 -1 5\r\n0 0"
    );
    assert_eq!(fixture.read("outside.bin"), b"protected");
    assert_eq!(fixture.read("work/local.bin"), b"local");
    assert!(!fixture.0.join("new.bin").exists());
    assert!(!work.join("taken.bin").exists());
}

#[test]
fn rejects_hard_links_to_files_outside_the_workspace() {
    let fixture = Workspace::new();
    fixture.write("outside.bin", b"protected");
    let work = fixture.0.join("work");
    fs::create_dir(&work).unwrap();
    fs::hard_link(fixture.0.join("outside.bin"), work.join("linked.bin")).unwrap();
    assert_eq!(
        run(
            r#"
?? FOPEN("linked.bin"), FERROR(), FCREATE("linked.bin"), FERROR()
? FERASE("linked.bin"), FERROR(), FRENAME("linked.bin", "moved.bin"), FERROR()
? LEN(DIRECTORY("*.*", "DHS"))
"#,
            &work,
        ),
        b"-1 5 -1 5\r\n-1 5 -1 5\r\n0"
    );
    assert_eq!(fixture.read("outside.bin"), b"protected");
    assert_eq!(fixture.read("work/linked.bin"), b"protected");
    assert!(!work.join("moved.bin").exists());
}

#[cfg(unix)]
#[test]
fn rejects_symlinked_files_directories_and_rename_destinations() {
    use std::os::unix::fs::symlink;

    let fixture = Workspace::new();
    fixture.write("outside.bin", b"protected");
    let work = fixture.0.join("work");
    fs::create_dir(&work).unwrap();
    fs::write(work.join("local.bin"), b"local").unwrap();
    symlink("../outside.bin", work.join("linked.bin")).unwrap();
    symlink("../uncreated.bin", work.join("dangling.bin")).unwrap();
    symlink("..", work.join("linked-dir")).unwrap();
    assert_eq!(
        run(
            r#"
?? FOPEN("linked.bin"), FERROR(), FCREATE("linked.bin"), FERROR()
? FCREATE("dangling.bin"), FERROR(), FERASE("linked.bin"), FERROR()
? FRENAME("linked.bin", "moved.bin"), FERROR(), FRENAME("local.bin", "dangling.bin"), FERROR()
? FOPEN("linked-dir/outside.bin"), FCREATE("linked-dir/new.bin")
? FRENAME("local.bin", "linked-dir/moved.bin"), FERASE("linked-dir/outside.bin")
? LEN(DIRECTORY("linked-dir/*.*", "DHS")), LEN(DIRECTORY("*.*", "DHS"))
"#,
            &work,
        ),
        b"-1 5 -1 5\r\n-1 5 -1 5\r\n-1 5 -1 5\r\n-1 -1\r\n-1 -1\r\n0 1"
    );
    assert_eq!(fixture.read("outside.bin"), b"protected");
    assert_eq!(fixture.read("work/local.bin"), b"local");
    assert!(!fixture.0.join("new.bin").exists());
    assert!(!fixture.0.join("uncreated.bin").exists());
    assert!(!fixture.0.join("moved.bin").exists());
    assert!(work.join("dangling.bin").is_symlink());
}

#[test]
fn directory_returns_five_typed_columns_with_dos_wildcards() {
    let workspace = Workspace::new();
    workspace.write("Alpha.DBF", b"dbf");
    workspace.write("beta.PrG", b"program");
    workspace.write("PLAIN", b"plain");
    workspace.write(".hidden", b"hidden");
    fs::create_dir(workspace.0.join("sub")).unwrap();
    workspace.write("sub/item.dbf", b"item");

    let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_715_829_965);
    File::options()
        .write(true)
        .open(workspace.0.join("Alpha.DBF"))
        .unwrap()
        .set_times(FileTimes::new().set_modified(modified))
        .unwrap();
    let local = DateTime::<Local>::from(modified);

    let output = workspace.run(
        r#"
LOCAL files := DIRECTORY("*.DbF"), row := files[1], dirs := DIRECTORY("s?b", "d")
LOCAL nested := DIRECTORY("sub\*.DBF"), hidden := DIRECTORY(".h*", "h")
?? LEN(files), LEN(row), row[1], row[2], VALTYPE(row[3]), DTOS(row[3]), row[4], row[5]
? LEN(DIRECTORY("*.prg")), LEN(DIRECTORY("*.*")), LEN(DIRECTORY())
? LEN(DIRECTORY("plain.*")), LEN(DIRECTORY("*.dbf", "V")), LEN(DIRECTORY("no-match.*"))
? dirs[1][1], dirs[1][2], dirs[1][5], nested[1][1], nested[1][2]
? hidden[1][1], hidden[1][5], LEN(DIRECTORY("sub/"))
"#,
    );
    assert_eq!(
        output,
        format!(
            "1 5 Alpha.DBF 3 D {} A\r\n1 3 3\r\n1 0 0\r\nsub 0 D item.dbf 4\r\n.hidden HA 1",
            local.format("%Y%m%d %H:%M:%S"),
        )
        .as_bytes()
    );
}

#[test]
fn create_attributes_control_directory_visibility_and_read_only_reopens() {
    let workspace = Workspace::new();
    assert_eq!(
        workspace.run(
            r#"
LOCAL h := FCREATE("marked.bin", 7), found
?? h >= 0, FWRITE(h, "contents"), FCLOSE(h), FERROR()
? LEN(DIRECTORY("*.bin")), LEN(DIRECTORY("*.bin", "H")), LEN(DIRECTORY("*.bin", "S"))
found := DIRECTORY("*.bin", "HS")
? found[1][1], found[1][2], found[1][5]
? FRENAME("marked.bin", "moved.bin"), LEN(DIRECTORY("moved.bin", "HS"))
? FOPEN("moved.bin", 1), FERROR(), FCREATE("moved.bin"), FERROR()
? FERASE("moved.bin"), FERROR(), FCREATE("invalid.bin", 16), FERROR()
h := FOPEN("moved.bin")
? FREADSTR(h, 16), FCLOSE(h)
"#,
        ),
        b".T. 8 .T. 0\r\n0 0 0\r\nmarked.bin 8 RHSA\r\n0 1\r\n-1 5 -1 5\r\n-1 5 -1 87\r\ncontents .T."
    );
    assert!(
        workspace
            .0
            .join("moved.bin")
            .metadata()
            .unwrap()
            .permissions()
            .readonly()
    );
    assert!(!workspace.0.join("invalid.bin").exists());

    #[cfg(windows)]
    {
        let path = workspace.0.join("moved.bin");
        let mut permissions = path.metadata().unwrap().permissions();
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions).unwrap();
    }
}

#[test]
fn cli_scopes_io_to_the_program_directory_and_curdir_hides_host_paths() {
    let workspace = Workspace::new();
    fs::create_dir(workspace.0.join("program")).unwrap();
    workspace.write(
        "program/main.prg",
        br#"
LOCAL h := FCREATE("result.bin")
?? CURDIR() == "", CURDIR("C") == "", CURDIR("c:") == "", CURDIR("Z:") == ""
? FWRITE(h, "cli"), FCLOSE(h), LEN(DIRECTORY("*.bin"))
"#,
    );
    let output = Command::new(env!("CARGO_BIN_EXE_heritage-clipper"))
        .current_dir(&workspace.0)
        .args(["run", "program/main.prg"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    assert_eq!(output.stdout, b".T. .T. .T. .T.\r\n3 .T. 1");
    assert_eq!(workspace.read("program/result.bin"), b"cli");
    assert!(!workspace.0.join("result.bin").exists());
}
