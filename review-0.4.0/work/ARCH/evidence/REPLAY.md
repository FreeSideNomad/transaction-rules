# Replay the architecture probes

Use a disposable copy of transaction-rules at commit `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7`. Copy [review_arch_behavior.rs](review_arch_behavior.rs) into `tests/` and run from the copy's root.

```sh
CARGO_BUILD_JOBS=2 cargo test --locked --test review_arch_behavior
```

Stable Rust 1.100.1 on macOS arm64. The observations use fixed dates and amounts and require no random seed. The assertions describe the observed release behaviour. Both tests passed and the process exited 0. The underlying potential failures are live-vs-forecast input admission and the forecast diagnostic trace including internal postings. See [raw output](probe.log).
