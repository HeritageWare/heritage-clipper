# HeritageWare Clipper

Independent source interpreter targeting CA-Clipper 5.2e on DOS. The source profile runs small ASCII PRGs, supports an 80×25 CP437 text console, and reads and writes a bounded DBFNTX table profile. Stage 9D adds structured recovery and single-process work-area locks. These additions carry `implemented-unverified` evidence for CA-Clipper 5.2e DOS. [Testing](TESTING.md#stage-9d-checks)

## Run from a checkout

With [rustup](https://rustup.rs/) installed, run these commands at the repository root. The toolchain file pins Rust 1.99.1, and Cargo resolves the shared DOS console from the sibling checkout at `../heritage-dos-console` and fetches the locked xbase-core Git revision.

```sh
cargo run --locked -- run examples/hello.prg
cargo run --locked -- run examples/procedures.prg
cargo test --locked
```

The first example prints `Hello, Clipper!`. The second prints two callee lines and one caller line. The CLI writes to standard output. Syntax and runtime diagnostics identify source lines.

## Standalone bundles

```sh
bundle_dir=$(mktemp -d)
cargo run --locked -- build examples/hello.prg --output "$bundle_dir"
cargo run --locked -- run-bundle "$bundle_dir"
"$bundle_dir/launch"
```

`build` expands includes, macros, `#command` and `#translate` rules and checks the expanded program's syntax. It writes `program.prg`, a versioned manifest with the original source line numbers, and a native launcher named `launch` (`launch.exe` on Windows). Run the launcher directly on the same OS and architecture. The bundle directory can move as a unit, and the launcher uses that directory for relative data paths. The output path may be absent or an empty directory.

Pass one `--asset <file>` for each DBF, DBT, or NTX to copy. Paths resolve from the invoking directory first and then from the main PRG's directory. Assets under the PRG directory keep their relative paths. Other assets are placed at the bundle root. Writes through the bundled program affect the copies. `run-bundle` and the launcher both accept `--tui` or `--headless-keys <keys.txt>` before the bundle directory where applicable. Bundling and the native launcher are Heritage Extensions.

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

## Browse related records and edit a note

```sh
demo_dir=$(mktemp -d)
cp examples/stage_3d.prg examples/stage_3d.keys examples/customers.dbf "$demo_dir/"
cp examples/customers.dbf "$demo_dir/lookup.dbf"
cargo run --locked -- run --tui "$demo_dir/stage_3d.prg"
cargo run --locked -- run --headless-keys "$demo_dir/stage_3d.keys" "$demo_dir/stage_3d.prg"
```

The demo attaches indexes by name and city, selects the city order, and relates the selected city to the lookup table. Press Down and Enter to select Grace Hopper and display the related record. In the memo rectangle, press End, type ` reviewed`, and press Ctrl+W to apply the edit. Run again and press Esc from the memo to keep `Customer notes`.

To package the same demo with both tables, add each DBF with `--asset`.

```sh
cargo run --locked -- build "$demo_dir/stage_3d.prg" --output "$demo_dir/bundle" \
  --asset "$demo_dir/customers.dbf" --asset "$demo_dir/lookup.dbf"
"$demo_dir/bundle/launch" --headless-keys "$demo_dir/stage_3d.keys"
```

## Source debugger

```sh
cargo run --locked -- debug --tui "$demo_dir/stage_3d.prg"
{ printf 'G\n'; cat "$demo_dir/stage_3d.keys"; printf 'Q\n'; } > "$demo_dir/debug.keys"
cargo run --locked -- debug --headless-keys "$demo_dir/debug.keys" "$demo_dir/stage_3d.prg"
```

The debugger opens in the terminal by default and pauses before the first statement. Press S or F8 to step into the next statement, and G or F5 to resume. Press B, type a one-based source line number, and press Enter to toggle a breakpoint. A headless key file also accepts `B 20` on one line. The stack lists active routines. Use Up and Down to select a frame and PgUp and PgDn to scroll its locals. Q or Esc quits from the inspector. Esc in the breakpoint prompt returns to the inspector.

During debug execution, `ALTD()` pauses at its call site. In this demo, press G, complete the browse and save the memo, then inspect `CCUSTOMER` and `CMEMO` at the `ALTD()` stop. `heritage-clipper run --debug` is an alias for `heritage-clipper debug`. The debugger UI and CLI are Heritage Extensions.

## Console commands

- Zero-based `@ row, col SAY value [COLOR spec]`, `@ row, col GET local [PICTURE mask]`, combined `SAY ... GET`, `CLS`, `CLEAR SCREEN`, `@ top, left TO bottom, right [DOUBLE]`, and `@ top, left, bottom, right BOX frame`. A custom frame takes up to eight clockwise CP437 border bytes starting at the top left and an optional ninth fill byte. `CHR()` can supply an OEM byte in ASCII source.
- `READ` edits fixed-width character, numeric, logical, and date locals. The active field uses the enhanced color. Inactive fields use the unselected color when supplied and the standard color otherwise. Left, Right, Home, and End move within a field, Insert toggles insertion, and Backspace and Delete remove characters. Enter, Down, and Tab advance, while Up and BackTab go back. In this baseline, Enter on the last field commits the whole form, and Esc or exhausted scripted input discards pending edits.
- `SETCOLOR([spec])` returns the previous settings and accepts DOS color pairs such as `"W+/B, N/W"`. The initial settings are `"W/N,N/W"`. `SET CURSOR ON|OFF`, `SETCURSOR(0|1)`, `ROW()`, `COL()`, `MAXROW()`, and `MAXCOL()` are supported.
- `SETPOS(row, col)` moves the screen cursor and returns the supplied row. `DEVPOS(row, col)` moves the same cursor, and `DEVOUT(value [, color])` displays a value there with the current standard color or a temporary override. `SCROLL([top, left, bottom, right [, vertical [, horizontal]]])` defaults to the full screen. Positive offsets move cells up or left, and negative offsets move them down or right. Zero offsets clear the region. Vacated cells use the standard color and the cursor stays in place.
- `SAVESCREEN(top, left, bottom, right)` returns row-major CP437 character and DOS attribute byte pairs. `RESTSCREEN(top, left, bottom, right, saved)` writes those pairs to a rectangle of the same size.
- `@ row, col PROMPT text [MESSAGE text]` adds an item to a lightbar menu. `MENU TO choice` starts at the variable's current choice and clears the pending items when it exits. Arrow keys move the highlight. `SET WRAP ON` enables wrapping at either end. `SET MESSAGE TO row [CENTER]` sets the message row. Enter or an item's first letter returns its one-based position. Esc returns zero.
- `ALERT(message [, options [, color]])` displays a centered dialog and splits message lines at semicolons. It defaults to an `Ok` button and displays up to four options. Use Left, Right, Tab, or BackTab to move and Enter, Space, or a button's first letter to select. The function returns the one-based choice or zero on Esc and restores the underlying screen.
- `INKEY()` polls, `INKEY(0)` waits, and a positive integer argument specifies a timeout in seconds. An empty scripted key queue returns 0. `?` and `??` write to the screen in console modes and scroll at the bottom.
- `ACHOICE(top, left, bottom, right, items [, selectable] [, NIL] [, initialItem] [, windowRow])` displays a scrollable menu. Use Up, Down, Home, End, PgUp, and PgDn to move. Enter returns the one-based item position and Esc or exhausted scripted input returns `0`. Availability can be a logical value or an array of logical values.
- `TBrowseDB(top, left, bottom, right)` displays the active table's visible rows. Add columns with `oBrowse:addColumn(TBColumnNew(heading, block))`. The column block runs for each visible row. Call `oBrowse:forceStable()` or `oBrowse:refreshAll()` to display headings, a separator, and the highlighted row. `up()`, `down()`, `goTop()`, and `goBottom()` move the record pointer. `hitTop` and `hitBottom` report attempts to move past an edge.
- `DBEDIT(top, left, bottom, right [, aColumns])` browses visible records in the active order. By default it displays every field. Pass an array of case-insensitive field names to select and arrange columns. Use Up, Down, PgUp, PgDn, Home, and End to move the record pointer and Left and Right to scroll columns. Enter, Esc, or exhausted scripted input exits and leaves the last selected record active. The function returns `NIL`.
- `MEMOEDIT(cString, top, left, bottom, right [, lEditMode])` edits multiline CP437 text. The rectangle scrolls with the caret. Use the arrow keys, Home, End, Backspace, Delete, and Enter. Ctrl+W returns the edited text. Esc or exhausted scripted input returns the original. Pass `.F.` for a read-only view. Enter uses the first line ending found in the input, or CRLF for single-line input.

## Source profile

- A program with top-level statements or an initial `PROCEDURE Main` or `FUNCTION Main`, followed by optional named procedures and functions. Callable names use their first ten characters, ignoring ASCII case. Every call gets fresh locals.
- `PROCEDURE name(a, b)` and `FUNCTION name(a, b)` declare positional local parameters. Calls use `DO name`, `DO name WITH x, y`, or `name(x, y)`. A bare local passed with `DO ... WITH` or an explicit `@local` in a parenthesized call shares its storage with the callee parameter. Other arguments pass by value. Missing arguments and comma-delimited empty slots bind `NIL`. Surplus arguments are evaluated and discarded.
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
- `SET SOFTSEEK ON` lets a missed `SEEK` move to the next visible higher key with `FOUND()` false. A miss with soft seek off, or with no higher visible key, moves to EOF. `SET EXACT ON` requires character comparisons to match through the end of the strings after ignoring trailing space padding. `==` compares all bytes and character seeks continue to accept prefixes.
- `DBCREATE(file, structure)` creates an empty table from rows of `{name, type, length, decimals}`. Open it with `USE`. `DBSTRUCT()` returns those rows for the current table. `FCOUNT()` returns the number of fields. `FIELDNAME(n)`, `FIELDGET(n)`, and `FIELDPUT(n, value)` access fields by one-based position.
- `APPEND BLANK`, `REPLACE field WITH expression [, ...]`, `DELETE`, and `RECALL` persist immediately. Write operations stage and sync a replacement DBF in the same directory and atomically rename it over the table. A `table.dbf.lock` sidecar coordinates concurrent HeritageWare writers and prevents writes from a stale table view. Keep that sidecar with the table while programs are using it.
- DBF versions 0x03 and 0x83 support character, fixed-point numeric (`N` and `F` descriptors), date, logical, and memo fields. The memo profile uses decimal pointers, 512-byte DBT blocks and a double `0x1A` terminator. Memo updates append blocks so either DBF image can still reach its memo values if a save is interrupted. Date fields persist as eight ASCII digits or eight spaces for an empty date.
- `INDEX ON expression TO index[.ntx]` creates and selects an ascending single-tag NTX with 1024-byte pages. `SET INDEX TO index1, index2, ...` attaches indexes in the given order, makes the first controlling, and moves to its first visible record. Bare `SET INDEX TO` detaches all indexes. `SET ORDER TO n` changes the controlling order while retaining the physical record position. Order `0` means physical order and `1` through the number of attached indexes select an index. `SEEK expression` uses the controlling index and accepts character prefixes and numeric or date keys. Record writes refresh every attached index. Attachment checks the saved keys against the current table and rebuilds stale indexes. Index key expressions support fields, literals, arithmetic, character concatenation, and a subset of deterministic string and date functions.
- `SET RELATION TO expression INTO alias` positions the child immediately and when the active parent moves. The child uses its controlling index to seek the expression result, or uses a whole numeric result as the physical record number in order `0`. A missing match or parent EOF sets the child to EOF. Relations can chain across work areas. Bare `SET RELATION TO` clears the selected area's relation. Closing a table clears relations to and from that work area.
- `DBUSEAREA([new], [driver], file, [alias], [shared], [readonly])` opens a table with `DBFNTX` as the default driver. With `new` true, it uses the first free work area. Otherwise it uses the selected area. Shared and read-only flags default to false. Sharing controls duplicate opens within an interpreter run, and read-only mode protects the table and its indexes from updates. `DBSELECTAREA(number | alias)`, `DBCLOSEAREA()`, and `DBCLOSEALL()` manage the same work areas as `USE` and `SELECT`.
- `DBGOTOP()`, `DBGOBOTTOM()`, `DBGOTO(record)`, `DBSKIP([count])`, `DBAPPEND()`, `DBDELETE()`, and `DBRECALL()` use the same record and index state as the corresponding commands. `DBSEEK(key [, softSeek])` returns whether the key matched and accepts a per-call override of `SET SOFTSEEK`. `ORDSETFOCUS([name | order])` returns the previous order name and optionally selects an order by NTX filename stem or number. `DBSETORDER(order)` selects by number, with zero selecting physical order.
- `DBSETFILTER(block [, description])` and `DBCLEARFILTER()` set and clear the selected area's filter. `DBFILTER()` returns its description. `DBEVAL(block [, for [, while [, next [, record [, rest]]]]])` evaluates a block over the selected record scope and honors the active filter, controlling order, and deleted-record visibility.

## Stage 4D standard library and bulk commands

- Character and numeric functions include `AT()`, `RAT()`, `STRTRAN()`, `STUFF()`, `PADL()`, `PADR()`, `PADC()`, `REPLICATE()`, `SPACE()`, `SUBSTR()`, `LEFT()`, `RIGHT()`, `ASC()`, `CHR()`, `LTRIM()`, `RTRIM()`, `ALLTRIM()`, `UPPER()`, `LOWER()`, `STR()`, `VAL()`, `TRANSFORM()`, `ABS()`, `INT()`, `ROUND()`, `MAX()`, `MIN()`, `SQRT()`, `MOD()`, `EXP()`, and `LOG()`. `CDOW()` and `CMONTH()` return English date names.
- `LEN()` handles characters, memo values, and arrays. Array operations include `AEVAL()`, `ASCAN()`, `ASORT()`, `ACOPY()`, `AFILL()`, `AINS()`, `ADEL()`, `ASIZE()`, `ACLONE()`, `ATAIL()`, and `AADD()`. `IIF()` and `IF()` evaluate only the selected branch. `VALTYPE()` and `EMPTY()` inspect values. `FILE()`, `MEMOREAD()`, and `MEMOWRIT()` resolve relative paths from the program data directory. `MEMOLINE()` and `MLCOUNT()` support wrapped display lines and tab expansion.
- `SET FILTER TO expression` sets a filter in the selected work area. Bare `SET FILTER TO` clears it. `GO TOP`, `GO BOTTOM`, `SKIP`, `LOCATE`, `DBEVAL()`, `LIST`, `COUNT`, `SUM`, and `AVERAGE` honor the filter alongside `SET DELETED` and the controlling order. `COUNT TO n`, `SUM expression TO n`, and `AVERAGE expression TO n` assign results to variables. `SUM` and `AVERAGE` accept comma-separated expression and result lists.
- `COPY TO file [FOR expression]` exports visible records to a new DBF. `APPEND FROM file [FOR expression]` imports matching fields into the active table and evaluates its condition against source rows. Both accept `SDF` for fixed-width text, `DELIMITED` for comma-separated fields, `DELIMITED WITH character` for a custom quote character, and `DELIMITED WITH BLANK` for space-separated fields. Text formats omit memo fields and use DOS record and EOF markers. Native transfers include memo values and keep deletion flags when `SET DELETED` is off.
- `PACK` removes deleted DBF records and positions at the first logical record. `ZAP` empties the DBF and resets its memo file when present. Both update every attached index.

## Stage 7G file and directory functions

- `FCREATE()` creates or truncates a file and opens it for reading and writing. `FOPEN()` opens an existing file in read, write, or read/write mode (`0`, `1`, or `2`). Each run has 32 reusable handles. `FERROR()` reports the DOS status of the last low-level file operation.
- `FREAD(handle, @buffer, count)` replaces the bytes read at the start of an initialized local buffer and returns the count. `FREADSTR()` returns the bytes before the first NUL and advances by the bytes actually read. `FWRITE()` accepts an optional count, and a zero-byte write sets the file length to the current position. `FSEEK()` supports offsets from the start, current position, or end. `FCLOSE()` releases a handle.
- `FERASE()` removes a file. `FRENAME()` moves a file to an unused name. These functions resolve relative paths under the program data directory, accept DOS or host separators, and reject absolute paths, parent traversal, symbolic links, hard-linked files, and device names. File names use the host filesystem's casing rules for direct opens.
- `DIRECTORY([fileSpec [, attributes]])` defaults to `*.*` and matches DOS wildcards without regard to case. Each row contains the name, byte size, modification date, local modification time, and attribute string. `D`, `H`, and `S` include directories, hidden files, and system files. `FCREATE()` applies read-only permissions on close and tracks DOS hidden and system flags for the current run. Listings are bounded to 4,096 matches and 65,536 scanned entries. The program data directory is the virtual drive root, so `CURDIR()` returns the empty root string.

## Stage 9D recovery and work-area locks

- `BEGIN SEQUENCE` supports nesting and ends with `END` or `END SEQUENCE`. `BREAK` and `BREAK([value])` unwind through calls to the nearest active sequence. `RECOVER USING variable` assigns the value to the target variable. A sequence without `RECOVER` resumes after `END`.
- `ERRORBLOCK([handler])` returns the previous codeblock and can install a new one. The handler receives an error object with `Description`, `CanDefault`, `CanRetry`, and `CanSubstitute` properties. A handler can call `BREAK()` for local recovery. Normal handler completion propagates the original diagnostic.
- `RLOCK()` and `DBRLOCK()` replace the selected area's locks with a lock on its current record. `DBRLOCK(nRec)` adds a record lock. `FLOCK()` replaces record locks with a file lock. `DBRLOCKLIST()` returns the selected area's record locks in acquisition order. `DBRUNLOCK([nRec])` releases one or all record locks. `UNLOCK` and `DBUNLOCK()` release the selected area's locks. `UNLOCK ALL` and `DBUNLOCKALL()` release locks in every area.
- `NETERR([lNewVal])` reads the previous run-wide flag and optionally sets a new value. The flag starts at `.F.`.

<a id="b-p2-boundaries"></a>

## Profile boundaries

The profile covers 32 work areas and 16 MiB per DBF, DBT, NTX, or bulk text file, with up to 100,000 DBF records. Character fields retain fixed-width OEM bytes and character index keys use byte order. Each area can attach up to 15 single-tag, ascending, non-unique indexes and set one outgoing relation. Work-area locks are advisory within one interpreter run. The profile excludes circular and additive relations, DBT block reuse during normal edits and `PACK`, and other RDDs.

`ACHOICE()` user callbacks and macro-based menu availability, general object classes, GET `WHEN` and `VALID` callbacks and custom validation messages, `PARAMETERS`, command-line parameters, external calls, and DOS `.OBJ`/`.EXE` linking and execution remain outside the profile.

`DBEDIT()` uses field names and supports read-only browsing in rectangles at least three rows high. `MEMOEDIT()` supports up to 64 KiB of text and scrolls long lines horizontally. Additional positional arguments, user callbacks, and expression-based `DBEDIT()` columns are outside this release. Debugger inspection covers routine frames and scalar previews of local values. Breakpoints use physical line numbers shared across the main PRG and its includes. Watches, evaluation, local modification, and step-over are outside this release.

Bundle format version 1 targets the platform of the executable that created it. It supports up to 256 explicitly listed assets, each at most 16 MiB. The bundled program has the same filesystem access as a program executed through `run`.

Preprocessor rules occupy one physical line and match expressions in the supported source grammar. Function-like `#define`, semicolon continuations, restricted and wild match markers, and repeating match and result clauses remain outside the profile. Source string literals use single or double quotes. Each line allows up to 256 rule expansions, with additional bounds on rule size, matching work, and nesting.

The picture profile covers the listed function codes and masks. Currency and fill templates (`$` and `*`) and parenthesized negative numbers are outside it. `SET DATE FORMAT` and `SET EPOCH` are outside the date profile. Two-digit years resolve to 1900–1999, explicit dates cover years 0001–9999, and NTX key expressions using `CTOD()` use the default American order for stable evaluation across sessions.

The initial target and evidence plan are recorded in the [profile decision](docs/adr/0001-initial-source-profile.md). See [Testing](TESTING.md) for the checks and fixture provenance.

## License

Original source code, build configuration, and executable examples are licensed under [Apache-2.0](LICENSE). Original prose documentation is licensed under [CC BY 4.0](LICENSE-DOCS). Third-party material retains its own terms.
