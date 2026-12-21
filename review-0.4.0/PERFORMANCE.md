# Performance and scalability

**Coordinator note.** [Verification](verification/PERF.md) re-aggregated the raw logs and reproduced every median. A single mortgage rerun gave 15.25 ms, inside the reported range, with load average around 4. The 100k-account row is 10,000 × the marginal cost of three rules over none, about 0.052 s. It omits roughly 0.1 s of base cost and uses `pending` as a stand-in for day-end. Treat it as a rule-overhead figure, not portfolio throughput ([TR-109](FINDINGS.md#tr-109)).

[PERF evidence](work/PERF/REPORT.md) · [Canonical findings](FINDINGS.md)

**Performance 8/10**, medium confidence. Pinned release microbenchmarks show modest in-process costs for individual accounts. End-to-end portfolio performance, allocations and peak memory remain unmeasured.

Five warmed release process runs, with no concurrent review builds. Ambient host activity remained. Ranges are between the measurements printed by each process, not between internal per-operation samples. Environment and full output are in evidence/.

| Operation | Median | Range |
|---|---:|---:|
| 30-year mortgage solve (20 solves per process) | 15.27 ms | 15.07–15.54 ms |
| 30-year fixed-payment forecast (20 per process) | 1.23 ms | 1.21–1.25 ms |
| Daily accrual expression (200,000 calls per process) | 58 ns | 57–59 ns |
| 30-year monthly schedule with two exclusions | 7.86 µs | 6.89–8.30 µs |
| Same dates with next-business-day adjustment | 22.62 µs | 22.26–22.74 µs |
| Live load, post, drain and save (200,000 iterations per process) | 0.648 µs | 0.627–0.649 µs |
| Live ordinary advance with clone and drain | 0.537 µs | 0.524–0.546 µs |
| Back-valuation, 10 days and 100 external postings per day | 115.193 µs | 114.796–116.030 µs |
| Warm compact load with 0 / 3 / 5 rules | 0.299 / 5.211 / 6.431 µs | See summary |

All five mortgage processes yielded payment 2761.69 with 15 reported forecasts. The fixed-payment forecast uses a separate hard-coded 2761.02 workload. No optimization was applied. The accountRate difference crosses zero between runs, so its measured overhead is inconclusive. The example's 100k account estimate is an arithmetic derivation of microbenchmarks and does not measure storage, batching or scheduling.

Use the actual product and portfolio distribution to decide whether to optimize. Compact load cost rises with rule count, making plan restoration an attractive profiling target. Benchmark a broad workload before adding caches or event-driven execution. Daily evaluation can be skipped only where preserved transaction order, accrual, rounding, triggers and dated rules are demonstrated equivalent.

[Samples](work/PERF/samples.csv), [summary](work/PERF/evidence/summary.csv), [replay](work/PERF/evidence/REPLAY.md).
