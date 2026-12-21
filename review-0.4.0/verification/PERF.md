# Independent verification of PERF

Verifier A. I reran the aggregation from the raw logs in a scratch copy, because `aggregate.py` overwrites `samples.csv` and `summary.csv` in place and the original package must stay frozen. Both regenerated files are byte-identical to the frozen ones (160 sample rows and 32 summary rows). I also reran one benchmark on a fresh `git archive` of `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7`. [Rerun output](evidence/a/bench_mortgage-rerun.log).

```sh
cp -R work/PERF/evidence <scratch>/PERF/ && rm <scratch>/PERF/evidence/summary.csv
python3 -I <scratch>/PERF/evidence/aggregate.py && diff <scratch>/PERF/evidence/summary.csv work/PERF/evidence/summary.csv   # identical
diff <scratch>/PERF/samples.csv work/PERF/samples.csv                                                                        # identical
cargo run --locked --release --example bench_mortgage -- 20                                                                  # one run
```

| ID or claim | Independent check | Verdict and report consequence |
|---|---|---|
| REPORT median/range table | Recomputed by hand from the raw logs, without the script. Solve medians 15.07, 15.26, 15.27, 15.28, 15.54 give 15.27 (15.07–15.54). Back-valuation 114.796–116.030 gives 115.193. "2 excluded" 6.89–8.30 gives 7.86. Next working day 22.26–22.74 gives 22.62. accountRate diffs −5.6, 1.7, 2.5, 2.6, 4.9 give 2.5. The other rows match `summary.csv` | Confirmed. Every quoted median and range matches the raw data |
| Mortgage rerun | One process gave a 15.25 ms median, 15.09 ms min, forecast 1.23 ms, accrual 58 ns, payment 2761.69, 15 forecasts | Consistent: inside the reported 15.07–15.54 range. **Caveat:** load average was 4.0 during the rerun, with an interactive desktop, browsers and IDE agents active. `before.log` shows similar ambient load (4.58). This is a single run on the same class of machine, not independent hardware |
| PERF-001 | `examples/bench_live.rs:383–388` computes `10_000 × (Δload_state + Δpending + Δterms_hash)` for 3 rules over 0 rules. From the medians, (5.211−0.299) + (0.451−0.440) + (0.349−0.110) = 5.162 µs × 10,000 ≈ 0.052 s, which matches the printed 0.051 | **Confirmed**, with one sharpening. The row is purely the *incremental* cost of 10,000 rule-bearing accounts. It excludes the baseline 100k × (load + day-end + hash) ≈ 0.1 s from the same medians, and it uses `pending`, not `advance`, as the day-end proxy. Its "≈ 0.2 s" column is a budget, not a measurement. Keep Medium as a measurement opportunity |
| "accountRate overhead inconclusive" | Raw values straddle zero (−5.6 to 4.9 ns) | Confirmed |

No disagreement with the package. The report's limitation that no end-to-end harness, allocation or memory measurement exists is accurate.
