# Guide

How products, accounts and forecasts work. Every example runs as a test.

## Products, runtimes and accounts

A **product** ([`AccountType`](crate::AccountType)) is plain data that describes a kind of account:

| Part                    | What it is                                                                 |
|-------------------------|----------------------------------------------------------------------------|
| positions               | named balances, e.g. `principal`, `accrued`; all start at zero             |
| properties              | numbers supplied per account, plain or value-dated, e.g. `advance`        |
| dates                   | dates supplied per account, plain or value-dated, e.g. `end_date` (default: the start date) |
| rate tables             | tiered rates, value-dated, e.g. `interest`                                |
| transaction types       | how an amount moves positions: credit (add), debit (subtract) or set     |
| schedules               | recurring dates, computed from expressions when an account opens         |
| scheduled transactions  | a transaction type posted on every date of a schedule                    |
| triggered transactions  | a transaction type posted whenever another one is                        |
| instalment              | a payment on a schedule, solved so a position reaches zero on a date     |

A **runtime** ([`AccountTypeRuntime`](crate::AccountTypeRuntime)) is a product with every formula
compiled, plus whatever functions and objects the application registers. Building one checks every
name in every formula, so a typo fails here and not in the middle of a forecast.

An **account** comes in two types over a shared [`AccountCore`](crate::AccountCore) expression
context: a [`ForecastAccount`](crate::ForecastAccount) (opened with
[`open`](crate::AccountTypeRuntime::open)) for forecasts and payment solving, and a
[`LiveAccount`](crate::LiveAccount) (opened with
[`open_live`](crate::AccountTypeRuntime::open_live) or loaded via
[`load_state`](crate::AccountTypeRuntime::load_state)) for day-by-day live processing. Both
dereference to `AccountCore` and expose one customer's parameters, positions, schedules and posted
transactions behind read-only getters (`start_date()`, `positions()`, `transactions()`, ...). Open
accounts, forecast or advance them and solve their payments through the runtime of the product that
opened them.

## Formulas

Amounts, schedule dates and intervals are [safe-expr](safe_expr::language) expressions. They can
read:

| Name                                   | Value                                                       |
|----------------------------------------|-------------------------------------------------------------|
| `value_date`                           | the day being processed                                     |
| `account.<position>`                   | a position's balance at this point in the day               |
| `account.<property>`, `account.<date>` | the value in effect on `value_date`                          |
| `account.<property>[date]`, `account.<date>[date]` | the value in effect on the specified date         |
| `account.start_date`                  | the account's opening date                                   |
| `accountType.<rate>.get_rate(date, amount)` | the rate of the tier containing `amount` on `date`     |
| `accountType.<rate>.get_fee(date, from, to)` | the fee for the band `from..to`, tier by tier         |
| `accountType.<rate>.get_daily_fee(n, date)` | the monthly fee for `n` spread over the month's days   |
| `accountRate.<rate>.<method>(...)`     | in account-rule expressions only, an account-added rate table |
| `transaction.amount`                   | in a triggered transaction, the triggering amount           |

## A day in a forecast

[`forecast`](crate::AccountTypeRuntime::forecast) starts from zero balances on the start date and
walks forward one day at a time. Each day runs in this order:

1. **Start of day:** scheduled transactions with [`Timing::StartOfDay`](crate::Timing) that are due,
   in the order they were added to the product, then the instalment if it is due and posted at the
   start of the day.
2. **External transactions** for the day, in the order given.
3. **End of day:** scheduled transactions with [`Timing::EndOfDay`](crate::Timing) that are due,
   then an end-of-day instalment.

Every posting immediately runs the transactions it triggers, depth first, so a formula always sees
the balances left by everything posted before it. The last day of a forecast runs the start of the
day and its external transactions but not its end of day: a forecast `to` a date gives the balances
at the start of that date.

Forecasting an account again starts over from the start date.

