# Servicing primitives: requirements and solution options

**Status:** proposal for discussion · **Date:** 2026-12-21 · **Baseline:** transaction-rules 0.4.0 plus the TR-001 guard (`4d06424`)

This note covers loan and lease servicing beyond the solved instalment: principal and interest splits, payment waterfalls, tax, arrears interest, age of debt, and expected versus actual schedules. It records what is needed, what the engine does today, and the options for each new primitive, with a recommendation and a proposed order. It builds on the [0.4.0 review](../../review-0.4.0/EXECUTIVE_SUMMARY.md), especially TR-001, TR-002, TR-003, TR-006, TR-104, TR-107 and TR-108 in its [findings register](../../review-0.4.0/FINDINGS.md).

## 1. Problem

Everything below can be built on 0.4.0, but only by hand. A lease with VAT, fees, a waterfall, arrears interest and five age bands needs about 22 positions and about 25 hand-written trigger and scheduled formulas. These figures are estimates from the worked design, not a measured product. The same patterns repeat in every such product:

- **Waterfall boilerplate.** Each bucket needs a transaction type, a trigger and a `min(account.payment_clearing, max(0, account.X))` formula. Allocation relies on same-type triggers running in declaration order (`src/plan.rs:787–800`). Product 14 in `PRODUCTS.md` has five such triggers.
- **Repeated sums.** Each consumer retypes total-due expressions, and the solver needs a mirror position because its target must be a stored position (`src/plan.rs:864`).
- **Accrual boilerplate.** Each accruing balance needs an accrual type, an end-of-day schedule, a hard-coded `/ 365`, and a bill or capitalise step.
- **Age needs a structure the engine lacks.** Days past due (DPD) needs a FIFO queue of dated obligations, and positions are single balances.
- **Expected versus actual is a recipe, not an API.** It needs a hand-built "autopay" account rule whose formula must match the due buckets.

Correctness depends on getting each of these right in every product. Errors in ordering, rounding or conservation are silent.

## 2. Requirements

**MUST** means required for servicing-grade products. **SHOULD** means strongly expected. **MAY** means a candidate. Each requirement has an acceptance condition.

### Functional

| ID | Requirement | Level | Acceptance condition |
|---|---|---|---|
| R1 | **Split each payment into components.** Each instalment or payment is attributable to principal (capital), contractual interest, fees, tax and arrears interest, as separate postings | MUST | For every payment, the component postings sum exactly to the payment amount, and each component maps to one transaction type |
| R2 | **Separate billing from collection.** What is billed on a due date is computed independently of what the customer pays. A short or missed payment leaves due amounts outstanding | MUST | A missed payment leaves due buckets equal to the billed amounts. The solver result does not depend on the customer's payments |
| R3 | **Contractual waterfall.** A payment is allocated across due components in a configured order, with a defined residual policy (keep as overpayment, move to a named position, or reject) | MUST | Allocated plus residual equals the payment, for every order and amount, including zero, overpayment and negative amounts if those are permitted |
| R4 | **Effective-dated allocation order.** The order can change for a period, for a hardship plan or a regulatory change, without redefining the product | SHOULD | An account rule changes the order from a date. A back-valued payment before that date uses the old order |
| R5 | **Tax and levies.** A billed item can carry a percentage charge (VAT, sales tax, insurance premium tax) with its own rounding, collected as a component and recorded as a liability | MUST | Tax equals `round(base × rate)` under the declared rounding. Tax stays outside the solved receivable. The rate is effective-dated |
| R6 | **Accrual with conventions.** Interest-like amounts accrue on any balance expression under a declared day-count convention and rounding, then are billed or capitalised on a schedule | MUST | Act/365F, Act/360 and 30/360 cases match independently derived values, including a leap year |
| R7 | **Arrears interest.** Interest accrues on overdue amounts from the day after the due date until payment, at its own effective-dated rate. The base (capital only, or including interest and fees) is configurable | MUST | A payment on day d stops accrual from day d. A back-valued payment reduces arrears interest through an adjustment posting |
| R8 | **Age of debt (bands).** Overdue debt is reported in contractual delinquency bands (current, 1, 2, 3 and 4+ cycles) and reduced oldest-first by payments | MUST | The sum of the bands equals the sum of the due buckets after every posting. Payments reduce the oldest band first |
| R9 | **Exact days past due.** DPD on any date is measured from the oldest unpaid due date, and amounts can be reported by age and component | SHOULD | DPD equals a FIFO match of billing against payments in independently computed cases, including a partial cure |
| R10 | **Expected schedule.** A full expected waterfall (every component on every due date) can be produced in advance, assuming payment of all amounts due on the due date | MUST | In the expected run, the due buckets and all overdue bands are zero after each due date. The expected run uses the same allocation logic as the live account |
| R11 | **Contractual baseline.** The schedule at origination can be kept as a versioned, typed artefact, independent of later rule, rate or calendar changes | SHOULD | Reloading the baseline after a rate change returns the original figures |
| R12 | **Expected versus actual.** Variance between expected and actual is available per due date and component | MUST | A short payment shows a capital shortfall and arrears-interest postings with no expected counterpart |
| R13 | **Delinquency events.** Fees, rate changes or flags can trigger when a condition is first met, for example when 30 or 90 DPD is reached | MAY | The event fires once per delinquency episode. A back-valued cure that removes the crossing reverses it |

