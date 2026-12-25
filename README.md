# transaction-rules

[![crates.io](https://img.shields.io/crates/v/transaction-rules.svg)](https://crates.io/crates/transaction-rules)
[![docs.rs](https://docs.rs/transaction-rules/badge.svg)](https://docs.rs/transaction-rules)
[![CI](https://github.com/FreeSideNomad/transaction-rules/actions/workflows/ci.yml/badge.svg)](https://github.com/FreeSideNomad/transaction-rules/actions/workflows/ci.yml)

Configurable transaction accounts — savings, loans, mortgages — driven by product configuration.

A product (`AccountType`) is plain, serialisable data: positions, properties, rate tables,
transaction types, schedules and formulas. The engine opens accounts, forecasts them day by day
(scheduled, triggered, external and instalment transactions) and solves instalments such as a
mortgage payment. Formulas are [safe-expr](https://github.com/FreeSideNomad/safe-expr) expressions,
compiled once when the product is loaded:

```text
account.principal * accountType.interest.get_rate(value_date, account.principal) / 365
transaction.amount * account.withholdingTax[value_date]
account.start_date + months(1) - days(1)
```

```rust
let runtime = AccountTypeRuntime::new(product)?;          // every formula compiled here
let mut account = runtime.open(params)?;
let solved = runtime.calculate_payment(&mut account, true)?;  // adjust_last_payment
runtime.forecast(&mut account, end_date)?;
assert_eq!(runtime.position(&account, "principal")?, Decimal::ZERO);
```

See the [documentation](https://docs.rs/transaction-rules) for a complete, runnable mortgage example,
the [guide](GUIDE.md) for the daily processing order, rounding, schedules, payment solving, the
JSON product format ([sample](examples/products/mortgage.json)), saving accounts and account rules,
and the [product catalog](PRODUCTS.md) for 21 complete financial-product blueprints with runnable
examples (deposits & term deposits, mortgages, consumer loans & leases, credit cards & revolving
credit, treasury bonds, escrow & brokerage margin).

## Features

- **Daily forecast engine:** start-of-day and end-of-day scheduled transactions, triggered
  transactions (e.g. withholding tax on interest), external transactions, instalments.
- **Payment solving:** Brent's method finds the instalment that brings a position, or a named total
  of several, to zero on a date (including end-of-day maturity instalments); the result is the smallest whole-cent payment
  that repays in full, optionally with the final instalment adjusted atomically to exact zero.
  Callers can fix or unfix individual slots with `fix_instalment` and `unfix_instalment`, and
  re-solve from a future date with `calculate_payment_from`.
- **Named formulas:** define `total_due` once with `AccountType::add_named_formula`, and read it as
  `account.total_due` in every other formula, in account rules and in `evaluate`. It is saved with
  the product, compiled once, evaluated on each read, and an instalment can be solved for it. See
  the [guide](GUIDE.md#named-formulas).
- **Day of month:** monthly schedules take a day, such as `day(account.start_date)`, so a loan
  started on the 31st is due on the 31st or the last day of a shorter month. Day 31 is the month end.
- **Day counts in formulas:** `year_fraction('30E/360', from, to)` for six conventions, and
  `instalment_fraction` for Apache Fineract's 30/360. See the [guide](GUIDE.md#day-counts), also for
  how to round such interest.
- **Exact arithmetic:** decimal throughout; every posting is rounded to the cent (banker's
  rounding) unless its transaction type keeps maximum precision.
- **Tiered, value-dated rates, properties and account dates.**
- **Schedules, business-day adjustment & calendars from
  [business-calendar 0.3](https://crates.io/crates/business-calendar):** re-exports `Schedule`,
  `Frequency`, `EndType`, `Occurrence`, `HORIZON_YEARS`, `Calendar`, `WeekendMask`,
  `BusinessDayCalculation`, `BusinessDayCalculator`, `CalendarIndex`, `HolidayDate` and
  `CalendarError`, and adds `calendar_namespace`. Schedules support all
  five `BusinessDayCalculation` conventions — including `NextBusinessDayThisMonthOrPrevious` (Modified
  Following) — with single or joint calendars (e.g. `["US", "CA"]` or US + Israel via
  `WeekendMask::FRIDAY_SATURDAY`), configured via `RuntimeBuilder::calendar` /
  `default_calendars`, `ScheduleType::with_adjustment` / `.with_calendars`, and
  `OpenParams::with_calendars`. Standalone calendars offer checked `try_get_*` methods.
  Combine calendars with `CalendarIndex::intersection` or `CalendarIndex::from_calculators`.
- **Account types with strategies (0.6):** write what a family of products shares once, name what differs as
  strategies (`"interest": ["capitalized", "paid"]`), and keep each product as a small file of choices. See the
  [guide](GUIDE.md#account-types-with-strategies) and the
  [sample files](examples/products/savings).
- **Extensions (0.6):** registered Rust code with its own typed state for each account, for what positions and formulas
  cannot hold, such as open invoices and which payment settled them. The engine saves the state, takes it back in
  time and runs its days again for a late entry, so corrections come out as adjustments without code for them. See the
  [guide](GUIDE.md#extensions).
- **Extensible without forking:** register functions, variables, shared objects, per-account
  objects and rate-table methods on `AccountTypeRuntime::builder`.
- **Checked up front:** unknown names, wrong argument counts and type errors (such as
  `account.start_date + 1`) in product formulas, and trigger cycles, fail when the runtime is built, not in the middle of a forecast.
- **Persistent accounts:** separate `ForecastAccount` and `LiveAccount` types over a shared
  `AccountCore` expression context expose read-only getters, serialise with serde and are reopened
  (or loaded from compact `AccountState`) against their product. Transaction-rules 0.3 rejects
  account snapshots, compact state, and pending day-ends saved with 0.2.0.
- **Live accounts:** keep a `LiveAccount` open on its current day, post one transaction at a
  time (with validations and constraints that reject), advance one day-end at a time, back-value a
  posting within a window (frozen types keep closed periods closed; differences come back as
  adjustment postings), and store compact versioned state. Loans and mortgages run live too
  (0.3.2, one API for both account types since 0.4): instalments post as they fall due, past ones are frozen, future ones are solved from
  today's positions with the same `calculate_payment` as a forecast account, and `projection`
  gives a forecast account that continues from today.
  See the [guide](GUIDE.md#live-accounts).
- **Account rules (0.3):** attach effective-dated rules per account — add, replace or suppress
  schedules, scheduled transactions, triggers and rate tables (with `accountRate` for account-local
  tables) — plus value-dated account dates, atomic change batches (`apply_changes`) with back-dated
  recompute or forecast instalment re-solving (`calculate_payment_from`), `Pending` rule-version
  checks (`terms_hash`), pre-deploy `check_rules`, cached rule compilation, and a crate-owned
  `Error` enum (`StalePending`, `UntakenPostings`, `OutsideBackValueWindow`, ...) for structured
  error handling. See the [guide](GUIDE.md#account-rules).

## Performance

Solving the payment of a 30-year mortgage (500,000 at 5.25 %, daily accrual, monthly
capitalisation; 15 full daily forecasts): **16 ms** on Apple Silicon
(`cargo run --release --example bench_mortgage`).

## Origin

A Rust port of the Python library
[transaction-accounts](https://pypi.org/project/transaction-accounts/) (MIT). Its test suite is
ported in `tests/python_port.rs` and gives the same results to the cent, with one deliberate
difference: here every amount is rounded as its transaction type says, where the original rounds
only scheduled amounts (triggered tax, for example, was posted with fractions of a cent). Product formulas
use a small, safe expression language instead of Python's `eval()`, so `Decimal(365)` becomes
`365` and `relativedelta(months=+1)` becomes `months(1)`. The Python original takes about 1.4 s to
solve the benchmark mortgage.

## License

MIT
