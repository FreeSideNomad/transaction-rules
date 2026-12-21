# Transaction-rules 0.3.0 independent review, round 2

Reviewed `transaction-rules` at `2525ae9`, `business-calendar` at `17cc550`, and `safe-expr` at `a0f5170`. The source and regression checks passed after the fixes below. Phase 3 still needs registry-backed dependency resolution and remote CI.

## Findings and fixes

- **Joint-calendar cache grew past its intended bound.** In `src/calendars.rs`, looking up an expired weak entry removed its map entry while retaining its queued key. The same selector could keep the map at one entry and accumulate 128 queue records in 128 insertions. The regression test failed with that exact count. Removal now updates both structures, and a cache hit borrows the canonical names without copying them. The regression and eviction tests passed. The mutex protects lookup and eviction, while intersection construction occurs outside it. Weak references let accounts release unused indexes.
- **Product 14 overstated its payment allocation.** The fixed waterfall in `PRODUCTS.md` allocates the full payment in one order. The $100 example sends $10 to fees and $90 to cash advances. Excess payments in the covered US consumer-credit context generally follow descending APR, subject to exceptions. The catalog and test labels now describe the example's actual rule. The dates and financial assertions remain the same. [CFPB Regulation Z § 1026.53](https://www.consumerfinance.gov/rules-policy/regulations/1026/53/)
- **Custom inputs have explicit persistence limits.** The guide now says when a custom calculator needs a definition fingerprint and when the caller needs to recompute `Pending` after host input changes. The engine cannot infer changes in an opaque predicate or in per-account extension data. The built-in date, rule, balance, sequence, and posting checks are exercised by the existing suites.

## Design decisions

- Retained the calendar hash and rule-binding lookup. The hash encodes base schedules, evaluated rule bindings, and derived segment boundaries in their existing order. A refactor that changed the inputs or byte order would affect persisted state. Accounts without bindings return before hashing. The rule and segment regressions exercise the current representation.
- Retained the point-query and window-enumeration implementations in `src/schedule.rs`. Point queries invert adjustment for a single date, whereas enumeration computes a conservative nominal window and filters forward adjustments. The repeated upper-bound calculation is small. The independent date matrix below and the existing due-flag property test cover agreement across both routes without changing the hot paths.
- The release decision supersedes the initial compatibility assessment. Transaction-rules 0.3 rejects account snapshots, compact state, and pending day-ends written by 0.2.0. Product-version compatibility applies within the 0.3 persistence format. Explicitly fixed instalments and supplied schedules continue to round-trip in 0.3.

## Regression coverage

| Area | Evidence |
|---|---|
| Prior solver and replay blockers | Round 2 regressions for start- and end-of-day maturity, residual rejection, frozen replay refusal, direct restore checks, and stale pending checks |
| Persistence | 0.2.0 rejection fixtures and 0.3 round trips for fixed instalments and supplied schedules |
| Calendar integration | Selection precedence, inverse nominal-date windows, collapsed repeats, explicit inclusions and exclusions, cutoff and horizon, replay, changes to rule bindings, and account plan sharing |
| Financial product catalog | 27 integration tests covering all 20 products and zero-value `Set` behavior, plus 36 guide, catalog, and library doctests |
| Independent schedule probe | 675 parameter combinations and 255,150 point-versus-enumeration comparisons across 1999–2000, including leap day, monthly anchors, repeat limits, Friday/Saturday weekends, and explicit exceptions |

Formatting, Rust 1.85 check, Clippy, rustdoc, release tests, doctests, and dependency checks passed. The release test run passed **357 unit and integration tests** plus **36 doctests**. Line coverage was **95.70%**. The Phase 2 mutation run had **2 caught, 2 unviable, 0 missed, 0 timed out**. The Phase 1 API change generated one unviable default-constructor mutation because the registry has no `Default`.

## Safe-expr dependency

Reviewed parser limits, strict decimal-literal parity, checked evaluation, namespace resolution, and the documented environment scope of the program cache. The serious failure was in the fuzz harness. Evaluating `calc.twice(79228162514264337593543950335)` used unchecked multiplication in the example host callback and aborted the process. The callback now returns a checked error, and the reproducer is a tracked fuzz seed. The seed replay and **1,501,330** further fuzz executions passed.

