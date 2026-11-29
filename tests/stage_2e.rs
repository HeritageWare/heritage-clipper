use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use heritage_clipper::{run, run_console, run_in};
use heritage_dos_console::{HeadlessBackend, ScreenBuffer, parse_scripted_keys};

fn batch(source: &str) -> Vec<u8> {
    let mut output = Vec::new();
    run(source, &mut output).unwrap();
    output
}

fn scripted(source: &str, keys: &str) -> (ScreenBuffer, HeadlessBackend) {
    let mut backend = HeadlessBackend::with_keys(parse_scripted_keys(keys).unwrap());
    let screen = run_console(source, &mut backend).unwrap();
    (screen, backend)
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("clipper-stage-2e-{}-{serial}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, contents).unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn expands_commands_translations_and_result_markers() {
    let source = r#"
#define OFFSET 2
#command printval <expr> [ AS <label> ] => ? EVAL(<{expr}>) [, <(label)>]
#translate DOUBLE(<n>) => (<n> * 2)
#translate SHOWSOURCE(<expr>) => <"expr">
#translate ASARRAY(<items,...>) => {<items>}
#translate NAMELIST(<items,...>) => {<"items">}
#translate BLOCKLIST(<items,...>) => {<{items}>}

LOCAL n := 5, a, b
prin n + DOUBLE(OFFSET)
PRINTVAL DOUBLE(n) AS total
PRINTVAL n AS ("dynamic " + "label")
? SHOWSOURCE(n + 1), SHOWSOURCE('a"b' + "c'd")
a := ASARRAY(1, DOUBLE(2), {8, 9})
? ALEN(a), a[2], a[3][2]
a := NAMELIST(n + 1, ALEN({1, 2}))
b := BLOCKLIST(n + 1, n + 2)
? a[1], a[2], EVAL(b[1]), EVAL(b[2])
"#;
    assert_eq!(
        batch(source),
        b"\r\n9\r\n10 total\r\n5 dynamic label\r\nn + 1 'a\"b' + \"c'd\"\r\n3 4 9\r\nn + 1 ALEN({1, 2}) 6 7"
    );
}

#[test]
fn uses_latest_rules_and_matches_adjacent_optional_clauses_in_either_order() {
    let source = r#"
#command DISPLAY <x> => ? 0
#command DISPLAY <x> [ AS <label> ] [ PLUS <amount> ] => ? <x> [+ <amount>] [, <(label)>]
#translate FLAG => 1
#translate FLAG => 2
DISPLAY FLAG PLUS 3 AS Label
DISPLAY 4 AS ("text") PLUS 6
DISPLAY 7
"#;
    assert_eq!(batch(source), b"\r\n5 Label\r\n10 text\r\n7");

    let error = run(
        "#command DISPLAY <x> => ? <x>\n?? DISPLAY 3",
        &mut Vec::new(),
    )
    .unwrap_err();
    assert_eq!(error.line, 2);
}

#[test]
fn skips_literals_and_comments_and_honors_nested_conditionals() {
    let source = r#"
#define ACTIVE
#define VALUE 7
#translate SWAP => VALUE
#ifdef ACTIVE
    #ifndef MISSING
        ?? SWAP, "SWAP /* not a comment */", 'VALUE && SWAP'
    #else
        #include "absent.ch"
    #endif
#else
    #command SWAP => ?? 100
    this branch cannot parse
#endif
#undef ACTIVE
#ifdef ACTIVE
    invalid
#else
    #ifndef VALUE
        invalid
    #else
        ?? " // SWAP" // SWAP
        /* #undef VALUE
        * SWAP */
        ?? /* SWAP */ SWAP && VALUE
        * SWAP
    #endif
#endif
"#;
    assert_eq!(
        batch(source),
        b"7 SWAP /* not a comment */ VALUE && SWAP // SWAP7"
    );
}

#[test]
fn bounds_preprocessor_expansion_and_maps_diagnostics_to_physical_lines() {
    for (source, line, message) in [
        (
            "#translate LOOPBACK => LOOPBACK\n? LOOPBACK",
            2,
            "macro expansion limit exceeded",
        ),
        (
            "#command A => B\n#command B => A\nA",
            3,
            "macro expansion limit exceeded",
        ),
        (
            "#ifdef MISSING\n#else\n#else\n#endif",
            3,
            "unexpected #else",
        ),
        ("#ifndef MISSING\n?? 1", 1, "conditional requires #endif"),
        ("#command TEST <arg> => <other>", 1, "unknown result marker"),
        ("#translate X [Y => 1", 1, "unclosed optional match in rule"),
    ] {
        let error = run(source, &mut Vec::new()).unwrap_err();
        assert_eq!((error.line, error.message.as_str()), (line, message));
    }

    let scratch = Scratch::new();
    scratch.write(
        "rules.ch",
        "\n#define ACTIVE\n#command FAIL => ?? undeclared\n",
    );
    let error = run_in(
        "#include \"rules.ch\"\n#ifndef ACTIVE\n?? not compiled\n#endif\nFAIL",
        &scratch.0,
        &mut Vec::new(),
    )
    .unwrap_err();
    assert_eq!(error.line, 5);
    assert!(error.message.contains("undeclared local"));
}

#[test]
fn formats_text_logical_and_numeric_pictures() {
    let source = r#"
?? TRANSFORM("6175550199", "@R (999) 999-9999")
? TRANSFORM("abcde", "XX-XX"), TRANSFORM("abcd", "@!R AA-NX")
? TRANSFORM("abcdef", "@S3"), TRANSFORM("1- 7", "9##9")
? TRANSFORM(.T., "Y"), TRANSFORM(.F., "[L]")
? "[" + TRANSFORM(1234.5, "999,999.99") + "]"
? "[" + TRANSFORM(1234.5, "@E 999,999.99") + "]"
? "[" + TRANSFORM(0, "@Z 999,999.99") + "]"
? "[" + TRANSFORM(7, "@B 999") + "]", TRANSFORM(7, "@C ##9"), TRANSFORM(-7, "@X ##9")
? TRANSFORM(12.345, "999.99"), TRANSFORM(9999, "99.99")
? "[" + TRANSFORM(-123.5, "999,999.99") + "]"
"#;
    assert_eq!(
        batch(source),
        b"(617) 555-0199\r\nab-de AB-CD\r\nabc 1- 7\r\nY [F]\r\n[  1,234.50]\r\n[  1.234,50]\r\n[          ]\r\n[7  ]   7 CR   7 DB\r\n 12.35 **.**\r\n[   -123.50]"
    );
}

#[test]
fn edits_mask_classes_skips_literals_and_removes_only_inserted_literals() {
    let (screen, backend) = scripted(
        r#"
LOCAL phone := "4155550100", code := "old7", literal := "ab-cd"
@ 1, 2 GET phone PICTURE "@R (999) 999-9999"
@ 2, 2 GET code PICTURE "@!K ANXX"
@ 3, 2 GET literal PICTURE "AA-AA"
READ
@ 5, 0 SAY "[" + phone + "] [" + code + "] [" + literal + "]"
"#,
        "TEXT:617\nLEFT\nRIGHT\nTEXT:5550199\nTAB\nTEXT:1b7\nTAB\nTEXT:xyzw\nENTER",
    );
    let lines = screen.render_text_lines();
    assert!(lines[1].starts_with("  (617) 555-0199"));
    assert!(lines[2].starts_with("  B7  "));
    assert!(lines[3].starts_with("  xy-zw"));
    assert!(lines[5].starts_with("[6175550199] [B7  ] [xy-zw]"));
    assert!(
        backend
            .frames()
            .iter()
            .any(|frame| frame.cursor() == (1, 5, true))
    );
    assert!(!backend.frames().iter().any(|frame| {
        let (row, col, _) = frame.cursor();
        row == 1 && [2, 6, 7, 11].contains(&col)
    }));
}

#[test]
fn scrolls_character_get_and_keeps_contents_outside_the_viewport() {
    let (screen, backend) = scripted(
        r#"
LOCAL a := "abcdef", b := "wxyz"
@ 1, 4 GET a PICTURE "@!S3 XXXXXX"
@ 2, 4 GET b PICTURE "@K XXXX"
READ
@ 4, 0 SAY a + " [" + b + "]"
"#,
        "END\nTEXT:q\nTAB\nRIGHT\nTEXT:1\nENTER",
    );
    assert!(screen.render_text_lines()[4].starts_with("ABCDEQ [w1yz]"));
    assert!(backend.frames().iter().any(|frame| {
        frame.cursor() == (1, 6, true) && frame.render_text_lines()[1].starts_with("    DEF")
    }));
}

#[test]
fn edits_decimal_and_accounting_pictures_and_blanks_zero() {
    let (screen, backend) = scripted(
        r#"
LOCAL amount := 0, balance := -12.5, zero := 99
@ 1, 0 GET amount PICTURE "@EZ 999,999.99"
@ 2, 0 GET balance PICTURE "@XC 999.99"
@ 3, 0 GET zero PICTURE "@Z 999"
READ
@ 5, 0 SAY STR(amount, 8, 2) + " " + STR(balance, 8, 2) + " " + STR(zero, 3)
"#,
        "TEXT:1234,56\nTAB\nTEXT:-20.25\nTAB\nTEXT:0\nENTER",
    );
    let lines = screen.render_text_lines();
    assert!(backend.frames()[0].render_text_lines()[1].starts_with("           "));
    assert!(backend.frames()[0].render_text_lines()[2].starts_with(" 12.50 DB"));
    assert!(lines[1].starts_with("  1.234,56"));
    assert!(lines[2].starts_with(" 20.25 DB"));
    assert!(lines[3].starts_with("    "));
    assert!(lines[5].starts_with(" 1234.56   -20.25   0"));
}

#[test]
fn formats_and_calculates_dates_across_formats_and_centuries() {
    let source = r#"
LOCAL d := STOD("20000229"), blank := CTOD("")
?? DTOC(d), DTOS(d), YEAR(d), MONTH(d), DAY(d), DOW(d)
? DTOS(d + 1), DTOS(d - 1), (d + 366) - d, DTOS(1 + d)
? d > d - 1, d == STOD("20000229"), d <= d, d >= d + 1, d <> d + 1
? EMPTY(blank), EMPTY(0.00), EMPTY(.F.), EMPTY({}), EMPTY("  "), EMPTY(d), DOW(blank)
? "[" + DTOC(blank) + "]", "[" + DTOS(blank) + "]"
SET DATE BRITISH
SET CENTURY ON
? DTOC(d), DTOS(CTOD("29/02/2000"))
SET DATE FRENCH
? DTOC(d)
SET DATE GERMAN
? DTOC(d), DTOS(CTOD("29.02.2000"))
SET DATE TO ITALIAN
? DTOC(d)
SET DATE ANSI
? DTOC(d)
SET DATE JAPAN
? DTOC(d)
SET CENTURY OFF
? DTOC(d), DTOS(CTOD("99/12/23")), EMPTY(CTOD("00/02/29"))
SET DATE AMERICAN
? TRANSFORM(d, "@E"), TRANSFORM(d, "99-99-99"), TRANSFORM(d, "99/99/9999")
"#;
    assert_eq!(
        batch(source),
        b"02/29/00 20000229 2000 2 29 3\r\n20000301 20000228 366 20000301\r\n.T. .T. .T. .F. .T.\r\n.T. .T. .T. .T. .T. .F. 0\r\n[  /  /  ] [        ]\r\n29/02/2000 20000229\r\n29/02/2000\r\n29.02.2000 20000229\r\n29-02-2000\r\n2000.02.29\r\n2000/02/29\r\n00/02/29 19991223 .T.\r\n29/02/00 02-29-00 02/29/2000"
    );

    let error = run("?? STOD(\"99991231\") + 1", &mut Vec::new()).unwrap_err();
    assert_eq!(error.message, "date is outside the supported range");
}

#[test]
fn reads_dates_with_active_settings_and_keeps_focus_on_invalid_input() {
    let (screen, backend) = scripted(
        r#"
LOCAL long := STOD("20240229"), short := STOD("")
SET DATE GERMAN
SET CENTURY ON
@ 1, 3 GET long
SET DATE JAPAN
SET CENTURY OFF
@ 2, 3 GET short PICTURE "99-99-99"
READ
@ 4, 0 SAY DTOS(long) + " " + DTOS(short)
"#,
        "TEXT:31022024\nTAB\nHOME\nTEXT:29022024\nTAB\nTEXT:991231\nENTER",
    );
    assert!(backend.frames().iter().any(|frame| {
        frame.cursor().0 == 1 && frame.render_text_lines()[1].starts_with("   31.02.2024")
    }));
    let lines = screen.render_text_lines();
    assert!(lines[1].starts_with("   29.02.2024"));
    assert!(lines[2].starts_with("   99-12-31"));
    assert!(lines[4].starts_with("20240229 19991231"));
}

#[test]
fn date_clock_can_be_overridden_per_process() {
    let scratch = Scratch::new();
    let program = scratch.write("today.prg", "?? DTOS(DATE()), DOW(DATE())");
    let execute = |date| {
        Command::new(env!("CARGO_BIN_EXE_heritage-clipper"))
            .env("HERITAGE_CLIPPER_TODAY", date)
            .arg("run")
            .arg(&program)
            .output()
            .unwrap()
    };
    let output = execute("20240229");
    assert!(output.status.success());
    assert_eq!(output.stdout, b"20240229 5");
    let output = execute("20230229");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("requires a valid YYYYMMDD date"));
}

#[test]
fn replays_the_pictures_and_dates_example_through_the_cli() {
    let output = Command::new(env!("CARGO_BIN_EXE_heritage-clipper"))
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")))
        .args([
            "run",
            "--headless-keys",
            "examples/pictures_and_dates.keys",
            "examples/pictures_and_dates.prg",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let screen = String::from_utf8(output.stdout).unwrap();
    assert!(screen.contains("Stored phone: 6175550199"));
    assert!(screen.contains("Stored code:  B7"));
    assert!(screen.contains("Amount:       1.234,50"));
    assert!(screen.contains("Day after due date: 02/03/2028"));
}
