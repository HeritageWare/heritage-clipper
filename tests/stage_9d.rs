use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use heritage_clipper::{run, run_console, run_in};
use heritage_dos_console::HeadlessBackend;

fn execute(source: &str) -> Vec<u8> {
    let mut output = Vec::new();
    run(source, &mut output).unwrap();
    output
}

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
        fs::create_dir_all(&root).unwrap();
        loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = root.join(format!("stage-9d-{}-{serial}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{error}"),
            }
        }
    }

    fn execute(&self, source: &str) -> Vec<u8> {
        let mut output = Vec::new();
        run_in(source, &self.0, &mut output).unwrap();
        output
    }

    fn records() -> Self {
        let workspace = Self::new();
        workspace.execute(
            r#"
DBCREATE("records", {{"ID", "N", 3, 0}})
USE records
FOR n := 1 TO 3
   APPEND BLANK
   REPLACE ID WITH n
NEXT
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

#[test]
fn nested_sequences_recover_values_and_skip_inactive_recovery() {
    assert_eq!(
        execute(
            r#"
local outer := "unchanged", inner, payload := {42}
begin sequence
   begin sequence
      BREAK(payload)
      ? "missed inner break"
   recover using inner
      inner[1] := 43
   end sequence
   begin sequence
      BREAK "discarded"
      ? "missed break without recover"
   end
   begin sequence
      BREAK()
   recover using inner
      ?? inner
   end
recover using outer
   ? "unexpected outer recovery"
end sequence
? outer, payload[1]
BEGIN SEQUENCE
   BREAK
RECOVER
   ? "bare break"
END
"#,
        ),
        b"NIL\r\nunchanged 43\r\nbare break"
    );
}

#[test]
fn break_unwinds_do_function_and_codeblock_frames() {
    assert_eq!(
        execute(
            r#"
PROCEDURE Main
LOCAL value := 5, received, count := 0
BEGIN SEQUENCE
   DO Through WITH count
   ? "missed procedure break"
RECOVER USING received
   ?? value, count, EVAL(received)
END
BEGIN SEQUENCE
   ? Bounce(@count), "missed function break"
RECOVER USING received
   ? value, count, EVAL(received)
END
? Healthy(9)
RETURN

PROCEDURE Through(count)
LOCAL value := 20
? value + Bounce(@count)
count := 90
RETURN

FUNCTION Bounce(count)
LOCAL value := 8, raise := {|x| BREAK(x)}
count := count + 1
RETURN EVAL(raise, {|| value + count})

FUNCTION Healthy(value)
RETURN value + 1
"#,
        ),
        b"5 1 9\r\n5 2 10\r\n10"
    );
}

#[test]
fn recovery_can_break_to_an_outer_sequence_or_leave_a_loop() {
    assert_eq!(
        execute(
            r#"
LOCAL caught, attempts := 0
BEGIN SEQUENCE
   BEGIN SEQUENCE
      BREAK(6)
   RECOVER USING caught
      BREAK caught + 1
   END
   ? "missed rethrow"
RECOVER USING caught
   ?? caught
END
DO WHILE .T.
   BEGIN SEQUENCE
      DO WHILE .T.
         EXIT
      ENDDO
      attempts := attempts + 1
      BREAK(attempts)
   RECOVER USING caught
      IF caught == 1
         LOOP
      ENDIF
      EXIT
   END
ENDDO
? attempts, Recovered()

FUNCTION Recovered
BEGIN SEQUENCE
   BREAK()
RECOVER
   RETURN 19
END
"#,
        ),
        b"7\r\n2 19"
    );
}

#[test]
fn malformed_sequences_are_diagnosed_before_execution() {
    for (source, line, message) in [
        (
            "BEGIN SEQUENCE\n",
            1,
            "BEGIN SEQUENCE requires END [SEQUENCE]",
        ),
        ("RECOVER\n", 1, "unexpected RECOVER or END"),
        ("BEGIN SEQUENCE extra\nEND\n", 1, "unexpected tokens"),
        (
            "BEGIN SEQUENCE\nRECOVER USING\nEND\n",
            2,
            "expected local variable name",
        ),
        (
            "BEGIN SEQUENCE\nEND SEQUENCE extra\n",
            2,
            "unexpected tokens",
        ),
        ("BEGIN SEQUENCE\nRETURN 1\nEND\n", 2, "RETURN cannot leave"),
        (
            "DO WHILE .T.\nBEGIN SEQUENCE\nEXIT\nEND\nENDDO\n",
            3,
            "EXIT and LOOP cannot leave",
        ),
    ] {
        let error = run(source, &mut Vec::new()).unwrap_err();
        assert_eq!(error.line, line, "{source}");
        assert!(error.message.contains(message), "{error}");
    }
}

#[test]
fn errorblock_passes_error_objects_and_returns_the_previous_handler() {
    assert_eq!(
        execute(
            r#"
LOCAL default := ERRORBLOCK(), received, count := 0, old, handler
handler := {|problem| NoteError(problem, @count)}
old := ERRORBLOCK(handler)
?? VALTYPE(default), VALTYPE(old), VALTYPE(ERRORBLOCK())
BEGIN SEQUENCE
   DO Fail
   ? "missed runtime error"
RECOVER USING received
   ? count, VALTYPE(received), received:description, received:canRetry
END
old := ERRORBLOCK({|problem| BREAK(problem:description)})
BEGIN SEQUENCE
   IF "invalid condition"
   ENDIF
RECOVER USING received
   ? count, VALTYPE(received), received
END
ERRORBLOCK(old)
BEGIN SEQUENCE
   ? NotDefined()
RECOVER USING received
   ? count, received:description
END
ERRORBLOCK(default)
? VALTYPE(ERRORBLOCK())
RETURN

PROCEDURE Fail
? LOG(0)
RETURN

FUNCTION NoteError(problem, count)
count := count + 1
BREAK problem
"#,
        ),
        b"B B B\r\n1 O LOG requires a positive number .F.\r\n1 C IF requires a logical condition\r\n2 unknown procedure NOTDEFINED\r\nB"
    );
}

#[test]
fn default_handler_preserves_origin_and_custom_handler_runs_once() {
    let source = |setup: &str| {
        format!(
            "LOCAL default := ERRORBLOCK()\n{setup}\nBEGIN SEQUENCE\nDO Fail\nRECOVER\n?? 'unexpected recovery'\nEND\nRETURN\nPROCEDURE Fail\n? LOG(0)\nRETURN\nFUNCTION Report(e)\n? e:description\nRETURN\n"
        )
    };
    for (setup, expected) in [
        ("", b"".as_slice()),
        (
            "ERRORBLOCK({|e| Report(e)})",
            b"\r\nLOG requires a positive number".as_slice(),
        ),
        ("ERRORBLOCK({|e| EVAL(default, e)})", b"".as_slice()),
        (
            "ERRORBLOCK({|e| BREAK(e)})\nERRORBLOCK(default)",
            b"".as_slice(),
        ),
    ] {
        let source = source(setup);
        let line = source.lines().position(|line| line == "? LOG(0)").unwrap() + 1;
        let mut output = Vec::new();
        let error = run(&source, &mut output).unwrap_err();
        assert_eq!(error.line, line);
        assert_eq!(error.message, "LOG requires a positive number");
        assert_eq!(output, expected);
    }
}

#[test]
fn unhandled_break_and_errors_in_handlers_propagate() {
    let mut output = Vec::new();
    let error = run("ERRORBLOCK({|| Unexpected()})\nBREAK()\n", &mut output).unwrap_err();
    assert_eq!(error.line, 2);
    assert_eq!(error.message, "BREAK requires an active BEGIN SEQUENCE");
    assert!(output.is_empty());

    let error = run(
        "ERRORBLOCK({|| Broken()})\n? LOG(0)\nRETURN\nFUNCTION Broken\n?? 'handler'\nRETURN OtherError()\n",
        &mut output,
    )
    .unwrap_err();
    assert_eq!(error.line, 6);
    assert_eq!(error.message, "unknown procedure OTHERERROR");
    assert_eq!(output, b"handler");
}

#[test]
fn the_console_runtime_recovers_and_continues_rendering() {
    let mut backend = HeadlessBackend::new();
    let screen = run_console(
        r#"
LOCAL message
ERRORBLOCK({|e| BREAK(e:description)})
BEGIN SEQUENCE
   @ 2, 0 SAY LOG(0)
RECOVER USING message
   @ 2, 0 SAY message
END
@ 3, 0 SAY "continued"
"#,
        &mut backend,
    )
    .unwrap();
    let rows = screen.render_text_lines();
    assert_eq!(rows[2].trim_end(), "LOG requires a positive number");
    assert_eq!(rows[3].trim_end(), "continued");
    assert_eq!(backend.last_frame(), Some(&screen));
}

#[test]
fn database_callback_breaks_clean_up_preview_scan_and_relation_state() {
    let workspace = Workspace::records();
    assert_eq!(
        workspace.execute(
            r#"
LOCAL caught
USE records ALIAS parent
USE records ALIAS child NEW
SELECT parent
BEGIN SEQUENCE
   REPLACE ID WITH BREAK("replace")
RECOVER USING caught
   ?? caught, ID
END
REPLACE ID WITH 10
BEGIN SEQUENCE
   DBEVAL({|| BREAK("scan")})
RECOVER USING caught
   ? caught, ID
END
DBSKIP()
BEGIN SEQUENCE
   SET RELATION TO BREAK("relation") INTO child
RECOVER USING caught
   ? caught, ALIAS(), ID
END
SET RELATION TO
REPLACE ID WITH 20
? ID
"#,
        ),
        b"replace 1\r\nscan 10\r\nrelation PARENT 2\r\n20"
    );
}

#[test]
fn record_locks_track_physical_numbers_and_unlock_selected_entries() {
    let workspace = Workspace::records();
    assert_eq!(
        workspace.execute(
            r#"
LOCAL snapshot, locks
USE records
GO 3
?? RLOCK(), DBRLOCK(1), DBRLOCK(3), RECNO()
snapshot := DBRLOCKLIST()
locks := DBRLOCKLIST()
? LEN(locks), locks[1], locks[2]
? VALTYPE(DBRUNLOCK(3)), LEN(DBRLOCKLIST()), LEN(snapshot)
locks := DBRLOCKLIST()
? locks[1], DBRLOCK(2)
GO 2
? DBRLOCK(), RECNO(), LEN(DBRLOCKLIST())
locks := DBRLOCKLIST()
? locks[1], VALTYPE(DBRUNLOCK()), LEN(DBRLOCKLIST())
? DBRLOCK(0), DBRLOCK(-1), LEN(DBRLOCKLIST())
"#,
        ),
        b".T. .T. .T. 3\r\n2 3 1\r\nU 1 2\r\n1 .T.\r\n.T. 2 1\r\n2 U 0\r\n.F. .F. 0"
    );
}

#[test]
fn unlock_commands_and_functions_respect_work_area_lifetimes() {
    let workspace = Workspace::records();
    assert_eq!(
        workspace.execute(
            r#"
USE records ALIAS first
GO 2
RLOCK()
USE records ALIAS second NEW
RLOCK()
UNLOCK
?? LEN(DBRLOCKLIST()), ALIAS()
SELECT first
? LEN(DBRLOCKLIST()), VALTYPE(DBUNLOCK()), LEN(DBRLOCKLIST())
RLOCK()
SELECT second
RLOCK()
UNLOCK ALL
? ALIAS(), LEN(DBRLOCKLIST())
SELECT first
? LEN(DBRLOCKLIST())
RLOCK()
SELECT second
RLOCK()
? VALTYPE(DBUNLOCKALL()), ALIAS(), LEN(DBRLOCKLIST())
SELECT first
? LEN(DBRLOCKLIST())
RLOCK()
USE
USE records ALIAS reopened
? LEN(DBRLOCKLIST()), ALIAS()
DBCLOSEALL()
UNLOCK
UNLOCK ALL
"#,
        ),
        b"0 SECOND\r\n1 U 0\r\nSECOND 0\r\n0\r\nU SECOND 0\r\n0\r\n0 REOPENED"
    );
}

#[test]
fn file_locks_replace_record_locks_and_neterr_is_run_wide() {
    let workspace = Workspace::records();
    assert_eq!(
        workspace.execute(
            r#"
?? NETERR(), NETERR(.T.), NETERR()
USE records
? DBRLOCK(2), FLOCK(), LEN(DBRLOCKLIST()), DBRLOCK(3), LEN(DBRLOCKLIST()), NETERR()
DBRUNLOCK()
? DBRLOCK(3), LEN(DBRLOCKLIST())
? RLOCK(), LEN(DBRLOCKLIST())
FLOCK()
DBUNLOCK()
? DBRLOCK(2), LEN(DBRLOCKLIST()), NETERR(.F.), NETERR()
FLOCK()
USE
USE records
? DBRLOCK(2), LEN(DBRLOCKLIST())
"#,
        ),
        b".F. .F. .T.\r\n.T. .T. 0 .T. 0 .T.\r\n.T. 0\r\n.T. 1\r\n.T. 1 .T. .F.\r\n.T. 1"
    );
    workspace.execute("NETERR(.T.)\n");
    assert_eq!(workspace.execute("?? NETERR(), NETERR(NIL)\n"), b".F. .F.");
}

#[test]
fn empty_and_compacted_tables_release_invalidated_record_locks() {
    let workspace = Workspace::records();
    assert_eq!(
        workspace.execute(
            r#"
USE records
RLOCK()
DELETE
PACK
?? RECCOUNT(), LEN(DBRLOCKLIST())
RLOCK()
ZAP
? RECCOUNT(), LEN(DBRLOCKLIST()), RLOCK(), LEN(DBRLOCKLIST())
"#,
        ),
        b"2 0\r\n0 0 .T. 0"
    );
}
