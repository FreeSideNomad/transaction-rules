# Payment solver findings

### FIN-001 · A promotional rebate defeats the documented minimum payment guarantee

- **Class** — Confirmed contract mismatch.
- **Category and impact** — High financial impact potential for products with payment-conditioned rebates or nonlinear tiers. In the one-slot case the solver demands 10.00 where 2.00 suffices. Conventional monotone mortgages have separate passing evidence.
- **Confidence** — High. The engine accepts the rule and reproduces each enumerated balance.
- **Contract and location** — `GUIDE.md:455–465`, `src/runtime.rs:1048–1052`, `src/solver.rs:19,122–126,153–185,268–307`. The private cent search explicitly assumes non-increasing balance. The public minimum guarantee omits this assumption.
- **Expected and actual** — For opening principal 10.00 and 8.00 rebate on a payment of at least 2.00 and less than 3.00, closing balance in cents is `1000 - c - (800 if 200 <= c < 300 else 0)`. Cent 199 leaves +8.01, 200 leaves zero, 300 leaves +7.00, and 1,000 leaves zero. The solver returns 10.00. The engine and independent formula agree throughout 0.00–11.00. A negative payment leaves a positive balance under the same rule.
- **Evidence** — `nonmonotone_promotion_breaks_published_minimum` in [the probe](oracle/review_fin_oracle.rs) and [log](evidence/probes.log).
- **Recommendation and alternatives** — Qualify the public guarantee immediately. Define a bounded monotone solve contract and offer explicit domains or a limited enumeration mode for irregular products. Sampling a few points may reveal failures but cannot certify a general monotonicity claim. Requiring a new product declaration or returning an uncertified result changes what consumers must handle.
- **Delivery** — Documentation and warning small. Validated solve modes medium to large depending on domain and API shape. Changing default acceptance or result shape may break callers. Saved data impact depends on where mode or bounds are stored.
- **Acceptance test** — The rebate product either returns 2.00 in a mode that certifies minima or receives an explicit unsupported or uncertified outcome. The monotone cent oracle still returns 3.34.

### FIN-002 · Fixed-only exact solve accepts a positive residual

- **Class** — Confirmed contract mismatch with existing compatibility constraints.
- **Category and impact** — Medium financial impact. Residual per solve is below one cent, but a caller using success to close a contract may leave a nonzero position.
- **Confidence** — High. The existing tolerance regression exercises `false` mode. The new public probe shows the branch applies in `true` mode as well.
- **Contract and location** — `src/solver.rs:22–25,104–120`, `src/runtime.rs:1048–1052`, `GUIDE.md:463–465`, `tests/business_day_adjustment.rs:1542–1558`.
- **Expected and actual** — `calculate_payment(true)` promises exact zero or failure. When the only instalment is fixed at 10.00 and maximum-precision opening principal is 10.001, it returns success and +0.001. Forecast confirms the same balance. There is no mutable slot.
- **Evidence** — `fixed_only_subcent_balance_returns_success_for_exact_solve` in [the probe](oracle/review_fin_oracle.rs) and [log](evidence/probes.log).
- **Recommendation and alternatives** — Require zero in exact mode and return `UnsolvablePayment` if all slots are fixed. A documented approximate outcome for the unadjusted mode preserves the existing tolerance use case. A structured distinction supports consumers that need a residual policy.
- **Delivery** — Small code/test change, with behaviour compatibility risk for users that depend on tolerant exact mode. No saved-state format change required.
- **Acceptance test** — Positive and negative sub-cent residuals reject in exact mode and keep the account unchanged. Exact zero succeeds. If unadjusted tolerance remains, test and document that outcome.

### FIN-003 · Additive final-slot correction cannot solve some representable payments

- **Class** — Confirmed capability limit. The result is an atomic refusal and the documentation already acknowledges adjustment failure.
- **Category and impact** — Medium product modelling impact. A compound debit rule can make loans unsolvable through the automatic exact-close path even when an exact schedule exists.
- **Confidence** — High for the model below.
- **Contract and location** — `src/solver.rs:129–136,220–247`, `GUIDE.md:463–465`.
- **Expected and actual** — A double posting debits `2 × amount`. Opening principal 10.02 and two regular payments of 2.51 give −0.02. Fixing the last to 2.50 produces exact zero. The additive correction tries 2.49 then 2.51, leaving +0.02 after five iterations and returning `UnsolvablePayment`. The account serialization remains identical.
- **Evidence** — `exact_final_payment_can_exist_when_adjustment_fails` in [the probe](oracle/review_fin_oracle.rs) and [log](evidence/probes.log).
- **Recommendation and alternatives** — Use a local bracketed final-slot root and exact search for declared monotone products, with an explicit search budget and no partial writes. Alternatively document the direct correction's one-for-one sensitivity assumption and keep manual last-slot control.
- **Delivery** — Medium implementation effort for a new bounded solver path and regression cases. API can remain compatible if the documented errors stay valid. Some products previously rejected could now solve.
- **Acceptance test** — The example either closes at 2.50 in a supported final-slot mode or reports the capability boundary explicitly. An unrepresentable exact target must still fail atomically.