### Non-functional

| ID | Requirement | Acceptance condition |
|---|---|---|
| N1 | **Everything is a posting.** Each new primitive produces ordinary postings, so the audit trail, `parent` links and back-valuation work unchanged | No new primitive changes balances except by recording postings |
| N2 | **Conservation by construction.** Allocation can neither create nor destroy money | A property test over random payments and bucket states shows allocated plus residual equals the payment |
| N3 | **Deterministic replay.** Back-valuation re-derives billing, allocation, accrual and aging. Policy decides what stays frozen | The TR-001 variant probe and a back-valued late payment both reconcile balances with stored postings |
| N4 | **Saved-format discipline.** No new saved state ships before named, versioned state (TR-003) | Items before the obligation ledger change neither `AccountState` nor snapshots |
| N5 | **Solver domain preserved.** Products built from these primitives stay inside the solver's monotone, unit-sensitivity domain, or are flagged (TR-002) | The lease product solves to the cent with an exact-zero final slot |
| N6 | **Jurisdiction neutrality.** The engine provides mechanisms. Tax rules, allocation orders and compounding limits are product configuration | No jurisdiction-specific rule is hard-coded |
| N7 | **Additive API.** Existing products, JSON and saved accounts behave identically | The 0.4.0 suite passes unchanged |
| N8 | **Performance.** Primitives that compile down cost no more than the hand-written equivalent | `bench_live` and a lease benchmark stay within the noise of the hand-built product |

## 3. Current capability

| Requirement | 0.4.0 today | Gap |
|---|---|---|
| R1 | Possible by hand. Without a waterfall, the split can be derived from `cap` postings | Boilerplate |
| R2 | Possible with due buckets fed by billing types | Pattern undocumented |
| R3 | Ordered `min()` triggers, as in product 14 | Boilerplate. Conservation is the author's job. No residual policy |
| R4 | Possible by replacing triggers with account rules (`RuleAction::Replace`, `RuleKind::Trigger`) | Each trigger has to be replaced separately |
| R5 | A trigger off each taxable type | Boilerplate. Rounding varies between products |
| R6 | Accrual schedule and formula. Day count hard-coded in the expression | No day-count functions (TR-108) |
| R7 | An accrual on the overdue balance, non-frozen so back-valuation corrects it | Boilerplate |
| R8 | Band positions rolled by start-of-day scheduled transactions, plus a second allocation over bands | Boilerplate. The invariant is the author's job |
| R9 | Not possible inside the engine. The host can match billing and payments FIFO from postings | **Missing** |
| R10 | An account rule adds an end-of-day "autopay" posting the total due, attached to a forecast | Recipe. The formula must stay in sync with the buckets |
| R11 | The host stores a forecast | No typed snapshot (TR-104) |
| R12 | `valuation_difference` compares transaction lists by date and type (`src/diff.rs:24–32`) | Internal postings must be filtered out (TR-006). There is no grouping by component |
| R13 | Conditions checked on a schedule | No edge-triggered events. Replay semantics undefined |

## 4. Solution options

Each feature lists the options considered, their trade-offs, and a recommendation. Signatures are illustrative, not final.

