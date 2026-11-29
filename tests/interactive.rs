use std::io;
use std::process::Command;
use std::time::Duration;

use heritage_clipper::{run, run_console};
use heritage_dos_console::{
    Attr, COLS, ConsoleBackend, HeadlessBackend, KeyEvent, ROWS, ScreenBuffer, parse_scripted_keys,
};

fn session(source: &str, keys: &str) -> (ScreenBuffer, HeadlessBackend) {
    let mut backend = HeadlessBackend::with_keys(parse_scripted_keys(keys).unwrap());
    let screen = run_console(source, &mut backend).unwrap();
    assert_eq!(backend.last_frame(), Some(&screen));
    (screen, backend)
}

fn attr(byte: u8) -> Attr {
    Attr::from_dos_byte(byte)
}

#[test]
fn edits_and_navigates_multiple_gets_with_dos_colors() {
    let (screen, backend) = session(
        r#"
LOCAL cName := "ABCD ", cRole := "    "
SETCOLOR("W+/B, N/W")
CLS
@ 2, 4 SAY "Name:" GET cName
@ 3, 10 GET cRole PICTURE "!!!!"
READ
@ 6, 4 SAY "[" + cName + "] [" + cRole + "]"
"#,
        "HOME\nRIGHT\nINS\nTEXT:x\nINS\nDEL\nEND\nBS\nDOWN\nTEXT:dev\nBACKTAB\nTEXT:!\nTAB\nTEXT:x\nUP\nENTER\nENTER",
    );

    let lines = screen.render_text_lines();
    assert!(lines[2].starts_with("    Name: AxC! "));
    assert!(lines[3].starts_with("          DEVX"));
    assert!(lines[6].starts_with("    [AxC! ] [DEVX]"));
    assert_eq!(backend.frames()[0].cursor(), (2, 10, true));
    assert_eq!(backend.frames()[0].cell(2, 10).unwrap().attr, attr(0x70));
    assert_eq!(backend.frames()[0].cell(3, 10).unwrap().attr, attr(0x1f));
    assert!(backend.frames().iter().any(|frame| {
        frame.cell(2, 10).unwrap().attr == attr(0x1f)
            && frame.cell(3, 10).unwrap().attr == attr(0x70)
    }));
    assert_eq!(screen.cell(3, 10).unwrap().attr, attr(0x1f));
}

#[test]
fn applies_distinct_colors_to_a_combined_say_and_get() {
    let (screen, backend) = session(
        r#"
LOCAL cOne := "A", cTwo := "B"
SETCOLOR("R/B,G/N,,,BG/GR")
@ 1, 2 SAY "Label" COLOR "W/N" GET cOne COLOR "R/N,B/W"
@ 2, 2 GET cTwo
READ
"#,
        "ENTER\nENTER",
    );
    let first = &backend.frames()[0];
    assert_eq!(first.cell(1, 2).unwrap().attr, attr(0x07));
    assert_eq!(first.cell(1, 8).unwrap().attr, attr(0x71));
    assert_eq!(first.cell(2, 2).unwrap().attr, attr(0x63));
    assert_eq!(screen.cell(1, 8).unwrap().attr, attr(0x04));
    assert_eq!(screen.cell(2, 2).unwrap().attr, attr(0x63));
}

#[test]
fn escape_or_exhausted_input_restores_fields_and_leaves_locals_intact() {
    let source = r#"
LOCAL cOne := "ONE", cTwo := "TWO"
@ 2, 3 GET cOne
@ 3, 3 GET cTwo
READ
@ 4, 3 SAY cOne + " " + cTwo
READ
"#;
    for ending in ["\nESC", ""] {
        let (screen, backend) = session(source, &format!("TEXT:abc\nENTER\nTEXT:xyz{ending}"));
        let lines = screen.render_text_lines();
        assert!(lines[2].starts_with("   ONE"));
        assert!(lines[3].starts_with("   TWO"));
        assert!(lines[4].starts_with("   ONE TWO"));
        assert!(
            backend
                .frames()
                .iter()
                .any(|frame| frame.cell(3, 3).unwrap().ch == b'x')
        );
    }
}

#[test]
fn reads_integer_and_logical_pictures_and_encodes_typed_cp437() {
    let (screen, _) = session(
        r#"
LOCAL nNumber := 42, lChoice := .F., cText := " "
@ 1, 2 GET nNumber PICTURE "999"
@ 2, 2 GET lChoice PICTURE "L"
@ 3, 2 GET cText PICTURE "!"
READ
@ 4, 2 SAY nNumber
@ 5, 2 SAY lChoice
"#,
        "TEXT:-x7\nTAB\nTEXT:y\nDOWN\nTEXT:é\nENTER",
    );
    let lines = screen.render_text_lines();
    assert!(lines[1].starts_with("   -7"));
    assert!(lines[2].starts_with("  T"));
    assert_eq!(screen.cell(3, 2).unwrap().ch, 0x90);
    assert!(lines[4].starts_with("  -7"));
    assert!(lines[5].starts_with("  .T."));
}

