# Forecast target before opening

A forecast to 2027-01-01 of an account that opens on 2027-01-02 returns success, emits a fee dated 2027-01-02 and reports a balance of −5. A date-bounded forecast must exclude postings after its requested date. Returning `InvalidParams` before mutating the account is consistent with the existing projection boundary. Check compatibility before changing the behaviour.

The forecast implementation guards the lower limit for projections and runs start-of-day processing for a fresh account even when the requested date precedes opening. See `src/forecast.rs:155–177` and the public contract for forecasting up to a date in `src/runtime.rs:1020–1030`.

From a clean archive of v0.4.0, copy [the probe](review_forecast_before_start.rs) to `tests/review_forecast_before_start.rs` and run `cargo test --locked --test review_forecast_before_start -- --nocapture`. The expected outcome is either a typed date rejection or success with no future postings and a zero position. The assertion fails after the future fee appears. [Observed run](forecast-before-start.log)