### F1 · Derived values (R2, R8, R10, R12; N5)

Named expressions over positions, properties and dates. They can be read as `account.<name>` and used as a solve target.

| Option | Description | For | Against |
|---|---|---|---|
| **A. Expression macros** | Textual substitution at compile time | Trivial | Cannot be a solve target. Errors point at the expanded text |
| **B. Computed derived values** | `p.add_derived("total_due", expr)`, evaluated on read and never stored. The solver accepts a derived target | No saved-format change. Removes mirror positions. Enables a built-in invariant check | Solver and plan changes. Cycle and name checks needed |
| **C. Engine-maintained mirror positions** | A stored position recomputed after each posting | Simple reads | Saved-format change. Redundant state that can drift |

**Recommendation: B.** Reject a derived value that references another derived value cyclically, or that shares a name with a position, property or date. Evaluate after each posting, like any `account.*` read. Add an optional `assert_equal(a, b)` product invariant, checked after each posting in tests and debug builds, for the band-sum and conservation checks. **Effort:** about 3–5 days. **Compatibility:** additive.

### F2 · Declarative allocation (R3, R4; N2)

| Option | Description | For | Against |
|---|---|---|---|
| **A. Builder that compiles to triggers** | `p.add_allocation(Allocation { on, source, order, residual })` generates one type and one `min()` trigger per bucket | No runtime change. Postings identical to hand-built ones. Back-valuation unchanged | Each bucket is still a separate posting. Rule-based reordering needs a wrapper |
| **B. Native allocation step** | The runtime allocates atomically and posts one posting per bucket, or one multi-position posting | Clear atomicity. Natural place for rejecting a residual | New execution path in both forecast and live, which risks the drift the review found (TR-006) |
| **C. Extension hook** | Users register an allocation function | Maximum flexibility | Conservation not guaranteed. Hard to audit or serialise |

**Recommendation: A**, keeping the option to move to B internally later without changing the declaration. Details:

- **Generated names** are `"<allocation>:<bucket>"`, so expected-versus-actual reports group by component.
- **Residual policies** are `Keep` and `To(position)`. A third policy, `Reject`, could compile to a product constraint on the source after the chain, reusing the atomic constraint rollback of live accounts. But forecasts never check constraints (`src/forecast.rs:132–144`, TR-006), so a forecast would accept what live rejects. Ship `Reject` only with F2 option B, or once forecast admission is decided. Until then, a rejecting product writes its own constraint and documents that it applies to live accounts only.
- **Reordering** uses `RuleBody::Allocation`, which the runtime expands into trigger replacements. This meets R4 without touching the rule engine's core.
- **Validation:** every bucket must exist, there must be no duplicates, and the source must not also be a bucket.
- **Effort:** about 5–8 days including the property test for N2. **Compatibility:** additive.

**Alternatives considered:** pro-rata allocation (each bucket in proportion to its balance) is common in syndicated lending and some regulated cards. It needs a rounding-remainder rule. Offer it as a second policy, `Allocation::ProRata { remainder_to }`, only if a product needs it.

### F3 · Accrual declarations and day-count conventions (R6, R7)

| Option | Description | For | Against |
|---|---|---|---|
| **A. Day-count functions only** | Expression functions such as `year_fraction("ACT/360", from, to)` | Smallest change. Fixes the hard-coded `/ 365` | Accrual boilerplate remains |
| **B. Builder that compiles to scheduled transactions** | `p.add_accrual(Accrual { base, rate, day_count, into, settle })` generates the accrual and the bill or capitalise steps | Removes boilerplate. Rounding declared once | Settlement variants must cover real products |
| **C. Native accrual with period provenance** | Accrual periods as first-class objects, with contractual and adjusted dates (TR-108) | Best for bonds and stubs | Largest change. New state |

**Recommendation: A, then B.** B covers interest, arrears interest and fee accrual. C waits for a bond or stub-period product to need it.

- **`settle`** is either `Bill { schedule, to, rounding }` or `Capitalise { schedule, to }`.
- **Accrual types are non-frozen by default.** Arrears interest must be re-derived by back-valuation (R7).
- **Effort:** A takes about 2–3 days, and B about 5–7 more. **Compatibility:** additive.

### F4 · Tax and levies (R5)

