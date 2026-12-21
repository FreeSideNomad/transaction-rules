# Financial correctness and payment solving

Reviewed commit `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7`. Scope includes `src/solver.rs`, `forecast.rs`, `model.rs`, the formula frame in `expressions.rs`, the runtime payment contract, and forecast, mortgage, instalment and payment-study tests. The principal decision is to keep the cent-level solver for verified monotone products and narrow the public contract before relying on it for configurable products with rebates, cliffs or non-unit payment effects.

| Claim | Expected behaviour and basis | Observed behaviour | Source or evidence | Confidence | Finding |
|---|---|---|---|---|---|
| Ordinary monotone loans solve to the minimum cent | Three payments against 10.01 require 3.34 because 3 × 3.33 = 9.99 | All 1,002 non-negative cents from 0.00 to 10.01 matched the integer oracle. Minimum 3.34, final 3.33, closing 0 | [probe](oracle/review_fin_oracle.rs) and [run](evidence/probes.log) | High for this scenario | |
| Whole-cent minimum for configurable rules | The smallest cent in a bounded promotion is 2.00 | All 1,101 cent forecasts matched the independent balance model. Solver returned 10.00 | `src/solver.rs:268–307`, [probe](oracle/review_fin_oracle.rs) | High | FIN-001 |
| Exact adjusted solve with every slot fixed | Positive residual needs a rejection or explicit tolerance outcome | A fixed 10.00 payment against 10.001 resulted in success at +0.001 in exact mode | `src/solver.rs:104–120`, [run](evidence/probes.log) | High | FIN-002 |
| Adjustment finds an exact result whenever representable | An exact 2.50 final payment exists with a 2.51 regular payment | Last slot oscillates and returns `UnsolvablePayment` while serialized account stays unchanged | `src/solver.rs:220–247`, [run](evidence/probes.log) | High for the limitation | FIN-003 |
| Ties are rounded to even and triggers see the posting | 2.005 → 2.00, 2.015 → 2.02 and corresponding negative values | Signed midpoint and trigger tests match | `src/forecast.rs:21–30,61–88`, [probe](oracle/review_fin_oracle.rs) | High for tested values | |
| Rates change on the effective day and band fee is marginal | 100 at 1%; 100.01 at 3%; fee across 95–105 is 0.20; rate becomes −2% on Feb 29 | All matched the hand-derived values, and negative base below tier returned zero | `src/model.rs:90–160`, [probe](oracle/review_fin_oracle.rs) | High for tested values | |
| Accrual can use Actual/365 Fixed with early repayment and negative rates | After a 3,650 prepayment on 36,500, accrue 4.50 on Feb 28 and −1.80 on Feb 29; capitalise 2.70 | Feb 29 opening principal 32,850 and accrual 4.50. Mar 1 principal 32,852.70 and accrual zero | [probe](oracle/review_fin_oracle.rs) and [run](evidence/probes.log) | High for formula as defined | |

## What holds up

- The mortgage tests compare the Python baseline, verify the cent immediately below the returned payment, and verify closing zero with final adjustment. The payment study broadens this over seeded conventional mortgages. Both suites passed on the pinned source.
- The separate cent verification is worth preserving. Brent's guesses and balance conversions use floating point under a fixed ±100,000,000 bracket, but the cent search and closing forecasts use `Decimal`. `Decimal` has finite precision while position updates explicitly check arithmetic failure. A formula using `/ 365` chooses Actual/365 Fixed. Leap-year inclusion comes from the schedule, so this test establishes no Actual/Actual convention.
- Forecast solves take a clone and keep the account unchanged when solving or adjustment fails. Instalment tests also exercise mid-life changes, payment holidays, fixed slots or maturity extension. Live, forecast and projection equivalence results belong in the operations report.

## Solver assumptions and limits

A guaranteed global minimum requires the set of feasible whole-cent payments to be empty, all values, or a single upper interval inside an explicitly declared domain. To certify a minimum by looking at adjacent cents, the search needs a feasible cent and a non-feasible cent immediately below it, plus the interval assumption. It also needs valid evaluations in its bracket. Piecewise monotone rounding can preserve this assumption. A configuration language with conditionals, nonlinear postings or payment rebates cannot guarantee it. An exact-cent scan is a useful independent oracle only where the bounds are small.

The current Brent ±100,000,000 trial and post-search distance of 10,000 cents impose additional limits even on monotone problems. For example, a product formula that rejects a trial position outside its declared rate bands can fail while cent-scale candidates are valid. Treat finite domain and evaluation errors as first-class inputs before replacing the root algorithm. A date cutoff also matters. The EOD instalment path includes cutoff EOD, while the SOD path follows the public opening-day forecast convention. A product with EOD capitalisation on a SOD solve date should explicitly define what zero balance means.

## Recommendation

1. Publish bounded monotone solve semantics and distinguish uncertified outcomes from supported minima. Pair that with an explicit product payment domain and exact discrete bracketing for supported products.
2. Make the fixed-only exact-mode outcome consistent with the documented zero test. Preserve the unadjusted tolerance only through an explicit documented outcome if compatibility requires it.
3. Solve the final slot over a bounded domain when a direct one-for-one correction is inapplicable, or publish the current adjustment preconditions and failure result.

| Dimension | Score / 10 | Why | Evidence | Confidence and gaps |
|---|---|---|---|---|
| Financial correctness | 7 | Rounding and common loans are supported by useful reference tests. The exact-mode tolerance and behaviour beyond ordinary linear repayment need clearer contracts | FIN-001 through FIN-003 and passing suites | Medium. The review covers selected product and arithmetic cases |
| Mathematical robustness | 6 | Exact cent verification is a good boundary. Monotonicity, root domain and final-slot sensitivity are implicit while the API promises a stronger result | FIN-001 through FIN-003 | High for the examples and medium for general product coverage |