Rust 1.85, formatting, Clippy, rustdoc, 98 unit and integration tests, 7 doctests, and dependency checks passed. Line coverage was **97.99%**. The fuzz-only diff had no applicable library mutants.

## Performance

Nine alternating runs of the live-account benchmark against v0.2.0 gave the medians below. The v0.2 comparison used a temporary checkout with equivalent extended measurement loops.

| Operation | 0.2.0 | 0.3.0 | Recorded target |
|---|---:|---:|---|
| Load, post, take postings, save | 0.792 µs | 0.570 µs | ≤20 µs |
| Advance one ordinary day | 0.422 µs | 0.456 µs | ≤10 µs |
| Advance over month end | 0.879 µs | 0.960 µs | ≤20 µs |
| Back-value 10 days at 100 postings/day | 95.092 µs | 105.806 µs | ≤2,000 µs |
| Load with 0 rules | 0.321 µs | 0.284 µs | No slower than 0.2 |
| Load with 5 properties and 2 dates | 0.392 µs | 0.396 µs | Within 50 ns |
| Warm load, 3 / 5 rules | — | 4.454 / 5.444 µs | <11 / <15 µs |
| Cache miss above warm load | — | 1.214 µs | Below the 5–30 µs budget |
| Pending, 5 rules against 0.2 with 0 rules | 0.642 µs | 0.396 µs | <5% above 0.2 |
| Day-end, 0 rules | 0.456 µs | 0.480 µs | See rate-call comparison below |
| Day-end, 5 rules vs 0.3 with 0 rules | — | +3.96% | <5% |
| Added rate namespace overhead | — | +0.4 ns | <50 ns |
| Terms hash, 5 rules | — | 0.605 µs | <1 µs |
| Estimated overhead for 100,000 accounts | — | 0.044 s | About 0.2 s |

The full day-end proxy exceeded the 5 ns rate-call target by measuring a 24 ns difference against v0.2.0. The benchmark measures the full operation and cannot isolate a cross-version rate call. The changelog already records a larger full-operation difference before this review.
A second alternating run measured 0.475 µs at the Phase 1 commit and 0.483 µs after the cache fix. The Phase 1 median was already 19 ns above v0.2. The benchmark product has no calendar bindings and never enters the joint-calendar cache.

## Persistence format decision and verification

The user rejected retaining 0.2.0 persistence compatibility. Commit `9e6a741` removes the migration and inference shims, requires the current product shape and persisted fields, and documents 0.3 persistence as a breaking format. Regression tests confirm genuine 0.2 forecast, live, compact state, and pending snapshots are rejected while current snapshots round-trip. Rust 1.85, formatting, Clippy, rustdoc, release tests and doctests, dependency checks, and 95.66% line coverage passed. Mutation testing reported **3 caught, 5 unviable, 0 missed, 0 timed out**.

## Phase 3.1 verification

Packaging initially warned about yanked Serde 1.0.229 entries. The safe-expr release candidate at `5ed0ea1` refreshes those lockfile entries to 1.0.230. Locked tests, Rust 1.85, coverage, dependency checks, locked packaging, and the locked publish dry run passed. The regression seed also passed with the updated fuzz lockfile, followed by 1,832,521 executions in 61 seconds. Tag `v0.2.0` was pushed and `safe-expr 0.2.0` was published and verified on crates.io and docs.rs.

## Final release verification

`business-calendar 0.1.0` was published at tag `v0.1.0`; main CI run `49125343730` passed. Its crate and docs.rs build are available.

`transaction-rules 0.3.0` was prepared with registry dependencies in commit `89319d6`, merged into main as `01c69da`, and released at tag `v0.3.0`. Main CI run `49126873998` passed all jobs. Rust 1.85 compilation, formatting, Clippy, rustdoc, release tests, 36 doctests, dependency checks, package verification, and the publish dry run passed. Coverage was **95.65%**. The package was published from a clean detached worktree at the same commit as pushed `main`; this excluded 53 preserved, untracked review/handover files that `cargo publish --allow-dirty` would otherwise include. The crate is downloadable and the docs.rs build history reports success.

All three crates are indexed on crates.io, and all three docs.rs builds succeeded. The review, design, and handover files remain untracked in the main checkout.
