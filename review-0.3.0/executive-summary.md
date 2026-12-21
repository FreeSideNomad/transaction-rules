# Transaction-rules 0.3.0 independent review

**NO GO for 1d73886bc71bc2639e62305d93a36d5c82a21963 on engine-0.3.** Reviewed 12 December 2026 against v0.2.0. Isolated copies only. No implementation changes.

This report describes the original review. The release decision supersedes the migration recommendation in finding 3. Transaction-rules 0.3 rejects account snapshots, compact state, and pending day-ends written by 0.2.0. Product-version compatibility applies within the 0.3 persistence format.

## Release blockers

1. **Maturity overpayment.** Two end-of-day payments on a $100 zero-interest loan are both set to $100. The solver reports zero at maturity opening. Closing the day leaves −$100. With $40 fixed on day one it instead rejects the feasible final $60. Align the solver cutoff and eligible payments. See src/solver.rs lines 96–117 and src/forecast.rs lines 165–177.
2. **Frozen fee vanishes on replay.** A declared-compatible upgrade removes the scheduling entry for a frozen $5 fee but keeps the transaction type. A backdated $10 deposit yields $1,008 balance and $50.38 accrued instead of $1,003 and $50.28. No reversal is emitted. Preserve the original replay slot or refuse replay atomically. See src/live.rs lines 211–233 and 631–635.
3. **Legacy payment silently fixed.** A genuine v0.2.0 loan stored a solver-adjusted $33.33 payment as fixed. After reopening and changing the draw to $120, the migrated loan charges $43.34, $43.34 and $33.33. Native 0.3 charges $40 three times. Migrate the legacy adjusted_last flag while preserving explicit fixes. See v0.2.0 src/engine.rs lines 1494–1502 and 0.3 src/account.rs lines 645–651, 697–708 and 740–744.
4. **Direct restore can relabel money.** Reordering two positions in a same-name product silently converts $100 balance to $100 fees through reopen_live and reopen. The compact save_state/load_state path correctly rejects the mismatch. Persist and validate ordered shape and version for direct serialization. Require an explicit known product mapping for older data.
5. **Stale pending accepted.** With a custom formula counting untaken transactions, taking a deposit after pending then rolling gives $110 instead of $100 on direct advance. A pending result for a different plain due date also rolls for $10 instead of $0. Include all observable inputs in freshness checks or constrain reuse. See src/state.rs lines 226–247 and src/live.rs lines 715–752.
6. **Solver returns success with residual principal.** On $100.01 and a matching payment trigger the five correction steps oscillate. Adjusted solve returns success with $0.01 outstanding. Require the documented postcondition or return an atomic error at src/solver.rs lines 171–206.

See [findings](findings.md), [verification](verification-results.md) and [reproduction instructions](reproductions/README.md). Re-run the cases after fixes, then repeat the clean baseline before releasing.
