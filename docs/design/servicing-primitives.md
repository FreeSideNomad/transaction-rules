# Servicing primitives: requirements and solution options

**Status:** parked · **Date:** 2026-12-21 · **Baseline:** transaction-rules 0.4.0 plus the TR-001 guard (`4d06424`)

> **Parked, 2026-12-21: no capability gap.** After the simplifications in section 10, almost every item makes something the engine can already do shorter or safer to write, rather than adding capability. Waterfalls, levies, accrual and capitalisation, aging bands, expected schedules, delinquency fees reversed on cure, and average-balance tiers can all be built with 0.4.0 products, and the host can compute expected versus actual and exact days past due from stored postings. The only genuinely new capabilities are exact days past due or age by lot inside a formula, whole-period rules with a mid-period rate change, and bounded live state through period checkpoints. None has a product that needs it, and the size of daily snapshots has not been measured as a problem.
>
> **Reopen when** a hand-built product shows real friction, such as mirror positions drifting or an error-prone waterfall (build the section 11 priority 0 reference lease first to find out); a product rule needs exact days past due inside a formula; or snapshot storage becomes a measured cost. Until then, effort goes to the 0.4.0 review's correctness findings (TR-002, TR-003, TR-006, TR-008). Sections 10–12 record the simplifications, plan and decisions that apply if the note is reopened.
>
> **Packaging decided, 2026-12-21.** Product builders and helper functions do not go into transaction-rules. They go into a separate crate, `transaction-rules-builders`, in its own directory and git repository, with Apache Fineract's published loan scenarios as the parity target. See section 13, which overrides earlier sections where they differ. All three existing crates may get new versions where that simplifies the builders (13.6), so an engine item is reopened when a builder needs it. The others stay parked.

This note covers loan and lease servicing beyond the solved instalment: principal and interest splits, payment waterfalls, tax, arrears interest, age of debt, expected versus actual schedules, and how much state a live account keeps (checkpoints and period calculations). It records what is needed, what the engine does today, and the options for each new primitive, with a recommendation and a proposed order. It builds on the [0.4.0 review](../../review-0.4.0/EXECUTIVE_SUMMARY.md), especially TR-001, TR-002, TR-003, TR-006, TR-104, TR-107 and TR-108 in its [findings register](../../review-0.4.0/FINDINGS.md).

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
| R14 | **Bounded live state.** A live account keeps only what back-dating within its configured window needs, for example 3 months. Earlier periods survive only as checkpoint summaries | MUST | State size does not grow with account age. A back-dated posting anywhere in the window gives the same postings as with daily snapshots |
| R15 | **Period calculations.** Interest and similar charges can be calculated at period close from the period's day-end balances and posted as one capitalisation, without daily postings | SHOULD | A period calculation and a daily running total agree to the cent for a rule that can be built up day by day. A rule that needs the whole period (for example a tier chosen by the average balance) is expressible |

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
| N9 | **Replay determinism for collections.** A formula evaluated on day *t* sees the same data in the original run and in any replay through *t*. Every collection a formula reads must therefore be derivable from the latest checkpoint at or before the replay start, plus the history after it | A formula over each collection kind gives identical results with daily snapshots and with monthly checkpoints |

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
| R14 | One snapshot per day for the open day and the `max_back_value_days` before it (`src/live.rs:296–305`, `src/state.rs:53–54`). Back-dating restores the snapshot of exactly the value date (`src/live.rs:561–566`) | State grows with the window: about 92 snapshots for 3 months. No period checkpoints |
| R15 | An internal, maximum-precision accrual type adds to a running-total position daily without producing stored postings. A month-end posting capitalises it | Works for rules that can be built up day by day. No access to the period's day-end balances for whole-period rules |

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
- **`mode`** chooses how the amount is computed (F8): `Accumulate` keeps a daily running total in an internal, maximum-precision position and rounds once at settlement. `PeriodCalculation(expr)` evaluates one formula over `period.days` at settlement. `Accumulate` is the default.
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
- **Retention (F8).** Open lots are kept whatever their age, because a two-year-old unpaid lot is still owed. Closed lots are dropped once they are older than the back-value window, since only a back-dated posting within the window can reopen them. The open lots are part of every checkpoint.
- **Effort:** A is covered by F1 and F2 plus about 2 days of documentation and tests, B about 3–5 days, and C about 3–5 weeks.

### F7 · Delinquency events (R13)

| Option | Description | For | Against |
|---|---|---|---|
| **A. Schedule-polled checks** | Daily scheduled transaction with a conditional amount, as today | Works now | Level-triggered, so "once per episode" needs flag positions |
| **B. Edge-triggered conditions** | `on_condition(expr, once_per: Episode, post: type)` fires when a predicate becomes true. It resets when the predicate becomes false | Natural for 30 or 90 DPD rules | Replay must reverse events that a back-valued cure removes. Episode state is new state |

**Recommendation:** defer B until after F6 C. Until then, document A with a flag-position pattern.

### F8 · Retention, checkpoints and period calculations (R14, R15; N3, N9)

**Today.** A live account keeps positions before start of day for the open day and each of the `max_back_value_days` before it (`src/live.rs:296–305`). Back-dating to day *v* restores the snapshot of exactly *v* (`src/live.rs:561–566`), then replays to the open day using the stored postings the host passes as `history` (`GUIDE.md:666–679`). Postings of internal types are never returned (`GUIDE.md:660–665`), so a daily accrual can already live in one position with no stored postings. What doesn't scale is the snapshots: one per day in the window.

#### F8.1 Checkpoint policy

| Option | Description | For | Against |
|---|---|---|---|
| **A. Daily snapshots** | As today | Replay starts exactly at *v* | State grows with the window: about 92 position vectors for 3 months |
| **B. Period checkpoints** | Keep a checkpoint at the start of each period (for example each month start) within the window, plus the open day. Back-dating to *v* restores the latest checkpoint at or before *v* and replays from there, inserting the new posting at *v* | About 4 checkpoints for 3 months. Matches month-end close. Gives period calculations a natural start | Replay covers up to one extra period, about 123 days instead of 92 for 3 months, which is still microseconds per account. The host must pass history from the checkpoint, not from *v* |
| **C. Hybrid** | Period checkpoints, plus daily snapshots in the open period only | Short replay for same-month corrections | Two retention rules to explain and test |

**Recommendation: B**, with the period given by a schedule (calendar month, statement cycle or anniversary), so checkpoints line up with closes. Changes needed:
- `replay_snapshot` must look for the latest checkpoint at or before *v* instead of an exact date.
- `trim_snapshots` must keep period starts instead of every day.
- `check_replay_window` stays as it is.
- A missing checkpoint must be reported as a storage-integrity error (TR-008).

While checkpoints hold only positions, this is **not a saved-format change**: `AccountState.snapshots` keeps its type and simply holds fewer entries. **Effort:** about 3–5 days, plus equivalence tests against daily snapshots.

#### F8.2 What a checkpoint must contain

A checkpoint must hold everything a replay needs to rebuild the state on later days (N9):

| State | Today in the snapshot? | With F8 |
|---|---|---|
| Positions, including internal running totals such as `accrued` | Yes | Yes |
| Rolling summaries (F8.3) | n/a | **Yes**, or replay would see today's summaries on past dates |
| Open obligation lots (F6 C) | n/a | **Yes**, for the same reason |
| Day-end balances of the current period (F8.4) | n/a | No. Rebuilt by replay from the period's checkpoint |

Snapshotting summaries and lots turns a snapshot from `Vec<Decimal>` into a structured record. That **is** a saved-format change, so F8.3 and F6 C ship with the named-state work (TR-003), and F8.1 does not have to wait for it.

