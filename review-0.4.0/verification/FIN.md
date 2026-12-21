# Independent verification of FIN

Replayed the supplied oracle on the clean pinned source at `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7`. All six assertions suites passed in 0.38 seconds. The tests characterize the pinned behaviour. [Raw results](evidence/b/fin-cal.log)

```sh
cargo test --locked --test review_fin_oracle --test review_calendar_order -- --nocapture
```

| ID | Independent check | Verdict and report consequence |
|---|---|---|
| FIN-001 | Hand check in cents: at payment 199 balance 801; at 200 balance 0; at 300 balance 700. For every nonnegative payment below 200 the rebate is absent and balance positive. Negative amounts also receive no rebate and increase principal. Probe replay returns 10.00 despite engine agreement with the independently enumerated 2.00 minimum | Confirmed. Public guarantee in `src/runtime.rs:1048–1052` and `GUIDE.md:455–465` omits the monotonicity assumption identified in `src/solver.rs:268–307`. Preserve High for the violated guarantee and scope it to affected contracts. The same probe validates a conventional monotone example |
| FIN-002 | Fixed-only probe returns success with +0.001 despite exact mode | Confirmed contract mismatch. Exact mode can fail or explicitly communicate tolerance in future releases. Existing tolerant unadjusted coverage is a distinct compatibility concern |
| FIN-003 | In the compound debit case, 10.02 − 2 × (2.51 + 2.50) = 0.00. Replay instead confirms atomic refusal in automatic adjustment | Confirmed capability limit. Keep the documented refusal distinct from a violated exact-close contract |
