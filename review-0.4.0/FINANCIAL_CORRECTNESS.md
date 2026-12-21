# Financial correctness

**Coordinator note.** The [FIN](verification/FIN.md) and [CAL](verification/CAL.md) verification notes confirm every claim in this chapter on a clean copy of the pinned commit. Register mapping: FIN-001 and FIN-003 → [TR-002](FINDINGS.md#tr-002), FIN-002 → [TR-004](FINDINGS.md#tr-004), CAL-001 → [TR-005](FINDINGS.md#tr-005).

The checked guarantee is that the solver returns the smallest repaying cent, for products whose closing balance does not increase as the payment increases and whose final slot moves the balance one-for-one. The guarantee does not hold outside those assumptions, and the public contract does not yet state them. Conventional loans and every shipped catalogue product fall inside the supported domain. Exact mode still accepts a sub-cent residual when every slot is fixed. That residual is left over from the 0.3.0 B2 fix ([cross-check](verification/coordinator/prior-review-crosscheck.md)). The live checks did not find a rounding or accrual error in the conventional cases. The one live balance defect is the replay issue in [TR-001](FINDINGS.md#tr-001), which is covered in [production readiness](PRODUCTION_READINESS.md).

[FIN evidence](work/FIN/REPORT.md) · [CAL evidence](work/CAL/REPORT.md) · [Canonical findings](FINDINGS.md)

## Amounts and payment solving

Reviewed commit `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7`. Scope includes `src/solver.rs`, `forecast.rs`, `model.rs`, the formula frame in `expressions.rs`, the runtime payment contract, and forecast, mortgage, instalment and payment-study tests. The principal decision is to keep the cent-level solver for verified monotone products and narrow the public contract before relying on it for configurable products with rebates, cliffs or non-unit payment effects.

| Claim | Expected behaviour and basis | Observed behaviour | Source or evidence | Confidence | Finding |
|---|---|---|---|---|---|
| Ordinary monotone loans solve to the minimum cent | Three payments against 10.01 require 3.34 because 3 × 3.33 = 9.99 | All 1,002 non-negative cents from 0.00 to 10.01 matched the integer oracle. Minimum 3.34, final 3.33, closing 0 | [probe](work/FIN/oracle/review_fin_oracle.rs) and [run](work/FIN/evidence/probes.log) | High for this scenario | |
| Whole-cent minimum for configurable rules | The smallest cent in a bounded promotion is 2.00 | All 1,101 cent forecasts matched the independent balance model. Solver returned 10.00 | `src/solver.rs:268–307`, [probe](work/FIN/oracle/review_fin_oracle.rs) | High | FIN-001 |
| Exact adjusted solve with every slot fixed | Positive residual needs a rejection or explicit tolerance outcome | A fixed 10.00 payment against 10.001 resulted in success at +0.001 in exact mode | `src/solver.rs:104–120`, [run](work/FIN/evidence/probes.log) | High | FIN-002 |
| Adjustment finds an exact result whenever representable | An exact 2.50 final payment exists with a 2.51 regular payment | Last slot oscillates and returns `UnsolvablePayment` while serialized account stays unchanged | `src/solver.rs:220–247`, [run](work/FIN/evidence/probes.log) | High for the limitation | FIN-003 |
| Ties are rounded to even and triggers see the posting | 2.005 → 2.00, 2.015 → 2.02 and corresponding negative values | Signed midpoint and trigger tests match | `src/forecast.rs:21–30,61–88`, [probe](work/FIN/oracle/review_fin_oracle.rs) | High for tested values | |
| Rates change on the effective day and band fee is marginal | 100 at 1%; 100.01 at 3%; fee across 95–105 is 0.20; rate becomes −2% on Feb 29 | All matched the hand-derived values, and negative base below tier returned zero | `src/model.rs:90–160`, [probe](work/FIN/oracle/review_fin_oracle.rs) | High for tested values | |
| Accrual can use Actual/365 Fixed with early repayment and negative rates | After a 3,650 prepayment on 36,500, accrue 4.50 on Feb 28 and −1.80 on Feb 29; capitalise 2.70 | Feb 29 opening principal 32,850 and accrual 4.50. Mar 1 principal 32,852.70 and accrual zero | [probe](work/FIN/oracle/review_fin_oracle.rs) and [run](work/FIN/evidence/probes.log) | High for formula as defined | |

### What holds up

- The mortgage tests compare the Python baseline, verify the cent immediately below the returned payment, and verify closing zero with final adjustment. The payment study broadens this over seeded conventional mortgages. Both suites passed on the pinned source.
- The separate cent verification is worth preserving. Brent's guesses and balance conversions use floating point under a fixed ±100,000,000 bracket, but the cent search and closing forecasts use `Decimal`. `Decimal` has finite precision while position updates explicitly check arithmetic failure. A formula using `/ 365` chooses Actual/365 Fixed. Leap-year inclusion comes from the schedule, so this test establishes no Actual/Actual convention.
- Forecast solves take a clone and keep the account unchanged when solving or adjustment fails. Instalment tests also exercise mid-life changes, payment holidays, fixed slots or maturity extension. Live, forecast and projection equivalence results belong in the operations report.

### Solver assumptions and limits

A guaranteed global minimum requires the set of feasible whole-cent payments to be empty, all values, or a single upper interval inside an explicitly declared domain. To certify a minimum by looking at adjacent cents, the search needs a feasible cent and a non-feasible cent immediately below it, plus the interval assumption. It also needs valid evaluations in its bracket. Piecewise monotone rounding can preserve this assumption. A configuration language with conditionals, nonlinear postings or payment rebates cannot guarantee it. An exact-cent scan is a useful independent oracle only where the bounds are small.

The current Brent ±100,000,000 trial and post-search distance of 10,000 cents impose additional limits even on monotone problems. For example, a product formula that rejects a trial position outside its declared rate bands can fail while cent-scale candidates are valid. Treat finite domain and evaluation errors as first-class inputs before replacing the root algorithm. A date cutoff also matters. The EOD instalment path includes cutoff EOD, while the SOD path follows the public opening-day forecast convention. A product with EOD capitalisation on a SOD solve date should explicitly define what zero balance means.

### Recommendation

1. Publish bounded monotone solve semantics and distinguish uncertified outcomes from supported minima. Pair that with an explicit product payment domain and exact discrete bracketing for supported products.
2. Make the fixed-only exact-mode outcome consistent with the documented zero test. Preserve the unadjusted tolerance only through an explicit documented outcome if compatibility requires it.
3. Solve the final slot over a bounded domain when a direct one-for-one correction is inapplicable, or publish the current adjustment preconditions and failure result.

| Dimension | Score / 10 | Why | Evidence | Confidence and gaps |
|---|---|---|---|---|
| Financial correctness | 7 | Rounding and common loans are supported by useful reference tests. The exact-mode tolerance and behaviour beyond ordinary linear repayment need clearer contracts | FIN-001 through FIN-003 and passing suites | Medium. The review covers selected product and arithmetic cases |
| Mathematical robustness | 6 | Exact cent verification is a good boundary. Monotonicity, root domain and final-slot sensitivity are implicit while the API promises a stronger result | FIN-001 through FIN-003 | High for the examples and medium for general product coverage |

## Dates, calendar integration and posting order

Reviewed commit `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7` and pinned business-calendar 0.2.0. The account engine has a coherent separation of nominal recurrence, effective due date and posting timing. The main gap found is a forecast before the opening date that returns the opening day's cash flows.

| Claim | Expected behaviour and basis | Observed behaviour | Source or evidence | Confidence | Finding |
|---|---|---|---|---|---|
| Anchored month-end preserves leap day and Modified Following | Feb 29 and Apr 30 stay; Mar 31 shifts back to Fri Mar 29 when next business day leaves the month | Due dates Feb 29, Mar 29, Apr 30 | [date cases](work/CAL/date-cases.csv), [probe output](work/CAL/evidence/probes.log) | High | |
| Rules and postings use the effective date | A 2% rate effective Feb 29 applies to that day's EOD balance after 10 start and 90 external. Immediate triggered audit sees 2.00 before the later scheduled EOD transaction | Posting order start 10, external 90, accrue 2, audit 2, close 2; opening balance 100 and through EOD 104 | `src/forecast.rs:61–128,158–183`, [probe](work/CAL/evidence/review_calendar_order.rs) | High | |
| Calendar selection follows schedule, then account, then runtime | US-only schedule remains due on Canada Day, jointly closed account schedule rolls | Both assertions hold, including caller-supplied recurrence bound to the product calendar | `src/calendars.rs:292–327`, `tests/business_day_adjustment.rs:735–837` | High for documented precedence | |
| Colliding dates consume nominal repeats and one value-date slot | Sat, Sun and Mon roll into a single Monday settlement with three nominal repeats used | One Monday value date, and all disappear if the effective Monday is excluded | `tests/business_day_adjustment.rs:610–645`, `src/account.rs:724–753` | High | |
| Maturity and horizon checks observe raw and adjusted boundaries | Weekend maturity can shift cutoff beyond maturity inside the permitted account horizon; a raw occurrence beyond horizon should not be pulled back | Tests passed for cutoff extension, expiry and opening crossings | `src/account.rs:515–558,857–871,1384–1440`, `tests/business_day_adjustment.rs:685,1018,1264,1660` | High for tested cases | |
| Forecast returns postings through the requested date | A query for Feb 28 on an account starting Feb 29 has no eligible postings, or rejects the request | Fresh account returns success and a +100 Feb 29 posting. Projection with the same open day rejects | `src/forecast.rs:149–184`, [probe](work/CAL/evidence/review_calendar_order.rs) | High | CAL-001 |

### Timing implications

In the calendar dependency, the nominal scheduled date is the recurrence input. Business-day adjustment produces the effective due date. A scheduled transaction then posts with that effective value date. The due flags coalesce collisions inside a schedule, so a product needing each nominal occurrence to generate distinct cash flow must avoid this assumption or model separate events. Treat `ScheduledTransaction` rule activation and dated rates as effective-date behaviour. `forecast` to a date includes start-of-day scheduling and external input for that date but not that day's EOD. The solve uses EOD on cutoff if the instalment itself posts at EOD.

The broader suite covers schedule suppression boundaries, calendar changes and a changed-calendar reopen. These checks exercise integration choices. They do not certify the completeness of customer-supplied holiday feeds or every day-count definition a product might encode. The FIN proof for a leap-day Actual/365 Fixed example is [available separately](work/CAL/../FIN/oracle/README.md).

### Recommendation

Fix or explicitly specify fresh forecast behaviour before account opening. Document the separate nominal and effective dates and the coalescing policy prominently around instalment calculations. Preserve the independent contractual maturity and effective solve cutoff in examples. Tests that assert posting sequence and dated rates together are more informative than checks against date queries alone.