#[test]
fn draws_boxes_and_restores_exact_oem_bytes_and_attributes() {
    let (screen, backend) = session(
        r#"
LOCAL cSaved, cPrevious, nCursor, nRow, nCol
cPrevious := SETCOLOR("W+/B, N/W")
CLEAR SCREEN
@ 1, 1 TO 5, 12 DOUBLE
@ 2, 3 SAY CHR(1) + CHR(255) COLOR "GR+/R*"
@ 6, 1 TO 8, 3
@ 6, 6, 8, 8 BOX "12345678."
cSaved := SAVESCREEN(1, 1, 2, 5)
IF LEN(cSaved) == 20
    INKEY()
    @ 1, 1 SAY "CLASH"
    RESTSCREEN(1, 1, 2, 5, cSaved)
    RESTSCREEN(10, 20, 11, 24, cSaved)
ENDIF
SET CURSOR OFF
nCursor := SETCURSOR(1)
@ 14, 2 SAY cPrevious + " " + SETCOLOR()
nRow := ROW()
nCol := COL()
@ 15, 2 SAY nCursor
@ 16, 2 SAY ALLTRIM(STR(nRow)) + " " + ALLTRIM(STR(nCol))
"#,
        "",
    );
    let before = &backend.frames()[0];
    assert_eq!(screen.cell(1, 1).unwrap().ch, 0xc9);
    assert_eq!(screen.cell(5, 12).unwrap().ch, 0xbc);
    assert_eq!(screen.cell(2, 3).unwrap().ch, 1);
    assert_eq!(screen.cell(2, 4).unwrap().ch, 255);
    assert_eq!(screen.cell(2, 3).unwrap().attr, attr(0xce));
    assert_eq!(screen.cell(6, 1).unwrap().ch, 0xda);
    assert_eq!(screen.cell(7, 7).unwrap().ch, b'.');
    assert_eq!(screen.cell(7, 8).unwrap().ch, b'4');
    assert_eq!(screen.cell(8, 6).unwrap().ch, b'7');
    for row in 0..2 {
        for col in 0..5 {
            let original = before.cell(1 + row, 1 + col);
            assert_eq!(screen.cell(1 + row, 1 + col), original);
            assert_eq!(screen.cell(10 + row, 20 + col), original);
        }
    }
    let lines = screen.render_text_lines();
    assert!(lines[14].starts_with("  W/N,N/W W+/B, N/W"));
    assert!(lines[15].starts_with("  0"));
    assert!(lines[16].starts_with("  14 19"));
    assert!(screen.cursor().2);
}

#[test]
fn maps_inkey_codes_through_a_while_loop() {
    let (screen, _) = session(
        r#"
LOCAL nRow := 0
DO WHILE nRow < 25
    @ nRow, 0 SAY INKEY()
    nRow := nRow + 1
ENDDO
"#,
        "ENTER\nESC\nUP\nDOWN\nLEFT\nRIGHT\nHOME\nEND\nPGUP\nPGDN\nINS\nDEL\nTAB\nBS\nF1\nF2\nF3\nF4\nF5\nF6\nF7\nF8\nF9\nF10\nTEXT:Z",
    );
    let codes = [
        13, 27, 5, 24, 19, 4, 1, 6, 18, 3, 22, 7, 9, 8, 28, -1, -2, -3, -4, -5, -6, -7, -8, -9, 90,
    ];
    for (line, code) in screen.render_text_lines().into_iter().zip(codes) {
        assert_eq!(line.trim_end(), code.to_string());
    }
}

#[test]
fn inkey_uses_distinct_poll_block_and_timeout_modes() {
    #[derive(Default)]
    struct RecordingBackend(Vec<Option<Duration>>);

    impl ConsoleBackend for RecordingBackend {
        fn present(&mut self, _: &ScreenBuffer) -> io::Result<()> {
            Ok(())
        }

        fn read_key(&mut self, timeout: Option<Duration>) -> io::Result<Option<KeyEvent>> {
            self.0.push(timeout);
            Ok(None)
        }
    }

    let mut backend = RecordingBackend::default();
    let screen = run_console(
        "@ 0, 0 SAY INKEY()\n@ 1, 0 SAY INKEY(0)\n@ 2, 0 SAY INKEY(2)",
        &mut backend,
    )
    .unwrap();
    assert_eq!(
        backend.0,
        [Some(Duration::ZERO), None, Some(Duration::from_secs(2))]
    );
    assert_eq!(screen.cell(2, 0).unwrap().ch, b'0');
}

