# Testing

Run the following commands from the repository root with the pinned toolchain.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The checked-in CI workflow configures Linux x86-64 and ARM64, macOS ARM64, and Windows x86-64. Platform execution evidence depends on completed jobs.

Declaration regressions cover duplicate locals in one declaration and across lines, as well as collisions with parameters in routines that are never called. An ASCII byte regression preserves DEL inside character literals and permits it inside comments.

The example and inline fixtures are independently authored and distributed under Apache-2.0. Tests assert exact stdout bytes from the CLI, local and control-flow behavior, and bounded error handling. The procedure tests exercise case folding, significant procedure names, fallthrough, isolated local scope, nested return, and limits on call expansion. The parameter tests cover reference aliasing, expression arguments, positional gaps, surplus arguments, and validation before execution. The function tests check scalar calls inside expressions, return propagation, and nesting limits. Selected argument binding, mutation, and scalar return cases have reference evidence for CA-Clipper 5.2e DOS. The parser and runtime limits are implementation tests. Record further comparisons in keeping with the [Foundation conformance and CI plan](https://github.com/heritageware/foundation/blob/main/CONFORMANCE.md).
