use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use heritage_clipper::{Error, run_console, run_in};
use heritage_dos_console::{HeadlessBackend, ScreenBuffer};

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
        fs::create_dir_all(&root).unwrap();
        loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = root.join(format!("stage-6g-{}-{serial}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{error}"),
            }
        }
    }

    fn execute(&self, source: &str) -> Result<Vec<u8>, Error> {
        let mut output = Vec::new();
        run_in(source, &self.0, &mut output)?;
        Ok(output)
    }

    fn run(&self, source: &str) -> Vec<u8> {
        self.execute(source).unwrap()
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.0.join(name)).unwrap()
    }

    fn sales() -> Self {
        let workspace = Self::new();
        workspace.run(
            r#"
DBCREATE("sales", {{"NAME", "C", 8, 0}, {"ID", "N", 3, 0}})
USE sales
APPEND BLANK
REPLACE NAME WITH "Zulu", ID WITH 1
APPEND BLANK
REPLACE NAME WITH "Alpha", ID WITH 2
APPEND BLANK
REPLACE NAME WITH "Gamma", ID WITH 3
APPEND BLANK
REPLACE NAME WITH "Beta", ID WITH 4
"#,
        );
        workspace
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn cell(screen: &ScreenBuffer, row: usize, col: usize) -> (u8, u8) {
    let cell = screen.cell(row, col).unwrap();
    (cell.ch, cell.attr.to_dos_byte())
}

#[test]
fn positioning_and_device_output_share_the_live_cursor_and_color_settings() {
    let mut backend = HeadlessBackend::new();
    let screen = run_console(
        r#"
LOCAL nRow := SETPOS(2, 3), old := SETCOLOR("G+/B"), result
DEVOUT(CHR(218))
?? "A"
@ ROW(), COL() SAY "B"
result := DEVPOS(4, 6)
DEVOUT(DTOC(STOD("20240102")), "R/W")
DEVOUT(7)
@ 6, 0 SAY STR(nRow, 1) + VALTYPE(result) + " " + old + " " + SETCOLOR()
DEVPOS(MAXROW(), MAXCOL())
DEVOUT("Z")
"#,
        &mut backend,
    )
    .unwrap();
    assert_eq!(cell(&screen, 2, 3), (218, 0x1a));
    assert_eq!(cell(&screen, 2, 4), (b'A', 0x1a));
    assert_eq!(cell(&screen, 2, 5), (b'B', 0x1a));
    assert!(screen.render_text_lines()[4][6..].starts_with("01/02/247"));
    assert_eq!(cell(&screen, 4, 13), (b'4', 0x74));
    assert_eq!(cell(&screen, 4, 14), (b'7', 0x1a));
    assert!(screen.render_text_lines()[6].starts_with("2U W/N,N/W G+/B,N/W"));
    assert_eq!(cell(&screen, 24, 79), (b'Z', 0x1a));
    assert_eq!(screen.cursor(), (24, 79, true));
    assert_eq!(backend.last_frame(), Some(&screen));
}

#[test]
fn scroll_moves_cells_in_both_axes_and_fills_with_the_standard_color() {
    let mut backend = HeadlessBackend::new();
    let screen = run_console(
        r#"
@ 0, 0 SAY "!"
@ 1, 1 SAY "ABC" COLOR "W/R"
@ 2, 1 SAY "DEF" COLOR "R/W"
@ 3, 1 SAY "GHI" COLOR "B/W"
@ 2, 4 SAY "?"
SETPOS(9, 7)
SETCOLOR("G/B")
SCROLL(1, 1, 3, 3, 1, -1)
INKEY()
SCROLL(1, 1, 3, 3, -1, 1)
INKEY()
SCROLL(2, 2, 2, 3)
"#,
        &mut backend,
    )
    .unwrap();
    let frames = backend.frames();
    assert_eq!(cell(&frames[0], 1, 1), (b' ', 0x12));
    assert_eq!(cell(&frames[0], 1, 2), (b'D', 0x74));
    assert_eq!(cell(&frames[0], 2, 3), (b'H', 0x71));
    assert_eq!(cell(&frames[0], 3, 3), (b' ', 0x12));
    assert_eq!(cell(&frames[1], 1, 1), (b' ', 0x12));
    assert_eq!(cell(&frames[1], 2, 1), (b'D', 0x74));
    assert_eq!(cell(&frames[1], 2, 2), (b'E', 0x74));
    assert_eq!(cell(&frames[1], 3, 1), (b'G', 0x71));
    assert_eq!(cell(&frames[1], 3, 3), (b' ', 0x12));
    assert_eq!(cell(&screen, 2, 2), (b' ', 0x12));
    assert_eq!(cell(&screen, 0, 0), (b'!', 0x07));
    assert_eq!(cell(&screen, 2, 4), (b'?', 0x07));
    assert_eq!(screen.cursor(), (9, 7, true));
}

#[test]
fn scroll_defaults_to_the_whole_screen_and_accepts_omitted_coordinates() {
    let mut backend = HeadlessBackend::new();
    let screen = run_console(
        r#"
@ 0, 0 SAY "AB"
@ 24, 79 SAY "Z"
SCROLL(, , 0, , , -1)
INKEY()
SCROLL(5, 5, 3, 3)
SCROLL(0, 0, 0, 0, 0, 0)
SETCOLOR("N/W")
SCROLL()
"#,
        &mut backend,
    )
    .unwrap();
    assert_eq!(cell(&backend.frames()[0], 0, 0), (b' ', 0x07));
    assert_eq!(cell(&backend.frames()[0], 0, 1), (b'A', 0x07));
    assert_eq!(cell(&backend.frames()[0], 0, 2), (b'B', 0x07));
    assert_eq!(cell(&backend.frames()[0], 24, 79), (b'Z', 0x07));
    for row in 0..25 {
        for col in 0..80 {
            assert_eq!(cell(&screen, row, col), (b' ', 0x70));
        }
    }
}

#[test]
fn functional_work_areas_open_select_close_and_reuse_slots() {
    let workspace = Workspace::sales();
    assert_eq!(
        workspace.run(
            r#"
LOCAL file := "sales.dbf", opened
DBCREATE("other", {{"ID", "N", 3, 0}})
opened := DBUSEAREA(, , file)
?? VALTYPE(opened), ALIAS(1), RECNO()
DBUSEAREA(.T., "dbfntx", "other", "Other_A", .T.)
? ALIAS(), ALIAS(2), EOF()
DBSELECTAREA("sAlEs")
? ALLTRIM(NAME)
DBSELECTAREA(2)
? VALTYPE(DBCLOSEAREA()), ALIAS() == "", ALIAS(1)
DBSELECTAREA(0)
DBUSEAREA(.F., , "other", "Replacement")
? ALIAS(2), ALIAS(1)
DBUSEAREA(, , "other", "NewName")
? ALIAS(2)
? VALTYPE(DBCLOSEALL()), ALIAS(1) == "", ALIAS(2) == ""
DBUSEAREA(, , "sales")
? ALIAS(1), EOF()
"#,
        ),
        b"U SALES 1\r\nOTHER_A OTHER_A .T.\r\nZulu\r\nU .T. SALES\r\nREPLACEMENT SALES\r\nNEWNAME\r\nU .T. .T.\r\nSALES .F."
    );
}

#[test]
fn functional_sharing_modes_reject_incompatible_opens() {
    let workspace = Workspace::sales();
    assert_eq!(
        workspace.run(
            "DBUSEAREA(, , 'sales', 'first', .T.)\nDBUSEAREA(.T., , 'sales', 'second', .T.)\n?? ALIAS(1), ALIAS(2)",
        ),
        b"FIRST SECOND"
    );
    for (first, second) in [(".F.", ".T."), (".T.", ".F."), ("NIL", "NIL")] {
        let error = workspace
            .execute(&format!(
                "DBUSEAREA(, , 'sales', 'first', {first})\nDBUSEAREA(.T., , 'sales', 'second', {second})",
            ))
            .unwrap_err();
        assert_eq!(error.line, 2);
        assert!(error.message.contains("incompatible sharing"));
    }
    assert_eq!(
        workspace.run(
            "DBUSEAREA(, , 'sales')\nDBCLOSEAREA()\nDBUSEAREA(.T., , 'sales', 'reused')\n?? ALIAS(1)",
        ),
        b"REUSED"
    );
}

#[test]
fn read_only_areas_support_navigation_and_protect_table_and_index_bytes() {
    let workspace = Workspace::sales();
    workspace.run("USE sales\nINDEX ON NAME TO names");
    let old_index = workspace.read("names.ntx");
    workspace.run("USE sales\nREPLACE NAME WITH 'Delta'");
    let table = workspace.read("sales.dbf");
    assert_eq!(
        workspace.run(
            "DBUSEAREA(, , 'sales', , , .T.)\nSET INDEX TO names\n?? DBSEEK('Delta'), RECNO(), ALLTRIM(NAME)",
        ),
        b".T. 1 Delta"
    );
    for operation in [
        "DBAPPEND()",
        "DBDELETE()",
        "DBRECALL()",
        "FIELDPUT(1, 'Changed')",
        "REPLACE NAME WITH 'Changed'",
        "INDEX ON ID TO ids",
        "PACK",
        "ZAP",
    ] {
        let error = workspace
            .execute(&format!("DBUSEAREA(, , 'sales', , , .T.)\n{operation}",))
            .unwrap_err();
        assert_eq!(error.line, 2);
        assert_eq!(error.message, "table is open read-only", "{operation}");
    }
    assert_eq!(workspace.read("sales.dbf"), table);
    assert_eq!(workspace.read("names.ntx"), old_index);
    assert!(!workspace.0.join("ids.ntx").exists());
}

#[test]
fn navigation_functions_follow_index_filters_and_relations() {
    let workspace = Workspace::sales();
    assert_eq!(
        workspace.run(
            r#"
DBCREATE("child", {{"ID", "N", 3, 0}})
USE child
APPEND BLANK
REPLACE ID WITH 11
APPEND BLANK
REPLACE ID WITH 22
APPEND BLANK
REPLACE ID WITH 33
APPEND BLANK
REPLACE ID WITH 44
DBUSEAREA(.T., , "sales")
INDEX ON NAME TO names
SET RELATION TO ID INTO child
DBSETFILTER({|| ID <> 3})
? VALTYPE(DBGoTop()), RECNO(), child->ID
DBSKIP()
? RECNO(), child->ID
DBSKIP(0)
? RECNO()
DBGOBOTTOM()
? RECNO(), child->ID
DBSKIP()
? EOF(), child->ID
DBSKIP(-2)
? RECNO(), BOF(), child->ID
DBSKIP(-20)
? RECNO(), BOF()
DBGOTO(3)
? RECNO(), child->ID
DBGOTO(99)
? RECNO(), EOF(), child->ID
DBCLEARFILTER()
DBGOTOP()
? RECNO(), child->ID
DBSELECTAREA("child")
DBCLOSEAREA()
DBSELECTAREA("sales")
DBGOBOTTOM()
? RECNO()
"#,
        ),
        b"\r\nU 2 22\r\n4 44\r\n4\r\n1 11\r\n.T. 0\r\n4 .F. 44\r\n2 .T.\r\n3 33\r\n5 .T. 0\r\n2 22\r\n1"
    );
}

#[test]
fn seek_honors_soft_seek_overrides_and_skips_filtered_and_deleted_duplicates() {
    let workspace = Workspace::sales();
    assert_eq!(
        workspace.run(
            r#"
USE sales
DBGOTO(1)
REPLACE NAME WITH "Alpha"
DBDELETE()
DBAPPEND()
REPLACE NAME WITH "Alpha", ID WITH 5
INDEX ON NAME TO names
SET DELETED ON
DBSETFILTER({|| ID <> 2})
?? DBSEEK("Al"), RECNO(), FOUND()
? DBSEEK("B", .F.), RECNO(), FOUND()
? DBSEEK("Baa"), EOF()
? DBSEEK("Baa", .T.), ALLTRIM(NAME), FOUND()
? DBSEEK("Baa"), EOF()
SET SOFTSEEK ON
? DBSEEK("Baa", .F.), EOF()
? DBSEEK("Baa"), ALLTRIM(NAME), FOUND()
? DBSEEK("Z"), EOF()
DBSETORDER(0)
DBGOTO(4)
? DBSEEK("Alpha"), RECNO()
"#,
        ),
        b".T. 5 .T.\r\n.T. 4 .T.\r\n.F. .T.\r\n.F. Beta .F.\r\n.F. .T.\r\n.F. .T.\r\n.F. Beta .F.\r\n.F. .T.\r\n.F. 4"
    );
}

#[test]
fn append_delete_and_recall_persist_and_order_changes_keep_the_current_record() {
    let workspace = Workspace::sales();
    assert_eq!(
        workspace.run(
            r#"
USE sales
INDEX ON NAME TO names
INDEX ON ID TO ids
SET INDEX TO names, ids
?? ORDSETFOCUS(), RECNO()
? ORDSETFOCUS("iDs"), ORDSETFOCUS(), RECNO()
? ORDSETFOCUS("unknown"), ORDSETFOCUS()
? ORDSETFOCUS(1), ORDSETFOCUS(), RECNO()
? VALTYPE(DBSETORDER(2)), ORDSETFOCUS(), RECNO()
? ORDSETFOCUS(0), ORDSETFOCUS() == "", RECNO()
? VALTYPE(DBAPPEND()), RECNO(), RECCOUNT(), ID
FIELDPUT(1, "Delta")
FIELDPUT(2, 12)
? VALTYPE(DBDELETE()), DELETED()
DBCLOSEALL()
"#,
        ),
        b"NAMES 2\r\nNAMES IDS 2\r\nIDS IDS\r\nIDS NAMES 2\r\nU IDS 2\r\nIDS .T. 2\r\nU 5 5 0\r\nU .T."
    );
    assert_eq!(
        workspace.run(
            r#"
DBUSEAREA(, , "sales")
SET INDEX TO names, ids
?? DBSEEK("Delta"), DELETED(), RECNO()
? VALTYPE(DBRECALL()), DELETED()
DBSETORDER(2)
? DBSEEK(12), ALLTRIM(NAME), RECNO()
"#,
        ),
        b".T. .T. 5\r\nU .F.\r\n.T. Delta 5"
    );
    assert_eq!(workspace.run("USE sales\nGO 5\n?? DELETED()"), b".F.");
}

#[test]
fn filter_blocks_and_dbeval_share_work_area_visibility_and_record_scopes() {
    let workspace = Workspace::sales();
    assert_eq!(
        workspace.run(
            r#"
LOCAL cutoff := 2, seen := "", result
DBUSEAREA(, , "sales", "Main", .T.)
DBSETFILTER({|| ID >= cutoff}, "ID >= cutoff")
DBUSEAREA(.T., , "sales", "Other", .T.)
?? DBFILTER() == "", RECNO()
DBSELECTAREA("Main")
? DBFILTER()
DBGOTO(1)
result := DBEVAL({|| seen := seen + ALLTRIM(NAME)}, {|| ID <> 3})
? seen, VALTYPE(result), EOF()
seen := ""
DBGOTO(2)
DBEVAL({|| seen := seen + ALLTRIM(NAME)}, {|| ID == 4}, , 2)
? seen == "", RECNO()
DBEVAL({|| seen := seen + ALLTRIM(NAME)}, , {|| ID < 4})
? seen, RECNO()
seen := ""
DBEVAL({|| seen := seen + ALLTRIM(NAME)}, , , 3, 2, .T.)
? seen, RECNO()
seen := ""
DBGOTO(3)
DBEVAL({|| seen := seen + ALLTRIM(NAME)}, , , , , .T.)
? seen, EOF()
cutoff := 4
DBGOTOP()
? RECNO()
DBSETFILTER({|| ID == 3})
GO TOP
? RECNO(), DBFILTER() == ""
DBCLEARFILTER()
DBGOTOP()
? RECNO(), DBFILTER() == ""
SET FILTER TO ID > 3
? DBFILTER()
DBEVAL({|| DBDELETE()})
SET DELETED ON
DBGOTOP()
? EOF(), BOF()
"#,
        ),
        b".T. 1\r\nID >= cutoff\r\nAlphaBeta U .T.\r\n.T. 3\r\nGamma 4\r\nAlpha 2\r\nGammaBeta .T.\r\n4\r\n3 .T.\r\n1 .T.\r\nID > 3\r\n.T. .T."
    );
}

#[test]
fn functional_calls_validate_arguments_and_protect_active_record_scopes() {
    let workspace = Workspace::sales();
    for (statement, message) in [
        ("DBUSEAREA(, 'DBFCDX', 'sales')", "DBFNTX driver"),
        (
            "DBUSEAREA(, , 'sales', '1invalid')",
            "invalid work area alias",
        ),
        ("DBUSEAREA(, , 'sales', , 1)", "expected a logical value"),
        ("DBUSEAREA(, , NIL)", "expected a character value"),
        ("DBSELECTAREA('unknown')", "unknown work area"),
        ("DBGOTO()", "incorrect number of function arguments"),
        ("DBSETFILTER(.T.)", "expected a codeblock"),
        ("DBSETFILTER({|| .T.}, 3)", "expected a character value"),
        (
            "DBEVAL({|| DBCLOSEALL()})",
            "changes the record scope inside DBEVAL",
        ),
        (
            "DBEVAL({|| NIL}, {|| DBDELETE()})",
            "mutation inside a record condition",
        ),
    ] {
        let error = workspace
            .execute(&format!("USE sales\n{statement}"))
            .unwrap_err();
        assert_eq!(error.line, 2);
        assert!(error.message.contains(message), "{statement}: {error}");
    }
}
