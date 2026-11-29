# HeritageWare Clipper

Independent source interpreter targeting CA-Clipper 5.2e on DOS. The v0.1 profile runs small ASCII PRGs with local procedures and functions and supports an 80×25 text console.

## Run from a checkout

With [rustup](https://rustup.rs/) installed, run these commands at the repository root. The toolchain file pins Rust 1.99.1, and Cargo resolves the shared DOS console from the sibling checkout at `../heritage-dos-console`.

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

## Console commands in v0.1

- Zero-based `@ row, col SAY value [COLOR spec]`, `@ row, col GET local [PICTURE mask]`, combined `SAY ... GET`, `CLS`, `CLEAR SCREEN`, `@ top, left TO bottom, right [DOUBLE]`, and `@ top, left, bottom, right BOX frame`. A custom frame takes up to eight clockwise CP437 border bytes starting at the top left and an optional ninth fill byte. `CHR()` can supply an OEM byte in ASCII source.
- `READ` edits fixed-width character, integer, and logical locals. The active field uses the enhanced color. Inactive fields use the unselected color when supplied and the standard color otherwise. Left, Right, Home, and End move within a field, Insert toggles insertion, and Backspace and Delete remove characters. Enter, Down, and Tab advance, while Up and BackTab go back. In this baseline, Enter on the last field commits the whole form, and Esc or exhausted scripted input discards pending edits.
- `SETCOLOR([spec])` returns the previous settings and accepts DOS color pairs such as `"W+/B, N/W"`. The initial settings are `"W/N,N/W"`. `SAVESCREEN()` and `RESTSCREEN()` preserve glyph and attribute bytes, including bright background attributes. `SET CURSOR ON|OFF`, `SETCURSOR(0|1)`, `ROW()`, `COL()`, `MAXROW()`, and `MAXCOL()` are supported.
- `INKEY()` polls, `INKEY(0)` waits, and a positive integer argument specifies a timeout in seconds. An empty scripted key queue returns 0. `?` and `??` write to the screen in console modes and scroll at the bottom.

## Source profile

- One source file with top-level statements or an initial `PROCEDURE Main` or `FUNCTION Main`, followed by optional named procedures and functions. Callable names use their first ten characters, ignoring ASCII case. Every call gets fresh locals.
- `PROCEDURE name(a, b)` and `FUNCTION name(a, b)` declare positional local parameters. Calls use `DO name`, `DO name WITH x, y`, or `name(x, y)`. A bare local passed with `DO ... WITH` shares its storage with the callee parameter. Other supported arguments pass by value. Missing arguments and comma-delimited empty slots bind `NIL`. Surplus arguments are evaluated and discarded.
- A parenthesized call in an expression uses the scalar returned by `RETURN expression`. Bare `RETURN` and reaching the end of the callable body yield `NIL`. A call used as a statement discards the return value.
- Case-insensitive ASCII names, `LOCAL` declarations before executable statements, and `:=` assignment to a local. Duplicate locals and local declarations that reuse a parameter name fail before execution.
- Single- or double-quoted character literals, checked signed 64-bit integers, `.T.`, `.F.`, and `NIL`.
- Parentheses, string concatenation, integer `+`, `-`, `*`, `<`, and `>`, and same-type character, integer and logical `==`.
- `IF` / `ELSE` / `ENDIF`, `DO WHILE` / `ENDDO` with `EXIT` and `LOOP`, and `?` / `??` output. Both output commands evaluate arguments left to right before writing their own output. In batch mode, `?` writes a CRLF before the values and `??` writes without a leading newline. Values are separated by one space. Scalar display uses simplified formatting.
- `PADR()`, `ALLTRIM()`, `TRIM()`, `UPPER()`, `LOWER()`, `LEN()`, `STR()`, `VAL()`, and `TRANSFORM()`. Numeric evaluation uses integers. `PICTURE` and `TRANSFORM()` cover basic uppercase `!`, numeric `9`, and logical `L` masks.

The source profile uses LF or CRLF line endings and supports full-line `*` comments and `&&` comments. Execution limits cover nested calls and total steps. Pending v0.1 boundaries include `ACHOICE()`, `TBROWSE`, the preprocessor, continuations, full GET validation and pictures, explicit `@` references, `PARAMETERS`, command-line parameters, external calls, arrays, the `DBFNTX` RDD and other DBF work areas, and `.OBJ`/`.EXE` linking or execution.

The initial target and evidence plan are recorded in the [profile decision](docs/adr/0001-initial-source-profile.md). See [Testing](TESTING.md) for the checks and fixture provenance.

## License

Original source code, build configuration, and executable examples are licensed under [Apache-2.0](LICENSE). Original prose documentation is licensed under [CC BY 4.0](LICENSE-DOCS). Third-party material retains its own terms.