| Option | Description | For | Against |
|---|---|---|---|
| **A. `.taxed(...)` on a transaction type** | Generates a trigger to a due bucket and a liability | Matches how people describe it | Tax-specific naming |
| **B. Generic percentage levy** | `.levy(Levy { name, rate, to, liability, rounding })`, which also covers commissions, insurance premium tax and stamp duty | One mechanism for every "percentage of this posting" | Slightly more abstract |

**Recommendation: B**, documented with VAT as the main example.

- **Effective dating:** rates come from existing rate tables, so they are effective-dated with no new mechanism.
- **Rounding:** per posting by default. Invoice-level rounding needs a billing grouping concept and stays out of scope.
- **Effort:** about 2–3 days. **Compatibility:** additive.

### F5 · Expected schedules and variance (R10, R11, R12)

| Option | Description | For | Against |
|---|---|---|---|
| **A. Documented recipe** | Guide section on the autopay account rule | No code | The formula drifts from the buckets |
| **B. Runtime API** | `rt.expected_schedule(&acc, Assumption::PayAllDue)` attaches the assumption internally and forecasts to maturity. `rt.expected_vs_actual(...)` groups `valuation_difference` by allocation bucket and filters internal postings | Uses the real waterfall. One call | Needs F1 (`total_due`) and F2 (bucket identity) |
| **C. Host-only** | Leave it to integrators | No engine work | Every host re-derives it, inconsistently |

**Recommendation: B**, after F1 and F2. Supported assumptions:

- `PayAllDue`: the autopay pays the `total_due` derived value at end of day on each due date.
- `PayInstalmentOnly`: pays the instalment but not fees, tax or arrears.
- `Custom(expr)`: any amount expression.

For R11, the baseline is stored as a typed snapshot (TR-104) carrying the product version. Effort is about 4–6 days after F1 and F2. The API is additive. The snapshot type is a format addition coordinated with TR-104.

### F6 · Age of debt and days past due (R8, R9)

| Option | Description | For | Against |
|---|---|---|---|
| **A. Bands plus a second allocation** | Band positions rolled at start of day on due dates, oldest first, then billing into `current`. A second F2 allocation consumes the bands oldest-first from the same payment | Works now, and with F1 and F2 it is short. No new state | Cycle precision only. Age by component would need components × bands positions |
| **B. Host DPD from postings** | Supported helper: FIFO match of billing postings (value date = due date) against allocation postings, giving exact DPD and age by component | Exact. Uses stored history. No engine state | Lives outside the engine, so rules cannot read it directly |
| **C. Obligation ledger** | Billing opens dated lots `(due_date, component, amount)`. Allocation consumes lots by policy. Expressions query `obligations.days_past_due()`, `obligations.overdue(component, days)` and `obligations.total_due()` | General. Exact DPD inside rules. Bands and the second waterfall disappear | New saved state. Replay must rebuild lots. Largest effort |

**Recommendation:** ship A now, as a documented pattern using F1 and F2, together with B as a public helper, `aging::fifo_days_past_due(product, history, on)`. Plan C for after posting origin and named state (TR-001 phase 2, TR-003), because it needs the same saved-format machinery. Design constraints for C:

- **Lots are derived from postings and never stored independently.** That gives correct back-valuation for free.
- **A lot is identified by its billing posting's origin.** That depends on the posting-origin work.
- **Allocation policies** are `OldestFirst { then_component }`, `ComponentFirst { then_oldest }` and `ProRata`.
- **Effort:** A is covered by F1 and F2 plus about 2 days of documentation and tests, B about 3–5 days, and C about 3–5 weeks.

### F7 · Delinquency events (R13)

| Option | Description | For | Against |
|---|---|---|---|
| **A. Schedule-polled checks** | Daily scheduled transaction with a conditional amount, as today | Works now | Level-triggered, so "once per episode" needs flag positions |
| **B. Edge-triggered conditions** | `on_condition(expr, once_per: Episode, post: type)` fires when a predicate becomes true. It resets when the predicate becomes false | Natural for 30 or 90 DPD rules | Replay must reverse events that a back-valued cure removes. Episode state is new state |

**Recommendation:** defer B until after F6 C. Until then, document A with a flag-position pattern.

## 5. Cross-cutting decisions

