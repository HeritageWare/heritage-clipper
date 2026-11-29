use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use heritage_clipper::{run, run_console_in, run_in};
use heritage_dos_console::{
    ConsoleBackend, HeadlessBackend, KeyCode, KeyEvent, ScreenBuffer, parse_scripted_keys,
};

const CUSTOMER_DBF: &[u8] = include_bytes!("../examples/customers.dbf");
const CUSTOMER_PROGRAM: &str = include_str!("../examples/customer_browse.prg");
const CUSTOMER_KEYS: &str = include_str!("../examples/customer_browse.keys");

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("clipper-stage-1c-{}-{serial}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{error}"),
            }
        }
    }

    fn write(&self, name: &str, bytes: impl AsRef<[u8]>) {
        fs::write(self.0.join(name), bytes).unwrap();
    }

    fn run(&self, source: &str) -> Vec<u8> {
        batch_in(source, &self.0)
    }

    fn console(&self, source: &str, keys: &str) -> (ScreenBuffer, HeadlessBackend) {
        let mut backend = HeadlessBackend::with_keys(parse_scripted_keys(keys).unwrap());
        let screen = run_console_in(source, &self.0, &mut backend).unwrap();
        assert_eq!(backend.last_frame(), Some(&screen));
        (screen, backend)
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn batch_in(source: &str, directory: &Path) -> Vec<u8> {
    let mut output = Vec::new();
    run_in(source, directory, &mut output).unwrap();
    output
}

fn table(version: u8, fields: &[(&str, u8, u8, u8)], rows: &[Vec<u8>]) -> Vec<u8> {
    let header = 32 + fields.len() * 32 + 1;
    let width = 1 + fields.iter().map(|field| field.2 as usize).sum::<usize>();
    let mut bytes = vec![0; header];
    bytes[0] = version;
    bytes[1..4].copy_from_slice(&[126, 1, 1]);
    bytes[4..8].copy_from_slice(&(rows.len() as u32).to_le_bytes());
    bytes[8..10].copy_from_slice(&(header as u16).to_le_bytes());
    bytes[10..12].copy_from_slice(&(width as u16).to_le_bytes());
    let mut offset = 1;
    for (index, &(name, kind, length, decimals)) in fields.iter().enumerate() {
        let at = 32 + index * 32;
        bytes[at..at + name.len()].copy_from_slice(name.as_bytes());
        bytes[at + 11] = kind;
        bytes[at + 12..at + 16].copy_from_slice(&(offset as u32).to_le_bytes());
        bytes[at + 16] = length;
        bytes[at + 17] = decimals;
        offset += length as usize;
    }
    bytes[header - 1] = 0x0d;
    for row in rows {
        assert_eq!(row.len(), width);
        bytes.extend_from_slice(row);
    }
    bytes.push(0x1a);
    bytes
}

#[test]
fn arrays_alias_nested_values_and_follow_clipper_resize_semantics() {
    let mut output = Vec::new();
    run(
        r#"
LOCAL a := {1, {2, 3}}, b := a, c := ARRAY(2)
b[2][1] := 7
c[1] := AADD(a, "end")
?? a[2][1], c[1], c[2], ALEN(b)
ADEL(b, 1)
?? a[1][2], a[2], a[3], ALEN(b)
ASIZE(a, 1)
ASIZE(a, 3)
?? b[1][1], b[2], b[3], ALEN(b)
a[1] := a
?? a[1][1][3], a[3] == NIL, a[1] == NIL
"#,
        &mut output,
    )
    .unwrap();
    assert_eq!(output, b"7 end NIL 33 end NIL 37 NIL NIL 3NIL .T. .F.");

    for source in ["?? ARRAY(1)[0]", "?? {1}[2]", "LOCAL a := {1}\na[2] := 1"] {
        assert_eq!(
            run(source, &mut Vec::new()).unwrap_err().message,
            "array subscript out of range"
        );
    }
}

#[test]
fn codeblocks_capture_locals_and_for_loops_use_exact_scaled_decimals() {
    let mut output = Vec::new();
    run(
        r#"
LOCAL a := {}, x := 10, b := {|x, y| x + y}, closure := {|| x}, total := 0
a := {closure, b, MakeBlock(4)}
x := 6
?? EVAL(a[1]), EVAL(a[2], 2.10, .2), EVAL(a[3], 3)
FOR i := .1 TO .3 STEP .1
    total := total + i
NEXT i
? total, i, 1.50 * 2, 2.20 - 1, 0.1 + 0.2 == 0.3
? "[" + STR(-1.235, 7, 2) + "]"
FOR n := 4 TO 1 STEP -1
    IF n == 3
        LOOP
    ENDIF
    IF n == 1
        EXIT
    ENDIF
    ? n
NEXT
? n, EVAL({|unused| unused})
FUNCTION MakeBlock(base)
RETURN {|offset| base + offset}
"#,
        &mut output,
    )
    .unwrap();
    assert_eq!(
        output,
        b"6 2.30 7\r\n0.6 0.4 3 1.20 .T.\r\n[  -1.24]\r\n4\r\n2\r\n1 NIL"
    );
    let error = run("FOR i := 1 TO 2 STEP 0\nNEXT", &mut Vec::new()).unwrap_err();
    assert_eq!(error.message, "FOR requires a nonzero STEP");
    assert!(run("FOR i := 1 TO 2\nNEXT j", &mut Vec::new()).is_err());
}

#[test]
fn expands_nested_headers_and_preserves_literals_and_comment_boundaries() {
    let workspace = Workspace::new();
    fs::create_dir(workspace.0.join("include")).unwrap();
    workspace.write("include/constants.ch", "#include \"numbers.ch\" && nested directory\n#define TOTAL COUNT + 2 && comment\n#define LABEL \"A && B\"");
    workspace.write("include/numbers.ch", "#define COUNT 3\n");
    assert_eq!(workspace.run(
        "#include \"include/constants.ch\"\n* COUNT is not substituted in comments\n?? TOTAL, LABEL, 'COUNT' && comment"
    ), b"5 A && B COUNT");

    workspace.write("outside.ch", "#define OUTSIDE 1");
    let error = run_in(
        "#include \"../outside.ch\"",
        &workspace.0.join("include"),
        &mut Vec::new(),
    )
    .unwrap_err();
    assert!(error.message.contains("inside the program directory"));
    workspace.write("cycle.ch", "#include \"cycle.ch\"");
    let error = run_in("#include \"cycle.ch\"", &workspace.0, &mut Vec::new()).unwrap_err();
    assert!(error.message.contains("recursive include"));
    let error = run_in(
        "#define A B\n#define B A\n?? A",
        &workspace.0,
        &mut Vec::new(),
    )
    .unwrap_err();
    assert!(error.message.contains("macro expansion limit"));
}

#[test]
fn achoice_scrolls_with_keyboard_and_confines_rendering_to_the_rectangle() {
    let workspace = Workspace::new();
    let source = r#"
LOCAL choice
@ 3, 2 SAY "Untouched"
choice := ACHOICE(3, 12, 5, 16, {"First", "Second", "Third", "Fourth", "Fifth", "Sixth", "Seventh"}, {.T., .F., .T.})
@ 7, 12 SAY choice
"#;
    let (screen, backend) =
        workspace.console(source, "DOWN\nPGDN\nEND\nUP\nPGUP\nHOME\nDOWN\nENTER");
    let lines = screen.render_text_lines();
    assert_eq!(&lines[7][12..13], "3");
    assert!(lines[3].starts_with("  Untouched First"));
    assert_eq!(screen.cell(5, 12).unwrap().attr.to_dos_byte(), 0x70);
    assert_eq!(screen.cell(4, 17).unwrap().ch, b' ');
    assert!(backend.frames().iter().any(|frame| {
        frame.cell(5, 12).unwrap().ch == b'S'
            && frame.cell(5, 12).unwrap().attr.to_dos_byte() == 0x70
    }));
    let (screen, _) = workspace.console(source, "PGDN\nESC");
    assert_eq!(&screen.render_text_lines()[7][12..13], "0");

    let (screen, _) = workspace.console(
        r#"
@ 1, 0 SAY ACHOICE(2, 0, 4, 7, {"One", "Two", "Three", "Four"}, , , 3, 1)
"#,
        "ENTER",
    );
    assert_eq!(screen.cell(1, 0).unwrap().ch, b'3');
    assert_eq!(screen.cell(3, 0).unwrap().ch, b'T');
}

#[test]
fn tbrowse_renders_indexed_rows_scrolls_and_retains_the_active_record() {
    let workspace = Workspace::new();
    workspace.write("customers.dbf", CUSTOMER_DBF);
    let (screen, backend) = workspace.console(
        r#"
LOCAL browse := TBrowseDB(2, 4, 5, 42), other
USE customers ALIAS People
INDEX ON UPPER(NAME) TO people
browse:addColumn(TBColumnNew("Name", {|| PEOPLE->NAME}))
browse:addColumn(TBColumnNew("City", {|| CITY}))
browse:forceStable()
browse:up()
@ 7, 0 SAY browse:hitTop
browse:down()
browse:forceStable()
browse:goBottom()
browse:down()
@ 8, 0 SAY browse:hitBottom
other := browse
other:refreshAll()
@ 9, 0 SAY RECNO()
"#,
        "",
    );
    let first = &backend.frames()[0];
    assert!(first.render_text_lines()[2].contains("Name                City"));
    assert_eq!(first.cell(3, 4).unwrap().ch, 0xc4);
    assert_eq!(first.cell(4, 4).unwrap().attr.to_dos_byte(), 0x70);
    assert!(first.render_text_lines()[4].contains("Ada Lovelace"));
    let lines = screen.render_text_lines();
    assert!(lines[4].contains("Grace Hopper"));
    assert!(lines[5].contains("Lin Chen"));
    assert!(lines[5].contains("Vancouver"));
    assert!(lines[7].starts_with(".T."));
    assert!(lines[8].starts_with(".T."));
    assert!(lines[9].starts_with('1'));
    assert_eq!(screen.cell(5, 4).unwrap().attr.to_dos_byte(), 0x70);
    assert_eq!(screen.cell(4, 4).unwrap().attr.to_dos_byte(), 0x07);
}

#[test]
fn dbf_work_areas_navigation_sequential_replacement_and_memos_round_trip() {
    let workspace = Workspace::new();
    let fields = [
        ("NAME", b'C', 12, 0),
        ("PRICE", b'N', 9, 2),
        ("BORN", b'D', 8, 0),
        ("NOTE", b'M', 10, 0),
        ("ACTIVE", b'L', 1, 0),
    ];
    workspace.write("people.dbf", table(0x03, &fields, &[]));
    workspace.write("other.dbf", table(0x03, &fields, &[]));
    assert_eq!(workspace.run(r#"
USE people.dbf ALIAS People
?? RECCOUNT(), EOF(), BOF(), RECNO()
APPEND BLANK
REPLACE NAME WITH "Zoe", PRICE WITH -12.34, BORN WITH STOD("20000229"), NOTE WITH PADR("Memo", 700, "."), ACTIVE WITH .T.
APPEND BLANK
REPLACE NAME WITH "Ada", PRICE WITH 8.25, BORN WITH CTOD("01/01/1990")
GO TOP
DELETE
SET DELETED ON
GO TOP
? ALIAS(), RECNO(), ALLTRIM(NAME), DELETED()
SKIP -1
? RECNO(), BOF(), EOF()
SKIP 3
? RECNO(), BOF(), EOF()
SKIP -1
? RECNO(), BOF(), EOF()
GO 1
? RECNO(), DELETED(), PRICE, DTOS(BORN), LEN(NOTE), ACTIVE
RECALL
USE other ALIAS Other NEW
? ALIAS(1), ALIAS(2), PEOPLE->PRICE
APPEND BLANK
REPLACE PRICE WITH PEOPLE->PRICE + 1, PRICE WITH PRICE + 1
? PRICE
SELECT PEOPLE
PEOPLE->NAME := "Zoey"
SELECT 2
USE
? ALIAS(), EOF(), RECCOUNT()
"#), b"0 .T. .T. 1\r\nPEOPLE 2 Ada .F.\r\n2 .T. .F.\r\n3 .F. .T.\r\n2 .F. .F.\r\n1 .T. -12.34 20000229 700 .T.\r\nPEOPLE OTHER -12.34\r\n-10.34\r\n .T. 0");
    let memo = fs::read(workspace.0.join("people.dbt")).unwrap();
    assert_eq!(memo.len(), 1536);
    assert_eq!(&memo[..4], &3_u32.to_le_bytes());
    assert_eq!(&memo[512..516], b"Memo");
    assert_eq!(&memo[1212..1214], &[0x1a, 0x1a]);
    assert_eq!(
        workspace.run(
            r#"
USE people
?? ALLTRIM(NAME), PRICE, LEN(NOTE), DELETED()
REPLACE NOTE WITH "Updated"
USE
USE people
? NOTE, ACTIVE, DTOS(BORN)
GO BOTTOM
? ALLTRIM(NAME), LEN(NOTE), RECNO()
"#
        ),
        b"Zoey -12.34 700 .F.\r\nUpdated .T. 20000229\r\nAda 0 2"
    );
}

#[test]
fn dbf_reads_a_seeded_legacy_dbt_block_and_rejects_invalid_memo_data() {
    let workspace = Workspace::new();
    workspace.write(
        "legacy.DBF",
        table(0x83, &[("NOTE", b'M', 10, 0)], &[b"          1".to_vec()]),
    );
    let mut memo = vec![0; 1024];
    memo[..4].copy_from_slice(&2_u32.to_le_bytes());
    memo[512..519].copy_from_slice(b"a\x1ab c\x1a\x1a");
    workspace.write("legacy.DBT", &memo);
    assert_eq!(workspace.run("USE legacy\n?? NOTE"), b"a\x1ab c");
    assert_eq!(
        workspace
            .run("USE legacy\nREPLACE NOTE WITH 'x' + CHR(26) + 'y'\nUSE\nUSE legacy\n?? NOTE"),
        b"x\x1ay"
    );
    let mut memo = fs::read(workspace.0.join("legacy.DBT")).unwrap();
    memo[1530..].fill(0);
    memo[1027..1029].fill(0);
    workspace.write("legacy.DBT", memo);
    let error = run_in("USE legacy\n?? NOTE", &workspace.0, &mut Vec::new()).unwrap_err();
    assert!(error.message.contains("memo pointer or terminator"));
}

#[test]
fn failed_replacement_and_a_stale_writer_leave_the_dbf_intact() {
    let workspace = Workspace::new();
    let dbf = table(
        0x03,
        &[("NAME", b'C', 8, 0), ("TOTAL", b'N', 3, 0)],
        &[b" OLD        ".to_vec()],
    );
    workspace.write("names.dbf", &dbf);
    let error = run_in(
        "USE names\nREPLACE NAME WITH 'Changed', TOTAL WITH 1000",
        &workspace.0,
        &mut Vec::new(),
    )
    .unwrap_err();
    assert!(error.message.contains("numeric overflow"));
    assert_eq!(fs::read(workspace.0.join("names.dbf")).unwrap(), dbf);
    let error = run_in(
        "USE names ALIAS First\nUSE names ALIAS Second NEW\nSELECT First\nREPLACE NAME WITH 'Winner'\nSELECT Second\nREPLACE NAME WITH 'Stale'",
        &workspace.0, &mut Vec::new(),
    ).unwrap_err();
    assert!(error.message.contains("table changed on disk"));
    assert_eq!(workspace.run("USE names\n?? ALLTRIM(NAME)"), b"Winner");
}

#[test]
fn a_failed_index_rename_leaves_the_previous_dbf_and_memo_pointer_readable() {
    struct ObstructIndex(PathBuf);

    impl ConsoleBackend for ObstructIndex {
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
    workspace.write(
        "notes.dbf",
        table(0x03, &[("NAME", b'C', 4, 0), ("NOTE", b'M', 10, 0)], &[]),
    );
    workspace.run("USE notes\nAPPEND BLANK\nREPLACE NAME WITH 'Old', NOTE WITH 'Old memo'\nUSE");
    let before = fs::read(workspace.0.join("notes.dbf")).unwrap();
    let error = run_console_in(
        r#"
USE notes
INDEX ON NAME TO obstructed
INKEY(0)
REPLACE NAME WITH "New", NOTE WITH "New memo"
"#,
        &workspace.0,
        &mut ObstructIndex(workspace.0.join("obstructed.ntx")),
    )
    .unwrap_err();
    assert!(error.message.contains("obstructed.ntx"));
    assert_eq!(fs::read(workspace.0.join("notes.dbf")).unwrap(), before);
    assert_eq!(
        workspace.run("USE notes\n?? ALLTRIM(NAME), NOTE"),
        b"Old Old memo"
    );
    assert!(!fs::read_dir(&workspace.0).unwrap().any(|entry| {
        entry
            .unwrap()
            .path()
            .extension()
            .is_some_and(|extension| extension == "tmp")
    }));
}

#[test]
fn ntx_orders_and_seeks_character_numeric_and_date_keys_after_mutations() {
    let workspace = Workspace::new();
    let fields = [
        ("NAME", b'C', 10, 0),
        ("PRICE", b'N', 8, 2),
        ("STAMP", b'D', 8, 0),
    ];
    workspace.write("items.dbf", table(0x03, &fields, &[]));
    assert_eq!(workspace.run(r#"
USE items
INDEX ON UPPER(NAME) TO names
APPEND BLANK
REPLACE NAME WITH "Beta", PRICE WITH -1.25, STAMP WITH STOD("20020501")
APPEND BLANK
REPLACE NAME WITH "Egg", PRICE WITH -11.10, STAMP WITH STOD("20250101")
APPEND BLANK
REPLACE NAME WITH "alpha", PRICE WITH 10.25, STAMP WITH STOD("19991231")
GO TOP
?? ALLTRIM(NAME), RECNO()
SKIP
? ALLTRIM(NAME), RECNO()
SEEK "BE"
? FOUND(), ALLTRIM(NAME)
REPLACE NAME WITH "Zeta"
GO BOTTOM
? ALLTRIM(NAME)
USE
USE items
SET INDEX TO names
SEEK "BE"
? FOUND(), EOF(), RECNO()
SEEK "ZE"
? FOUND(), RECNO()
DELETE
SET DELETED ON
SEEK "ZE"
? FOUND(), EOF()
SET DELETED OFF
SEEK "ZE"
RECALL
INDEX ON PRICE TO prices
GO TOP
? PRICE, RECNO()
SKIP
? PRICE, RECNO()
SEEK -11.1
? FOUND(), RECNO()
INDEX ON STAMP TO dates
GO TOP
? DTOS(STAMP)
SEEK STOD("20250101")
? FOUND(), RECNO()
USE
USE items
SET INDEX TO prices.ntx
SEEK 10.25
? FOUND(), RECNO()
SET INDEX TO dates.ntx
GO BOTTOM
? DTOS(STAMP), RECNO()
"#), b"alpha 3\r\nBeta 1\r\n.T. Beta\r\nZeta\r\n.F. .T. 4\r\n.T. 1\r\n.F. .T.\r\n-11.10 2\r\n-1.25 1\r\n.T. 2\r\n19991231\r\n.T. 2\r\n.T. 3\r\n20250101 2");
}

#[test]
fn ntx_reopens_multiple_pages_and_repairs_an_index_stale_after_detached_writes() {
    let workspace = Workspace::new();
    let rows: Vec<_> = (0..250)
        .rev()
        .map(|index| format!(" N{index:04}       ").into_bytes())
        .collect();
    workspace.write("records.dbf", table(0x03, &[("NAME", b'C', 12, 0)], &rows));
    workspace.run("USE records\nINDEX ON NAME TO names\nUSE");
    let path = workspace.0.join("names.ntx");
    let before = fs::read(&path).unwrap();
    assert!(before.len() > 2048 && before.len().is_multiple_of(1024));
    assert_eq!(&before[..2], &6_u16.to_le_bytes());
    workspace.run("USE records\nINDEX ON NAME TO names\nUSE");
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(
        workspace.run(
            r#"
USE records
SET INDEX TO names
GO TOP
?? ALLTRIM(NAME), RECNO()
SKIP 99
? ALLTRIM(NAME), RECNO()
GO BOTTOM
? ALLTRIM(NAME), RECNO()
SET INDEX TO
REPLACE NAME WITH "ZZZ"
USE
USE records
SET INDEX TO names
SEEK "ZZ"
? FOUND(), RECNO()
"#
        ),
        b"N0000 250\r\nN0099 151\r\nN0249 1\r\n.T. 1"
    );
    assert_ne!(fs::read(&path).unwrap(), before);

    let mut malformed = fs::read(&path).unwrap();
    malformed[4..8].copy_from_slice(&1_u32.to_le_bytes());
    workspace.write("invalid.ntx", malformed);
    let error = run_in(
        "USE records\nSET INDEX TO invalid",
        &workspace.0,
        &mut Vec::new(),
    )
    .unwrap_err();
    assert!(error.message.contains("unsupported NTX layout"));
}

#[test]
fn customer_demo_runs_through_the_headless_cli_and_persists_edits() {
    let workspace = Workspace::new();
    workspace.write("customers.dbf", CUSTOMER_DBF);
    workspace.write("customer_browse.prg", CUSTOMER_PROGRAM);
    workspace.write("customer_browse.keys", CUSTOMER_KEYS);
    let output = Command::new(env!("CARGO_BIN_EXE_heritage-clipper"))
        .args(["run", "--headless-keys"])
        .arg(workspace.0.join("customer_browse.keys"))
        .arg(workspace.0.join("customer_browse.prg"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    let screen = String::from_utf8(output.stdout).unwrap();
    for text in [
        "Customers",
        "Name",
        "City",
        "Ada Lovelace",
        "Morgan Reyes",
        "Saved: Morgan Reyes",
        "Customers closed.",
    ] {
        assert!(screen.contains(text), "missing {text}");
    }
    assert_eq!(
        workspace.run(
            r#"
USE customers
SET INDEX TO customers
SEEK "MORGAN"
?? FOUND(), ALLTRIM(NAME), ALLTRIM(CITY)
"#
        ),
        b".T. Morgan Reyes New York"
    );

    let (screen, _) = workspace.console(CUSTOMER_PROGRAM, "ENTER\nTEXT:Discarded\nESC\nESC");
    assert!(screen.render_text_lines()[18].contains("Name unchanged."));
    assert_eq!(
        workspace.run("USE customers\nGO 2\n?? ALLTRIM(NAME)"),
        b"Ada Lovelace"
    );
}
