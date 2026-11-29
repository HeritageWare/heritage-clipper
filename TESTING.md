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
