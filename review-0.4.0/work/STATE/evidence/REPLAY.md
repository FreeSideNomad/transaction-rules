# Replay persistence evidence

On a disposable copy of release commit 31fad1824c6033aa7c62bbf10bf4cf89acdb03b7, copy review_operational_state.rs into tests/. It uses the pinned savings fixture. Run from repository root.

```sh
CARGO_BUILD_JOBS=2 cargo test --locked --test review_operational_state -- --nocapture
```

Expected exit 0. The cases compare uninterrupted execution against compact and full JSON recoveries, demonstrate explicitly compatible ordinal reinterpretation, and show atomic refusal when an intentionally incomplete state reaches replay. Dates and amounts are fixed. [Recorded output](run.log).

For the product JSON check, copy review_legacy_config.rs into tests/ and mortgage-v0.3.2.json to tests/review_mortgage_032.json. The included fixture comes from `git show v0.3.2:examples/products/mortgage.json`.

```sh
CARGO_BUILD_JOBS=2 cargo test --locked --test review_legacy_config -- --nocapture
```

Expected exit 0. Assert rejection of legacy NoAdjustment and successful runtime compilation after the documented enum substitution. [Migration output](migration.log).
