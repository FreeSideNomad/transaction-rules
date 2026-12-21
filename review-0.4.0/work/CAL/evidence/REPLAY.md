# Replay

From the pinned commit `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7`, copy [review_calendar_order.rs](review_calendar_order.rs) into `tests/` in a disposable source copy, then run the following commands there.

```sh
cargo test --locked --test review_calendar_order -- --nocapture
cargo test --locked --test business_day_adjustment --test dated_terms
```

The [probe log](probes.log) captured two passing scenarios. The second scenario tests the pinned discrepancy, so a pass establishes that the problem was reproduced. The [calendar suite](calendar-suite.log) contains the native tests supporting the rows marked with pinned source locations in [the matrix](../date-cases.csv). No country holiday defaults outside the configured test fixtures were used.