#### F8.3 Rolling summaries

Facts about past periods that rules still need, such as "payments missed in the last 24 months", "the lowest balance in each of the last 12 months" or "the average balance last quarter", can't be recomputed from postings the engine no longer holds. They are carried forward instead:

```rust
p.add_summary(Summary {
    name: "months".into(),
    period: "month_end".into(),          // schedule that closes a period
    retain: 24,                           // ring length; oldest entry dropped at each close
    fields: vec![
        ("end_balance".into(),  "account.balance".into()),              // value at close
        ("min_balance".into(),  "account.min_balance_this_period".into()),
        ("missed".into(),       "account.due_capital > 0 ? 1 : 0".into()),
    ],
});
// read with lambdas (8.2): summaries.months.where(m -> m.missed == 1).count()
```

- **Values at close** are evaluated once, when the period closes.
- **Within-period aggregates** (minimum, maximum, sum) come from running-total positions, which already work with internal types and `.set(...)`.
- **The ring** is bounded by `retain` and stored in each checkpoint.
- **Effort:** about 1–2 weeks after named state.

#### F8.4 Period calculations

| Option | Description | For | Against |
|---|---|---|---|
| **A. Daily running total (works today)** | An internal, maximum-precision type adds `balance × rate / basis` to `accrued` each day. One real posting capitalises `round(accrued, 2)` at period close | One position of state. Rates and tiers can change on any day. Replay rebuilds it exactly | Can only express rules that can be built up day by day |
| **B. Period formula over `period.days`** | At close, one formula iterates the day-end balances since the period's checkpoint: `period.days.sum(d -> d.balance('principal') * accountType.interest.get_rate(d.date, d.balance('principal')) / days_in_year(d.date))` | Expresses rules that need the whole period: a tier chosen by the average balance, percentile rules, conditions judged over the whole period | Needs the day-end rows: either up to 31 rows kept in live state, or rebuilt at close by replaying from the checkpoint with host history |
| **C. Both** | A as the default, B only for rules that need it | Small state by default. Full expressiveness where justified | Two modes to document |

**Recommendation: C.** Sums, minimums, maximums and counts can all be built up with A using a few running-total positions. B is needed only when a day's charge depends on something known only at period end. For B, prefer **rebuilding at close** over storing rows: it keeps state bounded and reuses the replay path from F8.1. Close then needs the period's history from the host, exactly as back-dating does.

**Forecast and live must agree.** A forecast walks every day, so it could expose more days than live can. `period.days` must cover only the current period in both modes, or products would behave differently between them (the drift recorded as TR-006).

**Rounding** happens once, at settlement, in both A and B. That differs from rounding every day's accrual. The choice is contractual, so the builder states it (F3).

**Back-dating into a closed period** recomputes that period's charge. If the capitalisation type is recomputed (not frozen), replay emits an **interest adjustment posting** for the difference, which is the usual banking presentation. If it is frozen, the closed period stays as posted. Both work today. Each product must choose explicitly. Frozen types fall under the TR-001 rule.

**Effort:** A is documentation and an F3 builder mode. B takes about 1 week after lambdas (8.2) and F8.1.

## 5. Cross-cutting decisions

1. **Frozen or re-derived.** Billing of contractual items (rental, fees, tax on them) is typically frozen, because invoices are not reissued. Accrual-driven items (arrears interest, band rolls, allocation) are typically re-derived, so a back-valued payment corrects them (R7, N3). Builders should default accordingly and document the choice. Generated types must keep the TR-001 rule: a frozen type shared with the instalment must use the instalment's timing.
2. **Forecast admission (TR-006).** Expected schedules use engine-generated payments, so they are unaffected. Expected-versus-actual must filter internal postings, as the F5 API does.
3. **Solver domain (TR-002).** Waterfalls that pay interest before capital keep the balance monotone and unit-sensitive once the payment exceeds interest. Validation should warn when a product's solve target depends on a levy or rebate with a discontinuity.
4. **JSON representation** (superseded by section 13.3: the product JSON holds the expansion). Each builder has a serde representation that expands deterministically. Saved products keep the declaration, not the expansion, so hand-edited JSON cannot drift from the generated triggers. The generated names and their order are part of the stable output: stored postings refer to a transaction type by index (`src/model.rs:597`), and the shape hash covers the names and order of positions and transaction types (`src/state.rs:310–339`).
5. **Naming.** Generated names use a `:` separator. `check_names` (`src/model.rs:631–689`) enforces uniqueness only, not characters, so a hand-defined type named `collect:due_vat` would collide. Options: reserve `:` for generated names, which breaks products that already use it in names (unlikely, but this must be checked against the catalogue and known users); or detect collisions at compile time and report them. Prefer reservation, announced in the changelog.
6. **Retention invariant (N9).** Every collection or summary a formula can read declares its extent (8.2). A new primitive that keeps derived state must also say where that state lives at a checkpoint (F8.2).

## 6. Proposed sequence

Superseded by sections 11 and 13. Kept for the original estimates.

| Step | Content | Depends on | Effort (estimate) | Saved-format change |
|---|---|---|---|---|
| 1 | F1 derived values plus the invariant check | | 3–5 days | No |
| 2 | F3 A day-count functions · F4 levies | | 4–6 days | No |
| 3 | F2 allocation builder plus the property test | F1 for residual and invariants | 5–8 days | No |
| 4 | F3 B accrual builder | F3 A | 5–7 days | No |
| 5 | F6 A documented aging pattern · F6 B FIFO DPD helper | F1, F2 | 5–7 days | No |
| 6 | F5 expected schedule and variance API | F1, F2, TR-104 snapshot | 4–6 days | Snapshot type only |
| 7 | F8.1 period checkpoints, with replay from the latest checkpoint | | 3–5 days | No: fewer snapshots, same type |
| 8 | F8.4 B period formulas over `period.days`, rebuilt at close | F8.1, safe-expr lambdas (8.2) | About 1 week | No |
| 9 | F6 C obligation ledger · F8.2 structured checkpoints · F8.3 rolling summaries | Posting origin (TR-001 phase 2), named state (TR-003) | 4–7 weeks | Yes |
| 10 | F7 B edge-triggered events | F6 C | 1–2 weeks | Yes |

Steps 1–8 fit a 0.5 release with no change to `AccountState`, with step 8 waiting for safe-expr 0.3. Steps 9–10 belong with the saved-format redesign. Structured checkpoints, summaries and the obligation ledger are one design, because all three decide what a checkpoint holds.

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
9. A back-dated payment 10 weeks before the open day, under 3-month retention. Period checkpoints produce exactly the postings that daily snapshots produce (N9).
10. Month-end interest by daily running total and by a period formula. The two agree to the cent for a rule that can be built up day by day. A tier chosen by the average balance is computed only by the period formula, and matches an independent calculation.
11. A back-dated posting into a closed month. A recomputed capitalisation type emits an interest adjustment posting. A frozen one leaves the month unchanged.
12. Rolling summaries across a replay that starts in an earlier period. Summary-based rules give the same results as in the original run.

The suite should be compile-checked as an example in `PRODUCTS.md` and should include independent cash-flow assertions, not only engine self-consistency.

## 8. Expression language changes (safe-expr)

