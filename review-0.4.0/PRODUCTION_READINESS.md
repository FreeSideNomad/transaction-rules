# Production readiness

**Coordinator note.** [LIVE verification](verification/LIVE.md) reproduced the replay defect against a hand-derived expected principal of −12, and a variant probe bounds its scope. It occurs only when a scheduled transaction and the instalment share one frozen type and run in different day phases. Both phase orders fail. This is [TR-001](FINDINGS.md#tr-001), High. [STATE verification](verification/STATE.md) confirms both persistence findings. STATE-001 becomes [TR-003](FINDINGS.md#tr-003). The verifier recommended Medium, and the coordinator keeps High because the guide directs product owners to the path that misstates balances. STATE-002 becomes [TR-008](FINDINGS.md#tr-008), downgraded to Low: its refusal is atomic, though it reports `InvalidParams`. Both TR-001 and TR-003 are residuals of 0.3.0 blockers ([cross-check](verification/coordinator/prior-review-crosscheck.md)).

**Readiness by use.** Product design and reconciled forecasting are ready. Live servicing pilots are ready with a shadow ledger, provided products do not share a frozen type across phases and product versions never reorder fields. Authoritative live servicing should wait for TR-001 and TR-003. The host remains responsible for durable commits, idempotency, concurrency control and audit retention, as the persistence section below sets out.

[LIVE evidence](work/LIVE/REPORT.md) · [STATE evidence](work/STATE/REPORT.md) · [Canonical findings](FINDINGS.md)

## Live execution, day-end and back-valuation

Live account processing **6/10**, high confidence for the scenarios exercised. Live progression, projection, sequence metadata, rejection rollback and prepared day-end are useful interfaces. Fix LIVE-001 before enabling unrestricted frozen replay.

| Claim | Observed behaviour | Evidence |
|---|---|---|
| Live, forecast and projection agree on accepted flows at an aligned cutoff | Exact positions and ordered visible postings. Projection from Jan 31 covers 5 of the 8 visible postings. Final balance 11701.83 | [Trace](work/LIVE/traces/ledger.csv) |
| Rejection and stale day-end preserve state | Serialized snapshot unchanged on rejection and stale roll. Fresh pending succeeds | [Probe](work/LIVE/evidence/review_operational_live.rs) |
| Same external fields can describe two distinct transfers | Two identical deposits of 10 yield sequence 0 and 1 and balance 20 | [Run](work/LIVE/evidence/run.log) |
| Frozen history is applied once | An unrelated back-valued note changed principal from -12 to -24 with no posted principal difference | LIVE-001, [run](work/LIVE/evidence/run.log) |

Feed forecasts only accepted historical commands when comparing with live. Forecast external processing applies postings without live validation and constraints at `src/forecast.rs:132–145`. Exclude internal entries and compare financial fields. Forecasts omit live sequence/parent metadata. Positions close through the prior day and include start-of-day at the cutoff. The existing equivalence tests cover 50 seeded savings timelines (`tests/live_equivalence.rs:34–123`).

The caller owns deduplication. Use a stable command ID, account revision and a durable transaction covering state plus postings before acknowledging a request. Store every posting in the replay window, including adjustments. The engine cannot reconstruct omissions in caller history.

Reviewed `src/live.rs`, `src/forecast.rs`, `src/diff.rs`, runtime boundaries and affected tests. Existing operational and persistence suites passed all 48 tests across eight targets. Extension-dependent parity and portfolio reconciliation remain unverified.

## Persistence, compatibility and recovery

Persistence and compatibility **7/10**, high confidence for current-format state, medium for migration. Compact state supports restart under a matching runtime when paired with the committed ledger. Product compatibility and snapshot integrity need stronger integration contracts.

| Claim | Observed behaviour | Evidence |
|---|---|---|
| Current full and compact JSON checkpoints support recovery | Uninterrupted advance and both restore paths produced the same month-end day-end and subsequent back-valuation. Full postings, metadata and saved state matched | [Probe](work/STATE/evidence/review_operational_state.rs) |
| Compact save rejects undrained postings | UntakenPostings until drained | [Run](work/STATE/evidence/run.log) |
| Explicit compatibility trusts ordinal semantics | Reordering equal-length position fields changed the interpretation of 100 from balance to reserve | STATE-001 |
| Snapshot continuity is checked when needed | A valid-length state missing one snapshot loaded. Revaluation refused and left state unchanged | STATE-002 |

The full snapshot route includes live transaction data and validates shape on reopen (`src/account.rs:1084–1099`). Compact state persists a product version and positional arrays. Runtime restoration checks effective-dated slots, schedule inputs, rules and calendar bindings (`src/runtime.rs:669–742`). Hosts must reattach extensions. Historical correctness depends on recoverable product and calendar definitions.

The changelog documents v0.3 business-day enum replacements and changed calendar fingerprint semantics. Restoring adjusted pre-0.4 accounts requires migration. The existing pinned tests cover v0.2 refusals. [Recovery matrix](work/STATE/recovery.csv).

| Responsibility | Engine | Host application |
|---|---|---|
| Durable commit | Supplies postings and compact state at an allowed checkpoint | Atomically persist drained ledger rows, new state, operation ID and expected revision |
| Concurrency | Exclusive mutable borrow within a call and pending staleness checks | Per-account compare-and-swap or serialization across workers |
| Replay integrity | Validates ranges and sequence structure, uses available snapshots | Supply complete immutable history with all adjustment rows and keep runtime inputs |
| Idempotency | Supplies monotonic per-account sequence | Deduplicate incoming commands and enforce sequence uniqueness at the sink |
| Auditability | Value date, transaction kind, parent sequence, positions after, adjustment marker | Store command origin, account identity, crate and product version, commit time and decisions |

The v0.3.2 mortgage JSON from the release tag fails v0.4 deserialization at NoAdjustment. Rewriting NoAdjustment to AnyDay enables runtime construction for that fixture. This experiment covers product JSON only. A v0.3 saved adjusted account migration remains unverified. [Migration probe](work/STATE/evidence/review_legacy_config.rs) and [recorded output](work/STATE/evidence/migration.log).
