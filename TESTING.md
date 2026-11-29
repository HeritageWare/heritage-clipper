# Testing

Run the following commands from the repository root with the pinned toolchain and the sibling `../heritage-dos-console` checkout.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The checked-in CI workflow configures Linux x86-64 and ARM64, macOS ARM64, and Windows x86-64. A standalone CI checkout needs the sibling dependency provisioned before it can build this profile. Platform execution evidence depends on completed jobs.

Declaration regressions cover duplicate locals in one declaration and across lines, as well as collisions with parameters in routines that are never called. An ASCII byte regression preserves DEL inside character literals and permits it inside comments.

The example and inline fixtures are independently authored and distributed under Apache-2.0. Tests assert exact stdout bytes from the CLI, local and control-flow behavior, and bounded error handling. The procedure tests exercise case folding, significant procedure names, fallthrough, isolated local scope, nested return, and limits on call expansion. The parameter tests cover reference aliasing, expression arguments, positional gaps, surplus arguments, and validation before execution. The function tests check scalar calls inside expressions, return propagation, and nesting limits. Selected argument binding, mutation, and scalar return cases have reference evidence for CA-Clipper 5.2e DOS. The parser and runtime limits are implementation tests. Record further comparisons in keeping with the [Foundation conformance and CI plan](https://github.com/heritageware/foundation/blob/main/CONFORMANCE.md).

## Interactive checks

```sh
cargo test --locked --test interactive
cargo run --locked -- run --tui examples/customer_form.prg
cargo run --locked -- run --headless-keys examples/customer_form.keys examples/customer_form.prg
```

The demo and key script are independently authored Apache-2.0 fixtures. The scripted run enters Ada Lovelace, Sao Paulo, and Analyst, confirms the details, and exits. The final snapshot includes the restored form, the uppercase role, and the confirmation summary. In a terminal, repeat with Esc during field editing to discard pending edits, or choose N in the confirmation dialog.

Tests inspect screen cells and attributes before and after editing and region restoration, check scripted `INKEY()` codes and wait modes, and compare the demo's CLI snapshot byte for byte with the backend snapshot. The 80×25 CP437 console cases carry `implemented-unverified` evidence for the CA-Clipper 5.2e DOS target. The published CA-Clipper 5.3 descriptions guide overlapping syntax and behavior. [`@...GET`](https://harbour.github.io/doc/clc53.html#at-get-cmd) · [`READ`](https://harbour.github.io/doc/clc53.html#read-cmd) · [`SETCOLOR()`](https://harbour.github.io/doc/clc53.html#setcolor) · [`INKEY()`](https://harbour.github.io/doc/clc53.html#inkey)

## Stage 1C checks

```sh
cargo test --offline --locked --workspace
cargo test --locked --test stage_1c
```

Stage 1C tests exercise shared array references, codeblock parameters and captured locals, decimal loop bounds, and workspace-scoped headers. The console tests verify menu scrolling, disabled items, cancellation, browse row and header rendering, and selection attributes. The customer demo test runs the CLI in headless mode, reopens the edited DBF, and seeks the updated name through the persisted index. The [browse and edit walkthrough](README.md#browse-and-edit-customers) also runs in a terminal.

Storage cases check DBF bytes and record cursors, deleted record visibility, DBT values across blocks, deterministic multi-page NTX files, and indexed seeks for text, numeric, and date keys. They also check rejection of malformed input, stale writer detection, stale index repair, and preservation of the previous DBF and memo value when an index rename fails. `examples/customers.dbf` is an independently authored synthetic 0x03 table with two character fields and three synthetic example records. It, the key script, and executable examples are distributed under Apache-2.0.

Stage 1C carries `implemented-unverified` evidence for the CA-Clipper 5.2e DOS target. The tests use synthetic storage fixtures and exercise the documented [profile boundaries](README.md#profile-boundaries). UI descriptions from CA-Clipper 5.3 and public NTX layout declarations provide historical context. [AChoice](https://harbour.github.io/doc/clc53.html#achoice) · [TBrowseDB](https://harbour.github.io/doc/clc53.html#tbrowsedb) · [NTX layout](https://github.com/harbour/core/blob/master/include/hbrddntx.h)

## Stage 2E checks

```sh
cargo test --locked --lib
cargo test --locked --test stage_2e
cargo run --locked -- run --tui examples/pictures_and_dates.prg
cargo run --locked -- run --headless-keys examples/pictures_and_dates.keys examples/pictures_and_dates.prg
```

Unit tests verify preprocessing token boundaries and match limits, Gregorian leap days, date range checks, and DBF date bytes. Batch tests exercise rule precedence, list and result markers, optional clauses, conditional headers, expansion limits, and physical line diagnostics. Picture and date tests assert exact formatted bytes, date arithmetic and comparison, and the subprocess clock override. Headless tests inspect caret movement across phone literals, a scrolled character `GET`, capitalization and first-key clearing, decimal entry, zero blanking, and valid and invalid date input. The CLI test replays the [picture and date walkthrough](README.md#pictures-and-dates).

Stage 2E examples, scripted keys, and inline test fixtures are independently authored and distributed under Apache-2.0. Stage 2E carries `implemented-unverified` evidence for CA-Clipper 5.2e DOS. Historical CA-Clipper 5.3 documentation guides overlapping behavior. [Preprocessor rules](https://harbour.github.io/doc/clc53.html#pp-command-or-pp-translate) · [TRANSFORM()](https://harbour.github.io/doc/clc53.html#transform) · [GET](https://harbour.github.io/doc/clc53.html#at-get-cmd) · [SET DATE](https://harbour.github.io/doc/clc53.html#set-date-cmd) · [SET EPOCH](https://harbour.github.io/doc/clc53.html#set-epoch-cmd)

## Stage 3D checks

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --locked --test stage_3d
```

The bundle tests expand nested headers and rules, copy synthetic DBF, DBT, and NTX assets, remove the original source tree, and execute from an unrelated directory through both CLI entry points. They also replay headless input from a relocated bundle and verify manifest errors and source line diagnostics.

The work-area tests switch between two index orders and physical order, exercise append and replacement, reopen both indexes, and obstruct the second index to verify the original DBF and first index remain readable. Relation cases cover parent navigation in indexed and physical order, deleted children, EOF propagation, chaining, clearing, closing, and rejection of cycles.

Console tests assert browse screen cells, scrolling, selected records, and byte-exact memo changes. They cover editor save, cancellation, read-only mode, exhausted input, and preservation of existing line endings. Debugger tests inspect headless frames while stepping, resuming, toggling and hitting breakpoints, and stopping at `ALTD()`. They also inspect caller locals and verify that resume restores the program's screen.

The [browse and memo walkthrough](README.md#browse-related-records-and-edit-a-note) and [debugger walkthrough](README.md#source-debugger) use the same original demo and scripted input. The demo, key script, and inline tests use independently authored, synthetic fixtures distributed under Apache-2.0. The Stage 3D source and console behavior carries `implemented-unverified` evidence for CA-Clipper 5.2e DOS. CA-Clipper 5.3 documentation provides historical interface context. The bundle and debugger UI tests cover Heritage Extensions. [SET ORDER](https://harbour.github.io/doc/clc53.html#set-order-cmd) · [SET RELATION](https://harbour.github.io/doc/clc53.html#set-relation-cmd) · [DBEDIT()](https://harbour.github.io/doc/clc53.html#dbedit) · [MEMOEDIT()](https://harbour.github.io/doc/clc53.html#memoedit) · [ALTD()](https://harbour.github.io/doc/clc53.html#altd)

## Stage 4D checks

```sh
cargo test --locked --test stage_4d
```

The evaluator tests cover byte positions and character conversion, signed rounding and decimal math, date names, array sharing and recursive cloning, codeblock calls, lazy conditionals, memo files, and line wrapping. Database tests check per-area filters in indexed traversal, record scopes, aggregates, native DBF and memo transfer, SDF and delimited bytes, failed imports, and reopened indexes after `PACK` and `ZAP`.

Stage 4D uses independently authored, synthetic fixtures under Apache-2.0 and carries `implemented-unverified` evidence for CA-Clipper 5.2e DOS. Published CA-Clipper 5.3 documentation guides overlapping behavior. [AScan()](https://harbour.github.io/doc/clc53.html#ascan) · [MemoLine()](https://harbour.github.io/doc/clc53.html#memoline) · [COPY TO](https://harbour.github.io/doc/clc53.html#copy-to-cmd) · [APPEND FROM](https://harbour.github.io/doc/clc53.html#append-from-cmd) · [dbEval()](https://harbour.github.io/doc/clc53.html#dbeval) · [PACK](https://harbour.github.io/doc/clc53.html#pack-cmd) · [ZAP](https://harbour.github.io/doc/clc53.html#zap-cmd)

## Stage 5G checks

```sh
cargo test --locked --test stage_5g
```

Headless tests check menu choices and message placement, alert highlighting and screen restoration, and byte-exact CP437 screen rectangles. Database tests cover comparison settings, seeks through deleted or filtered keys, schema creation and reopen, and ordinal field writes that refresh attached indexes.

Stage 5G uses independently authored, synthetic fixtures under Apache-2.0 and carries `implemented-unverified` evidence for CA-Clipper 5.2e DOS. Published CA-Clipper 5.3 documentation guides overlapping behavior. [PROMPT](https://harbour.github.io/doc/clc53.html#at-prompt-cmd) · [MENU TO](https://harbour.github.io/doc/clc53.html#menu-to-cmd) · [Alert()](https://harbour.github.io/doc/clc53.html#alert) · [SaveScreen()](https://harbour.github.io/doc/clc53.html#savescreen) · [SET EXACT](https://harbour.github.io/doc/clc53.html#set-exact-cmd) · [SET SOFTSEEK](https://harbour.github.io/doc/clc53.html#set-softseek-cmd) · [dbCreate()](https://harbour.github.io/doc/clc53.html#dbcreate) · [dbStruct()](https://harbour.github.io/doc/clc53.html#dbstruct)

## Stage 6G checks

```sh
cargo test --locked --test stage_6g
```

Console tests inspect cursor coordinates, CP437 bytes, temporary color overrides, and screen attributes after scrolling in both axes. Database tests cover work-area reuse, sharing and read-only flags, record navigation and relations, indexed seeks, persisted mutations, order focus, and codeblock filters and evaluation scopes.

Stage 6G uses independently authored, synthetic fixtures under Apache-2.0 and carries `implemented-unverified` evidence for CA-Clipper 5.2e DOS. Published CA-Clipper 5.3 documentation guides overlapping behavior. [SetPos()](https://harbour.github.io/doc/clc53.html#setpos) · [DevOut()](https://harbour.github.io/doc/clc53.html#devout) · [Scroll()](https://harbour.github.io/doc/clc53.html#scroll) · [dbUseArea()](https://harbour.github.io/doc/clc53.html#dbusearea) · [dbSeek()](https://harbour.github.io/doc/clc53.html#dbseek) · [dbSetFilter()](https://harbour.github.io/doc/clc53.html#dbsetfilter) · [dbEval()](https://harbour.github.io/doc/clc53.html#dbeval) · [ordSetFocus()](https://harbour.github.io/doc/clc53.html#ordsetfocus)

## Stage 7G checks

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test
cargo test --locked --test stage_7g
```

The Stage 7G tests exercise the live evaluator and CLI with independently authored, synthetic fixtures under Apache-2.0. They check byte-exact reads and writes, reference buffers, cursor movement, EOF, handle reuse, DOS error status, rename and erase, workspace containment, directory row types and wildcards, and the virtual drive root. The CA-Clipper 5.2e DOS target carries `implemented-unverified` evidence. Published CA-Clipper 5.3 documentation guides overlapping behavior. [FCREATE()](https://harbour.github.io/doc/clc53.html#fcreate) · [FREAD()](https://harbour.github.io/doc/clc53.html#fread) · [FREADSTR()](https://harbour.github.io/doc/clc53.html#freadstr) · [FERROR()](https://harbour.github.io/doc/clc53.html#ferror) · [DIRECTORY()](https://harbour.github.io/doc/clc53.html#directory) · [CURDIR()](https://harbour.github.io/doc/clc53.html#curdir)

## Stage 9D checks

```sh
cargo test --locked --test stage_9d
```

The tests cover nested recovery, unwinding through procedures and codeblocks, handler replacement and restoration, diagnostic lines, headless console recovery, and cleanup after breaks in database callbacks. Locking tests check record numbers and order, file-lock transitions, work-area isolation and close, both scopes of `UNLOCK`, and the run-wide `NETERR()` flag.

Stage 9D uses independently authored source and synthetic DBFs under Apache-2.0. The CA-Clipper 5.2e DOS target carries `implemented-unverified` evidence. Published CA-Clipper 5.3 documentation guides overlapping behavior. [BEGIN SEQUENCE](https://harbour.github.io/doc/clc53.html#begin-sequence-cmd) · [BREAK()](https://harbour.github.io/doc/clc53.html#break) · [ERRORBLOCK()](https://harbour.github.io/doc/clc53.html#errorblock) · [RLOCK()](https://harbour.github.io/doc/clc53.html#rlock) · [DBRLOCK()](https://harbour.github.io/doc/clc53.html#dbrlock) · [FLOCK()](https://harbour.github.io/doc/clc53.html#flock) · [UNLOCK](https://harbour.github.io/doc/clc53.html#unlock-cmd) · [NETERR()](https://harbour.github.io/doc/clc53.html#neterr)
