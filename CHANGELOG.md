# Changelog

## 0.3.0 (unreleased)

Account-level rules, value-dated account dates, atomic change batches and instalment re-solving.

- Account rules: `AccountRule`, `RuleAction` (`Add`, `Replace`, `Suppress`), `RuleKind`
  (`Schedule`, `ScheduledTransaction`, `Trigger`, `Rate`), `RuleBody` and `Period`. Account-added
  rules live in the account's own namespace (`account:<name>` for schedules; `accountRate.<name>`
  for account-added rate tables).
- Atomic change batches: `AccountTypeRuntime::apply_changes`, `AccountChange` (`Attach`, `Close`,
  `Date`, `Property`) and `Applied { solved }`. Forward and open-day changes apply from now on
  without recomputing; back-dated changes on live accounts recompute through the back-valuation
  path within `max_back_value_days` (keeping frozen postings as stored, never rejected by
  constraints).
- Value-dated account dates (`DateValue`) and implicit `value_date` reads: `account.<property>`
  and `account.<date>` now read the value in effect on `value_date` (in 0.2, `account.<property>`
  errored on a value-dated property). Product schedules follow dated-date boundaries through
  derived segments.
- Forecast instalment re-solving & explicit slot fixing: `AccountTypeRuntime::calculate_payment_from`
  (atomic on a clone, leaving the account unchanged on failure), `AccountTypeRuntime::instalments`,
  `AccountTypeRuntime::fix_instalment`, and `AccountTypeRuntime::unfix_instalment`. `fixed` marks
  only caller-fixed slots (`adjust_last_payment` adjusts the final payment without fixing it),
  solving includes end-of-day instalments due on the maturity date (`forecast_through_eod`),
  adjusted solves fail atomically if the adjustment loop cannot reach exact zero, `Solved.last_payment`
  always reports the final slot (including user-fixed slots), paid-off loans (`|balance| < 0.01`)
  allow suppressing remaining slots via `apply_changes`, and when every remaining slot to maturity
  is fixed, solving succeeds unchanged if the projected closing balance is under one cent and
  refuses with `Error::UnsolvablePayment` naming the balance otherwise. `apply_changes` on a
  forecast account with an instalment re-derives slots and re-solves from the batch's
  affected-from date (re-evaluating start-date schedules when a date changes from the start date).
- `calculate_payment` and `calculate_payment_from` now return a clearer error naming the date range
  and maturity when no unfixed instalment lies on or before the maturity (previously Brent's method
  reported no sign change).
- Inspection, upgrades and caching: `AccountTypeRuntime::rules`, `AccountTypeRuntime::resolved_on`
  (`Result<Resolved, Error>`, `Source`), `AccountTypeRuntime::check_rules`, and
  `RuntimeBuilder::expression_cache_capacity` (bounded runtime-wide cache for compiled
  account-rule expressions; plain decimal literals following `safe-expr`'s exact number grammar and
  8192-byte limit skip compilation, and compilation runs outside the cache write lock with poison
  recovery).
- `Pending` records `terms_hash` (FNV-1a over `start_date`, plain `dates`, `schedules`, `rules`,
  dated dates, properties and dated properties, hashing decimals as normalised `(mantissa, scale)`
  and allocating no dated series when none are present) plus `base_untaken` when custom namespaces
  read `acc.transactions()`; `roll` refuses a `Pending` computed under other account terms or after
  observed untaken postings change. Custom namespaces evaluated during `pending` see untaken
  postings on the account.
- Public equality & hardening: `PartialEq`/`Eq` on `OpenParams`, `Applied`, `Solved`,
  `TransactionDifference`, `ExternalTransaction`, `Transaction`, `Calendar` and `Schedule` (cache
  field removed); forecast schedules with rules keep the 0.2 schedule-own 50-year horizon parity;
  build/load/deserialisation/replay hardening (`check_names` duplicate, reserved `start_date` and
  `u16::MAX` checks, eager product `Plan`, `sparse_instalments` horizon/overflow bounds, snapshot
  & `History` sequence checks, atomic `AccountMismatch` refusal on replay if a compatible upgrade
  retired a frozen scheduled slot, `RateType::get_fee` `to <= from => 0`, lower-tier-bound
  handling & checked arithmetic, non-cancelled schedule `evaluated` enforcement, `product_shape`
  checked on direct `reopen`/`reopen_live`, scheduled `Op::Set` (`TransactionType::set`)
  execution when evaluating to zero, and `OpenParams` duplicate property normalisation &
  schedule-name validation).
- Legacy 0.2 migration: `reopen` migrates v0.2 solver-adjusted `is_fixed: true` + `adjusted_last`
  slots to unfixed adjusted slots, and `apply_changes` infers pre-existing custom schedules when
  a migrated 0.2 account lacks `supplied_schedules`.
- Clean constructors and `Default` on configuration/input types: `OpenParams::new` with
  `with_property`, `with_date`, `with_schedule` and `with_rule`, `TransactionType::new`, and
  `Default` for `ScheduleType`.
