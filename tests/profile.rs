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
fn rejects_duplicate_locals_before_any_output() {
    for (source, line) in [
        ("LOCAL item, ITEM\n? 'unreached'", 1),
        ("? 'unreached'\nPROCEDURE unused\nLOCAL item, ITEM", 3),
        ("? 'unreached'\nPROCEDURE unused\nLOCAL item\nLOCAL ITEM", 4),
        ("? 'unreached'\nPROCEDURE unused(item)\nLOCAL ITEM", 3),
        ("? 'unreached'\nFUNCTION unused(item)\nLOCAL ITEM", 3),
    ] {
        let mut output = Vec::new();
        let error = run(source, &mut output).unwrap_err();
        assert_eq!(error.line, line);
        assert_eq!(error.message, "duplicate local ITEM");
        assert!(output.is_empty());
    }

    let mut output = Vec::new();
    let source =
        "LOCAL item := 'caller'\nDO child WITH item\n? item\nPROCEDURE child(item)\n? item";
    run(source, &mut output).unwrap();
    assert_eq!(output, b"\r\ncaller\r\ncaller");
}

#[test]
fn preserves_del_inside_ascii_text_and_ignores_it_in_comments() {
    let mut output = Vec::new();
    run("* a\x7fb\n? 'a\x7fb'", &mut output).unwrap();
    assert_eq!(output, b"\r\na\x7fb");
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

#[test]
fn executes_procedure_calls_with_fresh_locals_through_the_cli() {
    let program = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/procedures.prg");
    let output = Command::new(env!("CARGO_BIN_EXE_heritage-clipper"))
        .args(["run", program])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    assert_eq!(output.stdout, b"\r\ncallee\r\ncallee\r\ncaller\r\n");
}

#[test]
fn resolves_procedure_names_using_case_insensitive_significant_characters() {
    let source = r#"DO reportheader
?? "caller"
PROCEDURE ReportHeadVersion
IF .T.
    ?? "before "
    RETURN
ENDIF
?? "after"
"#;
    let mut output = Vec::new();
    run(source, &mut output).unwrap();
    assert_eq!(output, b"before caller");

    let source = "?? 'unreached'\nPROCEDURE ReportHeadVersion\nPROCEDURE reportheader";
    let mut output = Vec::new();
    let error = run(source, &mut output).unwrap_err();
    assert!(output.is_empty());
    assert_eq!(error.line, 3);
    assert_eq!(error.message, "duplicate procedure REPORTHEAD");
}

#[test]
fn keeps_caller_locals_private_and_rejects_unknown_procedures() {
    let source = "LOCAL name := 'caller'\nDO child\nPROCEDURE child\n?? name";
    let mut output = Vec::new();
    let error = run(source, &mut output).unwrap_err();
    assert_eq!(error.line, 4);
    assert_eq!(error.message, "undeclared local NAME");

    let error = run("DO missing", &mut output).unwrap_err();
    assert_eq!(error.line, 1);
    assert_eq!(error.message, "unknown procedure MISSING");
}

#[test]
fn binds_scalar_arguments_and_fills_omitted_slots_with_nil() {
    let source = r#"PROCEDURE Main(start)
Inspect(start, "entry")
Inspect(, "second")
Inspect("first",)
Inspect("first", "second", "extra")
DO Inspect WITH , .F.
DO Inspect WITH .T.,
DO Inspect
RETURN
PROCEDURE Inspect(first, second)
? first, second
"#;
    let mut output = Vec::new();
    run(source, &mut output).unwrap();
    assert_eq!(
        output,
        b"\r\nNIL entry\r\nNIL second\r\nfirst NIL\r\nfirst second\r\nNIL .F.\r\n.T. NIL\r\nNIL NIL"
    );
}

#[test]
fn passes_bare_do_arguments_by_reference_and_expressions_by_value() {
    let source = r#"LOCAL n := 1
Change(n, n)
? n
DO Change WITH (n), n + 1
? n
DO Change WITH n, n
? n
PROCEDURE Change(a, b)
a := a + 2
DO Add WITH b
? a, b
PROCEDURE Add(c)
c := c + 3
RETURN
"#;
    let mut output = Vec::new();
    run(source, &mut output).unwrap();
    assert_eq!(output, b"\r\n3 4\r\n1\r\n3 5\r\n1\r\n6 6\r\n6");
}

#[test]
fn validates_argument_lists_before_running_the_source() {
    for (line, message) in [
        ("DO Child WITH", "expected procedure argument"),
        ("Child(1", "missing closing parenthesis"),
        ("PROCEDURE Child(a,A)", "duplicate parameter A"),
    ] {
        let mut output = Vec::new();
        let source = format!("? 'unreached'\n{line}");
        let error = run(&source, &mut output).unwrap_err();
        assert!(output.is_empty());
        assert_eq!(error.line, 2);
        assert_eq!(error.message, message);
    }
}

#[test]
fn evaluates_scalar_returns_and_nested_calls_in_expressions() {
    let source = r#"FUNCTION Main
LOCAL caller := 4, text := Join("alpha", "beta")
? text
? -Sum(Factorial(caller), 1), caller, Pass(.T.), Pass()
? TakeValue()
DO Bump WITH caller
? caller
RETURN NIL

FUNCTION Join(a, b)
RETURN a + "/" + b

FUNCTION Sum(a, b)
RETURN a + b

FUNCTION Factorial(n)
IF n < 2
    RETURN 1
ENDIF
RETURN n * Factorial(n - 1)

FUNCTION Pass(value)
RETURN value

PROCEDURE TakeValue
RETURN "procedure value"

FUNCTION Bump(value)
value := value + 1
RETURN value
"#;
    let mut output = Vec::new();
    run(source, &mut output).unwrap();
    assert_eq!(
        output,
        b"\r\nalpha/beta\r\n-25 4 .T. NIL\r\nprocedure value\r\n5"
    );
}

#[test]
fn bare_return_and_fallthrough_yield_nil_but_only_return_stops_the_body() {
    let source = r#"?? Early(), Falls(), EmptyProcedure()
FUNCTION Early
IF .T.
    RETURN
ENDIF
?? "unreached"
FUNCTION Falls
?? "falling"
PROCEDURE EmptyProcedure
RETURN
"#;
    let mut output = Vec::new();
    run(source, &mut output).unwrap();
    assert_eq!(output, b"fallingNIL NIL NIL");
}

#[test]
fn bounds_recursive_calls_and_nested_arguments_in_expressions() {
    let source = "? Recurse()\nFUNCTION Recurse\nRETURN Recurse()";
    let error = run(source, &mut Vec::new()).unwrap_err();
    assert_eq!(error.line, 3);
    assert_eq!(error.message, "execution nesting limit exceeded");

    let source = format!("? {}1{}", "Child(".repeat(70), ")".repeat(70));
    let error = run(&source, &mut Vec::new()).unwrap_err();
    assert_eq!(error.line, 1);
    assert_eq!(error.message, "expression nesting limit exceeded");

    let source = format!(
        "? Recurse()\nFUNCTION Recurse\nRETURN Recurse(){}",
        "+ 1".repeat(60)
    );
    let error = run(&source, &mut Vec::new()).unwrap_err();
    assert_eq!(error.line, 3);
    assert_eq!(error.message, "expression execution nesting limit exceeded");
}

#[test]
fn bounds_recursive_and_expansive_procedure_calls() {
    let error = run("PROCEDURE Main\nDO Main", &mut Vec::new()).unwrap_err();
    assert_eq!(error.line, 2);
    assert_eq!(error.message, "execution nesting limit exceeded");

    let mut source = String::from("DO P0\n");
    for index in 0..18 {
        let next = index + 1;
        source.push_str(&format!("PROCEDURE P{index}\nDO P{next}\nDO P{next}\n"));
    }
    source.push_str("PROCEDURE P18\nRETURN");
    let error = run(&source, &mut Vec::new()).unwrap_err();
    assert_eq!(error.message, "execution step limit exceeded");
}