```rust
use transaction_rules::*;
use rust_decimal::Decimal;

let day = |d| Date::new(2025, 1, d).unwrap();
let mut product = AccountType::new("deposit");
for p in ["balance", "interest", "tax"] {
    product.add_position_type(p);
}
product.add_transaction_type("deposit", false).credit("balance");
product.add_transaction_type("interest", false).credit("interest").credit("balance");
product.add_transaction_type("tax", false).credit("tax").debit("balance");
product.add_schedule_type(ScheduleType::new("monthly", Frequency::Monthly, EndType::NoEnd, "1",
    "account.start_date + months(1) - days(1)"));
product.add_scheduled_transaction("interest", "monthly", Timing::EndOfDay, "interest", "account.balance * 0.01");
product.add_trigger_transaction("interest_tax", "interest", "tax", "transaction.amount * 0.25");

let runtime = AccountTypeRuntime::new(product)?;
let mut account = runtime.open(OpenParams { start_date: Some(day(1)), ..Default::default() })?;
let deposits = group_by_date(vec![ExternalTransaction {
    transaction_type: "deposit".into(),
    amount: Decimal::from(1000),
    value_date: day(1),
}]);

runtime.forecast_with_external(&mut account, day(31), &deposits)?;
assert_eq!(runtime.position(&account, "interest")?, Decimal::ZERO); // 31st: end of day not run yet

runtime.forecast_with_external(&mut account, day(31).tomorrow().unwrap(), &deposits)?;
assert_eq!(runtime.position(&account, "interest")?, Decimal::from(10));
assert_eq!(runtime.position(&account, "tax")?, Decimal::new(250, 2));
assert_eq!(runtime.position(&account, "balance")?, Decimal::new(100750, 2));
# Ok::<(), transaction_rules::Error>(())
```

## Amounts and rounding

* Every amount posted, whether scheduled, triggered, external or an instalment, is rounded to the
  cent (half to even) unless its transaction type keeps maximum precision
  (`add_transaction_type(name, true)`).
* Triggered transactions see the amount as posted: withholding tax is computed on the rounded
  interest.
* A scheduled amount that is zero after rounding is not posted.
* Arithmetic is exact decimal throughout; nothing is converted to floating point except inside the
  payment solver's search (below), whose answer is checked with exact forecasts.

Accrual transaction types usually keep maximum precision, so daily interest is not rounded 365
times a year; the capitalisation that moves the accrued total is then rounded once.

## Schedules

* A schedule starts on its start-date expression, evaluated when the account opens, and repeats
  every `interval` days or months. The interval must be at least 1.
* The engine re-evaluates product schedules on each date when a `DateValue::Dated` entry takes
  effect after opening. Each schedule applies until the next such date. Anchor a schedule to
  `account.start_date` to keep its original anchor, since `value_date` moves to each boundary.
  Supplied schedules keep their original definitions. Property changes alone do not start a segment.
* Monthly dates are computed from the start each time and clamped to the month end, so a schedule
  starting on 31 January falls on 28 (or 29) February, 31 March, 30 April, ...
* [`EndType::EndDate`](crate::EndType) includes its end date; `EndRepeats` produces that many dates;
  `NoEnd` runs to the engine's horizon ([`HORIZON_YEARS`](crate::HORIZON_YEARS) after the start).
  An `EndDate` schedule without an end-date expression does not end.
* [`Frequency::MonthEnd`](crate::Frequency) falls on the last day of every `interval` months, from
  the first month end on or after the start: started on 10 February, it is due on 28 February,
  31 March, 30 April, ... Start it at `end_of_month(account.start_date) + days(1)` to begin with the
  month after the opening month.
* Include and exclude dates add and remove single dates.
* Only [`BusinessDayAdjustment::NoAdjustment`](crate::BusinessDayAdjustment) is currently
  supported; any other adjustment is rejected when building a runtime, opening, loading or
  reopening an account, or attaching schedule rules. To move dates, compute them in the start-date
  expression with a registered calendar, or pass the schedule explicitly in
  [`OpenParams::schedules`](crate::OpenParams).

## Solving a payment

[`calculate_payment`](crate::AccountTypeRuntime::calculate_payment) finds the instalment that
brings the instalment's position to zero on its solve date:

1. Brent's method searches between −100,000,000 and 100,000,000, running a full forecast for each
   guess (13 or so for a 30-year mortgage).
2. The root is rounded to the cent, and a whole-cent search with exact forecasts picks the
   **smallest payment that repays in full** (position `<= 0`).
