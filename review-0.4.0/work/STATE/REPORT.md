# Persistence and recovery

Persistence and compatibility **7/10**, high confidence for current-format state, medium for migration. Compact state supports restart under a matching runtime when paired with the committed ledger. Product compatibility and snapshot integrity need stronger integration contracts.

| Claim | Observed behaviour | Evidence |
|---|---|---|
| Current full and compact JSON checkpoints support recovery | Uninterrupted advance and both restore paths produced the same month-end day-end and subsequent back-valuation. Full postings, metadata and saved state matched | [Probe](evidence/review_operational_state.rs) |
| Compact save rejects undrained postings | UntakenPostings until drained | [Run](evidence/run.log) |
| Explicit compatibility trusts ordinal semantics | Reordering equal-length position fields changed the interpretation of 100 from balance to reserve | STATE-001 |
| Snapshot continuity is checked when needed | A valid-length state missing one snapshot loaded. Revaluation refused and left state unchanged | STATE-002 |

The full snapshot route includes live transaction data and validates shape on reopen (`src/account.rs:1084–1099`). Compact state persists a product version and positional arrays. Runtime restoration checks effective-dated slots, schedule inputs, rules and calendar bindings (`src/runtime.rs:669–742`). Hosts must reattach extensions. Historical correctness depends on recoverable product and calendar definitions.

The changelog documents v0.3 business-day enum replacements and changed calendar fingerprint semantics. Restoring adjusted pre-0.4 accounts requires migration. The existing pinned tests cover v0.2 refusals. [Recovery matrix](recovery.csv).

| Responsibility | Engine | Host application |
|---|---|---|
| Durable commit | Supplies postings and compact state at an allowed checkpoint | Atomically persist drained ledger rows, new state, operation ID and expected revision |
| Concurrency | Exclusive mutable borrow within a call and pending staleness checks | Per-account compare-and-swap or serialization across workers |
| Replay integrity | Validates ranges and sequence structure, uses available snapshots | Supply complete immutable history with all adjustment rows and keep runtime inputs |
| Idempotency | Supplies monotonic per-account sequence | Deduplicate incoming commands and enforce sequence uniqueness at the sink |
| Auditability | Value date, transaction kind, parent sequence, positions after, adjustment marker | Store command origin, account identity, crate and product version, commit time and decisions |

The v0.3.2 mortgage JSON from the release tag fails v0.4 deserialization at NoAdjustment. Rewriting NoAdjustment to AnyDay enables runtime construction for that fixture. This experiment covers product JSON only. A v0.3 saved adjusted account migration remains unverified. [Migration probe](evidence/review_legacy_config.rs) and [recorded output](evidence/migration.log).
