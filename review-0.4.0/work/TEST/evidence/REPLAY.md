# Replay test evidence

Use a disposable source copy at 31fad1824c6033aa7c62bbf10bf4cf89acdb03b7. Copy the adjacent review_operational_test.rs into tests/. It uses only public engine APIs and numerical constants.

```sh
CARGO_BUILD_JOBS=2 cargo test --locked --test review_operational_test -- --nocapture
```

Expected exit 0. The first attempted advance fails atomically on arithmetic exhaustion after one internal day increment. The second attempt completes with Decimal::MAX - 4 and sequences 1, 2, 3. [Output](run.log). See the current baseline logs for CI, coverage and tests, and the LIVE package for the failing cross-phase probe.