3. With `adjust_last_payment`, the final instalment on or before the solve date is reduced by the
   overpayment, so the position ends at exactly zero.

The account keeps the solved instalments; its positions are reset, ready to forecast. End-of-day
instalment schedules evaluate through end-of-day processing on the solve date (without running
the next day's start of day; public [`forecast`](crate::AccountTypeRuntime::forecast) keeps the
opening-of-day convention). With `adjust_last_payment`, solving fails atomically with
`Error::UnsolvablePayment` if the final-slot adjustment does not reach zero (for example on odd-cent
step interactions). [`calculate_payment_from`](crate::AccountTypeRuntime::calculate_payment_from)
solves only the instalments on or after a given date while leaving earlier slots and user-fixed slots
untouched (and leaves the account unchanged on error). Callers fix and unfix individual slots
explicitly with [`fix_instalment`](crate::AccountTypeRuntime::fix_instalment) and
[`unfix_instalment`](crate::AccountTypeRuntime::unfix_instalment); `adjust_last_payment` adjusts the
final instalment without marking it fixed, so re-solving recalculates it cleanly. `Solved::last_payment`
reports the actual final instalment on or before the solve date (including user-fixed final slots).
If every slot from the solve date to maturity is fixed, solving leaves the slots unchanged and
succeeds when the projected closing balance is under one cent, or returns `Error::UnsolvablePayment`
naming the projected closing balance otherwise. [`instalments`](crate::AccountTypeRuntime::instalments)
returns the current payment dates and amounts; unfixed instalments can also be set directly with
[`AccountTypeRuntime::apply_calculated_instalment`](crate::AccountTypeRuntime::apply_calculated_instalment).

## Products as JSON

A product serialises with serde. Decimals are strings, so no precision is lost; rate tiers are
keyed by the date they take effect. [`examples/products/mortgage.json`][mortgage] is a complete
30-year mortgage:

```rust
use transaction_rules::*;
use rust_decimal::Decimal;

let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/products/mortgage.json")).unwrap();
let product: AccountType = serde_json::from_str(&json).unwrap();
let runtime = AccountTypeRuntime::new(product)?;

let date = |y, m, d| Date::new(y, m, d).unwrap();
let mut account = runtime.open(OpenParams {
    start_date: Some(date(2025, 1, 15)),
    properties: vec![
        ("advance".into(), Decimal::from(500_000).into()),
        ("payment".into(), Decimal::ZERO.into()),
    ],
    dates: vec![("end_date".into(), date(2055, 1, 15).into())],
    ..Default::default()
})?;
assert_eq!(runtime.calculate_payment(&mut account, false)?.payment, Decimal::new(276169, 2));
# Ok::<(), transaction_rules::Error>(())
```

[mortgage]: https://github.com/FreeSideNomad/transaction-rules/blob/main/examples/products/mortgage.json

## Saving and loading accounts

A [`ForecastAccount`](crate::ForecastAccount) serialises with serde too: parameters, positions,
schedules, posted transactions and instalment amounts. Working state the engine derives (due dates,
compiled lookups) is not saved, so a loaded forecast account must go through
[`reopen`](crate::AccountTypeRuntime::reopen) before it is forecast or solved. For live accounts,
prefer [`save_state`](crate::AccountTypeRuntime::save_state) and
[`load_state`](crate::AccountTypeRuntime::load_state); a directly deserialised
[`LiveAccount`](crate::LiveAccount) (including a 0.2 live `Account` JSON) can be restored with
[`reopen_live`](crate::AccountTypeRuntime::reopen_live). Accounts use serde `flatten`, so 0.3
supports self-describing formats such as JSON (not non-self-describing binary formats such as
`bincode`); always deserialise into the matching type, as reading a serialised `LiveAccount` as a
`ForecastAccount` drops its live state. Per-account objects
([`ForecastAccount::insert_extension`](crate::ForecastAccount::insert_extension) /
[`LiveAccount::insert_extension`](crate::LiveAccount::insert_extension)) are not saved either;
attach them again after loading.

