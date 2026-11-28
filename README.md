# HeritageWare Clipper

Independent source interpreter for an initial CA-Clipper 5.2e DOS compatibility target. The current profile runs small ASCII PRGs with local procedures and functions.

## Run from a checkout

With [rustup](https://rustup.rs/) installed, run these commands at the repository root. The toolchain file pins Rust 1.99.1.

```sh
cargo run --locked -- run examples/hello.prg
cargo run --locked -- run examples/procedures.prg
cargo test --locked
```

The first example prints `Hello, Clipper!`. The second prints two callee lines and one caller line. The CLI writes to standard output. Syntax and runtime diagnostics identify source lines.

## Source profile

- One source file with top-level statements or an initial `PROCEDURE Main` or `FUNCTION Main`, followed by optional named procedures and functions. Callable names use their first ten characters, ignoring ASCII case. Every call gets fresh locals.
- `PROCEDURE name(a, b)` and `FUNCTION name(a, b)` declare positional local parameters. Calls use `DO name`, `DO name WITH x, y`, or `name(x, y)`. A bare local passed with `DO ... WITH` shares its storage with the callee parameter. Other supported arguments pass by value. Missing arguments and comma-delimited empty slots bind `NIL`. Surplus arguments are evaluated and discarded.
- A parenthesized call in an expression uses the scalar returned by `RETURN expression`. Bare `RETURN` and reaching the end of the callable body yield `NIL`. A call used as a statement discards the return value.
- Case-insensitive ASCII names, `LOCAL` declarations before executable statements, and `:=` assignment to a local. Duplicate locals and local declarations that reuse a parameter name fail before execution.
- Single- or double-quoted character literals, checked signed 64-bit integers, `.T.`, `.F.`, and `NIL`.
- Parentheses, string concatenation, integer `+`, `-`, `*`, `<`, and `>`, and same-type character, integer and logical `==`.
- `IF` / `ELSE` / `ENDIF` and `?` / `??` output. Both output commands evaluate arguments left to right before writing their own output. `?` writes a CRLF before the values and `??` writes without a leading newline. Values are separated by one space. Scalar display uses the interpreter's simplified formatting.

The source profile uses LF or CRLF line endings and supports full-line `*` comments and `&&` comments. Execution limits cover nested calls and total steps. Preprocessing, continuations, explicit `@` references, the `PARAMETERS` command, command-line parameters, external calls, arrays, loops, DBFs, work areas, the DOS screen, and executable or object-file compatibility are tracked separately.

The initial target and evidence plan are recorded in the [profile decision](docs/adr/0001-initial-source-profile.md). See [Testing](TESTING.md) for the checks and fixture provenance.

## License

Original source code, build configuration, and executable examples are licensed under [Apache-2.0](LICENSE). Original prose documentation is licensed under [CC BY 4.0](LICENSE-DOCS). Third-party material retains its own terms.