1. **Frozen or re-derived.** Billing of contractual items (rental, fees, tax on them) is typically frozen, because invoices are not reissued. Accrual-driven items (arrears interest, band rolls, allocation) are typically re-derived, so a back-valued payment corrects them (R7, N3). Builders should default accordingly and document the choice. Generated types must keep the TR-001 rule: a frozen type shared with the instalment must use the instalment's timing.
2. **Forecast admission (TR-006).** Expected schedules use engine-generated payments, so they are unaffected. Expected-versus-actual must filter internal postings, as the F5 API does.
3. **Solver domain (TR-002).** Waterfalls that pay interest before capital keep the balance monotone and unit-sensitive once the payment exceeds interest. Validation should warn when a product's solve target depends on a levy or rebate with a discontinuity.
4. **JSON representation.** Each builder has a serde representation that expands deterministically. Saved products keep the declaration, not the expansion, so hand-edited JSON cannot drift from the generated triggers. The generated names are part of the stable output, because history refers to them by type.
5. **Naming.** Generated names use a `:` separator. `check_names` (`src/model.rs:631–689`) enforces uniqueness only, not characters, so a hand-defined type named `collect:due_vat` would collide. Options: reserve `:` for generated names, which breaks products that already use it in names (unlikely, but this must be checked against the catalogue and known users); or detect collisions at compile time and report them. Prefer reservation, announced in the changelog.

## 6. Proposed sequence

| Step | Content | Depends on | Effort (estimate) | Saved-format change |
|---|---|---|---|---|
| 1 | F1 derived values plus the invariant check | | 3–5 days | No |
| 2 | F3 A day-count functions · F4 levies | | 4–6 days | No |
| 3 | F2 allocation builder plus the property test | F1 for residual and invariants | 5–8 days | No |
| 4 | F3 B accrual builder | F3 A | 5–7 days | No |
| 5 | F6 A documented aging pattern · F6 B FIFO DPD helper | F1, F2 | 5–7 days | No |
| 6 | F5 expected schedule and variance API | F1, F2, TR-104 snapshot | 4–6 days | Snapshot type only |
| 7 | F6 C obligation ledger | Posting origin (TR-001 phase 2), named state (TR-003) | 3–5 weeks | Yes |
| 8 | F7 B edge-triggered events | F6 C | 1–2 weeks | Yes |

Steps 1–6 fit a 0.5 release with no change to `AccountState`. Steps 7–8 belong with the saved-format redesign.

## 7. Acceptance suite

One reference lease, built twice: by hand on 0.4.0 and with the primitives. Both versions must produce identical postings. Scenarios:

1. Origination solve with a fixed residual. The expected schedule has every component on every due date.
2. On-time payments. Actual equals expected, with zero variance.
3. A short payment. Allocation follows the waterfall order, arrears interest accrues on overdue capital, and one band ages.
4. A missed payment for three cycles, then a partial cure. Bands, FIFO DPD and component-by-age match independent calculations.
5. A back-valued late payment. Arrears interest and bands are corrected by adjustment postings, and frozen billing is unchanged.
6. A hardship plan from a date that changes the allocation order. A payment before the date uses the old order.
7. A VAT rate change from a date. Invoiced tax before the date is unchanged.
8. Conservation and band-sum property tests over random payment sequences.

The suite should be compile-checked as an example in `PRODUCTS.md` and should include independent cash-flow assertions, not only engine self-consistency.

## 8. Open questions

1. **Allocation granularity.** Should each bucket produce its own posting (as now and in F2 option A), or should a single multi-position posting be allowed? Separate postings make the audit and variance simpler. A single posting is closer to how a GL records it.
2. **Default allocation order for F6 C.** Oldest-first then by component, or by component then oldest-first? Both are common, and regulators differ.
3. **Invoice-level rounding of levies.** Is per-posting rounding acceptable for target products, or is a billing-group concept needed?
4. **Where DPD lives before F6 C.** Is a host helper acceptable for IFRS 9 staging, or do rules need DPD inside expressions sooner? If they do, F6 C moves up and drags the named-state work with it.
5. **Pro-rata allocation.** Is there a target product that needs it in 0.5?
6. **Rejecting overpayments.** Is `Residual::Reject` needed in 0.5? If so, it forces a decision on forecast admission (TR-006), or moves F2 to option B.
