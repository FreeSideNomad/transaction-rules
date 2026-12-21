# Performance findings

## PERF-001 · Verify portfolio throughput with an end-to-end harness

- **Class and priority** — Feature opportunity for measurement, Medium.
- **Evidence** — examples/bench_live.rs derives the 100k account overhead row from microbenchmark differences. Its 0.051-second median covers an estimated incremental rules cost only. No durable I/O, concurrent workers or aggregate memory is measured. [Summary](evidence/summary.csv).
- **Recommendation** — Benchmark restored portfolios with rule mix, back-value depth and history density parameters. Record per-account latency quantiles, throughput and memory, together with equal financial output assertions. Profile warm compact load before introducing caching.
- **Effort and compatibility** — Medium harness effort. No public API change.
- **Acceptance** — A repeatable end-to-end scenario publishes core engine timing separately from persistence, with matching posting and position totals.
