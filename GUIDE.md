# Guide

How products, accounts and forecasts work. Every example runs as a test.

## Products, runtimes and accounts

A **product** ([`AccountType`](crate::AccountType)) is plain data that describes a kind of account:

| Part                    | What it is                                                                 |
|-------------------------|----------------------------------------------------------------------------|
| positions               | named balances, e.g. `principal`, `accrued`; all start at zero             |
| properties              | numbers supplied per account, plain or value-dated, e.g. `advance`        |
| dates                   | dates supplied per account, e.g. `end_date` (default: the start date)     |
| rate tables             | tiered rates, value-dated, e.g. `interest`                                |
| transaction types       | how an amount moves positions: credit (add), debit (subtract) or set     |
| schedules               | recurring dates, computed from expressions when an account opens         |
| scheduled transactions  | a transaction type posted on every date of a schedule                    |
| triggered transactions  | a transaction type posted whenever another one is                        |
| instalment              | a payment on a schedule, solved so a position reaches zero on a date     |

A **runtime** ([`AccountTypeRuntime`](crate::AccountTypeRuntime)) is a product with every formula
compiled, plus whatever functions and objects the application registers. Building one checks every
name in every formula, so a typo fails here and not in the middle of a forecast.

An **account** ([`Account`](crate::Account)) holds one customer's parameters, positions, schedules
and posted transactions. Open accounts, forecast them and solve their payments through the runtime
of the product that opened them.

## Formulas

Amounts, schedule dates and intervals are [safe-expr](safe_expr::language) expressions. They can
read:

| Name                                   | Value                                                       |
|----------------------------------------|-------------------------------------------------------------|
| `value_date`                           | the day being processed                                     |
| `account.<position>`                   | a position's balance at this point in the day               |
| `account.<property>`                   | a plain property                                            |
| `account.<property>[date]`             | a property's value on or before `date` (plain ones too)     |
| `account.<date>`, `account.start_date` | the account's dates                                         |
| `accountType.<rate>.get_rate(date, amount)` | the rate of the tier containing `amount` on `date`     |
| `accountType.<rate>.get_fee(date, from, to)` | the fee for the band `from..to`, tier by tier         |
| `accountType.<rate>.get_daily_fee(n, date)` | the monthly fee for `n` spread over the month's days   |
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
use chrono::NaiveDate;
use rust_decimal::Decimal;

let day = |d| NaiveDate::from_ymd_opt(2025, 1, d).unwrap();
let mut product = AccountType::new("deposit");
for p in ["balance", "interest", "tax"] {
    product.add_position_type(p);
}
product.add_transaction_type("deposit", false).credit("balance");
product.add_transaction_type("interest", false).credit("interest").credit("balance");
product.add_transaction_type("tax", false).credit("tax").debit("balance");
product.add_schedule_type(ScheduleType::new("monthly", Frequency::Monthly, EndType::NoEnd, "1",
    "account.start_date + months(1) - days(1)"));
product.add_scheduled_transaction("monthly", Timing::EndOfDay, "interest", "account.balance * 0.01");
product.add_trigger_transaction("interest", "tax", "transaction.amount * 0.25");

let runtime = AccountTypeRuntime::new(product)?;
let mut account = runtime.open(OpenParams { start_date: Some(day(1)), ..Default::default() })?;
let deposits = group_by_date(vec![ExternalTransaction {
    transaction_type: "deposit".into(),
    amount: Decimal::from(1000),
    value_date: day(1),
}]);

runtime.forecast_with_external(&mut account, day(31), &deposits)?;
assert_eq!(runtime.position(&account, "interest")?, Decimal::ZERO); // 31st: end of day not run yet

runtime.forecast_with_external(&mut account, day(31).succ_opt().unwrap(), &deposits)?;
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
* Monthly dates are computed from the start each time and clamped to the month end, so a schedule
  starting on 31 January falls on 28 (or 29) February, 31 March, 30 April, ...
* [`EndType::EndDate`](crate::EndType) includes its end date; `EndRepeats` produces that many dates;
  `NoEnd` runs to the engine's horizon ([`HORIZON_YEARS`](crate::HORIZON_YEARS) after the start).
  An `EndDate` schedule without an end-date expression does not end.
