# Changelog

## Unreleased

- Evaluate same-file function and procedure calls as expressions with scalar return values.
- Bind positional scalar procedure parameters with `NIL` defaults and preserve local references in `DO ... WITH`.
- Execute argumentless procedures from the same PRG with fresh local variables and bounded call depth and execution steps.

- Add a runnable Rust interpreter and CLI for an initial Clipper PRG subset.
- Define a provisional CA-Clipper 5.2e DOS source target and add independent tests and native CI configuration.
