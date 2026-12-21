# Independent verification of CAL

Replayed the calendar probe on pinned commit `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7` with the solver oracle. Both calendar tests passed. [Raw results](evidence/b/fin-cal.log)

```sh
cargo test --locked --test review_fin_oracle --test review_calendar_order -- --nocapture
```

**CAL-001 confirmed.** By the stated cutoff, a forecast ending Feb 28 cannot contain Feb 29 transactions. Fresh forecast returned a Feb 29 posting of 100 while the projection refused the earlier date. `src/forecast.rs:156–174` guards only resumed runs, then processes the fresh account's opening day before checking the target in its loop. A deliberate clamp would need an explicit contract and would still explain the fresh-versus-resumed difference. Report as a cutoff defect with a pre-call application guard as mitigation.

The ordering control reproduced Feb 29, Mar 29 and Apr 30 monthly dates with ordered start-of-day and external transactions for the supplied calendar fixtures. This run did not independently rerun every calendar matrix row.