- Compatibility: a 0.2 `AccountState` loads into `LiveAccount` via `load_state` with no rules; a
  0.2-serialised forecast `Account` deserialises into `ForecastAccount` and reopens via `reopen`; a
  0.2 directly serialised live `Account` deserialises into `LiveAccount` and reopens via
  `reopen_live`; a 0.2 `Pending` deserialises with `terms_hash = 0` and is refused once by `roll`.

Breaking:

- `Error` is now a crate-owned `#[non_exhaustive]` enum (`Display`, `std::error::Error`,
  `From<safe_expr::Error>`, `Error::message`) replacing `pub use safe_expr::Error`, with variants
  `Formula(safe_expr::Error)`, `InvalidProduct(String)`, `InvalidParams(String)`,
  `InvalidRule(String)`, `AccountMismatch(String)`,
  `StalePending { day: Date, reason: PendingStaleReason }` (`DayMismatch`, `TermsChanged`,
  `ProductChanged`, `AccountChanged`, `ShapeMismatch`), `UntakenPostings`,
  `OutsideBackValueWindow { value_date: Date, earliest: Date }`, `UnsolvablePayment(String)` and
  `Arithmetic(String)`. `safe_expr` is re-exported for callers implementing custom `Namespace` /
  `ObjectNamespace` registrations.
- `Account` is split into `ForecastAccount` (`open`, `reopen`, `forecast`,
  `forecast_with_external`, `calculate_payment`, `calculate_payment_from`, `instalments`,
  `apply_calculated_instalment`, `schedule_dates`, `apply_changes`) and `LiveAccount` (`open_live`,
  `load_state`, `reopen_live`, `post`, `post_back_valued`, `advance`, `pending`, `roll`,
  `take_postings`, `save_state`, `apply_changes`, `open_day() -> Date`) over a shared `AccountCore`
  expression context (both dereference to `AccountCore`). `Environment<AccountCore>`,
  `Namespace<AccountCore>`, `RuntimeBuilder::variable`, `per_account::<T>`, `position`, `rules`,
  `resolved_on`, `evaluate`, `schedule` and `Expressions` work uniformly for both;
  `insert_extension` is available on both `LiveAccount` and `ForecastAccount`.
- Account methods check runtime ownership by product name and runtime id across `ForecastAccount`,
  `LiveAccount`, and shared queries (`position`, `schedule`, `evaluate`, `resolved_on`,
  `take_postings`), and `resolved_on` now returns `Result<Resolved, Error>`.
  `AccountTypeRuntime::take_postings` returns `Result<Vec<Transaction>, Error>` and
  `valuation_difference` returns `Result<BTreeMap<Date, Vec<TransactionDifference>>, Error>`.
  `PendingStaleReason::DayMismatch` carries `Date`. Several 0.2 error messages were reworded or
  moved to structured `Error` variants: stale pending reasons (`DayMismatch(day)`, `TermsChanged`,
  `ProductChanged`, `AccountChanged`, `ShapeMismatch`), `open_day < start_date` and
  unreopened/mismatched accounts (`AccountMismatch`), unsolvable payments (`UnsolvablePayment` naming
  date range / maturity / projected closing balance), `OutsideBackValueWindow`, `UntakenPostings`,
  and checked arithmetic (`Arithmetic`).
- `Account::apply_calculated_instalment(&mut self, amount)` moved to
  `AccountTypeRuntime::apply_calculated_instalment(&self, acc: &mut ForecastAccount, amount: Decimal) -> Result<(), Error>`,
  enforcing the same product and reopen ownership checks as every other forecast runtime method.
- `AccountTypeRuntime::apply_calculated_instalment` keeps caller-fixed slots untouched (unless
  reset via `unfix_instalment`).
- Account fields on `AccountCore` (`start_date`, `positions`, `properties`, `dated_properties`,
  `dates`, `dated_dates`, `schedules`, `transactions`) are now private behind read-only getters
  (`start_date()`, `positions()`, `properties()`, `dated_properties()`, `dates()`, `dated_dates()`,
  `schedules()`, `transactions()`). `dated_properties` and `dated_dates` share `Option<Arc<...>>`
  storage across clones; the JSON wire format is unchanged.
- `Pending`, `Applied`, `Resolved`, `TransactionDifference` and `Source` are now
  `#[non_exhaustive]` (alongside `Solved`, `PostOutcome` and the other public enums).
- `BusinessDayAdjustment` values other than `NoAdjustment` are now rejected when building a
  runtime (`RuntimeBuilder::build` / `AccountTypeRuntime::new`), opening, loading or reopening an
  account (`open`, `open_live`, `load_state`, `reopen`, `reopen_live`), or attaching/checking
  account schedule rules (`apply_changes`, `check_rules`). `"NoAdjustment"` in 0.2 JSON keeps
  working.
- `ScheduledTransaction` and `TriggeredTransaction` have a required `name`.
  `add_scheduled_transaction` and `add_trigger_transaction` take it first. Building a runtime
  refuses duplicate names within each of schedules, scheduled transactions, triggers and rate tables,
  and reserves the `accountRate` namespace root (disallowed in product expressions and application
  registrations).
