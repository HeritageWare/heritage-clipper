# HeritageWare Clipper

Independent source interpreter for an initial CA-Clipper 5.2e DOS compatibility target. The current profile runs small ASCII PRGs with one entry procedure. Exact 5.2e behavior remains unverified.

## Run from a checkout

With [rustup](https://rustup.rs/) installed, run these commands at the repository root. The toolchain file pins Rust 1.99.1.

```sh
cargo run --locked -- run examples/hello.prg
cargo test --locked
```

The example prints `Hello, Clipper!`. The CLI writes to standard output. Syntax and runtime diagnostics identify source lines.

## Source profile

- A top-level program or one `PROCEDURE Main` without parameters.
- Case-insensitive ASCII names, `LOCAL` declarations before executable statements, and `:=` assignment to a local.
- Single- or double-quoted character literals, checked signed 64-bit integers, `.T.`, `.F.`, and `NIL`.
- Parentheses, string concatenation, integer `+`, `-`, `*`, `<`, and `>`, and same-type character, integer and logical `==`.
- `IF` / `ELSE` / `ENDIF`, bare `RETURN`, and `?` / `??` output. `?` writes a CRLF before the values and `??` writes without a leading newline. Values are separated by one space. Scalar display uses the interpreter's simplified formatting.

The source profile uses LF or CRLF line endings and supports full-line `*` comments and `&&` comments. Preprocessing, continuations, calls, arrays, loops, DBFs, work areas, the DOS screen, and executable or object-file compatibility are tracked separately.

The initial target and evidence plan are recorded in the [profile decision](docs/adr/0001-initial-source-profile.md). See [Testing](TESTING.md) for the checks and fixture provenance.

## License

Original source code, build configuration, and executable examples are licensed under [Apache-2.0](LICENSE). Original prose documentation is licensed under [CC BY 4.0](LICENSE-DOCS). Third-party material retains its own terms.
