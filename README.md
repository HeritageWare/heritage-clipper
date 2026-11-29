# HeritageWare Clipper

Independent source interpreter targeting CA-Clipper 5.2e on DOS. The B-P3 source profile runs small ASCII PRGs, supports an 80×25 CP437 text console, and reads and writes a bounded DBFNTX table profile. Stage 2E adds preprocessor rules, scalar pictures and date commands. The CA-Clipper 5.2e DOS target carries `implemented-unverified` evidence for these additions. [Testing](TESTING.md#stage-2e-checks)

## Run from a checkout

With [rustup](https://rustup.rs/) installed, run these commands at the repository root. The toolchain file pins Rust 1.99.1, and Cargo resolves the shared DOS console from the sibling checkout at `../heritage-dos-console` and fetches the locked xbase-core Git revision.

```sh
cargo run --locked -- run examples/hello.prg
cargo run --locked -- run examples/procedures.prg
cargo test --locked
```

The first example prints `Hello, Clipper!`. The second prints two callee lines and one caller line. The CLI writes to standard output. Syntax and runtime diagnostics identify source lines.

## Interactive console

```sh
cargo run --locked -- run --tui examples/customer_form.prg
cargo run --locked -- run --headless-keys examples/customer_form.keys examples/customer_form.prg
```

In the terminal demo, fill in Name, City, and Role. Use Tab to advance and Enter on the last field to commit the edits. Press Y or N at the confirmation dialog, then press any key to exit. Use a terminal with at least 80 columns and 25 rows.

The console flags are Heritage Extensions. `--tui` opens an alternate terminal screen. `--headless-keys` replays a UTF-8 key script with one named key or `TEXT:` token per line. Blank lines are skipped. Named keys include `ENTER`, `ESC`, `TAB`, `BACKTAB`, `LEFT`, and `INS`. A `TEXT:` token types the rest of its line, including spaces. The command prints 25 rows of 80 CP437 cells as UTF-8, then the cursor row, column, and visibility on a final line.

## Browse and edit customers

Copy the example into a scratch directory. The program updates the copy of `customers.dbf` and creates `customers.ntx` alongside it.

```sh
demo_dir=$(mktemp -d)
cp examples/customer_browse.prg examples/customer_browse.keys examples/customers.dbf "$demo_dir/"
cargo run --locked -- run --tui "$demo_dir/customer_browse.prg"
```

Choose **Next customer** or **Previous customer** in the menu and press Enter to move the highlighted browse row. Choose **Edit name**, type the new name over the existing value, then press Enter to save or Esc to discard the edit. Press Esc in the menu or choose **Exit** to close the table.

Replay a fixed edit from a fresh copy of the demo data.

```sh
cp examples/customers.dbf "$demo_dir/"
cargo run --locked -- run --headless-keys "$demo_dir/customer_browse.keys" "$demo_dir/customer_browse.prg"
```

The script selects Grace Hopper, saves Morgan Reyes, and exits. The final screen contains both the updated name and the close message.

## Console commands

- Zero-based `@ row, col SAY value [COLOR spec]`, `@ row, col GET local [PICTURE mask]`, combined `SAY ... GET`, `CLS`, `CLEAR SCREEN`, `@ top, left TO bottom, right [DOUBLE]`, and `@ top, left, bottom, right BOX frame`. A custom frame takes up to eight clockwise CP437 border bytes starting at the top left and an optional ninth fill byte. `CHR()` can supply an OEM byte in ASCII source.
- `READ` edits fixed-width character, numeric, logical, and date locals. The active field uses the enhanced color. Inactive fields use the unselected color when supplied and the standard color otherwise. Left, Right, Home, and End move within a field, Insert toggles insertion, and Backspace and Delete remove characters. Enter, Down, and Tab advance, while Up and BackTab go back. In this baseline, Enter on the last field commits the whole form, and Esc or exhausted scripted input discards pending edits.
- `SETCOLOR([spec])` returns the previous settings and accepts DOS color pairs such as `"W+/B, N/W"`. The initial settings are `"W/N,N/W"`. `SAVESCREEN()` and `RESTSCREEN()` preserve glyph and attribute bytes, including bright background attributes. `SET CURSOR ON|OFF`, `SETCURSOR(0|1)`, `ROW()`, `COL()`, `MAXROW()`, and `MAXCOL()` are supported.
- `INKEY()` polls, `INKEY(0)` waits, and a positive integer argument specifies a timeout in seconds. An empty scripted key queue returns 0. `?` and `??` write to the screen in console modes and scroll at the bottom.
- `ACHOICE(top, left, bottom, right, items [, selectable] [, NIL] [, initialItem] [, windowRow])` displays a scrollable menu. Use Up, Down, Home, End, PgUp, and PgDn to move. Enter returns the one-based item position and Esc or exhausted scripted input returns `0`. Availability can be a logical value or an array of logical values.
- `TBrowseDB(top, left, bottom, right)` displays the active table's visible rows. Add columns with `oBrowse:addColumn(TBColumnNew(heading, block))`. The column block runs for each visible row. Call `oBrowse:forceStable()` or `oBrowse:refreshAll()` to display headings, a separator, and the highlighted row. `up()`, `down()`, `goTop()`, and `goBottom()` move the record pointer. `hitTop` and `hitBottom` report attempts to move past an edge.

## Source profile

- A program with top-level statements or an initial `PROCEDURE Main` or `FUNCTION Main`, followed by optional named procedures and functions. Callable names use their first ten characters, ignoring ASCII case. Every call gets fresh locals.
- `PROCEDURE name(a, b)` and `FUNCTION name(a, b)` declare positional local parameters. Calls use `DO name`, `DO name WITH x, y`, or `name(x, y)`. A bare local passed with `DO ... WITH` shares its storage with the callee parameter. Other supported arguments pass by value. Missing arguments and comma-delimited empty slots bind `NIL`. Surplus arguments are evaluated and discarded.
- A parenthesized call in an expression uses the value returned by `RETURN expression`. Bare `RETURN` and reaching the end of the callable body yield `NIL`. A call used as a statement discards the return value.
- Case-insensitive ASCII names, `LOCAL` declarations before executable statements, and `:=` assignment to a local. Duplicate locals and local declarations that reuse a parameter name fail before execution.
- Single- or double-quoted character literals, checked signed 64-bit integers, fixed-point decimals with up to 18 fractional digits, `.T.`, `.F.`, and `NIL`.
- Parentheses, string concatenation, numeric `+`, `-`, `*`, `<`, `>`, and `==`, character and logical equality, and date arithmetic and comparisons. Numeric output keeps the stored scale for fractional values and displays exact integers without a decimal point.
- `IF` / `ELSE` / `ENDIF`, `DO WHILE` / `ENDDO` and `FOR name := start TO end [STEP step]` / `NEXT [name]` with `EXIT` and `LOOP`, and `?` / `??` output. Both output commands evaluate arguments left to right before writing their own output. In batch mode, `?` writes a CRLF before the values and `??` writes without a leading newline. Values are separated by one space. Scalar display uses simplified formatting.
- `PADR()`, `ALLTRIM()`, `TRIM()`, `UPPER()`, `LOWER()`, `LEN()`, `STR()`, `VAL()`, and `TRANSFORM()`. `VAL()` reads the leading integer in this profile.
- Array literals use `{value, ...}` and one-based subscripts support reads and assignments. `ARRAY(n)` creates `n` NIL elements. `AADD()` appends, `ALEN()` returns the length, `ADEL()` shifts elements left and sets the final element to NIL, and `ASIZE()` resizes. Assignments and calls share the array.
- Codeblocks use `{|parameter, ...| expression}` or `{|| expression}`. `EVAL(block [, arguments...])` binds parameters and evaluates the expression. Blocks can retain previously declared local variables from their defining scope.
- The preprocessor expands case-sensitive object-style `#define NAME [value]` macros and nested `#include "file.ch"` headers. Use `#ifdef` or `#ifndef` with `#else` and `#endif` for conditional compilation and `#undef NAME` to remove a definition. The CLI resolves the first include and relative data paths from the PRG directory. Nested includes resolve relative to the including file and remain inside the PRG directory.

The source profile uses LF or CRLF line endings and supports full-line `*` comments, `&&` and `//` line comments, and `/* ... */` block comments. Limits cover input size, arrays, nested expressions and calls, and total execution steps.

## Preprocessor rules

`#command` matches a complete source line. `#translate` matches a token sequence anywhere in a line. Rules apply from their declaration onward, including rules declared in headers. The preprocessor expands object-style macros first, then translations, then commands. It tries the newest matching rule first at a given position. Rule keywords ignore ASCII case and accept abbreviations of at least four characters.

A match marker `<name>` captures an expression and `<name,...>` captures a comma-separated list of expressions. Square brackets make match clauses optional. Adjacent optional clauses can match in either order. The corresponding result clause appears only when at least one of its markers matched. In a result, `<name>` substitutes raw source, `<"name">` quotes the source, `<(name)>` quotes it while preserving parenthesized expressions and quoted strings, and `<{name}>` wraps it in a codeblock. The latter three forms apply to each expression individually for captured lists.

```clipper
#command PRINTVAL <value> [AS <label>] => ? EVAL(<{value}>) [, <(label)>]
#translate DOUBLE(<x>) => (<x> * 2)

PRINTVAL DOUBLE(3) AS total
```

The example prints `6 total`. Expansion preserves physical line numbers for diagnostics and leaves quoted literals and comments alone.

## Pictures and dates

`TRANSFORM(value, picture)` and `@ row, col GET local PICTURE picture` use the same scalar picture definitions. Separate the `@` function codes from the template with a space, as in `"@!K ANXX"`. Character templates use `A` for letters, `N` for letters or digits, `X` for any character, `!` for uppercase, `9` for digits, `#` for digits, signs or spaces, and `L` and `Y` for logical forms. Character masks validate new input during `READ`. Literal template characters occupy fixed positions.

- `@!` uppercases character values. `@R` inserts literals for display and strips them when saving a character `GET`. A character mask without `@R` replaces the corresponding characters in the stored value.
- `@K` clears a field on the first accepted character key before any caret movement. `@S<n>` limits the displayed width and lets the caret scroll through the entire field during `READ`.
- Numeric templates use `9` or `#` for digit positions, `.` for the decimal point, and `,` for grouping. `@E` exchanges decimal and grouping separators. `@Z` blanks zero, `@B` left-justifies the formatted value, `@C` appends ` CR` to positive values, and `@X` appends ` DB` to negative values. During numeric editing, the template keeps the decimal and grouping positions fixed.
- `SET DATE [TO] AMERICAN | BRITISH | FRENCH | GERMAN | ITALIAN | ANSI | JAPAN | USA` sets component order and punctuation for date input and display. The default is American order with a two-digit year. `SET CENTURY ON` displays four year digits and `OFF` displays two. A date `GET` uses the settings in effect when it is created. An explicit mask with six or eight digit positions selects its year width. Date pictures with `@E` use British order and slashes.

`CTOD()` reads the active component order, `DTOC()` applies the active display format, and `STOD()` and `DTOS()` convert the DBF representation `YYYYMMDD`. Invalid input to `CTOD()` or `STOD()` yields an empty date. Use `YEAR()`, `MONTH()`, `DAY()`, `DOW()` (Sunday is 1), and `EMPTY()` to inspect dates. Adding or subtracting whole days yields a date. Subtracting two dates yields a day count. `DATE()` reads the host's local calendar date. Set `HERITAGE_CLIPPER_TODAY=YYYYMMDD` to supply a fixed value to `DATE()` in a test process.

```sh
cargo run --locked -- run --tui examples/pictures_and_dates.prg
cargo run --locked -- run --headless-keys examples/pictures_and_dates.keys examples/pictures_and_dates.prg
```

Type `6175550199`, `b7`, `1234,50`, and `01032028`, using Tab to advance. Press Enter to save. The summary displays the stored phone digits, the uppercase code, the European-formatted amount, and `02/03/2028` as the day after the entered date. Press any key to exit.

## DBFNTX work areas

- `USE table[.dbf] [ALIAS name] [NEW]` opens an existing table. Bare `USE` closes the selected area. Select an open alias or a one-based area number with `SELECT`. Use a bare field name or `alias->FIELD` to read a field.
- `GO TOP`, `GO BOTTOM`, `GO n`, `SKIP [n]`, `RECNO()`, `RECCOUNT()`, `EOF()`, `BOF()`, `DELETED()`, `ALIAS([area])`, and `FOUND()` expose record and work-area state. `SET DELETED ON` hides deleted records from traversal and seeks. `GO n` addresses physical records.
- `APPEND BLANK`, `REPLACE field WITH expression [, ...]`, `DELETE`, and `RECALL` persist immediately. Write operations stage and sync a replacement DBF in the same directory and atomically rename it over the table. A `table.dbf.lock` sidecar coordinates concurrent HeritageWare writers and prevents writes from a stale table view. Keep that sidecar with the table while programs are using it.
- DBF versions 0x03 and 0x83 support character, fixed-point numeric (`N` and `F` descriptors), date, logical, and memo fields. The memo profile uses decimal pointers, 512-byte DBT blocks and a double `0x1A` terminator. Memo updates append blocks so either DBF image can still reach its memo values if a save is interrupted. Date fields persist as eight ASCII digits or eight spaces for an empty date.
- `INDEX ON expression TO index[.ntx]` creates an ascending single-tag NTX with 1024-byte pages. `SET INDEX TO index[.ntx]` attaches it and bare `SET INDEX TO` restores physical order. Key expressions can use fields, literals, arithmetic, character concatenation, and a subset of deterministic string and date functions. `SEEK expression` accepts character prefixes and numeric or date keys. Record writes refresh the attached index. Attachment checks the saved keys against the current table and rebuilds a stale index.

<a id="b-p2-boundaries"></a>

## Profile boundaries

The profile covers 32 work areas and 16 MiB per DBF, DBT, or NTX file, with up to 100,000 DBF records. Character fields retain fixed-width OEM bytes and character index keys use byte order. NTX support is limited to a single ascending non-unique order per work area. DBT block reuse, legacy multi-user locking protocols, table creation and packing, and other RDDs are outside the profile.

`ACHOICE()` user callbacks and macro-based menu availability, general object classes, GET `WHEN` and `VALID` callbacks and custom validation messages, explicit `@` references, `PARAMETERS`, command-line parameters, external calls, and `.OBJ`/`.EXE` linking and execution remain outside B-P3.

Preprocessor rules occupy one physical line and match expressions in the supported source grammar. Function-like `#define`, semicolon continuations, restricted and wild match markers, and repeating match and result clauses remain outside the profile. Source string literals use single or double quotes. Each line allows up to 256 rule expansions, with additional bounds on rule size, matching work, and nesting.

The picture profile covers the listed function codes and masks. Currency and fill templates (`$` and `*`) and parenthesized negative numbers are outside it. `SET DATE FORMAT` and `SET EPOCH` are outside the date profile. Two-digit years resolve to 1900–1999, explicit dates cover years 0001–9999, and NTX key expressions using `CTOD()` use the default American order for stable evaluation across sessions.

The initial target and evidence plan are recorded in the [profile decision](docs/adr/0001-initial-source-profile.md). See [Testing](TESTING.md) for the checks and fixture provenance.

## License

Original source code, build configuration, and executable examples are licensed under [Apache-2.0](LICENSE). Original prose documentation is licensed under [CC BY 4.0](LICENSE-DOCS). Third-party material retains its own terms.