Product formulas are compiled by [safe-expr](https://github.com/FreeSideNomad/safe-expr) 0.2. Its design goals are: no assignment, loops or I/O; names resolved to slots at compile time; evaluation as an immutable tree walk of about 55 ns for a typical accrual formula. The figure is from its README. This section lists the language changes that would support the features above. Lambdas get the most space, because they are the only change that alters the language's safety and cost model.

### 8.1 Smaller changes

| Change | Why | Supports | Effort |
|---|---|---|---|
| **Rounding modes**, e.g. `round(x, dp, 'half_up')` | `round` only rounds half to even (safe-expr `src/functions.rs:99–106`). Tax and invoice rounding is often half away from zero | F4 levies | Small. `rust_decimal` already provides the strategies |
| **Named expressions**, e.g. `env.define("total_due", "...")` | One definition compiled once and read like a variable. Removes repeated sums | F1 (the engine still makes them solve targets) | Small to medium |
| **Type checking at compile time** | Today only unknown names and argument counts fail at compile. Type mismatches such as `expected number, got date` surface at evaluation, possibly years into a forecast | All generated formulas, and lambdas (8.2) | Medium |
| **Labelled error locations** | Errors carry a byte offset. A caller-supplied label (rule, field) would make them actionable | TR-103 | Small |

Finance conventions such as day counts stay in transaction-rules. They are registered through the existing function hook (`Environment::function`, safe-expr `src/program.rs:54`), which keeps safe-expr domain-neutral.

### 8.2 Lambdas over host collections

**What they are for.** A predicate in a filter is the obvious use, but lambdas are a general way to compute over a host-supplied collection without a dedicated method for every question. Examples, written in the syntax proposed below:

| Need | Expression |
|---|---|
| Overdue capital older than 30 days (F6 C) | `obligations.where(o -> o.component == 'capital' && o.due_date < value_date - days(30)).sum(o -> o.remaining)` |
| Exact days past due (R9) | `value_date - obligations.where(o -> o.remaining > 0).min(o -> o.due_date, value_date)` |
| Remaining scheduled payments for a payoff quote | `instalments.where(i -> i.date > value_date).sum(i -> i.amount)` |
| Number of instalments in a window | `instalments.count(i -> i.date >= account.review_date && i.date <= value_date)` |
| A custom blended rate over tiers | `accountType.interest.tiers(value_date).sum(t -> max(0, min(account.balance, t.to) - t.from) * t.rate)` |
| Total due without a derived value, if positions carry tags | `positions.where(p -> p.tag == 'due').sum(p -> p.balance)` |
| Interest at month end with the tier chosen by the average balance (F8.4) | `period.days.sum(d -> d.balance('principal') * accountType.interest.get_rate(d.date, period.days.sum(x -> x.balance('principal')) / period.days.count())) / 365` |
| Missed payments in the last 12 months (F8.3) | `summaries.months.where(m -> m.end_date > value_date - months(12)).sum(m -> m.missed)` |

Iteration answers "how much", "how many", "the earliest" and "is there any" over data the engine already holds. Fixed methods cover the same queries only one at a time, and each new question needs an engine release.

**Option A: fixed host methods (no language change).** Expose `obligations.overdue('capital', 31)`, `obligations.days_past_due()` and similar.
- *For:* constant evaluation cost per method, typed by construction, no change to safe-expr.
- *Against:* every new question needs engine code. Product owners can't combine conditions, for example overdue *and* capital *and* billed after a restructure date.

**Option B: restricted lambdas as arguments to built-in collection operators (recommended).** Lambdas exist only as arguments to a fixed set of operators on host-supplied collections. A lambda is never a value: it can't be stored, returned or passed to a host function.

| Operator | Lambda returns | Result | Empty collection |
|---|---|---|---|
| `c.where(x -> bool)` | bool | a filtered view (chainable, not materialised) | an empty view |
| `c.sum(x -> number)` | number | exact decimal sum, an error on overflow | `0` |
| `c.count()` and `c.count(x -> bool)` | bool | number | `0` |
| `c.any(x -> bool)`, `c.all(x -> bool)` | bool | bool, short-circuit | `false` and `true` |
| `c.min(x -> v, default)`, `c.max(x -> v, default)` | number or date | the extreme value | `default`. The language has no null, so a default is required |
| `c.first(x -> v, default)`, `c.last(x -> v, default)` | any | the value for the first or last element in host order | `default` |
| `c.fold(init, (acc, x) -> v)` *(optional, see below)* | the type of `init` | an accumulated value | `init` |

**Option C: first-class lambdas and list values.** `Value::List`, `map` and `filter` returning lists, and lambdas as values.
- *For:* the most expressive option.
- *Against:* each step allocates, intermediate lists have unbounded size, and higher-order functions and closures need much richer typing. Formulas become small programs, which works against the crate's purpose.
- **Rejected.**

#### Design of option B

1. **Syntax.** `x -> expr` for one parameter and `(acc, x) -> expr` for `fold`. `->` is currently a syntax error, because `-` is followed by a `>` that cannot start an operand. So no valid 0.2 expression changes meaning, and the change is additive. An implicit `it` parameter is simpler to write but ambiguous in nested lambdas, so it is not proposed.
2. **Collections come only from the host.** A namespace declares a collection with an **element schema**: named fields, each with a reader `Fn(&E) -> Value` and, once compile-time typing exists (8.1), a type. The language cannot construct a collection, with no ranges and no literals. Iteration is therefore always bounded by data the host already holds, and nothing like `while` can be written.
3. **Compile-time resolution.** A lambda parameter opens a scope. `o.due_date` resolves at compile time against the element schema to a slot, like existing readers (safe-expr `src/program.rs:113–125` and `src/namespace.rs:7–11`). Outer names such as `account.*` and `value_date` stay readable inside the body as ordinary context readers. Captures are read-only because nothing can be assigned. An unknown element field is a compile error.
4. **Evaluation.** One new node kind: a collection operator with a source, an operator, a compiled body and a local slot. The host supplies a callback-style iterator, `Fn(&C, &mut dyn FnMut(&dyn Any) -> ControlFlow)`. The evaluator binds each element into a frame slot, evaluates the body, and folds the result without allocating. `where` composes as a predicate wrapped around the downstream operator, so filtered views are never materialised. `any`, `all` and `first` stop early.
5. **Limits** (in the same style as the existing ones, safe-expr `src/parse.rs:7–11`):
   - lambda nesting depth of at most 2, for example lots within components;
   - an **element-visit budget** per evaluation, configurable per environment (default 100,000) and counted across nested iterations, failing with `evaluation budget exceeded`;
   - existing source-length and tree-height limits apply to lambda bodies as well.
6. **Determinism.** Iteration order is the host's documented order: due date then component for obligations, date order for `period.days` and the summary rings. Decimal sums don't depend on order, except where overflow occurs, which is an error in either order. `first`, `last`, and ties in `min` and `max` depend on order, so the host must document it.
7. **Declared extent.** Every collection declares where its data comes from: *terms*, *current period*, *retained ring of N* or *open items* (see the table below). A collection with no declared extent can't be registered. The compiler can then refuse a formula that couldn't be replayed correctly under the product's retention, for example a summary window longer than the ring retains (N9, F8).
8. **`fold` is optional.** It is what makes the language general, for example a running remainder for a custom waterfall. It is also the one operator whose body can grow a value at every step: a fold over dates or periods stays bounded, but a numeric accumulator can overflow. Ship without `fold` first. Add it if a concrete product needs it, together with compile-time typing so that `init` and the body have to agree.

#### Engine requirements for exposing collections

| Collection | Element fields | Extent | Size bound | Constraint |
|---|---|---|---|---|
| `instalments` | `date`, `amount`, `fixed` | Terms | Number of slots | Recomputed from terms, so retention doesn't affect it. Available in forecast and live |
| `accountType.<rate>.tiers(date)` | `from`, `to`, `rate` | Terms | Number of tiers | Pure and value-dated |
| `positions` | `name`, `tag`, `balance` | Current state | Number of positions | Needs a tag on each position definition. This changes the product, but not saved state |
| `period.days` | `date`, `balance(name)` | Current period | 31 | Rebuilt from the period's checkpoint (F8.4). Same extent in forecast and live |
| `summaries.<name>` | `end_date` plus the declared fields | Retained ring | `retain` | Stored in every checkpoint (F8.2, F8.3) |
| `obligations` | `due_date`, `component`, `amount`, `remaining` | Open items, plus closed lots within the window | Open lots | Only after F6 C. Stored in every checkpoint |

**Postings are deliberately not a collection.** A live account doesn't keep posting history: the host holds it, and the engine sees only untaken postings and whatever the host passes in for replay. A formula over postings would give different results in the original run and in a replay from a checkpoint (N9). Reading untaken postings would also interact with pending freshness, as the 0.3.0 B5 fix showed (`src/account.rs:183,376`). History-derived facts reach formulas only through structures that checkpoints carry: running-total positions, summaries and obligations.

**What lambdas do not replace.** They make *queries* expressive. They don't change what a formula *produces*: still one value per posting. So the waterfall (F2) still needs one posting per bucket, and conservation still needs a mechanism that spans postings. Lambdas also don't remove the need for state: days past due inside a formula still needs the obligation ledger (F6 C) to iterate over. The main gains are composable F6 C and F7 conditions, payoff and arrears queries, and custom tier logic without new engine methods.

**Cost model change.** Today a formula's cost is roughly constant. With lambdas it depends on the size of the data, and it is paid on every evaluation. Declared extents keep every collection small: at most 31 days, a ring of `retain` entries, or the open lots. A daily accrual over *n* obligations still costs *n* element visits per day of the forecast, and back-valuation replays repeat it. The budget bounds the worst case, but product guidance should keep iteration out of daily formulas where a running-total position would do, and prefer period formulas (F8.4) that run once per close. Benchmarks for F6 C should cover a 30-year daily run with a realistic number of lots.

**Effort.** In safe-expr: lexer and parser about 2 days, scopes and the element schema in the compiler about 4–6 days, evaluator and budget about 3 days, plus fuzz targets added to the existing `compile_eval` target and language reference examples. In total roughly 2–3 weeks, without `fold`. Each collection in transaction-rules takes another 2–4 days. This can ship as safe-expr 0.3, an additive minor release, ahead of transaction-rules 0.5.

**Recommended order:**

1. Rounding modes.
2. Labelled error locations.
3. Named expressions.
4. Compile-time typing.
5. Lambdas without `fold`, first over `instalments` and rate tiers.
6. `period.days` and `summaries` with F8.
7. `obligations` once F6 C lands.
8. `fold` only on demand.

Compile-time typing comes before lambdas because element schemas give it more to check, and lambda bodies are where type errors would otherwise surface late.

## 9. Open questions

1. **Allocation granularity.** Should each bucket produce its own posting (as now and in F2 option A), or should a single multi-position posting be allowed? Separate postings make the audit and variance simpler. A single posting is closer to how a GL records it.
2. **Default allocation order for F6 C.** Oldest-first then by component, or by component then oldest-first? Both are common, and regulators differ.
3. **Invoice-level rounding of levies.** Is per-posting rounding acceptable for target products, or is a billing-group concept needed?
4. **Where DPD lives before F6 C.** Is a host helper acceptable for IFRS 9 staging, or do rules need DPD inside expressions sooner? If they do, F6 C moves up and drags the named-state work with it.
5. **Pro-rata allocation.** Is there a target product that needs it in 0.5?
6. **Rejecting overpayments.** Is `Residual::Reject` needed in 0.5? If so, it forces a decision on forecast admission (TR-006), or moves F2 to option B.
7. **Lambda syntax.** Method-chained operators (`c.where(...).sum(...)`), as proposed, or function form (`sum(c, x -> ..., x -> ...)`)? Chaining reads better and composes `where`. Function form fits the existing built-ins table.
8. **`fold`.** Is there a concrete product that needs a running accumulator inside a formula, as opposed to the declarative waterfall (F2)? If not, leave it out.
9. **Checkpoint period.** Calendar month, statement cycle or anniversary? Statement cycles suit cards. Calendar months suit GL close. One schedule per product, or a runtime default?
10. **Visit budget.** Is a single per-evaluation budget enough, or does replay need a per-day or per-account budget so one heavy product cannot dominate a portfolio run?
11. **Closed-period default.** When a back-dated posting reaches a closed period, should builder-generated capitalisation be recomputed (emitting an adjustment) or frozen by default?
12. **Rebuilding `period.days` at close.** Rebuilding needs the period's history from the host at every close, not only when back-dating. Is that acceptable for the batch close, or should live state keep up to 31 day-end rows instead?
13. **Summary retention.** What `retain` do target products need (12, 24 or 36 months), and does any rule need a summary older than the longest ring, which would push it to the host?

## 10. Proposed simplifications

The proposal has eight features, four checkpoint sub-features and five language changes. Several overlap, and some repeat what the engine or safe-expr already does. The cuts below keep every MUST requirement. Each says what it still satisfies and what is lost.

### 10.1 Things the engine or safe-expr already does

| # | Proposal item | What already exists | Simplification | What is lost |
|---|---|---|---|---|
| S1 | Named expressions in safe-expr (8.1), as the basis for F1 | A namespace reader is any `Fn(&C) -> Result<Value>` (safe-expr `src/namespace.rs:7`). The engine builds `account.*` from its own namespace (`src/namespaces.rs:104–126`) and compiles every product formula in one place (`src/expressions.rs:29–50`). A derived-value reader can evaluate another compiled `Program` against the same `AccountCore` | Implement F1 entirely in transaction-rules. Drop named expressions from safe-expr | Named expressions for other safe-expr hosts. None of the MUSTs need them |
| S2 | Custom blended rate over tiers (8.2 example) and the `accountType.<rate>.tiers(date)` collection | `get_fee(date, from, to)` already charges each part of a band at its own tier's rate (`src/model.rs:123–152`), so the example equals `accountType.interest.get_fee(value_date, 0, account.balance)` | Drop the `tiers` collection | Tier logic other than "each band at its own rate". No catalogue product needs it |
| S3 | `positions` collection with tags (8.2) | Derived values (F1) give `account.total_due` | Drop tags and the `positions` collection | Ad hoc sums over tags without declaring a derived value |
| S4 | Day-count functions (F3 A) for daily accrual | Daily Act/365F is `/ 365`, Act/360 is `/ 360` and daily Act/Act (ISDA) is `/ days_in_year(value_date)`, all expressible today (safe-expr `LANGUAGE.md`, built-in functions) | F3 A shrinks to one function, `year_fraction(convention, from, to)`, registered by the builders crate (13.2), needed for the 30/360 family and multi-day fractions | Nothing |
| S5 | Labelled error locations in safe-expr (8.1) | Errors already carry the byte offset in the message. The engine already prefixes the source text (`src/expressions.rs:39–41`) and knows which rule it is compiling | Do TR-103 in the engine. Drop the safe-expr item | Nothing for this engine |
| S6 | F7 B edge-triggered events | A non-frozen scheduled fee is recomputed by replay, and the engine emits an adjustment wherever its total changes (`GUIDE.md:672–676`). A flag position set by the fee's own trigger gives "once per episode", and a back-valued cure removes the fee through an adjustment | Drop F7 B. Document option A, which meets R13's acceptance condition | A shorter declaration. Option A still needs DPD or bands inside the engine |
| S7 | `assert_equal` product invariant (F1) | `AccountTypeRuntime::evaluate` (`src/runtime.rs:1150`) evaluates any formula against an account | Check band-sum and conservation in the acceptance tests by evaluating after each posting. No product-level invariant | A debug-build check inside production products |

### 10.2 Overlaps to merge

| # | Overlap | Merge | Requirement still met | What is lost |
|---|---|---|---|---|
| M1 | F2, F3 B and F4 are three builders with the same shape: a declaration that expands to types, triggers and scheduled transactions | One expansion pass, run by the builders crate before the product reaches the engine (13.3) and shared by all builders, with one set of rules for naming, collision checks, frozen inference and ordering. Builders **never generate positions**: the author declares them and the builder refers to them by name. Generated types are appended after hand-declared ones, in declaration order | R1, R3, R5, R6, R7, N1, N7. Builders that never add positions cannot reorder `AccountState.positions`, which is positional (TR-003, `src/state.rs:32`) | Fully self-contained builders. The author lists a few positions |
| M2 | F5 `expected_vs_actual` and F6 B FIFO DPD both match billed or expected amounts against allocation postings by due date | One host-side helper, `reconcile(product, expected, actual, on)`, returning per due date and component: expected, billed, paid, outstanding, days past due and age band | R8 (as a report), R9, R12. `valuation_difference` groups by value date and type (`src/diff.rs:32–45`), so on its own it books a late payment against its payment date, not its due date | Nothing. It replaces two APIs with one |
| M3 | F2 residual policies `Keep` and `To(position)` | A waterfall is an ordered list of buckets, each with an optional cap (default: the bucket's own balance). `Keep` is no final bucket. `To(position)` is a final bucket with no cap | R3 | Nothing |
| M4 | F2 reordering through a new `RuleBody::Allocation` | Name generated triggers by slot (`<allocation>:1`, `:2` …) and generated types by bucket. A host helper turns a new order into one `RuleAction::Replace(RuleBody::Trigger)` per slot. A replacement keeps the product trigger's position in the chain (`src/plan.rs:660–700`) | R4 | One account rule per slot instead of one per allocation. The gain: `AccountState.rules` is saved (`src/state.rs:42`), so a new `RuleBody` variant would be a saved-format addition, which section 6 step 3 does not count |
| M5 | F6 A bands and F6 B helper both report age bands | Bands come from the M2 helper by default. F6 A (band positions plus a second allocation) remains a documented pattern only for products whose rules must read bands before F6 C | R8 | In-engine band reads by default |
| M6 | F6 C obligations and F8.3 summaries | Already one design in the note. Additionally, defer both until a product rule needs them inside the engine | R9 is met by M2 (SHOULD). R13 by S6 with bands | Exact DPD inside formulas until then |

### 10.3 Options to drop or defer

| # | Item | Decision | Why it is safe | What is lost |
|---|---|---|---|---|
| D1 | F8.4 B period formulas, and the `period.days` collection | Defer | The note's flagship case, a tier chosen by the average balance, is expressible with running totals: accumulate `Σ balance / days_in_year(d)` and `Σ balance` and count the days, then at close `round(accountType.interest.get_rate(value_date, account.sum_balance / account.days) * account.sum_year_fraction, 2)`. This is exact while the rate table does not change within the period. It also removes open question 12 | Rules where one day's charge depends on both a whole-period statistic and a day-varying parameter (for example a mid-period rate change), and percentile rules |
| D2 | F8.1 option C (hybrid) | Drop | Replay of up to one extra period is the only cost of B | Shorter replays for same-month corrections |
| D3 | F5 `PayInstalmentOnly` | Drop | It is `Custom("account.instalment_due")` | A named shortcut |
| D4 | F5 typed baseline through TR-104 | Drop the dependency | R11 (SHOULD) is met if the host stores the expected postings with the product version. `Transaction` is already serialisable (`src/model.rs:591–593`) | An engine-owned baseline type |
| D5 | Lambdas on the 0.5 critical path | Build lambdas in safe-expr in parallel, but expose collections in the engine only once a collection needs them | After S2, S3, D1 and M6, the only collection available before named state is `instalments` | Composable queries over instalments in 0.5, unless safe-expr 0.3 is ready in time |
| D6 | Compile-time typing as a gate for lambdas | Keep typing as a separate item. Lambdas check element types at evaluation like every other value, with types declared in element schemas so a later checker can use them | Same dynamic checking as all other formulas today | Earlier detection of type errors inside lambda bodies |
| D7 | `Residual::Reject`, pro-rata allocation, `fold`, F3 C | Defer, as the note suggests | No MUST needs them | As in the note |

### 10.4 Corrections to the plan's assumptions

- **Checkpoint before the window.** Back-dating may reach `open − max_back_value_days` (`src/live.rs:549–558`). The latest period start at or before that day is usually before the window, so `trim_snapshots` (`src/live.rs:302–305`) must keep the latest checkpoint at or before the window start, not only those within it.
- **Older engines.** `check_snapshots` accepts any strictly increasing dates (`src/state.rs:482–508`), so a 0.4 engine loads a state with sparse checkpoints and then refuses back-dating to a day without a snapshot (TR-008). The type does not change, but the upgrade is one-way.
- **Frozen capitalisation after a back-dated posting.** Replay restores the running total from the snapshot, recomputes the non-frozen accrual and reposts the frozen capitalisation from history (`GUIDE.md:666–679`; product 1, `PRODUCTS.md:77–92`). The difference therefore stays in `accrued` and is capitalised at the next close. "The closed period stays as posted" is true for the posting, but the correction is carried forward, not lost. This is derived from the guide and has not been tested.
- **`account:` prefix.** Account-added schedules are already referred to as `account:<name>` (`src/rules.rs:519`, `src/plan.rs:627`, `GUIDE.md:874`). A builder named `account` would generate names in that space.
- **Frozen levies.** A frozen type may trigger only frozen types (`src/model.rs:770–785`). A levy on frozen billing must itself be frozen, so the builder has to inherit frozen-ness from the base type.

### 10.5 Result

| Kept for 0.5 | Documented patterns only | After named state (TR-003) | On demand only |
|---|---|---|---|
| F8.1 B checkpoints. F1 derived values. Expansion layer with F2 (buckets), F4 levies, F3 A and F3 B (`Accumulate`). F5 expected schedule. M2 reconciliation helper | F6 A bands. F7 A events. F8.4 A period interest by running totals. Closed-period behaviour | Structured checkpoints, F6 C obligations, F8.3 summaries, collections for lambdas | F8.4 B, `Reject`, pro-rata, `fold`, F3 C, F7 B |

The "Kept for 0.5" column is now split by crate: checkpoints and derived values are engine work, and the rest belongs to `transaction-rules-builders` (13.2).

Nothing here waits for safe-expr any more: rounding modes shipped in safe-expr 0.3.0. transaction-rules still depends on 0.2 and has to upgrade before formulas can use them.

## 11. Implementation plan by priority

Effort figures are estimates, derived from the note's own figures and adjusted for the cuts in section 10. None is measured. Scenario numbers refer to section 7.

### 11.1 Engine and builders

Priorities 1, 2, 7 and 8 are engine work. Priorities 0 and 3–6 belong to `transaction-rules-builders`, except the TR-008 error in priority 0, which is engine work. Section 13.5 gives the order inside that crate.

| Priority | Item | Goal | Scope | Depends on | Effort (estimate) | Saved-format impact | Acceptance |
|---|---|---|---|---|---|---|---|
| 0 | Reference lease, hand-built | An oracle before any primitive exists | The section 7 lease built on 0.4.0 with independent cash-flow assertions. Also the TR-008 storage-integrity error, which F8.1 reports | None | 3–5 days | None | Scenarios 1–3, 7, by hand. Fixes the postings every later phase must reproduce |
| 1 | F8.1 period checkpoints | R14, the user's stated need | Product-declared checkpoint schedule. Replay from the latest checkpoint at or before *v*, for back-valued postings and account-rule changes (`src/live.rs:561–583`). Trim keeps the checkpoint at or before the window start. No schedule declared means daily snapshots, as today | 0 for the error variant | 4–7 days including equivalence tests | Same type, fewer entries. One-way: a 0.4 engine cannot back-date such a state | Scenario 9. Snapshot count bounded by the number of periods in the window. Back-dating to the first day of the window, where the checkpoint precedes it. A 0.4 state with daily snapshots loads and trims |
| 2 | F1 derived values | Remove mirror positions and repeated sums | `account.<name>` reader evaluating a compiled program. Cycle and name-clash checks. Solver target may be a derived value (`src/solver.rs:252–266` reads a position today) | None | 3–4 days | None. Public API: derived names join the `account.*` namespace | Scenario 1 solved against `total_due` with no mirror position. Cycle and clash refused at compile |
| 3 | Expansion layer, F2 allocation, F4 levy | R1, R3, R4, R5, N2 | One expansion pass (M1). Ordered buckets with caps (M3). Slot-named triggers and the reorder helper (M4). Levy with per-posting rounding and inherited frozen-ness. Collision checks including the `account` prefix | Rounding modes (safe-expr) or a bridging function | 7–10 days | None in state. Saved products hold the expansion (13.3). Generated names and order become part of history (hard to change later) | Scenarios 3, 6, 7, 8. Postings identical to the hand-built lease. Conservation property test |
| 4 | F3 A and B accrual | R6, R7, R15 for buildable rules | `year_fraction` registered by the builders crate. `add_accrual` in `Accumulate` mode only, generating an internal, maximum-precision accrual type. Settlement defaults per decision X1 | 3 | 6–9 days | None | Act/365F, Act/360 and 30/360 cases including a leap year. Scenarios 5 and 11. Scenario 10 in the form of D1: the average-balance tier computed with running totals matches an independent calculation |
| 5 | F5 expected schedule and reconciliation helper | R10, R11, R12, R9, R8 reporting | `expected_schedule(acc, PayAllDue \| Custom(expr))`. The M2 helper. Internal postings filtered (TR-006) | 2, 3 | 5–8 days | None. The host stores the baseline | Scenarios 1, 2, 3, 4 (FIFO DPD, partial cure) |
| 6 | Documented patterns | Cover the deferred options honestly | F6 A bands, F7 A events with a flag position, F8.4 A, closed-period choice. Compile-checked in `PRODUCTS.md` | 3, 4 | 3–4 days | None | Scenario 5 for bands. A 30-DPD fee reversed by a back-valued cure |
| 7 | Named state, then structured checkpoints, F6 C, F8.3 | Exact DPD and history-derived facts inside formulas | Posting origin (TR-001 phase 2) and named state (TR-003) first, then one checkpoint record holding positions, open lots and summary rings | TR-001 phase 2, TR-003, safe-expr lambdas for collections | 4–7 weeks after TR-003 | **Yes.** Hard to reverse | Scenarios 4 (in-engine), 9 with lots, 12 |
| 8 | Collections for lambdas | Composable queries | `instalments` first (possible as soon as safe-expr 0.3 ships), then `obligations` and `summaries` with phase 7 | safe-expr lambdas | 2–4 days each | None for `instalments`, phase 7 for the others | N9: each collection gives identical results with daily snapshots and with checkpoints |

### 11.2 safe-expr

**Done:** L1, L2 and L3 shipped in safe-expr 0.3.0 on 2026-12-21. The table is kept as the record of the plan.

| Priority | Item | Depends on | Effort (estimate) | Acceptance |
|---|---|---|---|---|
| L1 | Rounding modes as an optional third argument to `round` | None | 1 day | Half-even stays the default. Half-away-from-zero, down and up cases. Existing tests unchanged |
| L2 | Lambdas over host collections, option B without `fold` | None | 2–3 weeks (the note's estimate) | Language reference examples. Fuzz target. Budget error. Nesting limit. No valid 0.2 expression changes meaning |
| L3 | Compile-time typing | Better after L2, so element schemas are covered | Not estimated. The note says "medium". It needs a spike first | Type mismatches in literal-free formulas fail at compile, not at evaluation |

### 11.3 Ordering and parallelism

- **Critical path for 0.5:** 0 → 1 and 0 → 3 → 4, with 2 in parallel with 3, and 5 after 2 and 3. Phase 1 is independent of every primitive and is the highest-value item for live accounts, so it goes first.
- **Parallel tracks:** the builders crate and the engine phases are released separately. L2 has no engine consumer until phase 8.
- **Saved format:** phases 0–6 and 8 (`instalments`) change neither the `AccountState` type nor snapshots (N4). Phase 7 is the first saved-format change and ships with TR-003.
- **Release cut:** phases 1 and 2 make engine 0.5, if reopened. Phases 0 and 3–6 are releases of the builders crate. Phase 7 and the remaining collections belong with the saved-format redesign.

## 12. Decision record

Decisions marked **Hard to reverse** fix a saved format, stored history or a public API. "Note" means this document's recommendation in sections 4–9.

| ID | Question | Options considered | Decision | Pros | Cons | Rationale |
|---|---|---|---|---|---|---|
| Q1 | Allocation granularity | One posting per bucket. One multi-position posting | One posting per bucket. **Hard to reverse** (shape of stored history) | Matches triggers. Variance and audit by type. `parent` links show the split | A GL wanting one multi-leg entry groups by `parent` | Option A of F2 produces exactly this. A multi-position posting needs F2 option B, rejected below |
| Q2 | Default allocation order for F6 C | Oldest first, then component. Component first, then oldest | No default. Each product declares its policy | Jurisdiction-neutral (N6). No silent regulatory choice | One more required field | Both are common and regulators differ. A default would be a hidden policy |
| Q3 | Invoice-level rounding of levies | Per posting. Billing-group concept | Per posting only in 0.5 | No new concept | Invoice totals may differ by cents from a per-invoice tax line | Agrees with the note. No target product has asked for a billing group |
| Q4 | Where DPD lives before F6 C | Host helper. Move F6 C forward | Host helper (M2). Products whose rules need ageing use F6 A bands | Keeps the saved-format change with TR-003 | Rules cannot read exact DPD before phase 7 | IFRS 9 staging is a batch, host-side calculation over stored postings. Bringing F6 C forward would drag named state with it |
| Q5 | Pro-rata allocation in 0.5 | Yes. No | No | Smaller F2 | Syndicated and some card products wait | No target product is named |
| Q6 | `Residual::Reject` in 0.5 | Yes, forcing TR-006 or F2 option B. No | No. A product constraint, documented as live-only | Avoids forecast and live behaving differently | Forecasts accept what live rejects | Agrees with the note |
| Q7 | Lambda syntax | Method chain. Function form | Method chain. A chained call is legal only on a collection operator, and `where` only as the receiver of another operator. **Hard to reverse** (public language) | Reads naturally. Composes filters | Grammar change beyond `->`: calling a call result is a compile error today ("only functions and methods can be called", safe-expr `LANGUAGE.md`) | Additive, because every newly legal form is an error in 0.2. Treating a filtered view as compile-time only means no new value type |
| Q8 | `fold` | Ship. Leave out | Leave out | Element-visit cost stays linear and values stay bounded | No custom running accumulators | Agrees with the note. The waterfall is declarative (F2) |
| Q9 | Checkpoint period | Calendar month. Statement cycle. Anniversary. Product schedule or runtime default | A product schedule reference, normally the schedule that closes interest periods. No runtime default. Without one, daily snapshots as today | Checkpoints line up with closes. Cards use the statement cycle, GL products the month. Existing products unchanged (N7) | One more product field | A runtime default would change behaviour for existing products. The schedule mechanism already covers all three cases |
| Q10 | Visit budget scope | Per evaluation. Per day. Per account | Per evaluation, configurable, default 100,000 | Simple. Deterministic | No fairness across a portfolio | Portfolio scheduling is the host's job. The default is the note's figure and has no measured basis: review it with the F6 C benchmark |
| Q11 | Closed-period default for builder capitalisation | Recomputed with an adjustment. Frozen | Contractual interest capitalisation: frozen, with the correction carried into the next close (10.4). Arrears interest billing: recomputed, emitting an adjustment | Matches catalogue products 1 and 2. Meets R7's acceptance condition | Two defaults to document | Differs from the note, which left it open. R7 requires an adjustment for arrears interest. Contractual capitalisation follows cross-cutting decision 1. Phase 4 must test the carry-forward |
| Q12 | `period.days`: rebuild at close or store rows | Rebuild with host history. Store up to 31 rows | Defer F8.4 B (D1). If revived after named state, store the rows | No history fetch at every close | Up to 31 rows of state | Differs from the note. Rebuilding was preferred to avoid a saved-format change. After TR-003 that cost is gone, but fetching history for every account at every close remains |
| Q13 | Summary retention | 12, 24 or 36 months. Host-held | No summaries in 0.5. With F8.3, `retain` is declared per summary by the product, with no engine default. Facts older than the ring stay with the host | No invented default | Each product must size its rings | No target product has stated a window. The compiler check on declared extents (8.2 item 7) catches rules that outrun the ring |
| F1 | Derived values | Macros. Computed. Engine-maintained mirrors | Computed, implemented in the engine (S1). Names clashing with positions, properties or dates are refused. No `assert_equal` (S7). **Hard to reverse** (public API) | No saved state. Removes mirror positions. Solver can target it | Solver change | Agrees with the note's B. Differs in where it is built and in dropping the invariant. Today a clash between positions, properties and dates is resolved silently by precedence (`src/namespaces.rs:107`), so refusal is needed for derived names |
| F2 | Allocation | Builder. Native step. Hook | Builder with ordered capped buckets (M3), slot-named triggers and bucket-named types. Reordering through generated `Replace` rules (M4), not `RuleBody::Allocation`. **Hard to reverse** (generated names and order are in stored history) | No runtime change. No new saved rule variant | More rule records per reorder | Differs from the note on reordering and residual policies. A new `RuleBody` variant would be saved in `AccountState.rules` (`src/state.rs:42`) |
| F3 | Accrual | Functions. Builder. Native periods | `year_fraction` (S4), then a builder with `Accumulate` only, both in the builders crate (X6). Accrual type internal and maximum precision. The builder declares whether the sub-cent remainder is carried or dropped at settlement (13.4) | Bounded state. Removes the hard-coded `/ 365` | No `PeriodCalculation` mode yet | Agrees with "A, then B". Differs in dropping the `PeriodCalculation` mode (D1) |
| F4 | Tax and levies | `.taxed`. Generic levy | Generic levy, frozen-ness inherited from the base type, rounding declared | One mechanism for VAT, commission and stamp duty. Satisfies the frozen-trigger rule (`src/model.rs:770–785`) | Slightly abstract name | Agrees with the note, plus the frozen inference it omits |
| F5 | Expected schedules | Recipe. Runtime API. Host-only | `expected_schedule` with `PayAllDue` and `Custom`. Variance from the M2 helper. Baseline stored by the host | Smaller API. No TR-104 dependency | No engine-owned baseline type | Differs from the note on `PayInstalmentOnly` (D3), TR-104 (D4) and variance by due date (M2) |
| F6 | Age of debt | Bands. Host FIFO. Obligation ledger | Host FIFO helper now (merged with variance). Bands only as a pattern. Ledger in phase 7, lots in checkpoints. **Hard to reverse** for the ledger | Exact DPD without new state now | No in-engine DPD until phase 7 | Agrees on the order. Differs in making bands optional rather than the default pattern |
| F7 | Delinquency events | Polled checks. Edge-triggered | Polled checks with a flag position. Edge triggers dropped, not deferred | No episode state. Replay already reverses a removed fee | Wordier products | Differs from the note. Replay adjustments already meet R13 (S6) |
| F8.1 | Checkpoint policy | Daily. Period. Hybrid | Period checkpoints, keeping one at or before the window start. One-way upgrade | About one checkpoint per period in the window, not one per day | Replay of up to one extra period | Agrees, with the window-start correction from 10.4 |
| F8.2 | Checkpoint contents | Positions only. Structured record | Positions only until phase 7. Then one structured record | No saved-format change before TR-003 | None | Agrees with the note |
| F8.3 | Rolling summaries | Ship with named state. Host-held | With phase 7, only once a product rule needs one | Nothing built speculatively | Rules needing history facts wait | Partly differs: the note schedules it unconditionally in step 9 |
| F8.4 | Period calculations | Running totals. Period formula. Both | Running totals only. Period formula deferred | No `period.days` and no history at close | The rules listed in D1 | Differs from the note's C. The average-balance tier works with running totals |
| X1 | Frozen or re-derived defaults for builders | Per note: contractual frozen, accrual-driven re-derived | As the note, with the split in Q11 | Predictable | None | Agrees |
| X4 | JSON representation | Save declarations. Save the expansion | **Revised 2026-12-21:** the product JSON holds the expansion. The builders crate may save the declaration beside it. Expansion deterministic and appended after hand-declared items. **Hard to reverse** (saved product format) | The engine's product format does not change and the engine does not know about builders | Hand-edited product JSON can drift from its declaration. Changing a declaration changes the shape hash | Follows from X6. Replaces the earlier decision to save declarations. The order rule follows from postings storing type indices (`src/model.rs:597`) |
| X6 | Where builders and helpers live | Inside transaction-rules. Separate crate in the same repository. Separate crate and repository | `transaction-rules-builders`, in its own directory and git repository, holding the product builders, helper functions and Fineract parity tests | The engine stays small and jurisdiction-neutral (N6). Builders release on their own schedule. It exercises the public API as any other user would. Existing crates can still be extended (X8) | More repositories to keep in step. Products that use helpers need them registered to load | User decision, 2026-12-21. See section 13 |
| X7 | Payment rounding in builders | Always the smallest payment that repays in full. Configurable | Configurable: the engine's result, or a supplied or nearest-cent payment with the last instalment adjusted | Matches lenders that round to nearest | One more declared choice | Four of six Fineract cases differ from the engine's solver by one cent (13.4) |
| X8 | Extending the existing crates | Builders use only today's public APIs. Extend where it simplifies builders | safe-expr, business-calendar and transaction-rules may each get a new version when it simplifies the builders | Less generated boilerplate and fewer workarounds | Releases have to be ordered across crates | User decision, 2026-12-21. Test and candidates in 13.6 |
| X5 | Naming of generated items | Reserve `:`. Detect collisions | Detect collisions at compile. Refuse builder names equal to `account` | No existing product breaks (N7) | A hand-named type can block a builder | Differs from the note. Reservation breaks N7 for any product that already uses `:`, and `account:` already has a meaning (10.4) |
| L-a | Rounding modes | Add. Leave to host functions | Add as an optional third argument to `round` | General and small | None | Agrees |
| L-b | Named expressions | Add to safe-expr. Engine-side | Engine-side (S1). Not in safe-expr | Less language surface | Other hosts lack them | Differs from the note |
| L-c | Compile-time typing | Before lambdas. Separately | Separately, after lambdas (D6) | Removes a medium task from the lambda path | Type errors in lambda bodies surface at evaluation, like all errors today | Differs from the note's order |
| L-d | Labelled error locations | safe-expr. Engine (TR-103) | Engine (S5) | No safe-expr change | None | Differs from the note |
| L-e | Lambda model | Fixed methods. Restricted lambdas. First-class lambdas | Restricted lambdas (option B), single parameter, no `it`, nesting depth 2, declared extent mandatory, postings not a collection. **Hard to reverse** (public language) | Composable queries with bounded cost | Formula cost depends on data size | Agrees with the note |
| L-f | Which collections | `instalments`, tiers, `positions`, `period.days`, `summaries`, `obligations` | `instalments` first. `summaries` and `obligations` with phase 7. Tiers (S2), `positions` (S3) and `period.days` (D1) dropped | Each collection has a requirement behind it | Fewer examples work in 0.5 | Differs from the note's list |

## 13. Packaging and Fineract parity

### 13.1 Decision

Allocation, levies, accrual and re-ageing are ways of writing a product, not engine capabilities. A product (`AccountType`) is plain data, and the methods that assemble one are public (`src/model.rs:450–519`), as are those that register functions and variables (`src/runtime.rs:301`, `:316`). So a separate crate can produce ordinary products without the engine knowing.

`transaction-rules-builders` depends on transaction-rules. transaction-rules never depends on it. safe-expr, business-calendar and transaction-rules are all open to extension in new versions when that makes the builders simpler (13.6). The builders themselves stay in their own crate.

### 13.2 What goes where

| transaction-rules-builders | transaction-rules |
|---|---|
| F2 allocation, including the reorder helper (M4) | F1 derived values, because formulas and the solver read them |
| F4 levies | F8.1 checkpoints and replay |
| F3 A `year_fraction` registration (the arithmetic may move to business-calendar, 13.6) and F3 B accrual | F6 C obligations and exact days past due inside a formula, if ever needed |
| F5 expected schedule, and the M2 `reconcile` helper (expected versus actual, days past due, age bands) | Collections for lambdas |
| Payment rounding policy (X7), unless the solver gains the option (13.6) | |
| Re-ageing and re-amortising, as sets of account changes | |
| Fineract parity tests | |

Until F1 exists, builders repeat sums or use mirror positions, as hand-written products do today. That makes F1 a strong engine candidate (13.6). Whether F5 and re-ageing can be built entirely on the public API has not been tested.

**Helper functions** are registered together by one call on `RuntimeBuilder`. A saved product whose formulas use a helper can only be loaded by a runtime that has registered it. The crate must document this and keep helper names and results stable, because saved products depend on them.

### 13.3 Saved products

The product JSON holds the expanded types, schedules and triggers. The declaration may be saved separately, to edit and regenerate from. Stored postings refer to transaction types by index and saved accounts are checked against the product's shape, so regeneration must:

- produce the same names in the same order from the same declaration, in every release of the crate;
- append new items after existing ones;
- treat any other change of shape as a new product version or a migration.

A test should compare the expansion of fixed declarations with stored copies, so that an accidental change of order fails.

### 13.4 Fineract as the parity target

Apache Fineract's end-to-end suite (`fineract-e2e-tests-runner/src/test/resources/features`) was read at commit `5f621b76b616ab349369b5b5263597096598110b`. It has 4,924 scenarios in Gherkin text, of which 1,894 are in files for its separate working-capital loans. Many state the loan terms, the events and the expected schedule to the cent. Savings are covered mostly by Java tests instead.

**First probe, 2026-12-21.** Six cases from `EMICalculation-Part1.feature` were run in a throwaway project on transaction-rules 0.4.0, with no engine change: C3152 and C3153 (Act/Act), C3154 (30/360, using a `year_fraction` registered from outside), C3159, C3160 and C3166 (Act/365, the last every 15 days). With Fineract's payment supplied, all 36 rows matched on interest, amount due and balance. With the engine's solver choosing the payment, only C3160 and C3166 matched. The probe covered plain schedules only: no late payments, fees, rate changes or multiple disbursements.

It needed three conventions, which builders must be able to declare:

| Convention | Fineract, in these cases | Engine products today |
|---|---|---|
| Payment rounding | Level payment that can be a cent below the engine's, with a larger last instalment | Smallest whole-cent payment that repays in full |
| Sub-cent remainder at settlement | Dropped each period | Carried in `accrued` when the rounded amount is moved out |
| Act/Act across a year end | The night of 31 December uses the new year's length: `days_in_year(value_date + days(1))` | `days_in_year(value_date)`, as written in S4 |

**Scope of parity.** The target is calculated results: schedules, interest, allocation, delinquency and balances. Out of scope are Fineract's API behaviour, journal entries, events, asset transfers and working-capital loans. Parity shows agreement with Fineract, not correctness, so it adds to the independent cash-flow assertions of section 7 and does not replace them.

**How to run it.** A small reader parses the feature files and maps the steps it knows to builder calls. A scenario with an unsupported step is reported as skipped, with the step named, so that passed, failed and skipped counts measure progress. Copied scenarios are pinned to a commit and keep Fineract's Apache-2.0 licence and attribution. A deliberate difference is listed with its reason, never silently skipped.

### 13.5 Order of work

| Step | Content | Parity files, by name | Requirements |
|---|---|---|---|
| 1 | Repository, helper registration, day counts, payment and remainder rounding, level-instalment builder, scenario reader | `EMICalculation` (167 scenarios), plain schedules first | R6, R10 |
| 2 | Allocation and levies, checked against the reference lease of section 7 | `LoanRepayment` (168) | R1–R5, N2 |
| 3 | Reconciliation, days past due and bands | `LoanDelinquency` (69) | R8, R9, R12 |
| 4 | Rate changes and back-dated payments | `LoanInterestRateChange` (34) | R7, N3 |
| 5 | Re-ageing and re-amortising | `LoanReAging*`, `LoanReAmortization*` (536) | New: section 2 has no requirement for these yet |

Scenario counts are totals per file group, not the number in scope: some check only out-of-scope behaviour. No effort estimate is given until step 1 shows how much of a file the reader can cover.

### 13.6 Extending the existing crates

A change goes into an existing crate when it removes code or a source of error from the builders **and** makes sense without them. Something only a builder would use stays in the builders crate. Changes stay additive where possible (N7), and formula or saved-format changes keep their existing rules.

These are candidates, not commitments. Each is confirmed when a builder first needs it.

| Crate | Candidate | What it simplifies | First needed in step |
|---|---|---|---|
| transaction-rules | F1 derived values | Repeated total-due sums and mirror positions | 2 |
| transaction-rules | Payment rounding option in the solver: smallest that repays, or nearest cent | Fixing all but the last instalment and solving again, as the probe did | 1 |
| transaction-rules | Upgrade to safe-expr 0.3 | Rounding modes and earlier type errors in generated formulas | 1 |
| transaction-rules | Public access for F5 and re-ageing, if the API falls short | Workarounds in the host | 3, 5 |
| business-calendar | Day-count arithmetic: 30/360, Act/360, Act/365, Act/Act, with the year-end rule explicit | A second home for date arithmetic. The builders crate would only register it as `year_fraction` | 1 |
| business-calendar | Semi-monthly frequency, if the Fineract cases in scope need it | Two schedules, or long include lists | 1 |
| safe-expr | None known. Rounding modes, lambdas and typing are in 0.3.0 | | |

Release order follows the dependencies: safe-expr and business-calendar, then transaction-rules, then `transaction-rules-builders`.