An account records the name, product shape (`product_shape`, present on 0.3 accounts) and runtime
id of the runtime that opened or reopened it. Every runtime method (including `take_postings`,
`position`, `schedule`, `evaluate` and `resolved_on`, which returns `Result<Resolved, Error>`)
rejects an account from another product or runtime, and `reopen` / `reopen_live` rejects one whose
product changed shape (names, kinds, order, or field counts; 0.2 JSON without `product_shape`
still checks counts). [`valuation_difference`](crate::valuation_difference) also returns
`Result<_, Error>` (`Error::Arithmetic` on decimal overflow).

```rust
# use transaction_rules::*;
# let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/products/mortgage.json")).unwrap();
# let runtime = AccountTypeRuntime::new(serde_json::from_str(&json).unwrap())?;
# let date = |y, m, d| Date::new(y, m, d).unwrap();
# let mut account = runtime.open(OpenParams {
#     start_date: Some(date(2025, 1, 15)),
#     properties: vec![("advance".into(), rust_decimal::Decimal::from(500_000).into()), ("payment".into(), rust_decimal::Decimal::ZERO.into())],
#     dates: vec![("end_date".into(), date(2055, 1, 15).into())],
#     ..Default::default()
# })?;
runtime.calculate_payment(&mut account, true)?;
let saved = serde_json::to_string(&account).unwrap();

let mut loaded: ForecastAccount = serde_json::from_str(&saved).unwrap();
assert!(matches!(
    runtime.forecast(&mut loaded, date(2055, 1, 15)),
    Err(Error::AccountMismatch(_))
)); // not reopened
let mut loaded = runtime.reopen(loaded)?;
runtime.forecast(&mut loaded, date(2055, 1, 15))?;
assert!(runtime.position(&loaded, "principal")?.is_zero());
# Ok::<(), transaction_rules::Error>(())
```

## Live accounts

A forecast starts over from the start date every time. A *live* account is kept open instead, one
day at a time, for an application that posts transactions as they happen and stores the account
between calls ([`AccountTypeRuntime::open_live`](crate::AccountTypeRuntime::open_live)).

* **The open day.** A live account has an open day: start-of-day processing for it has run,
  external transactions can still be posted on it, and end-of-day processing hasn't run.
  `open_live` makes the start date the open day.
* **`advance(acc, to)`** runs end-of-day for the open day, then start-of-day for the next, until
  `to` is the open day. `advance(acc, open day + 1)` is one day-end. The result is the same as a
  forecast to `to` with the same external transactions (end-of-day through the day before `to`).
* **`post(acc, tx)`** posts one external transaction on the open day: the type's validations
  (`transaction.amount`, `value_date`), the posting, its triggers, then the product's constraints.
  A false rule is a **rejection** ([`PostOutcome::Rejected`](crate::PostOutcome)), not an error.
  A rejection or an error leaves the account exactly as it was; postings an earlier call produced
  and the caller hasn't taken are kept.
* **`take_postings(acc)`** checks account ownership (`Result<Vec<Transaction>, Error>`), removes
  and returns the postings produced since the last call. Each has a `sequence`, unique and increasing
  per account, its triggering posting's sequence as `parent`, and `positions_after`, the value of each
  position it changed right after it. Postings of *internal* transaction types, which only drive
  formulas (for example a "balance went below the minimum this month" flag), are never returned.
* **Back-valuation.** [`post_back_valued`](crate::AccountTypeRuntime::post_back_valued) posts a
  transaction with a value date up to `max_back_value_days` before the open day. The account keeps
  the positions at the start of each of those days (snapshots). The engine restores the snapshot of
  the value date, checks the transaction type's validations against the account state on the value
  date immediately before posting the new transaction, and re-runs each day to the open day with the
  transaction included, re-posting the stored external postings passed in `history`. Scheduled and
  triggered postings are recomputed, except those of *frozen* types (capitalisation, tax, fees): a
  re-run posts exactly what `history` holds for them at their scheduled slot (and fails atomically
  with `Error::AccountMismatch` if a compatible product upgrade retired a frozen scheduled slot), so
  a closed period stays closed. Wherever a recomputed type's total for a value date differs from the
  stored total, the engine returns an **adjustment** posting for the difference (`positions_after`
  on adjustments reflects the post-replay open-day balances). Stored with the other postings,
  adjustments keep the stored totals equal to the account's current view, so a later back-dated
  posting adjusts only by its own effect.
