use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use heritage_clipper::{run, run_in};

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("clipper-stage-4d-{}-{serial}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{error}"),
            }
        }
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        fs::write(self.0.join(name), bytes).unwrap();
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.0.join(name)).unwrap()
    }

    fn run(&self, source: &str) -> Vec<u8> {
        let mut output = Vec::new();
        run_in(source, &self.0, &mut output).unwrap();
        output
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn batch(source: &str) -> Vec<u8> {
    let mut output = Vec::new();
    run(source, &mut output).unwrap();
    output
}

fn dbf(fields: &[(&str, u8, u8, u8)], rows: &[&[u8]]) -> Vec<u8> {
    let header = 33 + fields.len() * 32;
    let width = 1 + fields
        .iter()
        .map(|field| usize::from(field.2))
        .sum::<usize>();
    let mut data = vec![0; header];
    data[0] = if fields.iter().any(|field| field.1 == b'M') {
        0x83
    } else {
        0x03
    };
    data[4..8].copy_from_slice(&(rows.len() as u32).to_le_bytes());
    data[8..10].copy_from_slice(&(header as u16).to_le_bytes());
    data[10..12].copy_from_slice(&(width as u16).to_le_bytes());
    let mut offset = 1;
    for (descriptor, &(name, kind, len, decimals)) in data[32..header - 1]
        .as_chunks_mut::<32>()
        .0
        .iter_mut()
        .zip(fields)
    {
        descriptor[..name.len()].copy_from_slice(name.as_bytes());
        descriptor[11] = kind;
        descriptor[12..16].copy_from_slice(&(offset as u32).to_le_bytes());
        descriptor[16] = len;
        descriptor[17] = decimals;
        offset += usize::from(len);
    }
    data[header - 1] = 0x0d;
    for row in rows {
        assert_eq!(row.len(), width);
        data.extend_from_slice(row);
    }
    data.push(0x1a);
    data
}

const SALES: &[(&str, u8, u8, u8)] = &[("NAME", b'C', 8, 0), ("AMOUNT", b'N', 6, 2)];
const SALES_ROWS: &[&[u8]] = &[
    b" Zulu      1.25",
    b" Alpha     2.00",
    b"*Gamma    10.00",
    b" Beta      3.75",
];
const MIXED: &[(&str, u8, u8, u8)] = &[
    ("NAME", b'C', 8, 0),
    ("AMOUNT", b'N', 6, 2),
    ("SOLD", b'D', 8, 0),
    ("ACTIVE", b'L', 1, 0),
    ("NOTE", b'M', 10, 0),
];

#[test]
fn string_search_and_replacement_use_one_based_byte_positions() {
    assert_eq!(
        batch(
            r##"
?? AT("ana", "banana"), RAT("ana", "banana"), AT("", "abc"), RAT("x", "abc")
? STRTRAN("a#a#a#a", "#", "/", 2, 1), STRTRAN("abracadabra", "a"), STRTRAN("abc", "b", "x", 0) == ""
? STUFF("abcdef", 2, 3, "XYZ"), STUFF("abc", 4, 0, "!"), STUFF("abc", 2, 8, "")
? SUBSTR("abcdef", -3, 2), SUBSTR("abcdef", 4), SUBSTR("abcdef", 9) == "", LEFT("abc", 2), RIGHT("abc", 2)
? ASC(CHR(130)), ASC(CHR(255)), ASC(""), LEN(CHR(0) + CHR(130))
"##
        ),
        b"2 4 0 0\r\na#a/a#a brcdbr .T.\r\naXYZef abc! a\r\nde def .T. ab bc\r\n130 255 0 2"
    );
}

#[test]
fn padding_trimming_case_and_conversion_keep_character_bytes() {
    assert_eq!(
        batch(r#"
?? "|" + PADL("a", 4, ".") + "|", "|" + PADR("a", 4, ".") + "|", "|" + PADC("a", 4, ".") + "|"
? PADL(12, 4, "0"), PADR("long", 2), REPLICATE("ab", 3), "[" + SPACE(2) + "]"
? "[" + LTRIM("  a ") + "]", "[" + RTRIM(" a  ") + "]", "[" + ALLTRIM("  a  ") + "]"
? UPPER("Ab"), LOWER("Ab"), STR(-2.375, 7, 2), STR(100, 2), VAL(" -125kg"), VAL("oops")
? TRANSFORM("abc", "@!"), ASC(UPPER(CHR(130)))
"#),
        b"|...a| |a...| |.a..|\r\n0012 lo ababab [  ]\r\n[a ] [ a] [a]\r\nAB ab   -2.38 ** -125 0\r\nABC 144"
    );
}

#[test]
fn numeric_functions_round_with_signed_places_and_preserve_decimal_values() {
    assert_eq!(
        batch(
            r#"
?? ABS(-3.25), INT(-3.99), ROUND(1.125, 2), ROUND(-1.125, 2), ROUND(-150, -2)
? MAX(-1, 3.50), MIN(-2.5, -2), MOD(-7, 3), MOD(7, -3), MOD(5.25, 2), MOD(3, 0)
? SQRT(81), SQRT(-1), ROUND(SQRT(2), 5), ROUND(EXP(1), 5), ROUND(LOG(2), 5), EXP(LOG(1))
"#
        ),
        b"3.25 -3 1.13 -1.13 -200\r\n3.50 -2.5 2 -2 1.25 3\r\n9 0 1.41421 2.71828 0.69315 1"
    );
}

#[test]
fn calendar_functions_use_the_active_date_picture_and_name_blank_dates() {
    assert_eq!(
        batch(
            r#"
LOCAL leap
SET DATE BRITISH
SET CENTURY ON
leap := CTOD("29/02/2024")
?? DTOC(leap), DTOS(leap), YEAR(leap), MONTH(leap), DAY(leap), DOW(leap), CDOW(leap), CMONTH(leap)
? EMPTY(CTOD("29/02/2023")), CDOW(CTOD("")) == "", CMONTH(CTOD("")) == "", MONTH(CTOD(""))
? DAY(MAX(leap, leap + 1)), DAY(MIN(leap, leap + 1)), VALTYPE(DATE()), YEAR(DATE()) > 1900
"#
        ),
        b"29/02/2024 20240229 2024 2 29 5 Thursday February\r\n.T. .T. .T. 0\r\n1 29 D .T."
    );
}

#[test]
fn arrays_apply_blocks_and_sort_only_the_requested_range() {
    assert_eq!(
        batch(
            r#"
LOCAL items := {9, 3, 1, 2, 8}, weighted := 0, alias := items
AEVAL(items, {|value, position| weighted := weighted + value * position}, 2, 3)
?? weighted, ASCAN(items, 1), ASCAN(items, {|value| value < 3}, 4), ASCAN(items, 1, 1, 2)
? ASCAN({"ABC", "D"}, "AB"), ASCAN({1, 2}, 1.0), ASCAN({}, 1)
ASORT(items, 2, 3)
? alias[1], alias[2], alias[3], alias[4], alias[5]
ASORT(items, 2, 3, {|a, b| a > b})
? alias[1], alias[2], alias[3], alias[4], ATAIL(alias)
"#
        ),
        b"17 3 4 0\r\n1 1 0\r\n9 1 2 3 8\r\n9 3 2 1 8"
    );
}

#[test]
fn arrays_distinguish_shallow_copies_from_recursive_clones() {
    assert_eq!(
        batch(
            r#"
LOCAL original := {{1}, 2, 3}, copy := ARRAY(4), deep, self := {NIL, {4}}, cycle
ACOPY(original, copy, 1, 2, 2)
deep := ACLONE(original)
original[1][1] := 8
?? copy[1], copy[2][1], copy[3], deep[1][1]
AFILL(copy, "x", 3)
AINS(copy, 2)
? copy[2], copy[3][1], ATAIL(copy)
ADEL(copy, 3)
ASIZE(copy, 2)
? AADD(copy, 9), ATAIL(copy), LEN(copy), ATAIL({})
self[1] := self
cycle := ACLONE(self)
self[2][1] := 6
? cycle[1][2][1], self[1][2][1]
"#
        ),
        b"NIL 8 2 1\r\nNIL 8 x\r\n9 9 3 NIL\r\n4 6"
    );
}

#[test]
fn type_and_conditional_functions_preserve_lazy_evaluation() {
    assert_eq!(
        batch(
            r#"
LOCAL v := 0
?? VALTYPE(NIL), VALTYPE(""), VALTYPE(1.5), VALTYPE(.T.), VALTYPE({}), VALTYPE({|| 1})
? EMPTY("  "), EMPTY(NIL), EMPTY(.F.), EMPTY(0.0), EMPTY({}), EMPTY({0}), EMPTY({|| 0})
? IIF(.T., "yes", MISSING()), IF(.F., MISSING(), "no")
IF(.T., DoChange(), MISSING())
IF (v == 0)
    ?? " unchanged"
ENDIF
FUNCTION DoChange()
    ?? " chose"
    RETURN NIL
"#
        ),
        b"U C N L A B\r\n.T. .T. .T. .T. .T. .F. .F.\r\nyes no chose unchanged"
    );
}

#[test]
fn memo_functions_enforce_file_and_line_semantics() {
    let workspace = Workspace::new();
    let output = workspace.run(r#"
LOCAL note := "alpha beta" + CHR(13) + CHR(10) + "line"
?? FILE("note.txt"), MEMOWRIT("note.txt", note), FILE("note.txt"), MEMOREAD("note.txt") == note
? MEMOREAD("missing.txt") == "", MEMOWRIT("missing/note.txt", note)
? FILE("n?te.*"), FILE("*.dbf"), FILE("*.*")
? MLCOUNT(note, 6), "[" + MEMOLINE(note, 6, 1) + "]", "[" + MEMOLINE(note, 6, 2) + "]", "[" + MEMOLINE(note, 6, 3) + "]"
? MLCOUNT(note, 6, 4, .F.), "[" + MEMOLINE(note, 6, 2, 4, .F.) + "]", MEMOLINE(note, 6, 4) == ""
? MLCOUNT("A" + CHR(141) + CHR(10) + "B", 8), "[" + MEMOLINE("A" + CHR(9) + "B", 8) + "]"
"#);
    assert_eq!(output, b".F. .T. .T. .T.\r\n.T. .F.\r\n.T. .F. .T.\r\n3 [alpha ] [beta  ] [line  ]\r\n2 [line  ] .T.\r\n1 [A   B   ]");
    assert_eq!(workspace.read("note.txt"), b"alpha beta\r\nline\x1a");
}

#[test]
fn filters_are_per_area_and_apply_in_index_order_to_navigation_and_locate() {
    let workspace = Workspace::new();
    workspace.write("sales.dbf", &dbf(SALES, SALES_ROWS));
    workspace.write("other.dbf", &dbf(SALES, SALES_ROWS));
    assert_eq!(workspace.run(r#"
LOCAL minimum := 2
USE sales
INDEX ON NAME TO names
SET DELETED ON
SET FILTER TO AMOUNT >= minimum .AND. !DELETED()
GO TOP
?? RECNO(), BOF(), EOF()
GO BOTTOM
? RECNO()
SKIP -1
? RECNO()
SKIP -1
? RECNO(), BOF()
GO TOP
SKIP 2
? RECNO(), EOF()
SKIP -1
? RECNO()
LOCATE FOR NAME = "Al"
? RECNO(), FOUND()
LOCATE FOR AMOUNT > 0
CONTINUE
? RECNO(), FOUND()
CONTINUE
? EOF(), FOUND()
GO 1
? RECNO()
USE other NEW
GO TOP
? RECNO()
SELECT sales
minimum := 4
GO TOP
? BOF(), EOF()
SET FILTER TO
GO BOTTOM
? RECNO(), BOF(), EOF()
"#), b"2 .F. .F.\r\n4\r\n2\r\n2 .T.\r\n5 .T.\r\n4\r\n2 .T.\r\n4 .T.\r\n.T. .F.\r\n1\r\n1\r\n.T. .T.\r\n1 .F. .F.");
}

#[test]
fn aggregates_list_and_dbeval_share_filter_and_for_scopes() {
    let workspace = Workspace::new();
    workspace.write("sales.dbf", &dbf(SALES, SALES_ROWS));
    assert_eq!(
        workspace.run(
            r#"
LOCAL total, mean, weight, result := "", processed
USE sales
INDEX ON NAME TO names
SET DELETED ON
SET FILTER TO AMOUNT >= 2
COUNT TO tally FOR AMOUNT < 3
SUM AMOUNT, AMOUNT * 2 TO total, weight
AVERAGE AMOUNT TO mean
?? tally, total, weight, mean
LIST ALLTRIM(NAME), AMOUNT FOR AMOUNT < 3 OFF
processed := DBEVAL({|| result := result + ALLTRIM(NAME)}, {|| AMOUNT > 2})
? result, VALTYPE(processed), EOF()
GO TOP
DBEVAL({|| FIELD->AMOUNT := AMOUNT + 1}, , , 1)
? AMOUNT
COUNT TO tally ALL WHILE AMOUNT < 3.5
? tally, ALLTRIM(NAME)
COUNT TO tally RECORD 1
? tally
SET FILTER TO AMOUNT > 100
SUM AMOUNT TO total
AVERAGE AMOUNT TO mean
? total, mean, BOF(), EOF()
"#
        ),
        b"1 5.75 11.50 2.875\r\nAlpha 2\r\nBeta U .T.\r\n3\r\n1 Beta\r\n0\r\n0 0 .T. .T."
    );
}

#[test]
fn text_transfers_round_trip_dos_records_and_custom_delimiters() {
    let workspace = Workspace::new();
    workspace.write(
        "source.dbf",
        &dbf(
            MIXED,
            &[
                b" A,B'      7.5020240229Y          ",
                b" Second   10.2520240301F          ",
            ],
        ),
    );
    workspace.write("target.dbf", &dbf(MIXED, &[]));
    assert_eq!(
        workspace.run(
            r#"
LOCAL destination := "fixed"
USE source
COPY TO (destination) SDF FOR AMOUNT > 7
COPY TO delimited FOR RECNO() = 1 DELIMITED WITH '
COPY TO standard DELIMITED
USE target
APPEND FROM delimited.txt DELIMITED WITH "'"
APPEND FROM fixed SDF FOR RECNO() = 2
APPEND FROM standard FOR .F. DELIMITED
GO TOP
?? ALLTRIM(NAME), AMOUNT, DTOS(SOLD), ACTIVE, EMPTY(NOTE)
SKIP
? ALLTRIM(NAME), AMOUNT, DTOS(SOLD), ACTIVE, EMPTY(NOTE), RECCOUNT()
"#
        ),
        b"A,B' 7.50 20240229 .T. .T.\r\nSecond 10.25 20240301 .F. .T. 2"
    );
    assert_eq!(
        workspace.read("fixed.txt"),
        b"A,B'      7.5020240229T\r\nSecond   10.2520240301F\r\n\x1a"
    );
    assert_eq!(
        workspace.read("delimited.txt"),
        b"'A,B''',7.50,20240229,T\r\n\x1a"
    );
    assert_eq!(
        workspace.read("standard.txt"),
        b"\"A,B'\",7.50,20240229,T\r\n\"Second\",10.25,20240301,F\r\n\x1a"
    );
}

#[test]
fn native_transfers_map_fields_and_preserve_deleted_and_memo_records() {
    let workspace = Workspace::new();
    let source = &[("NAME", b'C', 6, 0), ("NOTE", b'M', 10, 0)];
    let target = &[
        ("NOTE", b'M', 10, 0),
        ("NAME", b'C', 4, 0),
        ("EXTRA", b'L', 1, 0),
    ];
    workspace.write(
        "source.dbf",
        &dbf(
            source,
            &[
                b"*Alfred          ",
                b" Bea             ",
                b" Carl            ",
            ],
        ),
    );
    workspace.write("target.dbf", &dbf(target, &[]));
    assert_eq!(workspace.run(r#"
USE source
REPLACE NOTE WITH "first memo bytes"
GO 2
REPLACE NOTE WITH "another memo"
SET FILTER TO NAME <> "Carl"
INDEX ON NAME TO names
COPY TO exported FOR !EMPTY(NOTE)
USE exported
?? RECCOUNT(), DELETED(), VALTYPE(NOTE), NOTE
GO BOTTOM
? NOTE
USE target
APPEND FROM exported
SET DELETED ON
APPEND FROM exported FOR RECNO() > 1
GO 1
? RECCOUNT(), NAME, DELETED(), NOTE, EXTRA
GO BOTTOM
? NAME, NOTE
"#), b"2 .T. M first memo bytes\r\nanother memo\r\n3 Alfr .T. first memo bytes .F.\r\nBea  another memo");
    assert!(workspace.read("exported.dbt").len() >= 3 * 512);
}

#[test]
fn rejected_imports_leave_the_table_and_its_index_intact() {
    let workspace = Workspace::new();
    workspace.write("sales.dbf", &dbf(SALES, SALES_ROWS));
    workspace.run("USE sales\nINDEX ON NAME TO names");
    let before = workspace.read("sales.dbf");
    let index = workspace.read("names.ntx");
    workspace.write("bad.txt", b"\"OK\",1.00\r\n\"bad\",something\r\n");
    workspace.write(
        "mismatch.dbf",
        &dbf(&[("AMOUNT", b'C', 5, 0)], &[b" text "]),
    );
    for (command, message) in [
        ("APPEND FROM bad DELIMITED", "invalid N value"),
        ("APPEND FROM mismatch", "incompatible import field AMOUNT"),
        ("APPEND FROM bad DELIMITED FOR AMOUNT", "invalid N value"),
        ("COPY TO sales", "cannot overwrite an open table"),
    ] {
        let error = run_in(
            &format!("USE sales\nSET INDEX TO names\n{command}"),
            &workspace.0,
            &mut Vec::new(),
        )
        .unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
        assert_eq!(workspace.read("sales.dbf"), before);
        assert_eq!(workspace.read("names.ntx"), index);
    }
}

#[test]
fn pack_and_zap_refresh_open_indexes_and_persist_physical_record_numbers() {
    let workspace = Workspace::new();
    workspace.write("sales.dbf", &dbf(SALES, SALES_ROWS));
    assert_eq!(
        workspace.run(
            r#"
USE sales
INDEX ON NAME TO names
INDEX ON AMOUNT TO amounts
SET INDEX TO names, amounts
PACK
?? RECCOUNT(), ALLTRIM(NAME)
SEEK "Beta"
? RECNO(), FOUND()
SET ORDER TO 2
SEEK 3.75
? RECNO(), FOUND()
"#
        ),
        b"3 Alpha\r\n3 .T.\r\n3 .T."
    );
    assert_eq!(
        workspace.run(
            r#"
USE sales
SET INDEX TO names, amounts
SEEK "Gamma"
?? FOUND(), EOF()
ZAP
? RECCOUNT(), EOF(), BOF()
SET ORDER TO 2
SEEK 3.75
? FOUND(), EOF(), BOF()
"#
        ),
        b".F. .T.\r\n0 .T. .T.\r\n.F. .T. .T."
    );
    assert_eq!(workspace.read("sales.dbf"), dbf(SALES, &[]));
    let names = workspace.read("names.ntx");
    let amounts = workspace.read("amounts.ntx");
    assert_eq!(
        workspace.run(
            r#"
USE sales
SET INDEX TO names, amounts
APPEND BLANK
REPLACE NAME WITH "New", AMOUNT WITH 8.10
SET ORDER TO 1
SEEK "New"
?? RECNO(), FOUND()
SET ORDER TO 2
SEEK 8.10
? RECNO(), FOUND()
"#
        ),
        b"1 .T.\r\n1 .T."
    );
    assert_ne!(workspace.read("names.ntx"), names);
    assert_ne!(workspace.read("amounts.ntx"), amounts);
}

#[test]
fn rejects_invalid_types_limits_and_cursor_mutation_inside_filters() {
    let workspace = Workspace::new();
    workspace.write("sales.dbf", &dbf(SALES, SALES_ROWS));
    for (program, message) in [
        ("?? SPACE(65537)", "size limit"),
        ("?? REPLICATE(\"ab\", 65536)", "size limit"),
        ("?? STRTRAN(\"aa\", \"a\", SPACE(40000))", "size limit"),
        ("?? AEVAL({1}, 7)", "expected a codeblock"),
        ("?? ASORT({1, 2}, , , {|a,b| a + b})", "logical comparison"),
        ("?? FILE(1)", "expected a character value"),
        ("?? LOG(0)", "positive number"),
        ("?? IIF(1, 2, 3)", "expected a logical value"),
        (
            "USE sales\nSET FILTER TO AMOUNT\nCOUNT TO n",
            "expected a logical value",
        ),
        (
            "USE sales\nSET FILTER TO Mutate()\nGO TOP\nFUNCTION Mutate()\nSKIP\nRETURN .T.",
            "database mutation inside a record condition",
        ),
    ] {
        let error = run_in(program, &workspace.0, &mut Vec::new()).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }
}

#[test]
fn zap_releases_memo_blocks_and_reuses_the_empty_memo_file() {
    let workspace = Workspace::new();
    workspace.write(
        "notes.dbf",
        &dbf(&[("NOTE", b'M', 10, 0)], &[b"           "]),
    );
    workspace.run(
        r#"
USE notes
REPLACE NOTE WITH REPLICATE("old", 300)
ZAP
"#,
    );
    let memo = workspace.read("notes.dbt");
    assert_eq!(memo.len(), 512);
    assert_eq!(&memo[..4], &1_u32.to_le_bytes());
    assert_eq!(
        workspace.run(
            r#"
USE notes
APPEND BLANK
REPLACE NOTE WITH "fresh"
?? VALTYPE(NOTE), NOTE == "fresh"
"#
        ),
        b"M .T."
    );
}

#[test]
fn delimited_blank_fields_use_a_single_space_separator() {
    let workspace = Workspace::new();
    workspace.write("sales.dbf", &dbf(SALES, SALES_ROWS));
    workspace.write("target.dbf", &dbf(SALES, &[]));
    assert_eq!(
        workspace.run(
            r#"
USE sales
COPY TO blank FOR AMOUNT < 2 DELIMITED WITH BLANK
USE target
APPEND FROM blank DELIMITED WITH BLANK
?? RECCOUNT(), ALLTRIM(NAME), AMOUNT
"#
        ),
        b"1 Zulu 1.25"
    );
    assert_eq!(workspace.read("blank.txt"), b"Zulu 1.25\r\n\x1a");
}
