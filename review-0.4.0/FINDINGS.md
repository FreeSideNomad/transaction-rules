# Canonical findings register

This is the single register for the transaction-rules 0.4.0 review, pinned at `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7`. Each entry groups one underlying cause and keeps every originating package ID. Severity rates consequence. Confidence rates the evidence. Verification notes are in [`verification/`](verification/). Line references are to the pinned source.

Severity follows the [package template](plan/PACKAGE_TEMPLATE.md). Critical means silent, material balance corruption in ordinary supported use. High means a consequential failure in a supported scenario. Medium means bounded impact with a workaround. Low means minor friction. Opportunities carry a benefit rating instead of a severity.

## Summary

| ID | Title | Class | Severity | Confidence | Origin | Verification |
|---|---|---|---|---|---|---|
| [TR-001](#tr-001) | Frozen replay doubles cross-phase postings of one type | Confirmed defect | **High** | High | LIVE-001, TEST-001 | [LIVE](verification/LIVE.md), [TEST](verification/TEST.md) |
| [TR-002](#tr-002) | Payment solver promises a minimum outside its monotone domain | Confirmed contract mismatch | **High** | High | FIN-001, FIN-003 | [FIN](verification/FIN.md) |
| [TR-003](#tr-003) | Declared-compatible state upgrade relabels reordered fields | Confirmed contract defect | **High** | High | STATE-001 | [STATE](verification/STATE.md) |
| [TR-004](#tr-004) | Exact solve succeeds with a residual when every slot is fixed | Confirmed contract mismatch | Medium | High | FIN-002 | [FIN](verification/FIN.md) |
| [TR-005](#tr-005) | Forecast date boundaries are not validated | Confirmed defect | Medium | High | CAL-001, API-002, coordinator | [CAL](verification/CAL.md), [API](verification/API.md), [coordinator](verification/coordinator/forecast-before-start.md) |
| [TR-006](#tr-006) | Forecast and live apply different input and output policies | Potential risk + documentation mismatch | Medium | High | ARCH-001, ARCH-002 | [ARCH](verification/ARCH.md) |
| [TR-007](#tr-007) | Projection allows fixing historical instalment slots | Potential risk | Low | High | API-001 | [API](verification/API.md) |
| [TR-008](#tr-008) | Missing replay snapshot surfaces late with a misleading error | Potential risk | Low | High | STATE-002 | [STATE](verification/STATE.md) |
| [TR-009](#tr-009) | A forecast cutoff guard is excluded from mutation testing | Test gap | Low | High | TEST-002 | [TEST](verification/TEST.md) |
| [TR-010](#tr-010) | Catalogue documentation errors | Documentation defect | Low | High | PROD verification | [PROD](verification/PROD.md) |
| [TR-101](#tr-101) | Scope product support tiers and host responsibilities | Opportunity | High benefit | High | PROD-001 | [PROD](verification/PROD.md) |
| [TR-102](#tr-102) | Add an independent closed-form payment oracle | Opportunity | Medium benefit | High | COMP-001 | [COMP](verification/COMP.md) |
| [TR-103](#tr-103) | Structured, field-addressed configuration errors | Opportunity | Medium benefit | High | API-004 | [API](verification/API.md) |
| [TR-104](#tr-104) | Typed forecast snapshot and restore | Design preference | Medium benefit | High | API-003 | [API](verification/API.md) |
| [TR-105](#tr-105) | Explicit evaluation context for expressions | Design preference | Medium benefit | High | ARCH-003 | [ARCH](verification/ARCH.md) |
| [TR-106](#tr-106) | Typed slot identity and posting kind after compilation | Design preference | Low benefit | High | ARCH-004 | [ARCH](verification/ARCH.md) |
| [TR-107](#tr-107) | Reusable payment allocation primitive | Opportunity | Medium benefit | Medium | PROD-002, COMP-003 | [PROD](verification/PROD.md), [COMP](verification/COMP.md) |
| [TR-108](#tr-108) | Accrual period provenance for adjusted schedules | Opportunity | Medium benefit | Medium | COMP-002 | [COMP](verification/COMP.md) |
| [TR-109](#tr-109) | End-to-end portfolio benchmark | Opportunity | Medium benefit | High | PERF-001 | [PERF](verification/PERF.md) |

No Critical finding was confirmed. TR-001 produces silent drift between account state and the stored ledger, but only for one product shape, which the bounded scope probe identifies exactly. Three earlier blockers left residuals that are recorded here: TR-001, TR-003 and TR-004. See the [prior-review cross-check](verification/coordinator/prior-review-crosscheck.md).

## Confirmed defects and risks

### TR-001

**Frozen replay doubles cross-phase postings of one type** · High · Confirmed defect · Origin LIVE-001, TEST-001

- **Contract and location** — Frozen types are reposted from history, not recalculated (`GUIDE.md:666–679`, `GUIDE.md:822`). `repost_frozen` reposts every stored root for `(date, type)` at `src/live.rs:207–221`. History groups roots by date and type only (`src/live.rs:488–495`). The repost set is local to one phase (`src/live.rs:232–260`). The instalment guard only skips when a scheduled slot of the same phase reposted (`src/live.rs:286–290`). `check_kinds` counts only scheduled transactions per frozen type and accepts the shape (`src/model.rs:715–738`).
- **Expected and actual** — On Jan 2 a scheduled start-of-day debit of 7 and a fixed end-of-day instalment of 5 share frozen type `repay`. The ledger sums to principal −12. An unrelated back-valued credit to another position should leave principal unchanged. Replay returns `Posted`, only the unrelated credit, and principal −24.
- **Scope** — Verifier A's variant probe bounds the trigger exactly. Both phase orders fail. The same phase or distinct types stay correct. A day with only the scheduled posting is unaffected. Mortgage-style products with a separate fee type are not affected.
- **Why it matters** — Back-valuation succeeds and returns no adjustment for frozen types, so the state silently disagrees with stored postings. Later interest accrues on the wrong principal.
- **Evidence** — [Probe](work/LIVE/evidence/review_operational_live.rs), [variant probe](verification/evidence/a/verify_a_live_variants.rs), [log](verification/evidence/a/verify_a_live_variants.log).
- **Recommendation** — 0.4.x: reject in `check_kinds` a frozen type shared by a scheduled transaction and an instalment in different phases. This is cheap and exact given the measured scope. Alternatively, refuse such a replay atomically. 0.5: persist posting origin, meaning schedule or instalment plus phase, and replay each root in its original slot. Deduplicating by date and type alone is wrong, because it would move the end-of-day amount ahead of external processing.
- **Delivery** — Validation patch 1–2 days. Products already using the shape must split the type before upgrading, which is a breaking change for them. The origin-aware fix takes 2–4 weeks and changes the saved format.
- **Acceptance test** — The six-row variant table all ends at −12, or the two cross-phase rows are rejected at product compile. An unrelated back-value leaves principal and the frozen posting total unchanged. Extend `tests/code_review_2.rs` next to the 0.3.0 B3 case.

### TR-002

**Payment solver promises a minimum outside its monotone domain** · High · Confirmed contract mismatch · Origin FIN-001, FIN-003

- **Contract and location** — The public guarantee promises the smallest repaying cent (`src/runtime.rs:1048–1052`, `GUIDE.md:455–465`). The private search assumes the balance does not increase with the payment (`src/solver.rs:268–307`). The final-slot correction assumes one-for-one sensitivity (`src/solver.rs:129–136,220–247`).
- **Symptoms** — (a) With a rebate of 8.00 for payments from 2.00 up to but not including 3.00 on principal 10.00, the closing balance is `1000 − c − 800·[200 ≤ c < 300]` cents. 2.00 repays. The solver returns 10.00. The engine matches the independent formula over 0.00–11.00. (b) A rule that debits twice the payment makes 10.02 solvable with 2.51 then 2.50. The additive correction oscillates and returns `UnsolvablePayment`. The refusal is atomic.
- **Catalogue exposure** — No shipped product hits either limit as configured. Product 11, the deferred-interest promotion, is the nearest risk, but this is unconfirmed by probe ([PROD verification](verification/PROD.md)).
- **Evidence** — [Oracle](work/FIN/oracle/review_fin_oracle.rs), [log](verification/evidence/b/fin-cal.log).
- **Recommendation** — 0.4.x: state the monotonicity and unit-sensitivity assumptions in rustdoc and the guide. 0.5: declare a solve domain, check the preceding cent, and use a bracketed final-slot root. Provide bounded enumeration for small nonmonotone domains, or return an explicit uncertified outcome.
- **Delivery** — The documentation fix takes under a day. Solve modes take 1–3 weeks. A new result type would break callers that match on `Solved`.
- **Acceptance test** — The rebate fixture yields 2.00 or an explicit uncertified result. The doubled-debit fixture closes at 2.50 or reports the capability limit. The monotone oracle still returns 3.34.

### TR-003

**Declared-compatible state upgrade relabels reordered fields** · High · Confirmed contract defect · Origin STATE-001

- **Contract and location** — `GUIDE.md:698–704` counts field order as part of a product's shape and says a product that changed shape must list the old version in `compatible_versions`. No document says listed versions must keep the ordinal layout. Listed versions skip the version and shape checks, leaving only length checks (`src/state.rs:394–425`). `AccountState.positions` is an unnamed `Vec<Decimal>` bound by position (`src/account.rs:1050–1065`).
- **Expected and actual** — Version 1 state holds balance 100. Version 2 swaps two positions and lists version 1 as compatible. Loading gives balance 0 and reserve 100 with no error. A strict load refuses.
- **Severity arbitration** — Verifier A recommended Medium, because a host must both reorder fields and declare compatibility. The coordinator keeps High. The guide directs product owners to declare compatibility after a shape change, so following the documentation produces silent misstatement of money. This is the remaining path of the 0.3.0 B6 blocker.
- **Evidence** — [Probe](work/STATE/evidence/review_operational_state.rs), [log](verification/evidence/a/review_operational_state.log).
- **Recommendation** — 0.4.x: document that compatible versions must preserve ordinal layout, and add the counterexample to the guide. Then persist field names, or a per-version shape fingerprint, and refuse an equal-length reorder unless an explicit mapping is supplied.
- **Delivery** — Documentation takes under a day. A name- or fingerprint-based guard takes 3–8 days and adds to the saved format.
- **Acceptance test** — An equal-length reorder either maps values by name or is refused. A same-order rule revision still loads.

### TR-004

**Exact solve succeeds with a residual when every slot is fixed** · Medium · Confirmed contract mismatch · Origin FIN-002

- **Location** — `src/solver.rs:104–119` accepts any balance with magnitude below 0.01 when no slot is unfixed, regardless of `adjust_last_payment`. The adjusted path enforces zero (`src/solver.rs:129–136`).
- **Expected and actual** — Exact mode promises zero or failure. Principal 10.001 with one fixed payment of 10.00 returns success and +0.001.
- **Consequence** — Bounded below one cent per solve. A caller that treats success as contract closure keeps a nonzero position. Products 8 and 10 are exposed only if a caller fixes every slot ([PROD verification](verification/PROD.md)).
- **Recommendation** — In exact mode, require zero and otherwise return `UnsolvablePayment`. Keep the tolerance in unadjusted mode and document it.
- **Delivery** — Under a day. This changes behaviour for callers that rely on the tolerance in exact mode.
- **Acceptance test** — Positive and negative sub-cent residuals are rejected atomically in exact mode. Exact zero succeeds.

### TR-005

**Forecast date boundaries are not validated** · Medium · Confirmed defect · Origin CAL-001, API-002, coordinator note

- **Location** — `src/forecast.rs:149–184`. The before-start guard applies only to resumed runs and checks bucket keys, never transaction value dates.
- **Symptoms** — (a) A forecast to Feb 28 of an account funded on opening day Feb 29 returns balance 100 with a Feb 29 posting. Projection refuses the same date. (b) A forecast to 2027-01-01 of an account opening 2027-01-02 posts a fee dated 2027-01-02 and reports −5. (c) A deposit with value date Jan 2 placed under the Jan 1 key posts on Jan 1. In the reverse case, accrual to Jan 5 is 2.000 instead of 4.000. `group_by_date` cannot produce (c), so it needs caller misuse.
- **Evidence** — [CAL probe](work/CAL/evidence/review_calendar_order.rs), [coordinator probe](verification/coordinator/review_forecast_before_start.rs), [API consumer probe](work/API/consumer/review_api_consumer.rs).
- **Recommendation** — Reject a target before opening with `InvalidParams` and no mutation, consistent with projection. Reject any input whose value date differs from its bucket key. An additive entry point that accepts dated transactions and groups them internally removes the misuse path.
- **Delivery** — 1–3 days. This breaks callers that rely on implicit clamping or on bucket override.
- **Acceptance test** — The three fixtures are refused atomically. Forecasting on the opening day still posts start-of-day and same-day external flows.

### TR-006

**Forecast and live apply different input and output policies** · Medium · Potential risk and documentation mismatch · Origin ARCH-001, ARCH-002

- **Contract** — Product validations are "checked before an external posting of this type" (`src/model.rs:197`). Constraints are "checked after every external posting" (`src/model.rs:420`). Internal types are never "returned, stored or adjusted" (`src/model.rs:194–196`).
- **Actual** — Forecast applies listed inputs directly (`src/forecast.rs:132–144`). A withdrawal of 1 from zero is rejected live and gives −1 in forecast. Forecast also records internal postings, which live filters (`src/forecast.rs:61–87`, `src/live.rs:151–170`). Forecast output is serialised, so these postings are also stored.
- **Root cause** — Forecast and live implement routine posting and trigger decisions separately. The architecture chapter treats this as the main structural weakness.
- **Recommendation** — Document forecast inputs as a pre-accepted stream and qualify the internal-type rustdoc. Offer an opt-in validated forecast and a ledger-shaped output filter. In 0.5, share one posting executor with explicit mode policy.
- **Delivery** — Documentation is small. An opt-in validation mode takes about a week. A shared executor takes 2–4 weeks.
- **Acceptance test** — A published contract with two pinned scenarios, accepted replay and validated admission. Internal records appear only in a documented trace view.

### TR-007

**Projection allows fixing historical instalment slots** · Low · Potential risk · Origin API-001

- A projection accepts `fix_instalment` for a past slot and reports the new amount. Live refuses it. Verifier C showed the edit is display-only: principal 458,763.60 and all 1,877 postings are identical. Downgraded from Medium.
- **Recommendation** — Apply the open-day boundary consistently for fix and unfix on projections, as `apply_calculated_instalment` already does. Takes about a day.
- **Acceptance test** — Fix or unfix of a past slot on a projection is refused. Future edits still work.

### TR-008

**Missing replay snapshot surfaces late with a misleading error** · Low · Potential risk · Origin STATE-002

- A state lacking a required snapshot loads successfully. Back-valuation to exactly that date then fails atomically with `InvalidParams`, which points at caller input rather than storage (`src/state.rs:440,482–507`, `src/live.rs:561–566`). Downgraded from Medium, because the refusal is atomic and nothing is misstated.
- **Recommendation** — Return a storage-integrity error, and offer an opt-in deep validation that lists missing replay dates.
- **Acceptance test** — Deep validation reports the missing date. The error variant identifies stored-state integrity.

### TR-009

**A forecast cutoff guard is excluded from mutation testing** · Low · Test gap · Origin TEST-002

- `.cargo/mutants.toml:28–32` excludes the guard at `src/forecast.rs:205–208`. The `<=` mutant survives all 408 tests. Whether it changes any result is unproven.
- **Recommendation** — Build the documented fixture: a fixed historical instalment, a calendar adjustment and the retained original maturity. Then remove the exclusion. Takes 1–2 days.

### TR-010

**Catalogue documentation errors** · Low · Documentation defect · Origin PROD verification

- The `PRODUCTS.md` header still says 0.3.0. Catalogue row 10 describes the overpaid lease end state as a "negative receipt". The PROD report's test breakdown adds up to 28 instead of 27.
- **Recommendation** — Correct the text. Takes under an hour.

## Opportunities and design preferences

| ID | Proposal | Evidence | Effort and compatibility | Acceptance |
|---|---|---|---|---|
| <a id="tr-101"></a>TR-101 | Publish support tiers per blueprint, gather the existing "Design & production notes" into one host responsibility table (settlement, arrears, ledger, FX, audit), and scope "complete" claims | [products.csv](work/PROD/products.csv), PROD-001. All 20 blueprints already have production notes | Small, documentation only | Each blueprint states one executable claim, its tested scope and one host duty |
| <a id="tr-102"></a>TR-102 | Add a closed-form payment oracle for a purpose-built per-period product, separate from the actual/365 mortgage fixture (closed form 2,761.02 against fixture 2,761.69) | [NumPy Financial PMT](https://numpy.org/numpy-financial/latest/_api_stubs/numpy_financial.pmt.html), COMP-001 | Small test change | Zero-rate and positive-rate cases match the equation, and minimum cent and final adjustment are checked separately |
| <a id="tr-103"></a>TR-103 | Carry product, transaction and field path into formula compile errors | API-004, `src/error.rs:27–42`, `src/expressions.rs:35–41` | Medium, additive wrapper | Bad scheduled, triggered and rule formulas give distinct paths with spans |
| <a id="tr-104"></a>TR-104 | Separate unopened forecast snapshot type and typed restore | API-003, `src/account.rs:192–218` | Medium, versioned serde | Cookbook restore without an executable-looking intermediate |
| <a id="tr-105"></a>TR-105 | Replace the mutable `Cell<Frame>` with an explicit evaluation context | ARCH-003, `src/account.rs:179–189` | Medium to large, extension impact | Legacy and new callbacks give identical cash flows, including pending refresh |
| <a id="tr-106"></a>TR-106 | Typed private slot IDs and a validated posting kind at the compile boundary | ARCH-004, `src/plan.rs:132–153` | Medium, internal | Invalid combinations rejected at compile, with round-trip names preserved. Also enables the TR-001 origin fix |
| <a id="tr-107"></a>TR-107 | Opt-in allocation helper for payment waterfalls. Today the card waterfall is six ordered triggers using min and max, so this is an ergonomic gain, not a capability gap | PROD-002, COMP-003, [Fineract 1.15 allocation](https://fineract.apache.org/docs/1.15.0/) | Medium, prototype on one product first | Amount conserved across buckets and residual, three product uses with no duplicated policy |
| <a id="tr-108"></a>TR-108 | Resolved accrual period view (contractual against posting dates) with day-count helper | COMP-002, [Strata schedules](https://strata.opengamma.io/schedules/) | Medium | Stub, leap-day and adjusted coupon cash flows match independent values |
| <a id="tr-109"></a>TR-109 | End-to-end portfolio benchmark. The current 100k-account row is 10,000 × the marginal cost of 3 rules (about 0.052 s) and omits about 0.1 s of base cost | PERF-001, [PERF verification](verification/PERF.md) | Medium harness | Published per-account latency quantiles, throughput and memory, with matching financial totals |

## Disputed or unverified

- **TR-003 severity** — Verifier A recommends Medium. The coordinator keeps High, with the reasoning above.
- **Product 11 solver exposure** — Analysis only. A probe is needed to decide whether the deferred-interest waiver makes some fixed-slot schedules unsolvable.
- **Fineract re-amortization claims** — Verifier C could not locate the body text in the 1.15.0 manual. The [competitive analysis](COMPETITIVE_ANALYSIS.md) marks them unverified.
- **TR-009 mutant effect** — Unproven whether the surviving mutant changes any output.