* **A day-end computed in advance.** [`pending`](crate::AccountTypeRuntime::pending) computes
  the open day's day-end now, as if nothing else is posted that day, without changing the
  account: its postings, the positions after them and the next day's snapshot, as a serialisable
  [`Pending`](crate::Pending). [`roll`](crate::AccountTypeRuntime::roll) later closes the day with
  exactly those figures and evaluates nothing: the account ends as `advance` to the next day would
  leave it, and the next `take_postings` returns the postings. `roll` refuses a `Pending` for
  another day, one computed before the account last changed (including when untaken postings observed
  by custom namespaces via `acc.transactions()` were drained, tracked in `base_untaken`), one
  computed under another product version, or one computed under other account terms (`terms_hash`
  covers `start_date`, `dates`, `schedules`, `rules`, `dated_dates`, `properties` and
  `dated_properties`).
* **State.** [`save_state`](crate::AccountTypeRuntime::save_state) gives an
  [`AccountState`](crate::AccountState): positions, properties, dates (including value-dated
  dates), account rules, schedules, the open day, the next sequence and the snapshots, with no
  posting history. Loading checks the product's name, `version`, shape (names, order and kinds of
  positions, properties, dates, schedules and transaction types) and re-checks the account's rules
  against the runtime; a product that changed shape must list the old version in
  `compatible_versions`.

```
use transaction_rules::*;
use rust_decimal_macros::dec;

let date = |y, m, d| Date::new(y, m, d).unwrap();
let mut product = AccountType::new("savings");
product.max_back_value_days = 10;
product.add_position_type("balance");
product.add_position_type("accrued");
product.add_rate_type("interest").add_tier(date(2026, 1, 1), dec!(1000000000), dec!(0.0365));
product.add_transaction_type("deposit", false).credit("balance")
    .validate("transaction.amount > 0", "invalid_amount");
product.add_transaction_type("withdrawal", false).debit("balance");
product.add_transaction_type("accrual", true).credit("accrued");
product.add_constraint("covered", "account.balance >= 0", "insufficient_funds");
product.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
product.add_scheduled_transaction("accrual", "daily", Timing::EndOfDay, "accrual",
    "account.balance * accountType.interest.get_rate(value_date, account.balance) / 365");
let rt = AccountTypeRuntime::new(product)?;

let mut acc = rt.open_live(OpenParams { start_date: Some(date(2027, 1, 1)), ..Default::default() })?;
let deposit = |amount, day| ExternalTransaction { transaction_type: "deposit".into(), amount, value_date: day };
assert_eq!(rt.post(&mut acc, &deposit(dec!(1000), date(2027, 1, 1)))?, PostOutcome::Posted);
rt.advance(&mut acc, date(2027, 1, 4))?;                  // day-ends for 1, 2 and 3 January
let stored = rt.take_postings(&mut acc)?;                  // the deposit and three accruals of 0.10

let withdrawal = ExternalTransaction { transaction_type: "withdrawal".into(), amount: dec!(5000), value_date: date(2027, 1, 4) };
assert!(matches!(rt.post(&mut acc, &withdrawal)?, PostOutcome::Rejected { .. }));

// a deposit back-dated to 2 January: itself, then adjustments for 2 and 3 January
rt.post_back_valued(&mut acc, &deposit(dec!(1000), date(2027, 1, 2)), &stored[2..])?;
let out = rt.take_postings(&mut acc)?;
assert_eq!(out.iter().filter(|t| t.adjustment).map(|t| t.amount).collect::<Vec<_>>(), vec![dec!(0.1), dec!(0.1)]);

let state = rt.save_state(&acc)?;                          // store it; later:
let acc = rt.load_state(state)?;
assert_eq!(rt.position(&acc, "balance")?, dec!(2000));
# Ok::<(), transaction_rules::Error>(())
```

## Account rules

An account can hold its own effective-dated rules and dated terms without changing the product.
Every product schedule, scheduled transaction, trigger and rate table has a unique name within its
kind; account rules target product rules by `(kind, name)`.

