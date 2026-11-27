# Testing

Run the following commands from the repository root with the pinned toolchain.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The checked-in CI workflow configures Linux x86-64 and ARM64, macOS ARM64, and Windows x86-64. Platform execution evidence depends on completed jobs.

The example and inline fixtures are independently authored and distributed under Apache-2.0. Tests assert exact stdout bytes from the CLI, local and control-flow behavior, and bounded error handling. Their evidence class is implementation-only for the provisional CA-Clipper 5.2e DOS target. Record future comparisons in keeping with the [Foundation conformance and CI plan](https://github.com/heritageware/foundation/blob/main/CONFORMANCE.md).
