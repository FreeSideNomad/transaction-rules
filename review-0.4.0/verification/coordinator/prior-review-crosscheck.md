# Prior review cross-check

Performed after the independent 0.4.0 packages were frozen, as section 4 of the [execution plan](../../plan/EXECUTION_PLAN.md) requires. Sources: the 0.3.0 [executive summary](../../../review-0.3.0/executive-summary.md) and [maintainer response](../../../review-0.3.0/response-0.3.0-fixes.md). Every claim below was rechecked against pinned commit `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7`.

The regression suite `tests/code_review_2.rs` is still present and passes in the [baseline run](../../baseline/logs/test-all.log). None of the six 0.3.0 blockers reappears in the form originally reported. Three 0.4.0 findings are gaps left by the scope of the earlier fixes.

| 0.3.0 item | 0.4.0 status | Relation to this review |
|---|---|---|
| B1 · Maturity overpayment on end-of-day loans | Regression test present | No new evidence |
| B2 · Adjusted solve succeeds with residual | Fixed for the adjusted path (`src/solver.rs:129–136`) | **FIN-002 is a residual of the same class.** The all-fixed branch at `src/solver.rs:104–119` accepts any balance below 0.01 without consulting `adjust_last_payment`, so exact mode still succeeds with a residual when no slot can move |
| B3 · Frozen fee vanishes on replay | Fixed by `consumed_frozen` (`src/live.rs:58,216,676`) | **LIVE-001 sits on the same mechanism.** The guard keys frozen roots by `(Date, transaction type)`. Phase and slot origin are not part of the key, so two frozen roots of one type on one date cannot be told apart during replay |
| B4 · Legacy 0.2 migration | Migration paths removed and 0.2 data rejected by design | Out of scope |
| B5 · Stale pending accepted | Guards present (`tests/pending.rs`, `code_review_2.rs`) | LIVE confirmed rejection and stale roll leave state unchanged |
| B6 · Direct restore relabels reordered positions | Ordered shape hash enforced for same-version reopen | **STATE-001 is the remaining path.** A product version the host lists as compatible bypasses shape validation (`src/state.rs:394–425`), so an equal-length reorder is reinterpreted by position |

**Consequence for the register.** FIN-002, LIVE-001 and STATE-001 are recorded as incomplete closures of earlier blockers, not new defect classes. Their acceptance tests should extend the existing `code_review_2.rs` cases rather than duplicate them.
