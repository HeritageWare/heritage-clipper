use std::process::Command;

use heritage_clipper::run;

#[test]
fn executes_the_checked_in_source_through_the_cli() {
    let program = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/hello.prg");
    let output = Command::new(env!("CARGO_BIN_EXE_heritage-clipper"))
        .args(["run", program])
        .output()
        .unwrap();

    assert!(output.status.success(), "{:?}", output.stderr);
    assert_eq!(output.stdout, b"\r\nHello, Clipper!\r\n");
    assert!(output.stderr.is_empty());
}

#[test]
fn evaluates_original_source_constructs_in_one_local_scope() {
    let source = r#"proCedure MAIN()
        local nValue, cText := 'A && B'
        NVALUE := 2 + 3 * 4
        if nvalue > 10
            if ctext == "A && B"
                ?? cText, nValue
                return
            endif
        else
            ? "wrong branch"
        endif
        ? "past return"
    "#;
    let mut output = Vec::new();
    run(source, &mut output).unwrap();
    assert_eq!(output, b"A && B 14");
}

#[test]
fn parses_the_complete_source_before_executing() {
    let mut output = Vec::new();
    let error = run("? 'starts'\nIF .T.\n? 'missing end'", &mut output).unwrap_err();
    assert!(output.is_empty());
    assert_eq!(error.line, 2);
    assert_eq!(error.message, "IF requires ENDIF");
}

#[test]
fn reports_unsupported_values_with_source_lines() {
    let mut output = Vec::new();
    let error = run("LOCAL n := 9223372036854775807\nn := n + 1", &mut output).unwrap_err();
    assert_eq!(error.line, 2);
    assert_eq!(error.message, "integer overflow");

    let error = run("IF 1\n? 'unsupported'\nENDIF", &mut output).unwrap_err();
    assert_eq!(error.line, 1);
    assert_eq!(error.message, "IF requires a logical condition");
}

#[test]
fn bounds_expression_nesting() {
    let source = format!("? {}1{}", "(".repeat(100), ")".repeat(100));
    let error = run(&source, &mut Vec::new()).unwrap_err();
    assert_eq!(error.message, "expression nesting limit exceeded");
}