* **Kinds and actions.** A rule ([`AccountRule`](crate::AccountRule)) has one of four kinds
  ([`RuleKind`](crate::RuleKind)) — `Schedule`, `ScheduledTransaction`, `Trigger` or `Rate` — and
  one of three actions ([`RuleAction`](crate::RuleAction)):
  * **`Add`** adds a rule in the **account's own namespace**, so it can never collide with a product
    rule (even one added in a later product version). Account-added scheduled transactions reference
    an account-added schedule as `account:<name>`.
  * **`Replace`** replaces a named product rule for a period, keeping its slot and identity (same
    `transaction_type` and `timing`, or same `trigger` and `generated` types).
  * **`Suppress`** turns off a named product rule for a period. Outside the period the product rule
    applies again. Rate tables cannot be suppressed (use a replacement with a zero tier instead).
* **Periods.** Each rule version has an `id` (unique within the account), `effective_from`
  (inclusive), `effective_to` (**exclusive**, the first day it no longer applies; `None` means
  open-ended) and `recorded_on` (the action date, stored for audit and not used in calculation).
  Closing a version at date `D` and attaching a new version from `D` leaves no gap and no overlap.
  Setting `effective_to == effective_from` cancels a version so it never applies. Versions of the
  same target or account name may not overlap.

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let date = |y, m, d| Date::new(y, m, d).unwrap();
let mut product = AccountType::new("checking");
product.add_position_type("balance");
product.add_transaction_type("deposit", false).credit("balance");
product.add_transaction_type("monthly_fee", false).debit("balance").frozen();
product.add_schedule_type(ScheduleType::new(
    "month_end", Frequency::MonthEnd, EndType::NoEnd, "1", "account.start_date",
));
product.add_scheduled_transaction("monthly_fee", "month_end", Timing::EndOfDay, "monthly_fee", "5");

let rt = AccountTypeRuntime::new(product)?;
let mut acc = rt.open_live(OpenParams { start_date: Some(date(2027, 1, 1)), ..Default::default() })?;
rt.post(&mut acc, &ExternalTransaction {
    transaction_type: "deposit".into(), amount: dec!(1000), value_date: date(2027, 1, 1),
})?;
rt.advance(&mut acc, date(2027, 1, 20))?;
rt.take_postings(&mut acc)?;

// Waive the monthly fee for February, March and April (effective_to is exclusive).
let waiver = AccountRule {
    id: "waiver-1".into(),
    effective_from: date(2027, 2, 1),
    effective_to: Some(date(2027, 5, 1)),
    recorded_on: date(2027, 1, 20),
    action: RuleAction::Suppress { kind: RuleKind::ScheduledTransaction, name: "monthly_fee".into() },
};
rt.apply_changes(&mut acc, &[AccountChange::Attach(waiver)], &[])?;

rt.advance(&mut acc, date(2027, 6, 1))?;
let fee_dates: Vec<Date> = rt.take_postings(&mut acc)?.into_iter()
    .filter(|t| rt.product().transaction_type_name(t.transaction_type) == Some("monthly_fee"))
    .map(|t| t.value_date)
    .collect();
