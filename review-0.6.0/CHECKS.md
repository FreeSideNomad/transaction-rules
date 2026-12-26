# Checks of 0.6.0 (2026-12-25)

Run on macOS (Apple silicon) with the commands of `.github/workflows/ci.yml`, on commit b854f9a. Later commits change
only this folder.

| Check | Result |
|---|---|
| `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` | passed |
| `cargo test --all-targets`, `cargo test --doc` | passed |
| `cargo doc --no-deps` with `-D warnings` | passed |
| `cargo +1.85 check` | passed |
| `cargo deny check` | passed |
| Line coverage (at least 95 %) | 97.38 % |
| `cargo publish --dry-run` from a clean checkout | passed |

**Mutation tests** of all changed code in `src`: 414 mutants of e3eb51e, 302 caught, 93 did not build, 19 missed, no timeout.
After that, 16 were closed with tests, two fell away with simpler code, and one (`ExtensionSet::is_empty`) is excluded
in `.cargo/mutants.toml` because it changes only speed. All mutants of the functions concerned were run again on b854f9a: 79 of 79 caught.

**Speed** against 0.5.0, products without extensions, best of 5 alternating runs on a quiet machine: live operations between
-4 % and +5 %, schedules within 1 %. Solving the payment of a 30-year loan is about 5 % slower (17.0 to 17.8 ms, medians
of 15 alternating runs).

**Applications**, both ported from 0.4.0 in copies and tested against b854f9a or, for the browser tests, e3eb51e:

| | 0.4.0 | 0.6.0 |
|---|---|---|
| a private application, `cargo test --workspace` | 289 passed, 12 ignored | 289 passed, 12 ignored |
| transaction-rules-demo, engine | 476 passed | 480 passed |
| transaction-rules-demo, `bun test src` | 663 passed | 666 passed |
| transaction-rules-demo, Playwright in Chromium | 107 passed | 106 passed, 1 failed |

The one that failed is a scroll test that fails now and then with both: 7 of 30 with 0.4.0, 5 of 30 with 0.6.0. The 12
ignored ones need MongoDB or Kafka. Firefox and WebKit were not run.
