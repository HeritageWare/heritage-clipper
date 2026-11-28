# ADR 0001: Begin with a CA-Clipper 5.2e source interpreter

Status: Provisional compatibility target.

Use CA-Clipper 5.2e on DOS as the target for the first source profile. Begin with a bounded parser and interpreter in Rust so that source semantics can be tested directly. The `dialect` module owns tokenization and parsing. The `runtime` module executes parsed statements, and the CLI handles input and output.

The published Clipper 5.3 reference helps identify syntax and observable behavior to investigate. Selected declaration, parameter, and return cases have direct reference comparisons for the 5.2e target. The checked-in smoke cases and runtime limits provide implementation-only evidence. Track Summer '87 as a separate possible profile.

The current interpreter includes calls to same-file procedures and functions with positional parameters, fresh local scopes, and scalar returns. Extend this slice with independently authored reference cases for value formatting, additional language constructs, loops, and work areas. Evaluate shared `xbase-core` storage primitives when the selected Clipper DBF profile is established. Keep the language and runtime rules here. Document the behavior and licensing comparison with Harbour and xHarbour as research advances.

Published references used to identify the starting behavior: [LOCAL](https://harbour.github.io/doc/clc53.html#local-cmd), [PROCEDURE](https://harbour.github.io/doc/clc53.html#procedure-cmd), [DO](https://harbour.github.io/doc/clc53.html#do-cmd), [IF](https://harbour.github.io/doc/clc53.html#if-cmd), and [console output](https://harbour.github.io/doc/clc53.html#quorququ-op).
