# Test findings

## TEST-001 · Frozen replay tests miss interactions between individually supported sources

- **Class and priority** — Test opportunity, high benefit. Cross-reference LIVE-001 for the underlying production defect.
- **Location** — tests/back_valuation.rs, tests/live_instalments.rs:625–661, tests/live_equivalence.rs:34–123. Existing fixtures cover frozen scheduled and frozen instalment postings separately.
- **Evidence** — A valid product with same-type schedule and instalment across two phases breaks closed balance preservation. [Reproduction](../../LIVE/evidence/review_operational_live.rs).
- **Recommendation** — Check a no-effect replay oracle where the unrelated position changes and both the balance and sum of its immutable postings stay fixed. Vary posting phase, rule replacement date, validations and historical checkpoints.
- **Effort, compatibility and acceptance** — Small targeted Rust integration test plus a moderate composition matrix. No public API change. Include both rejection and success paths for the eventual fix.

## TEST-002 · One non-equivalent forecast guard has an explicit mutation exclusion

- **Class and priority** — Test opportunity, medium benefit.
- **Location** — .cargo/mutants.toml:28–32 and src/forecast.rs:205–208.
- **Evidence** — The configuration documents that a correct boundary guard is uncovered because it requires a calendar or rule change moving a payment cutoff before or onto the live open day.
- **Recommendation** — Construct a date-boundary fixture with a fixed historical instalment, a calendar adjustment and a retained original maturity. Verify zero or one final-day processing according to the cutoff. Remove the mutation exclusion after the regression catches both mutants.
- **Effort and acceptance** — Small to moderate fixture work. No API migration. Run each affected mutation against the proposed case.