* Include and exclude dates add and remove single dates.
* Business-day adjustment is recorded but not applied yet. To move dates, compute them in the
  start-date expression with a registered calendar, or pass the schedule explicitly in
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

The account keeps the solved instalments; its positions are reset, ready to forecast. Instalments
can also be set directly with [`Account::apply_calculated_instalment`](crate::Account::apply_calculated_instalment).

## Products as JSON

A product serialises with serde. Decimals are strings, so no precision is lost; rate tiers are
keyed by the date they take effect. [`examples/products/mortgage.json`][mortgage] is a complete
30-year mortgage:

```rust
use transaction_rules::*;
use chrono::NaiveDate;
use rust_decimal::Decimal;

let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/products/mortgage.json")).unwrap();
let product: AccountType = serde_json::from_str(&json).unwrap();
let runtime = AccountTypeRuntime::new(product)?;

let date = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
let mut account = runtime.open(OpenParams {
    start_date: Some(date(2025, 1, 15)),
    properties: vec![
        ("advance".into(), Decimal::from(500_000).into()),
        ("payment".into(), Decimal::ZERO.into()),
    ],
    dates: vec![("end_date".into(), date(2055, 1, 15))],
    ..Default::default()
})?;
assert_eq!(runtime.calculate_payment(&mut account, false)?.payment, Decimal::new(276169, 2));
# Ok::<(), transaction_rules::Error>(())
```

[mortgage]: https://github.com/FreeSideNomad/transaction-rules/blob/main/examples/products/mortgage.json

## Saving and loading accounts

An account serialises with serde too: parameters, positions, schedules, posted transactions and
instalment amounts. Working state the engine derives (due dates, compiled lookups) is not saved, so
a loaded account must go through [`reopen`](crate::AccountTypeRuntime::reopen) before it is
forecast or solved. Per-account objects ([`Account::insert_extension`](crate::Account::insert_extension))
are not saved either; attach them again after loading.

An account records the name of the product that opened it. Every runtime method rejects an account
from another product, and `reopen` rejects one whose product has since gained or lost positions,
properties, dates, schedules or transaction types.

```rust
# use transaction_rules::*;
# use chrono::NaiveDate;
# let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/products/mortgage.json")).unwrap();
# let runtime = AccountTypeRuntime::new(serde_json::from_str(&json).unwrap())?;
# let date = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
# let mut account = runtime.open(OpenParams {
#     start_date: Some(date(2025, 1, 15)),
#     properties: vec![("advance".into(), rust_decimal::Decimal::from(500_000).into()), ("payment".into(), rust_decimal::Decimal::ZERO.into())],
#     dates: vec![("end_date".into(), date(2055, 1, 15))],
#     ..Default::default()
# })?;
runtime.calculate_payment(&mut account, true)?;
let saved = serde_json::to_string(&account).unwrap();

let mut loaded: Account = serde_json::from_str(&saved).unwrap();
assert!(runtime.forecast(&mut loaded, date(2055, 1, 15)).is_err()); // not reopened
let mut loaded = runtime.reopen(loaded)?;
runtime.forecast(&mut loaded, date(2055, 1, 15))?;
assert!(runtime.position(&loaded, "principal")?.is_zero());
# Ok::<(), transaction_rules::Error>(())
```

## When errors happen

| Stage                         | Examples                                                                  |
|-------------------------------|---------------------------------------------------------------------------|
| building the runtime          | unknown names or wrong argument counts in a formula; a trigger cycle      |
| opening an account            | missing `start_date` or property; unknown property or date; a schedule interval below 1 |
| forecasting                   | a formula fails on a date (`error calculating accrual on 2025-01-01: division by zero`); an external transaction of an unknown type; no rate tier for an amount |
| solving                       | the product has no instalment; Brent's method finds no sign change        |
| any runtime method            | the account belongs to another product, or must be reopened after loading |

A failed forecast leaves the account part-way through; forecast it again after fixing the cause.
