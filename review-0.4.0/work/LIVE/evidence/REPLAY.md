# Replay live evidence

Use a disposable source directory from commit 31fad1824c6033aa7c62bbf10bf4cf89acdb03b7. Copy the adjacent review_operational_live.rs into tests/ and run from the repository root.

```sh
CARGO_BUILD_JOBS=2 cargo test --locked --test review_operational_live -- --nocapture
```

Exit 101 on the pinned release. Two tests pass and LIVE-001 fails with principal -24 versus the expected -12. Inputs are fixed and the first two tests use existing tests/common fixtures. [Recorded output](run.log).

```sh
CARGO_BUILD_JOBS=2 cargo test --locked --test live --test back_valuation --test pending --test live_equivalence --test live_instalment_scenarios --test state --test persistence_format --test reopen
```

Exit 0. [Recorded output](existing-tests.log).
