# Testing and release verification

**Coordinator note.** [Verification](verification/TEST.md) confirms that no existing test combines a frozen scheduled slot and an instalment of the same type, which is the gap behind [TR-001](FINDINGS.md#tr-001). A no-effect replay check would catch double posting, but not wrong ordering, so the acceptance test also needs a phase-sensitive rule. The `.cargo/mutants.toml` exclusion is confirmed. The `<=` mutant survives all 408 tests ([TR-009](FINDINGS.md#tr-009)). The baseline counts are 371 all-target tests and 37 doctests. The verifier's 408 includes the review probes it added.

[TEST evidence](work/TEST/REPORT.md) · [Canonical findings](FINDINGS.md)

**Reliability and error handling 7/10**, medium confidence. Structured errors and reversible live operations work on tested paths, with a confirmed ledger drift case in LIVE-001 and incomplete recovery assurance.

**Testing quality 8/10**, high confidence for pinned breadth and medium for independent numerical guarantees. The suite combines independently known values, ported Python behaviour, targeted regression tests and deterministic generators. It should add explicit adversarial but valid product semantics to generalize beyond familiar fixtures.

| Evidence | Strength | Limit |
|---|---|---|
| Baseline 371 all-target tests and 37 doctests pass | Broad API and scenario coverage and executable docs | A frozen shared-slot replay invariant still fails |
| LLVM coverage 96.28% lines, 93.67% regions, 94.28% functions | Clear coverage gate in CI and high measured coverage on the pinned checkout | Counts reachability only, and excludes correctness of dependency contracts |
| tests/python_port.rs, tests/mortgage.rs | Reference numbers and migration parity | Validate assumptions and conventions independently when changing rounding or accrual |
| tests/live_equivalence.rs and tests/pending.rs | Distinct execution paths catch ordering and stale-state errors | Paths share expression and Decimal machinery |
| tests/payment_study.rs, tests/common/study.rs and tests/code_review_2.rs | Neighbor tests, residual assertions and explicit regressions | Neighbor minimality uses engine simulations. A lower solution in another satisfying region needs a broader oracle |
| .cargo/mutants.toml and CI | Targeted source-diff mutation testing can detect weak assertions economically | No pinned production diff to mutate. An annotated projection-cutoff exclusion is explicitly uncovered |
| New near-limit arithmetic check | An overflow after one simulated close restores state and postings. Retry yields exact expected balance and sequences | Covers a single position and arithmetic limit |

The direct overflow probe starts with Decimal::MAX - 1. It advances across two pending increments, checks exact rollback after the second cannot fit, withdraws 5, and retries. Final value is MAX - 4. Existing test coverage of ordinary valid product configurations and negative cases makes the suite useful for change detection. Strengthen it with no-effect replay as a property across phases and rule replacements, independently enumerated solver objectives, and saved-state roundtrip tests that preserve live sequence and account revision.

Reviewed all test group names plus the specific financial, live, safety, code-review, persistence and calendar scenarios cited in [the invariant matrix](work/TEST/invariants.csv). Untested scenarios are recommendations or explicit gaps, with probe evidence for the reproduced defect and overflow case. [Probe output](work/TEST/evidence/run.log).