- `OpenParams.dates` changes from `Vec<(String, Date)>` to `Vec<(String, DateValue)>` (`Date`
  converts via `Into`), and `OpenParams` gains `rules: Vec<AccountRule>`.
- `AccountState` and `Pending` gain new fields (`AccountState` struct literals need the new fields;
  `Pending` is now `#[non_exhaustive]`).

Measured with `cargo run --release --example bench_live` (Apple Silicon), medians of 9 alternating
runs against `transaction-rules = "=0.2.0"` on the Everyday Savings `LiveAccount` from
`tests/common/deposit.rs`:

| Operation | 0.2.0 | 0.3.0 | Target |
|---|---|---|---|
| load_state + post + take_postings + save_state | 0.744 µs | 0.496 µs (−33.3 %) | ≤ 20 µs |
| advance by one ordinary day | 0.408 µs | 0.414 µs (+1.5 %) | ≤ 10 µs |
| advance over a month-end | 0.852 µs | 0.875 µs (+2.7 %) | ≤ 20 µs |
| post_back_valued, 10 days back, 100 postings a day | 93.407 µs | 103.346 µs (+10.6 %) | ≤ 2000 µs |
| load_state, 0 rules | 0.301 µs | 0.249 µs (−52 ns, −17.3 %) | unchanged from 0.2 |
| load_state, 0 rules, 5 properties + 2 dates | 0.378 µs | 0.346 µs (−32 ns, −8.5 %) | within 50 ns of 0.2 |
| load_state, 3 rules (cache warm) | — | 4.212 µs | < 11 µs |
| load_state, 5 rules (cache warm) | — | 5.143 µs | < 15 µs |
| cache miss: 3-rule load, one new expression text, less warm load | — | 1.101 µs | 5–30 µs |
| pending, 0 rules | 0.611 µs | 0.354 µs (−42.1 %) | 0.2 comparison |
| pending, 3 rules | — | 0.359 µs | — |
| pending, 5 rules | — | 0.361 µs (−40.9 % vs 0.2 0-rule) | < 5 % over 0.2 |
| day-end (advance one day), 0 rules, 10,000 consecutive | 0.455 µs | 0.461 µs (+6.0 ns) | rate call < 5 ns over 0.2 |
| day-end (advance one day), 3 rules, 10,000 consecutive | — | 0.481 µs | — |
| day-end (advance one day), 5 rules (no suppression), 10,000 consecutive | — | 0.483 µs (+6.2 % vs 0.2, +4.8 % vs 0.3 0-rule) | < 5 % over 0.3 0-rule |
| `accountRate.<name>` over `accountType.<name>` (median of 9 × 10,000 day-ends) | — | −0.5 ns | < 50 ns |
| `terms_hash` (`LiveAccount`), 0 / 3 / 5 rules | — | 0.110 / 0.347 / 0.575 µs | < 1 µs (5 rules) |
| 100k accounts, 10 % with 3 rules: load + day-end + hash over 0-rule (derived) | — | 0.042 s | ≈ 0.2 s |

## 0.2.0 (2026-12-11)

Live accounts.

- `AccountTypeRuntime::open_live`, `advance`, `post`, `post_back_valued`, `take_postings`,
  `save_state`, `load_state`; `PostOutcome`, `AccountState`, `Account::open_day`.
- `AccountTypeRuntime::pending` and `roll`, and `Pending`: a day-end computed in advance and
  applied later without evaluating anything. `Pending` records the product version and shape;
  `roll` refuses figures computed under another.
- Transaction types can be `frozen` (back-valuation re-posts their stored postings) or `internal`
  (never returned, stored or adjusted), and carry `validations`; products carry `constraints`,
  `version`, `compatible_versions` and `max_back_value_days`; `Rule`.
- Postings carry `sequence`, `parent`, `adjustment` and `positions_after`.
- `Frequency::MonthEnd`; `Schedule::is_due_on` computes due dates without the horizon.
- `AccountType::shape_hash` and `position_name`.

Breaking:

- `Transaction` is no longer `Copy`. `AccountType` and `TransactionType` have new fields (struct
  literals need `..Default::default()`; both implement `Default`).
- Position overflow is an error (was a panic). An external transaction before the start date is an
  error in `forecast_with_external` (was ignored).
- Building a runtime rejects a type that is both frozen and internal, a frozen type that triggers
  or is triggered by a non-frozen type, and an internal type that triggers a non-internal one.

Measured with `cargo run --release --example bench_live` (Apple Silicon), the Everyday Savings
product from `tests/common/deposit.rs`:

| Operation | Measured | Target |
|---|---|---|
| load_state + post + take_postings + save_state | 0.88 µs | ≤ 20 µs |
| advance by one ordinary day | 0.51 µs | ≤ 10 µs |
| advance over a month-end | 1.06 µs | ≤ 20 µs |
| post_back_valued, 10 days back, 100 postings a day | 110.66 µs | ≤ 2000 µs |

## 0.1.0

First release.
