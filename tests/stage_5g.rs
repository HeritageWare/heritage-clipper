use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use heritage_clipper::{run, run_console, run_in};
use heritage_dos_console::{HeadlessBackend, ScreenBuffer, parse_scripted_keys};

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
        fs::create_dir_all(&root).unwrap();
        loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = root.join(format!("stage-5g-{}-{serial}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{error}"),
            }
        }
    }

    fn run(&self, source: &str) -> Vec<u8> {
        let mut output = Vec::new();
        run_in(source, &self.0, &mut output).unwrap();
        output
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

fn session(source: &str, keys: &str) -> (ScreenBuffer, HeadlessBackend) {
    let mut backend = HeadlessBackend::with_keys(parse_scripted_keys(keys).unwrap());
    let screen = run_console(source, &mut backend).unwrap();
    assert_eq!(backend.last_frame(), Some(&screen));
    (screen, backend)
}

fn cell(screen: &ScreenBuffer, row: usize, col: usize) -> (u8, u8) {
    let cell = screen.cell(row, col).unwrap();
    (cell.ch, cell.attr.to_dos_byte())
}

#[test]
fn menu_paints_prompts_and_updates_centered_messages_and_colors() {
    let (screen, backend) = session(
        r#"
LOCAL choice
SETCOLOR("W+/B,N/W")
SET MESSAGE TO 20 CENTER
@ 1, 4 PROMPT "First" MESSAGE "A longer message"
@ ROW(), COL() + 2 PROMPT "Second" MESSAGE "Short!"
INKEY()
MENU TO choice
@ 3, 0 SAY STR(choice, 1)
"#,
        "F1\nDOWN\nENTER",
    );
    let frames = backend.frames();
    assert_eq!(cell(&frames[0], 1, 4), (b'F', 0x1f));
    assert_eq!(cell(&frames[0], 1, 11), (b'S', 0x1f));
    assert_eq!(frames[0].cursor(), (1, 17, true));
    assert_eq!(cell(&frames[1], 1, 4), (b'F', 0x70));
    assert_eq!(cell(&frames[1], 20, 32), (b'A', 0x1f));
    assert!(!frames[1].cursor().2);
    assert_eq!(cell(&frames[2], 1, 4), (b'F', 0x1f));
    assert_eq!(cell(&frames[2], 1, 11), (b'S', 0x70));
    assert_eq!(cell(&frames[2], 20, 32), (b' ', 0x1f));
    assert_eq!(cell(&frames[2], 20, 37), (b'S', 0x1f));
    assert_eq!(cell(&screen, 3, 0), (b'2', 0x1f));
    assert!(screen.cursor().2);
}

#[test]
fn menu_routes_arrows_home_end_and_page_keys_with_the_current_wrap_setting() {
    let body = r#"
@ 4, 1 PROMPT "One"
@ 2, 9 PROMPT "Two"
@ 3, 3 PROMPT "Three"
MENU TO choice
@ 0, 0 SAY STR(choice, 1)
"#;
    for (setting, keys, expected) in [
        ("", "UP\nENTER", b'1'),
        ("SET WRAP ON", "LEFT\nENTER", b'3'),
        ("SET WRAP ON", "END\nRIGHT\nENTER", b'1'),
        ("SET WRAP OFF", "END\nDOWN\nENTER", b'3'),
        ("SET WRAP ON\nSET WRAP OFF", "UP\nPGUP", b'1'),
        ("SET WRAP OFF", "END\nHOME\nRIGHT\nPGDN", b'2'),
    ] {
        let (screen, _) = session(&format!("{setting}\n{body}"), keys);
        assert_eq!(cell(&screen, 0, 0).0, expected, "{setting}: {keys}");
    }
}

#[test]
fn menu_uses_initial_choice_and_consumes_prompts_on_selection_or_cancel() {
    let source = r#"
LOCAL choice := 2, blank
@ 2, 0 PROMPT "One" MESSAGE "Unused"
@ 3, 0 PROMPT "Two" MESSAGE "Also unused"
MENU TO choice
MENU TO blank
@ 0, 0 SAY STR(choice, 1) + STR(blank, 1) + STR(INKEY(), 2)
"#;
    for (keys, expected) in [("ENTER\nF1", "2028"), ("ESC\nF1", "0028"), ("", "00 0")] {
        let (screen, backend) = session(source, keys);
        assert!(screen.render_text_lines()[0].starts_with(expected));
        assert_eq!(cell(&backend.frames()[0], 3, 0), (b'T', 0x70));
        assert!(screen.render_text_lines()[1].trim().is_empty());
    }
}

#[test]
fn menu_shortcuts_use_cp437_and_message_zero_disables_output() {
    let (screen, _) = session(
        r#"
LOCAL choice
SET MESSAGE TO 19
@ 5, 0 PROMPT "File" MESSAGE "At column zero"
@ 6, 0 PROMPT CHR(130) + "dit" MESSAGE "Selected"
MENU TO choice
@ 18, 0 SAY STR(choice, 1)
SET MESSAGE TO 0
@ 7, 0 PROMPT "Other" MESSAGE "Suppressed"
MENU TO choice
@ 18, 1 SAY STR(choice, 1)
"#,
        "TEXT:É\nENTER",
    );
    assert_eq!(cell(&screen, 6, 0), (130, 0x70));
    assert!(screen.render_text_lines()[18].starts_with("21"));
    assert!(screen.render_text_lines()[19].starts_with("Selected"));
}

#[test]
fn alert_centers_lines_and_buttons_and_restores_the_screen_and_cursor() {
    let (screen, backend) = session(
        r#"
SETCOLOR("BG+/N*")
@ 10, 30 SAY REPLICATE(CHR(176), 20)
@ 22, 6 SAY "Before"
INKEY()
IF ALERT("Proceed?;Choose one", {"Save", "Discard"}) <> 2
    @ 0, 0 SAY "wrong choice"
ENDIF
"#,
        "F1\nRIGHT\nENTER",
    );
    let frames = backend.frames();
    assert_eq!(frames.len(), 4);
    assert_eq!(cell(&frames[1], 9, 30), (0xc9, 0x4f));
    assert_eq!(cell(&frames[1], 14, 49), (0xbc, 0x4f));
    assert_eq!(cell(&frames[1], 10, 36), (b'P', 0x4f));
    assert_eq!(cell(&frames[1], 11, 35), (b'C', 0x4f));
    assert_eq!(cell(&frames[1], 13, 33), (b'S', 0x1f));
    assert_eq!(cell(&frames[1], 13, 40), (b'D', 0x4f));
    assert_eq!(cell(&frames[2], 13, 33), (b'S', 0x4f));
    assert_eq!(cell(&frames[2], 13, 40), (b'D', 0x1f));
    assert!(!frames[1].cursor().2);
    assert_eq!(screen, frames[0]);
    assert_eq!(cell(&screen, 10, 30), (176, 0x8b));
}

#[test]
fn alert_handles_default_options_custom_colors_and_escape() {
    let source = r#"
SET CURSOR OFF
IF ALERT("Notice", , "G+/RB*") <> expected
    @ 0, 0 SAY "wrong choice"
ENDIF
"#;
    for (keys, expected) in [("ENTER", "1"), ("ESC", "0"), ("", "0")] {
        let (screen, backend) = session(&source.replace("expected", expected), keys);
        let dialog = &backend.frames()[0];
        assert_eq!(cell(dialog, 10, 35), (0xc9, 0xda));
        assert_eq!(cell(dialog, 13, 39), (b'O', 0x25));
        assert!(!screen.cursor().2);
        assert!(screen.render_text_lines()[0].trim().is_empty());
    }
}

#[test]
fn alert_wraps_buttons_and_accepts_space_and_letter_shortcuts() {
    let source = r#"
LOCAL choice := ALERT("Pick", {"First", "Second", "Third", "Fourth", "Fifth"})
@ 0, 0 SAY STR(choice, 1)
"#;
    for (keys, expected) in [
        ("LEFT\nTEXT: ", b'4'),
        ("TAB\nENTER", b'2'),
        ("TEXT:t", b'3'),
        ("BACKTAB\nRIGHT\nENTER", b'1'),
    ] {
        let (screen, backend) = session(source, keys);
        assert!(
            backend.frames()[0]
                .render_text_lines()
                .iter()
                .all(|line| !line.contains("Fifth"))
        );
        assert_eq!(cell(&screen, 0, 0).0, expected);
    }
}

#[test]
fn screen_regions_round_trip_exact_cp437_pairs_and_clip_at_screen_edges() {
    let (screen, _) = session(
        r#"
LOCAL raw := CHR(0) + CHR(255) + CHR(255) + CHR(0) + CHR(130) + CHR(128) + CHR(196) + CHR(127)
LOCAL saved, result
@ 3, 4 SAY "anchor"
RESTSCREEN(23, 78, 24, 79, raw)
saved := SAVESCREEN(23, 78, 30, 90)
result := RESTSCREEN(8, 9, 9, 10, saved)
IF saved == raw .AND. result == NIL .AND. ROW() == 3 .AND. COL() == 10
    @ 0, 0 SAY "ok"
ENDIF
"#,
        "",
    );
    for (index, pair) in [(0, 255), (255, 0), (130, 128), (196, 127)]
        .into_iter()
        .enumerate()
    {
        assert_eq!(cell(&screen, 23 + index / 2, 78 + index % 2), pair);
        assert_eq!(cell(&screen, 8 + index / 2, 9 + index % 2), pair);
    }
    assert_eq!(cell(&screen, 8, 8), (b' ', 0x07));
    assert!(screen.render_text_lines()[0].starts_with("ok"));
}

#[test]
fn restore_rejects_data_that_does_not_fill_the_requested_rectangle() {
    let mut backend = HeadlessBackend::new();
    let error = run_console(r#"RESTSCREEN(0, 0, 1, 1, "short")"#, &mut backend).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("screen data does not match the rectangle")
    );
}

#[test]
fn exact_controls_relational_operators_and_array_search_for_the_session() {
    let mut output = Vec::new();
    run(
        r#"
?? "ABCD" = "AB", "AB" = "ABCD", "ABCD" >= "AB", "ABCD" > "AB", "A" = ""
SetExact()
? "ABCD" = "AB", "ABCD" > "AB", "A" = "A  ", "A " == "A", "A" <> "A "
? "A" < "A " + CHR(9), ASCAN({"ABCD", "AB  "}, "AB"), ASCAN({"AB  "}, "AB")
SET EXACT OFF
? "A" = "A ", "A " = "A", "A " == "A", ASCAN({"ABCD", "AB"}, "AB")
FUNCTION SetExact()
    SET EXACT ON
    RETURN NIL
"#,
        &mut output,
    )
    .unwrap();
    assert_eq!(
        output,
        b".T. .F. .T. .F. .T.\r\n.F. .T. .T. .F. .F.\r\n.T. 2 1\r\n.F. .T. .F. 1"
    );
}

#[test]
fn creates_and_reopens_dbf_schema_and_writes_fields_by_ordinal() {
    let workspace = Workspace::new();
    assert_eq!(
        workspace.run(r#"
LOCAL schema, result
result := DBCREATE("ledger", {{"name", "Character", 6, 0}, {"amount", "n", 8, 2}, {"when", "D", 8, 0}, {"active", "L", 1, 0}, {"note", "M", 10, 0}, {"float", "F", 6, 1}})
?? result, ALIAS() == "", LEN(DBSTRUCT()), FCOUNT(), FIELDNAME(1) == "", FIELDGET(1), FIELDPUT(1, "x")
USE ledger
schema := DBSTRUCT()
? FCOUNT(), FIELDNAME(1), FIELDNAME(6), FIELDNAME(7) == "", FIELDNAME(-1) == ""
? schema[1][1], schema[1][2], schema[1][3], schema[2][4], schema[6][2], EOF()
schema[1][1] := "local array only"
? FIELDNAME(1), EMPTY(FIELDGET(1)), FIELDPUT(1, "without a record")
APPEND BLANK
? FIELDPUT(1, "Abcdefghi"), FIELDPUT(2, 12.375), FIELDPUT(5, "memo" + CHR(130)), FIELDPUT(7, "x")
FIELDPUT(3, STOD("20240229"))
FIELDPUT(4, .T.)
FIELDPUT(6, -2.5)
? FIELDGET(1), FIELDGET(2), DTOS(FIELDGET(3)), FIELDGET(4), VALTYPE(FIELDGET(5)), FIELDGET(6), FIELDGET(7)
DBCREATE("empty.dbf", DBSTRUCT())
? ALIAS(), RECNO(), RECCOUNT()
"#),
        b"NIL .T. 0 0 .T. NIL NIL\r\n6 NAME FLOAT .T. .T.\r\nNAME C 6 2 F .T.\r\nNAME .T. NIL\r\nAbcdefghi 12.375 memo\x82 NIL\r\nAbcdef 12.38 20240229 .T. M -2.5 NIL\r\nLEDGER 1 1"
    );
    let dbf = workspace.read("ledger.dbf");
    assert_eq!(dbf[0], 0x83);
    assert_eq!(&dbf[4..12], &[1, 0, 0, 0, 225, 0, 40, 0]);
    assert_eq!(&dbf[208..210], &[6, 1]);
    assert_eq!(dbf[224], 0x0d);
    assert_eq!(dbf.last(), Some(&0x1a));
    assert_eq!(workspace.read("ledger.dbt").len(), 1024);
    assert_eq!(workspace.read("empty.dbt").len(), 512);
    assert_eq!(
        workspace.run(
            r#"
USE ledger
?? FIELDGET(5) == "memo" + CHR(130), FIELDGET(3) == STOD("20240229")
USE empty
? FCOUNT(), RECCOUNT()
"#
        ),
        b".T. .T.\r\n6 0"
    );
}

#[test]
fn extended_character_widths_round_trip_in_descriptors_and_records() {
    let workspace = Workspace::new();
    assert_eq!(
        workspace.run(
            r#"
LOCAL structure
DBCREATE("wide", {{"entry", "C", 1024, 0}, {"tail", "L", 1, 0}})
USE wide
APPEND BLANK
FIELDPUT(1, REPLICATE("x", 1023) + CHR(255))
FIELDPUT(2, .T.)
USE
USE wide
structure := DBSTRUCT()
?? LEN(FIELDGET(1)), ASC(RIGHT(FIELDGET(1), 1)), FIELDGET(2), structure[1][3], structure[1][4]
"#
        ),
        b"1024 255 .T. 1024 0"
    );
    let dbf = workspace.read("wide.dbf");
    assert_eq!(dbf[0], 0x03);
    assert_eq!(&dbf[48..50], &[0, 4]);
    assert_eq!(&dbf[76..80], &[1, 4, 0, 0]);
}

#[test]
fn rejects_invalid_schema_and_open_destinations_before_replacing_the_table() {
    let workspace = Workspace::new();
    workspace.run(r#"DBCREATE("guard", {{"Name", "C", 8, 0}})"#);
    let before = workspace.read("guard.dbf");
    for (source, message) in [
        (r#"DBCREATE("guard", {})"#, "at least one field"),
        (r#"DBCREATE("guard", {{"Name", "C", 8}})"#, "four-element"),
        (
            r#"DBCREATE("guard", {{"Name", "C", 8, 0}, {"name", "L", 1, 0}})"#,
            "duplicate",
        ),
        (
            r#"DBCREATE("guard", {{"bad name", "C", 8, 0}})"#,
            "invalid DBF field name",
        ),
        (
            r#"DBCREATE("guard", {{"Name", "N", 2, 1}})"#,
            "invalid type, length, or decimals",
        ),
        (
            r#"DBCREATE("guard", {{"Name", "C", 64000, 0}, {"Tail", "C", 2000, 0}})"#,
            "layout limits",
        ),
        (
            r#"DBCREATE("", {{"Name", "C", 8, 0}})"#,
            "expected a data filename",
        ),
        (
            "USE guard\nDBCREATE(\"guard\", DBSTRUCT())",
            "cannot overwrite an open table",
        ),
    ] {
        let error = run_in(source, &workspace.0, &mut Vec::new()).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
        assert_eq!(workspace.read("guard.dbf"), before);
    }
}

#[test]
fn fieldput_refreshes_attached_indexes_and_rejects_incompatible_values() {
    let workspace = Workspace::new();
    assert_eq!(
        workspace.run(
            r#"
DBCREATE("people", {{"name", "C", 10, 0}})
USE people
APPEND BLANK
FIELDPUT(1, "First")
INDEX ON NAME TO names
FIELDPUT(1, "Second")
SEEK "First"
?? FOUND(), EOF()
SEEK "Second"
? FOUND(), RECNO()
"#
        ),
        b".F. .T.\r\n.T. 1"
    );
    let dbf = workspace.read("people.dbf");
    let ntx = workspace.read("names.ntx");
    let error = run_in(
        "USE people\nSET INDEX TO names\nFIELDPUT(1, 3)",
        &workspace.0,
        &mut Vec::new(),
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("incompatible value for DBF field NAME")
    );
    assert_eq!(workspace.read("people.dbf"), dbf);
    assert_eq!(workspace.read("names.ntx"), ntx);
    assert_eq!(
        workspace.run("USE people\nSET INDEX TO names\nSEEK \"Second\"\n?? FOUND(), RECNO()"),
        b".T. 1"
    );
}

const INDEXED_TABLE: &str = r#"
DBCREATE("items", {{"name", "C", 8, 0}, {"score", "N", 4, 0}})
USE items
APPEND BLANK
REPLACE NAME WITH "Zulu", SCORE WITH 50
APPEND BLANK
REPLACE NAME WITH "Alpha", SCORE WITH 10
APPEND BLANK
REPLACE NAME WITH "Alpine", SCORE WITH 20
DELETE
APPEND BLANK
REPLACE NAME WITH "Beta", SCORE WITH 30
DELETE
APPEND BLANK
REPLACE NAME WITH "Delta", SCORE WITH 40
APPEND BLANK
REPLACE NAME WITH "Echo", SCORE WITH 45
INDEX ON NAME TO names
"#;

#[test]
fn softseek_skips_hidden_records_and_exact_does_not_change_character_seek_keys() {
    let workspace = Workspace::new();
    workspace.run(INDEXED_TABLE);
    assert_eq!(
        workspace.run(r#"
USE items
SET INDEX TO names
SEEK "Alpine"
?? RECNO(), FOUND(), DELETED()
SET EXACT ON
SEEK "Al"
? RECNO(), FOUND(), NAME = "Al"
SET DELETED ON
SEEK "Alpine"
? RECNO(), FOUND(), EOF()
SET SOFTSEEK ON
SEEK "Alpine"
? RECNO(), FOUND(), EOF()
SET FILTER TO SCORE > 40
SEEK "Alpine"
? RECNO(), FOUND(), EOF()
SEEK "E"
? RECNO(), FOUND(), EOF()
SEEK "zz"
? RECNO(), FOUND(), EOF()
SET SOFTSEEK OFF
SEEK "A"
? RECNO(), FOUND(), EOF()
SET FILTER TO
SET DELETED OFF
SEEK "Alpine"
? RECNO(), FOUND(), DELETED()
"#),
        b"3 .T. .T.\r\n2 .T. .F.\r\n7 .F. .T.\r\n5 .F. .F.\r\n6 .F. .F.\r\n6 .T. .F.\r\n7 .F. .T.\r\n7 .F. .T.\r\n3 .T. .T."
    );
}

#[test]
fn deleted_setting_applies_to_index_navigation_but_go_uses_physical_record_numbers() {
    let workspace = Workspace::new();
    workspace.run(INDEXED_TABLE);
    assert_eq!(
        workspace.run(
            r#"
USE items
SET INDEX TO names
SET DELETED ON
GO TOP
?? RECNO()
SKIP
? RECNO()
GO 4
? RECNO(), DELETED()
SKIP -1
? RECNO()
GO BOTTOM
SKIP -2
? RECNO()
SET DELETED OFF
GO TOP
SKIP 2
? RECNO(), DELETED()
"#
        ),
        b"2\r\n5\r\n4 .T.\r\n2\r\n5\r\n4 .T."
    );
}

#[test]
fn numeric_softseek_uses_the_next_key_and_relations_do_an_exact_seek() {
    let workspace = Workspace::new();
    workspace.run(INDEXED_TABLE);
    assert_eq!(
        workspace.run(
            r#"
USE items
INDEX ON SCORE TO scores
SET SOFTSEEK ON
SET DELETED ON
SEEK 20
?? RECNO(), FOUND(), SCORE
SEEK 40
? RECNO(), FOUND(), SCORE
SEEK 51
? RECNO(), FOUND(), EOF()
DBCREATE("parent", {{"key", "N", 4, 0}})
USE parent NEW
APPEND BLANK
REPLACE KEY WITH 20
SET RELATION TO KEY INTO items
? EMPTY(items->NAME)
REPLACE KEY WITH 40
GO TOP
? items->SCORE
"#
        ),
        b"5 .F. 40\r\n5 .T. 40\r\n7 .F. .T.\r\n.T.\r\n40"
    );
}