// Fee posted on 31 Jan and 31 May; skipped on 28 Feb, 31 Mar and 30 Apr.
assert_eq!(fee_dates, vec![date(2027, 1, 31), date(2027, 5, 31)]);
assert_eq!(rt.rules(&acc).len(), 1);
assert!(rt.resolved_on(&acc, date(2027, 3, 31))?.scheduled_transactions.is_empty());
# Ok::<(), transaction_rules::Error>(())
```

* **Batches and `apply_changes`.** [`apply_changes`](crate::AccountTypeRuntime::apply_changes)
  takes a batch of [`AccountChange`](crate::AccountChange) items (`Attach`, `Close`, `Date`,
  `Property`) and applies them atomically on a clone: if any check, recompute or payment re-solve
  fails, the account is unchanged. A supersede (close `v1` at `D`, attach `v2` from `D`) goes in
  one batch so the overlap check sees the final periods. Every change has an affected-from date
  (`effective_from` for `Attach`, the new `effective_to` for `Close`, `from` for `Date` and
  `Property`); the batch's affected-from date `A` is the earliest of them:
  * **Forward or open-day change (`A >= open_day`):** no recompute (`history` is ignored). The new
    terms apply from now on — later external postings today, today's end of day and all later days
    (and remain in effect if a later back-dated posting replays `open_day`). What today's start of
    day or earlier postings already posted is not revisited. `Pending` carries `terms_hash`, so
    `roll` still refuses any `Pending` computed before the change.
  * **Back-dated change (`A < open_day`):** re-runs from `A` through the open day through the
    back-valuation path (within `max_back_value_days`, using `history` for `A..=open_day`) and
    emits adjustment postings (with `parent: None`) wherever a non-frozen type's daily total
    changed. Product constraints never reject a change.
* **Frozen types.** During a back-dated re-run (`apply_changes` or `post_back_valued`), a frozen
  type always re-posts exactly what `history` holds for `(day, type)` at its scheduled slot,
  whether or not the rule is still active or due on that day under the new rules. A back-dated
  waiver of a frozen fee therefore leaves already-posted fees untouched (no adjustment).
* **Account rate tables and `accountRate`.**
  * A `Replace` of kind `Rate` ([`RuleBody::Rate`](crate::RuleBody::Rate)) substitutes the
    account's own undated tier set for a product rate table during its period. On attach, its top
    tier must reach at least the product table's top tier in effect on `effective_from`. On day
    `d`, the evaluation's `value_date` selects the active version and passes the whole table to the
    rate method unchanged, so every built-in or registered rate method sees the replacement tiers.
  * An `Add` of kind `Rate` creates an account-local rate table read only by account-rule
    expressions as `accountRate.<name>.<method>(...)` (with the same methods as `accountType`).
    Product expressions cannot reference `accountRate` (`accountRate` is a reserved namespace root).
    Every account rule reading `accountRate.<name>` must be covered for its whole period by versions
    of that table; closing a table version that would leave a reader uncovered is refused.
* **Dated dates and properties.** [`OpenParams::dates`](crate::OpenParams::dates) takes
  [`DateValue`](crate::DateValue) (plain or value-dated, mirroring
  [`PropertyValue`](crate::PropertyValue)). `AccountChange::Date` and `AccountChange::Property`
  record a new value from `from`, promoting a plain value to a series with its opening value on
  `start_date`. In formulas, `account.<property>` and `account.<date>` read the value in effect on
  `value_date` (the latest entry `<= value_date`), and `account.<name>[d]` reads on `d` (including
  future dates if indexed explicitly). Product positions, properties and dates may not be named
  `start_date`, which is reserved for the account's opening date. Trigger-cycle validation checks
  the union of product and all attached account trigger versions regardless of period.
* **Anchor product schedules on `account.start_date`, not `value_date`.** Whenever an account has
  dated dates, each product schedule is evaluated into derived segments — one per boundary date
  (`start_date` plus every dated-date entry), evaluated with `value_date` set to that boundary —
  so a schedule ending at `account.end_date` automatically follows maturity changes. Anchor product
  schedule start expressions on `account.start_date`, not `value_date`, or each segment will shift
  the schedule's anchor date. Supplied schedules (`OpenParams::schedules`) and account-added
  schedules are not re-evaluated on date boundaries. Note that a segment expression reading an
  explicit future date (`account.<prop>[future_date]`) re-reads that lookup whenever a batch changes
  a property and rebuilds segments.
* **Cap debiting rules.** Scheduled postings are not checked against product constraints, and
  `apply_changes` never rejects on constraints. Write debiting account rules (such as standing
  orders) with a balance cap — e.g. `min(250, max(0, account.balance))` — so a scheduled debit
  cannot push an account below a `balance >= 0` constraint and cause later deposits to be rejected.
* **Instalment re-solving (forecast only).** Instalments remain forecast-only (`open_live`,
  `load_state` and `reopen_live` refuse products with an instalment). On a forecast account with an
  instalment, `apply_changes` re-derives the instalment slots from the resolved schedule and
  re-solves from `A` via
  [`calculate_payment_from`](crate::AccountTypeRuntime::calculate_payment_from), leaving earlier
  slots and user-fixed slots alone and targeting the latest value of the maturity date; the result is
  returned in [`Applied::solved`](crate::Applied::solved) and can be inspected with
  [`instalments`](crate::AccountTypeRuntime::instalments). Payment holidays, maturity extensions,
  rate replacements and dated-property margin changes all re-solve in one batch. If a batch removes
  all remaining slots while the loan is already repaid (`|balance| < 0.01` on maturity), the batch
  succeeds with `solved: None`; otherwise (such as moving the maturity before `A` or leaving an
  unpaid loan with no remaining unfixed slots), `apply_changes` returns an error and leaves the
  account unchanged.
* **Inspection, upgrades and expression caching.** Use [`rules`](crate::AccountTypeRuntime::rules)
  to read attached versions, [`resolved_on`](crate::AccountTypeRuntime::resolved_on) to inspect the
  effective rules on a day ([`Resolved`](crate::Resolved), [`Source`](crate::Source)), and
  [`check_rules`](crate::AccountTypeRuntime::check_rules) to validate stored accounts' rules
  against a candidate product version before deploying it. Account-rule expressions are compiled
  through a bounded runtime-wide cache keyed by text
  ([`RuntimeBuilder::expression_cache_capacity`](crate::RuntimeBuilder::expression_cache_capacity));
  plain decimal literals skip compilation and caching.

## When errors happen

Fallible operations return [`Error`](crate::Error) — a `#[non_exhaustive]` crate-owned enum
implementing `Display`, `std::error::Error`, `From<safe_expr::Error>` and
[`Error::message`](crate::Error::message) — so callers can match on structured, retryable errors
such as [`Error::StalePending`](crate::Error::StalePending) (with
[`PendingStaleReason`](crate::PendingStaleReason)),
[`Error::UntakenPostings`](crate::Error::UntakenPostings) and
[`Error::OutsideBackValueWindow`](crate::Error::OutsideBackValueWindow) without parsing strings.

