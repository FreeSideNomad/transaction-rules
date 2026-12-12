# Changelog

## 0.3.0 (unreleased)

Account-level rules.

Breaking:

- `ScheduledTransaction` and `TriggeredTransaction` have a required `name`.
  `add_scheduled_transaction` and `add_trigger_transaction` take it first. Building a runtime
  refuses duplicate names within each of schedules, scheduled transactions, triggers and rate tables.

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
