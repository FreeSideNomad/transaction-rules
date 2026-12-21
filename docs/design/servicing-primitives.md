# Servicing primitives: requirements and solution options

**Status:** proposal for discussion · **Date:** 2026-12-21 · **Baseline:** transaction-rules 0.4.0 plus the TR-001 guard (`4d06424`)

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
4. **JSON representation.** Each builder has a serde representation that expands deterministically. Saved products keep the declaration, not the expansion, so hand-edited JSON cannot drift from the generated triggers. The generated names are part of the stable output, because history refers to them by type.
5. **Naming.** Generated names use a `:` separator. `check_names` (`src/model.rs:631–689`) enforces uniqueness only, not characters, so a hand-defined type named `collect:due_vat` would collide. Options: reserve `:` for generated names, which breaks products that already use it in names (unlikely, but this must be checked against the catalogue and known users); or detect collisions at compile time and report them. Prefer reservation, announced in the changelog.
6. **Retention invariant (N9).** Every collection or summary a formula can read declares its extent (8.2). A new primitive that keeps derived state must also say where that state lives at a checkpoint (F8.2).

## 6. Proposed sequence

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
