# Live account execution

Live account processing **6/10**, high confidence for the scenarios exercised. Live progression, projection, sequence metadata, rejection rollback and prepared day-end are useful interfaces. Fix LIVE-001 before enabling unrestricted frozen replay.

| Claim | Observed behaviour | Evidence |
|---|---|---|
| Live, forecast and projection agree on accepted flows at an aligned cutoff | Exact positions and ordered visible postings. Projection from Jan 31 covers 5 of the 8 visible postings. Final balance 11701.83 | [Trace](traces/ledger.csv) |
| Rejection and stale day-end preserve state | Serialized snapshot unchanged on rejection and stale roll. Fresh pending succeeds | [Probe](evidence/review_operational_live.rs) |
| Same external fields can describe two distinct transfers | Two identical deposits of 10 yield sequence 0 and 1 and balance 20 | [Run](evidence/run.log) |
| Frozen history is applied once | An unrelated back-valued note changed principal from -12 to -24 with no posted principal difference | LIVE-001, [run](evidence/run.log) |

Feed forecasts only accepted historical commands when comparing with live. Forecast external processing applies postings without live validation and constraints at `src/forecast.rs:132–145`. Exclude internal entries and compare financial fields. Forecasts omit live sequence/parent metadata. Positions close through the prior day and include start-of-day at the cutoff. The existing equivalence tests cover 50 seeded savings timelines (`tests/live_equivalence.rs:34–123`).

The caller owns deduplication. Use a stable command ID, account revision and a durable transaction covering state plus postings before acknowledging a request. Store every posting in the replay window, including adjustments. The engine cannot reconstruct omissions in caller history.

Reviewed `src/live.rs`, `src/forecast.rs`, `src/diff.rs`, runtime boundaries and affected tests. Existing operational and persistence suites passed all 48 tests across eight targets. Extension-dependent parity and portfolio reconciliation remain unverified.
