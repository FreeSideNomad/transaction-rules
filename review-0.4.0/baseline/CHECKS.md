# Baseline checks

Rust and rustdoc warnings are errors. Cargo build jobs were limited to three for the core checks and two for coverage.

| Command | Exit | Seconds | Log |
|---|---:|---:|---|
| `cargo fmt --check` | 0 | 0.35 | [fmt](logs/fmt.log) |
| `cargo clippy --locked --all-targets -- -D warnings` | 0 | 7.20 | [clippy](logs/clippy.log) |
| `cargo test --locked --all-targets` | 0 | 41.08 | [test-all](logs/test-all.log) |
| `cargo test --locked --doc` | 0 | 2.11 | [test-doc](logs/test-doc.log) |
| `cargo doc --locked --no-deps` | 0 | 2.36 | [doc](logs/doc.log) |
| `cargo +1.85 check --locked` | 0 | 5.12 | [msrv](logs/msrv.log) |
| `cargo llvm-cov --locked --all-targets --fail-under-lines 95` | 0 | 57.17 | [coverage](logs/coverage.log) |
| `cargo deny --locked check` | 0 | 0.66 | [deny](logs/deny.log) |

The all-target run passed 371 tests. The separate doc-test run passed 37. Coverage was 96.28% of lines, 93.67% of regions and 94.28% of functions. The CI mutation job consumes a pull request diff, and this review had no production diff.

See also the [package inventory](PACKAGING.md).
