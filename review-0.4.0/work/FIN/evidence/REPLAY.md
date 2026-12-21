# Replay

Use commit `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7` and copy [review_fin_oracle.rs](../oracle/review_fin_oracle.rs) into `tests/` in a disposable repository copy. Run these commands from that copy.

```sh
cargo test --locked --test review_fin_oracle -- --nocapture
cargo test --locked --test account_instalments --test business_day_adjustment --test dated_terms --test financial_products --test mortgage --test payment_study
```

[Probe output](probes.log) contains six passing tests. These tests assert both the independent oracle and the pinned defects, so a pass reproduces the discrepancy. The [expanded suite output](initial-run.log) comes from the first successful run with five probes before adding the separate leap-day accrual case. The payment study uses the default seed and environment. The cent bounds are listed with each oracle and in the probe source. No benchmark results are inferred from these debug tests.

Read the [oracle notes](../oracle/README.md) for hand calculations and the [findings](../FINDINGS.md) for expected outcome and acceptance criteria.
