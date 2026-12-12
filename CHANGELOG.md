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
- Forecast instalment re-solving: `AccountTypeRuntime::calculate_payment_from` (atomic on a clone,
  leaving the account unchanged on failure) and `AccountTypeRuntime::instalments`. `apply_changes`
  on a forecast account with an instalment re-derives slots and re-solves from the batch's
  affected-from date.
- `calculate_payment` and `calculate_payment_from` now return a clearer error naming the date range
  and maturity when no unfixed instalment lies on or before the maturity (previously Brent's method
  reported no sign change).
- Inspection, upgrades and caching: `AccountTypeRuntime::rules`, `AccountTypeRuntime::resolved_on`
  (`Resolved`, `Source`), `AccountTypeRuntime::check_rules`, and
  `RuntimeBuilder::expression_cache_capacity` (bounded runtime-wide cache for compiled
  account-rule expressions; plain decimal literals skip compilation).
- `Pending` records `terms_hash` (FNV-1a over rules, dated dates, properties and supplied
  schedules); `roll` refuses a `Pending` computed under other account rules or terms.
- Compatibility: a 0.2 `AccountState` and a 0.2-serialised `Account` deserialise and load with no
  rules; a 0.2 `Pending` deserialises with `terms_hash = 0` and is refused once by `roll`.

Breaking:

- `ScheduledTransaction` and `TriggeredTransaction` have a required `name`.
  `add_scheduled_transaction` and `add_trigger_transaction` take it first. Building a runtime
  refuses duplicate names within each of schedules, scheduled transactions, triggers and rate tables,
  and reserves the `accountRate` namespace root (disallowed in product expressions and application
  registrations).
- `OpenParams.dates` changes from `Vec<(String, Date)>` to `Vec<(String, DateValue)>` (`Date`
  converts via `Into`), and `OpenParams` gains `rules: Vec<AccountRule>`.
- `Account`, `AccountState` and `Pending` gain new fields (struct literals need the new fields or
  `..Default::default()` where supported).

Measured with `cargo run --release --example bench_live` (Apple Silicon), medians of 9 alternating
runs against `transaction-rules = "=0.2.0"` on the Everyday Savings product from
`tests/common/deposit.rs`:

| Operation | 0.2.0 | 0.3.0 | Target |
|---|---|---|---|
| load_state + post + take_postings + save_state | 0.763 µs | 0.832 µs | ≤ 20 µs |
| advance by one ordinary day | 0.469 µs | 0.453 µs | ≤ 10 µs |
| advance over a month-end | 0.929 µs | 0.933 µs | ≤ 20 µs |
| post_back_valued, 10 days back, 100 postings a day | 94.939 µs | 96.667 µs | ≤ 2000 µs |
| load_state, 0 rules | 0.306 µs | 0.350 µs (+44 ns, +14.4 %) | unchanged from 0.2 *(miss)* |
| load_state, 3 rules (cache warm) | — | 4.046 µs | < 11 µs |
| load_state, 5 rules (cache warm) | — | 4.902 µs | < 15 µs |
| cache miss: 3-rule load, one new expression text, less warm load | — | 1.136 µs | 5–30 µs |
| pending, 0 rules | 0.618 µs | 0.633 µs (+2.4 %) | 0.2 comparison |
| pending, 3 rules | — | 0.975 µs | — |
| pending, 5 rules | — | 1.598 µs (+158.6 % vs 0.2 0-rule) | < 5 % over 0.2 *(miss)* |
| day-end (advance one day), 0 rules, 10,000 consecutive | 0.456 µs | 0.456 µs (+0.0 ns) | rate call < 5 ns over 0.2 |
| day-end (advance one day), 3 rules, 10,000 consecutive | — | 0.486 µs | — |
| day-end (advance one day), 5 rules, 10,000 consecutive | — | 0.488 µs (+7.0 % vs 0.2 0-rule) | < 5 % over 0.2 *(miss)* |
| `accountRate.<name>` over `accountType.<name>` (median of 9 × 10,000 day-ends) | — | 2.7 ns | < 50 ns |
| roll refused on `terms_hash` (upper bound on hash), 0 / 3 / 5 rules | — | 0.037 / 0.198 / 0.512 µs | < 1 µs (5 rules) |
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