#[test]
fn keeps_batch_bytes_and_scrolls_console_output() {
    let mut output = Vec::new();
    let source = "? 'one', 2, .T., NIL\n?? 'tail'\n?";
    run(source, &mut output).unwrap();
    assert_eq!(output, b"\r\none 2 .T. NILtail\r\n");

    let (screen, _) = session(
        "@ MAXROW() - 1, 0 SAY 'previous'\n@ MAXROW(), MAXCOL() SAY 'Z'\n?? 'X'\n? 'next'\n?? '!'\nSET CURSOR OFF",
        "",
    );
    let lines = screen.render_text_lines();
    assert_eq!(lines.len(), ROWS);
    assert!(lines.iter().all(|line| line.chars().count() == COLS));
    assert!(lines[21].starts_with("previous"));
    assert!(lines[22].ends_with('X'));
    assert!(lines[24].starts_with("next!"));
    assert_eq!(screen.cursor(), (24, 5, false));
}

#[test]
fn handles_loop_control_nested_returns_and_invalid_blocks() {
    let mut output = Vec::new();
    run(
        r#"
LOCAL n := 0
DO WHILE .T.
    n := n + 1
    IF n < 2
        LOOP
    ENDIF
    DO WHILE .T.
        EXIT
    ENDDO
    ?? n, Find()
    EXIT
ENDDO
FUNCTION Find
DO WHILE .T.
    IF .T.
        RETURN 7
    ENDIF
ENDDO
"#,
        &mut output,
    )
    .unwrap();
    assert_eq!(output, b"2 7");

    for (source, message) in [
        ("DO WHILE .T.", "DO WHILE requires ENDDO"),
        ("LOOP", "EXIT and LOOP require DO WHILE"),
        ("DO WHILE 1\nENDDO", "DO WHILE requires a logical condition"),
        ("DO WHILE .T.\nENDDO", "execution step limit exceeded"),
    ] {
        assert_eq!(run(source, &mut Vec::new()).unwrap_err().message, message);
    }
}

#[test]
fn formats_bounded_scalar_values_using_clipper_functions() {
    let mut output = Vec::new();
    run(
        r#"
?? "[" + PADR("a", 4, "0") + "]"
?? "[" + PADR("abcd", 2) + "]"
?? "[" + ALLTRIM("   Abc   ") + "]"
?? "[" + TRIM("   Abc   ") + "]"
?? UPPER("aBc") + LOWER("AbC")
?? LEN("abc")
?? "[" + STR(7, 6, 2) + "]" + STR(100, 2)
?? VAL(" -20.4f"), VAL("nonnumeric")
?? TRANSFORM("ab", "!!"), TRANSFORM(7, "999"), TRANSFORM(.T., "L")
"#,
        &mut output,
    )
    .unwrap();
    assert_eq!(
        output,
        b"[a000][ab][Abc][   Abc]ABCabc3[  7.00]**-20 0AB   7 T"
    );
}

#[test]
fn preserves_existing_identifiers_and_procedure_resolution() {
    let mut output = Vec::new();
    run(
        r#"
LOCAL READ := 1, CLS := 1
READ := READ + CLS
DO WHILE WITH READ
?? READ, LEN()
PROCEDURE While(n)
n := n + 1
FUNCTION Len
RETURN 8
"#,
        &mut output,
    )
    .unwrap();
    assert_eq!(output, b"3 8");
}

#[test]
fn runs_customer_demo_through_the_headless_cli() {
    let (screen, backend) = session(
        include_str!("../examples/customer_form.prg"),
        include_str!("../examples/customer_form.keys"),
    );
    let lines = screen.render_text_lines();
    assert!(lines[1].starts_with("  ╔"));
    assert!(lines[6].starts_with("  ║     Name:   Ada Lovelace"));
    assert!(lines[8].starts_with("  ║     City:   Sao Paulo"));
    assert!(lines[10].starts_with("  ║     Role:   ANALYST"));
    assert!(lines[16].contains("Review the customer details."));
    assert!(lines[18].contains("Confirmed: Ada Lovelace / Sao Paulo / ANALYST"));
    assert!(lines[20].contains("Press any key to exit."));
    assert!(!screen.cursor().2);
    assert!(
        backend
            .frames()
            .iter()
            .any(|frame| frame.render_text_lines()[15].contains("Keep these customer details?"))
    );

    let output = Command::new(env!("CARGO_BIN_EXE_heritage-clipper"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "run",
            "--headless-keys",
            "examples/customer_form.keys",
            "examples/customer_form.prg",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    assert!(output.stderr.is_empty());
    assert_eq!(
        output.stdout,
        format!("{}\n", screen.render_snapshot()).as_bytes()
    );
}
