use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use heritage_clipper::{bundle::LAUNCHER, debug_console_in, run_console_in, run_in};
use heritage_dos_console::{
    ConsoleBackend, HeadlessBackend, KeyCode, KeyEvent, ScreenBuffer, parse_scripted_keys,
};

const CLI: &str = env!("CARGO_BIN_EXE_heritage-clipper");
const CUSTOMERS: &[u8] = include_bytes!("../examples/customers.dbf");

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("clipper-stage-3d-{}-{serial}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{error}"),
            }
        }
    }

    fn write(&self, name: &str, content: impl AsRef<[u8]>) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn batch(&self, source: &str) -> Vec<u8> {
        batch_in(source, &self.0)
    }

    fn cli(&self, args: &[&str]) -> Output {
        Command::new(CLI)
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap()
    }

    fn console(&self, source: &str, keys: &str) -> (ScreenBuffer, HeadlessBackend) {
        let mut backend = scripted(keys);
        let screen = run_console_in(source, &self.0, &mut backend).unwrap();
        (screen, backend)
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn batch_in(source: &str, directory: &Path) -> Vec<u8> {
    let mut bytes = Vec::new();
    run_in(source, directory, &mut bytes).unwrap();
    bytes
}

fn scripted(keys: &str) -> HeadlessBackend {
    HeadlessBackend::with_keys(parse_scripted_keys(keys).unwrap())
}

fn stdout(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    output.stdout
}

fn empty_note_table() -> Vec<u8> {
    let mut bytes = vec![0; 66];
    bytes[0] = 0x03;
    bytes[8..10].copy_from_slice(&65_u16.to_le_bytes());
    bytes[10..12].copy_from_slice(&11_u16.to_le_bytes());
    bytes[32..36].copy_from_slice(b"NOTE");
    bytes[43] = b'M';
    bytes[44] = 1;
    bytes[48] = 10;
    bytes[64] = 0x0d;
    bytes[65] = 0x1a;
    bytes
}

#[test]
fn bundle_preprocesses_and_runs_with_assets_from_an_unrelated_directory() {
    let workspace = Workspace::new();
    workspace.write("src/main.prg", "#include \"rules/main.ch\"\nUSE tables/notes\nSET INDEX TO tables/lookup\nSEEK 7\nSHOW TWICE(3), FOUND(), NOTE\n");
    workspace.write(
        "src/rules/main.ch",
        "#include \"print.ch\"\n#translate TWICE(<x>) => (<x> * 2)\n",
    );
    workspace.write(
        "src/rules/print.ch",
        "#command SHOW <values,...> => ? <values>\n",
    );
    workspace.write("src/tables/notes.dbf", empty_note_table());
    assert!(batch_in(
        "USE tables/notes\nAPPEND BLANK\nREPLACE NOTE WITH 'Packed memo'\nINDEX ON 7 TO tables/lookup",
        &workspace.0.join("src")
    ).is_empty());
    fs::create_dir(workspace.0.join("bundle")).unwrap();
    stdout(workspace.cli(&[
        "build",
        "src/main.prg",
        "--asset",
        "src/tables/notes.dbf",
        "--output",
        "bundle",
        "--asset",
        "tables/notes.dbt",
        "--asset",
        "src/tables/lookup.ntx",
    ]));
    let bundle = workspace.0.join("bundle");
    let manifest = fs::read_to_string(bundle.join("manifest.txt")).unwrap();
    assert!(manifest.starts_with("heritage-clipper-bundle 1\n"));
    assert!(manifest.contains("asset=tables/notes.dbt"));
    let normalized = fs::read_to_string(bundle.join("program.prg")).unwrap();
    assert!(!normalized.contains("#include"));
    assert!(!normalized.contains("TWICE"));
    fs::remove_dir_all(workspace.0.join("src")).unwrap();
    let isolated = Workspace::new();
    assert_eq!(
        stdout(isolated.cli(&["run-bundle", bundle.to_str().unwrap()])),
        b"\r\n6 .T. Packed memo"
    );
    assert_eq!(
        stdout(
            Command::new(bundle.join(LAUNCHER))
                .env("PATH", "")
                .current_dir(&isolated.0)
                .output()
                .unwrap()
        ),
        b"\r\n6 .T. Packed memo"
    );
}

#[test]
fn bundle_and_launcher_accept_headless_input_after_relocation() {
    let workspace = Workspace::new();
    workspace.write("main.prg", "@ 1, 2 SAY INKEY(0)\n");
    workspace.write("keys.txt", "TEXT:H\n");
    stdout(workspace.cli(&["build", "main.prg", "--output", "built"]));
    fs::remove_file(workspace.0.join("main.prg")).unwrap();
    fs::rename(workspace.0.join("built"), workspace.0.join("moved")).unwrap();
    let via_cli = stdout(workspace.cli(&["run-bundle", "--headless-keys", "keys.txt", "moved"]));
    let via_launcher = stdout(
        Command::new(workspace.0.join("moved").join(LAUNCHER))
            .args(["--headless-keys", "keys.txt"])
            .current_dir(&workspace.0)
            .output()
            .unwrap(),
    );
    assert_eq!(via_cli, via_launcher);
    assert!(
        String::from_utf8(via_cli)
            .unwrap()
            .lines()
            .nth(1)
            .unwrap()
            .starts_with("  72")
    );
}

#[test]
fn bundle_reports_original_lines_and_rejects_invalid_or_occupied_output() {
    let workspace = Workspace::new();
    workspace.write("bad.prg", "#define FLAG\n#ifdef FLAG\n? (\n#endif\n");
    let result = workspace.cli(&["build", "bad.prg", "--output", "bad"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("line 3:"));
    assert!(!workspace.0.join("bad").exists());
    workspace.write(
        "main.prg",
        "#define FLAG\n#ifdef FLAG\n? Missing()\n#endif\n",
    );
    workspace.write("occupied/keep", "keep");
    let result = workspace.cli(&["build", "main.prg", "--output", "occupied"]);
    assert!(!result.status.success());
    assert_eq!(
        fs::read(workspace.0.join("occupied/keep")).unwrap(),
        b"keep"
    );
    stdout(workspace.cli(&["build", "main.prg", "--output", "valid"]));
    let result = workspace.cli(&["run-bundle", "valid"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("line 3: unknown procedure MISSING"));
    workspace.write("valid/manifest.txt", "heritage-clipper-bundle 0\n");
    let result = workspace.cli(&["run-bundle", "valid"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("unsupported bundle manifest"));
}

#[test]
fn switches_controlling_orders_and_persists_writes_to_every_attached_index() {
    let workspace = Workspace::new();
    workspace.write("customers.dbf", CUSTOMERS);
    assert_eq!(
        workspace.batch(
            r#"
USE customers
INDEX ON NAME TO names
INDEX ON CITY TO cities
SET INDEX TO names, "cities.ntx"
GO TOP
? RECNO(), ALLTRIM(NAME)
SET ORDER TO 2
SKIP
? RECNO(), ALLTRIM(CITY)
GO BOTTOM
? RECNO()
SET ORDER TO 0
GO TOP
? RECNO()
APPEND BLANK
REPLACE NAME WITH "Aaron", CITY WITH "Zurich"
SET ORDER TO 1
SEEK "Aaron"
? FOUND(), RECNO()
SET ORDER TO 2
SEEK "Zurich"
? FOUND(), RECNO()
SET INDEX TO
GO BOTTOM
? RECCOUNT(), RECNO()
"#
        ),
        b"\r\n2 Ada Lovelace\r\n3 New York\r\n1\r\n1\r\n.T. 4\r\n.T. 4\r\n4 4"
    );
    let names = fs::read(workspace.0.join("names.ntx")).unwrap();
    let cities = fs::read(workspace.0.join("cities.ntx")).unwrap();
    assert_eq!(
        workspace.batch(
            r#"
USE customers
SET INDEX TO cities, names
SEEK "Zurich"
?? RECNO()
SET ORDER TO 2
SEEK "Aaron"
? RECNO()
"#
        ),
        b"4\r\n4"
    );
    assert_eq!(fs::read(workspace.0.join("names.ntx")).unwrap(), names);
    assert_eq!(fs::read(workspace.0.join("cities.ntx")).unwrap(), cities);
    let error = run_in(
        "USE customers\nSET ORDER TO 1",
        &workspace.0,
        &mut Vec::new(),
    )
    .unwrap_err();
    assert!(error.message.contains("order number out of range"));
}

#[test]
fn an_obstructed_second_index_leaves_the_table_and_first_index_unchanged() {
    struct Obstruct(PathBuf);

    impl ConsoleBackend for Obstruct {
        fn present(&mut self, _: &ScreenBuffer) -> std::io::Result<()> {
            Ok(())
        }

        fn read_key(&mut self, _: Option<Duration>) -> std::io::Result<Option<KeyEvent>> {
            fs::remove_file(&self.0)?;
            fs::create_dir(&self.0)?;
            Ok(Some(KeyEvent::key(KeyCode::Enter)))
        }
    }

    let workspace = Workspace::new();
    workspace.write("customers.dbf", CUSTOMERS);
    workspace.batch("USE customers\nINDEX ON NAME TO names\nINDEX ON CITY TO cities");
    let names = fs::read(workspace.0.join("names.ntx")).unwrap();
    let error = run_console_in(
        "USE customers\nSET INDEX TO names, cities\nINKEY(0)\nREPLACE NAME WITH 'Changed'",
        &workspace.0,
        &mut Obstruct(workspace.0.join("cities.ntx")),
    )
    .unwrap_err();
    assert!(error.message.contains("cities.ntx"));
    assert_eq!(fs::read(workspace.0.join("names.ntx")).unwrap(), names);
    assert_eq!(
        fs::read(workspace.0.join("customers.dbf")).unwrap(),
        CUSTOMERS
    );
}

#[test]
fn indexed_relations_follow_parent_navigation_and_propagate_eof() {
    let workspace = Workspace::new();
    for file in ["parent.dbf", "child.dbf", "grand.dbf"] {
        workspace.write(file, CUSTOMERS);
    }
    assert_eq!(workspace.batch(r#"
USE grand NEW
USE child NEW
INDEX ON NAME TO child_names
INDEX ON CITY TO child_cities
SET INDEX TO child_names, child_cities
SET ORDER TO 2
GO 3
DELETE
SET DELETED ON
SET RELATION TO RECNO() INTO grand
USE parent NEW
INDEX ON NAME TO parent_names
SET RELATION TO ALLTRIM(CITY) INTO child
GO TOP
? ALLTRIM(child->NAME), ALLTRIM(grand->NAME), ALIAS()
SKIP
SELECT child
? EOF(), FOUND()
SELECT grand
? EOF()
SELECT parent
GO BOTTOM
? ALLTRIM(child->NAME)
GO 2
? ALLTRIM(child->NAME)
SEEK "Lin"
? ALLTRIM(child->NAME)
SEEK "Missing"
SELECT child
? EOF()
SELECT parent
GO TOP
SET RELATION TO
GO BOTTOM
? ALLTRIM(child->NAME)
"#), b"\r\nAda Lovelace Ada Lovelace PARENT\r\n.T. .F.\r\n.T.\r\nLin Chen\r\nAda Lovelace\r\nLin Chen\r\n.T.\r\nAda Lovelace");
}

#[test]
fn physical_relations_use_numeric_keys_and_release_closed_children() {
    let workspace = Workspace::new();
    workspace.write("parent.dbf", CUSTOMERS);
    workspace.write("child.dbf", CUSTOMERS);
    assert_eq!(
        workspace.batch(
            r#"
LOCAL offset := 1
USE parent
USE child NEW
SELECT parent
SET RELATION TO RECNO() + offset INTO child
?? ALLTRIM(child->NAME)
offset := 0
GO 3
? ALLTRIM(child->NAME)
offset := 1
SKIP 0
SELECT child
? EOF()
USE
USE child
SELECT parent
GO 2
? ALLTRIM(child->NAME)
"#
        ),
        b"Ada Lovelace\r\nGrace Hopper\r\n.T.\r\nLin Chen"
    );
    let error = run_in(
        "USE parent\nUSE child NEW\nSET RELATION TO 1 INTO parent\nSELECT parent\nSET RELATION TO 1 INTO child",
        &workspace.0, &mut Vec::new()
    ).unwrap_err();
    assert!(error.message.contains("cyclic work area relation"));
}

#[test]
fn dbedit_scrolls_in_index_order_and_leaves_the_selected_record_active() {
    let workspace = Workspace::new();
    workspace.write("customers.dbf", CUSTOMERS);
    let (screen, backend) = workspace.console(
        r#"
USE customers
INDEX ON CITY TO cities
DBEDIT(2, 3, 5, 14, {"city", "NAME"})
@ 8, 0 SAY "Selected: " + ALLTRIM(NAME)
"#,
        "DOWN\nUP\nPGDN\nPGUP\nEND\nHOME\nDOWN\nRIGHT\nLEFT\nRIGHT\nENTER",
    );
    assert!(screen.render_snapshot().contains("Selected: Grace Hopper"));
    assert_eq!(screen.cell(2, 3).unwrap().ch, b'N');
    assert_eq!(screen.cell(3, 3).unwrap().ch, 0xc4);
    assert_ne!(
        screen.cell(4, 3).unwrap().attr,
        screen.cell(5, 3).unwrap().attr
    );
    assert!(
        backend
            .frames()
            .iter()
            .any(|frame| frame.render_snapshot().contains("Vancouver"))
    );
    assert!(
        backend
            .frames()
            .iter()
            .any(|frame| frame.render_snapshot().contains("London"))
    );
    assert_eq!(backend.last_frame(), Some(&screen));
}

#[test]
fn dbedit_handles_empty_tables_and_escape_without_writing() {
    let workspace = Workspace::new();
    let empty = empty_note_table();
    workspace.write("notes.dbf", &empty);
    let (screen, _) = workspace.console(
        "USE notes\nDBEDIT(1, 1, 3, 6)\n@ 5, 1 SAY EOF()",
        "END\nPGDN\nESC",
    );
    let snapshot = screen.render_snapshot();
    assert!(snapshot.contains(" NOTE"));
    assert!(snapshot.contains(".T."));
    assert_eq!(fs::read(workspace.0.join("notes.dbf")).unwrap(), empty);
}

#[test]
fn memoedit_saves_a_multiline_edit_to_dbt_and_scrolls_with_the_cursor() {
    let workspace = Workspace::new();
    workspace.write("notes.dbf", empty_note_table());
    let (screen, backend) = workspace.console(r#"
LOCAL content := "Alpha" + CHR(13) + CHR(10) + "Beta"
USE notes
APPEND BLANK
content := MEMOEDIT(content, 1, 3, 2, 7)
REPLACE NOTE WITH content
@ 6, 0 SAY LEN(content)
"#, "END\nDOWN\nHOME\nDELETE\nTEXT:Z\nEND\nBS\nTEXT:a\nENTER\nTEXT:Final\nUP\nLEFT\nRIGHT\nDOWN\nEND\nCTRL+W");
    assert_eq!(
        workspace.batch("USE notes\n?? NOTE"),
        b"Alpha\r\nZeta\r\nFinal"
    );
    assert!(screen.render_text_lines()[6].starts_with("18"));
    assert!(
        backend
            .frames()
            .iter()
            .any(|frame| frame.render_text_lines()[2].contains("Zeta"))
    );
    assert!(screen.render_text_lines()[2].contains("inal"));
}

#[test]
fn memoedit_cancel_read_only_and_exhausted_keys_return_the_original() {
    let workspace = Workspace::new();
    for (mode, keys) in [
        (".T.", "DEL\nTEXT:X\nESC"),
        (".F.", "END\nENTER\nTEXT:X\nCTRL+W"),
        ("NIL", "DEL\nTEXT:X"),
    ] {
        let (screen, _) = workspace.console(
            &format!("LOCAL memo := MEMOEDIT('Original', 4, 7, 6, 17, {mode})\n@ 8, 1 SAY memo"),
            keys,
        );
        assert!(screen.render_text_lines()[8].starts_with(" Original"));
    }
}

const DEBUG_PROGRAM: &str = "PROCEDURE Main\nLOCAL initial := 4, result\n@ 23, 0 SAY \"Program screen\"\nresult := Worker(initial)\n@ 24, 0 SAY result\nRETURN\nFUNCTION Worker(arg)\nLOCAL doubled := arg * 2\nALTD()\ndoubled := doubled + 1\nRETURN doubled\n";

#[test]
fn debugger_uses_step_altd_breakpoints_and_inspects_caller_locals() {
    let workspace = Workspace::new();
    let mut backend = scripted("S\nF8\nTEXT:B 10\nENTER\nF5\nDOWN\nUP\nG\nQ");
    let screen = debug_console_in(DEBUG_PROGRAM, &workspace.0, &mut backend).unwrap();
    let snapshot = screen.render_snapshot();
    assert!(snapshot.contains("WORKER  Line 10 [breakpoint]"));
    assert!(snapshot.contains("ARG = 4"));
    assert!(snapshot.contains("DOUBLED = 8"));
    assert!(snapshot.contains("MAIN  Line 4"));
    assert!(!snapshot.contains("Program screen"));
    let frames = backend
        .frames()
        .iter()
        .map(ScreenBuffer::render_snapshot)
        .collect::<Vec<_>>();
    assert!(
        frames
            .iter()
            .any(|frame| frame.contains("MAIN  Line 3") && frame.contains("INITIAL = 4"))
    );
    assert!(
        frames
            .iter()
            .any(|frame| frame.contains("WORKER  Line 9") && frame.contains("INITIAL = 4"))
    );
    assert!(
        frames
            .iter()
            .any(|frame| frame.contains("Breakpoint set at line 10"))
    );
}

#[test]
fn debugger_cli_toggles_breakpoints_and_restores_the_program_screen() {
    let workspace = Workspace::new();
    workspace.write("main.prg", DEBUG_PROGRAM);
    workspace.write("debug.keys", "B 10\nB 10\nF5\nG\n");
    let output = stdout(workspace.cli(&["debug", "--headless-keys", "debug.keys", "main.prg"]));
    let output = String::from_utf8(output).unwrap();
    assert!(
        output
            .lines()
            .nth(23)
            .unwrap()
            .starts_with("Program screen")
    );
    assert!(output.lines().nth(24).unwrap().starts_with('9'));
    workspace.write("debug.keys", "S\n");
    let output = stdout(workspace.cli(&[
        "run",
        "--debug",
        "--headless-keys",
        "debug.keys",
        "main.prg",
    ]));
    assert!(String::from_utf8(output).unwrap().contains("MAIN  Line 3"));
    assert_eq!(workspace.batch("ALTD()\n?? 'batch'"), b"batch");
}