| Stage                         | Variants | Examples                                                                  |
|-------------------------------|----------|---------------------------------------------------------------------------|
| building the runtime          | `Formula`, `InvalidProduct` | unknown names or wrong argument counts in a formula; duplicate rule names; unsupported business-day adjustment; reserved `accountRate` namespace; a trigger cycle |
| opening an account            | `InvalidParams`, `InvalidRule`, `InvalidProduct`, `Formula` | missing `start_date` or property; unknown property or date; a schedule interval below 1; unsupported business-day adjustment; invalid `OpenParams::rules`; live product with an instalment |
| live accounts                 | `InvalidParams`, `UntakenPostings`, `OutsideBackValueWindow`, `StalePending`, `AccountMismatch`, `InvalidRule`, `Arithmetic` | a value date that isn't the open day (`post`) or is outside the back-valuation window; postings not taken before `post_back_valued`, `apply_changes` or `save_state`; a stale `Pending` in `roll` (`PendingStaleReason::DayMismatch(day)` etc.); a state whose `open_day` is before `start_date`, saved under another product, version, shape, unsupported business-day adjustment or incompatible rules |
| account changes               | `InvalidRule`, `InvalidParams`, `UntakenPostings`, `OutsideBackValueWindow`, `UnsolvablePayment` | overlapping rule periods; unknown target rule or `accountRate` table; uncovered `accountRate` reader; trigger cycle or kind conflict; unsolvable loan batch |
| forecasting                   | `Formula`, `InvalidParams`, `Arithmetic` | a formula fails on a date (`error calculating accrual on 2025-01-01: division by zero`), including a missing rate tier inside an expression (`Formula`; direct `RateType::get_rate`/`get_fee` returns `InvalidParams`); an external transaction of an unknown type; checked position or fee arithmetic overflow (`Arithmetic`) |
| solving                       | `UnsolvablePayment`, `Formula` | the product has no instalment; all remaining instalments are fixed with a non-zero projected balance; Brent's method finds no sign change |
| any runtime method            | `AccountMismatch` | the account belongs to another product or runtime, or must be reopened after loading |

A failed forecast leaves the account part-way through; forecast it again after fixing the cause.
A failed live call (`advance`, `post`, `post_back_valued`), `apply_changes` or `calculate_payment`
leaves the account unchanged.
