# Guide

How products, accounts and forecasts work. Every example runs as a test.

For 20 end-to-end financial product blueprints with runnable doc-tests across retail deposits,
mortgages, consumer finance, revolving credit and treasury/bonds, see the
[`products`](crate::products) catalog.

## Products, runtimes and accounts

A **product** ([`AccountType`](crate::AccountType)) is plain data that describes a kind of account:

| Part                    | What it is                                                                 |
|-------------------------|----------------------------------------------------------------------------|
| positions               | named balances, e.g. `principal`, `accrued`; all start at zero             |
| properties              | numbers supplied per account, plain or value-dated, e.g. `advance`        |
| dates                   | dates supplied per account, plain or value-dated, e.g. `end_date` (default: the start date) |
| named formulas          | formulas other formulas read by name, e.g. `total_due`                     |
| rate tables             | tiered rates, value-dated, e.g. `interest`                                |
| transaction types       | how an amount moves positions: credit (add), debit (subtract) or set     |
| schedules               | recurring dates, computed from expressions when an account opens         |
| scheduled transactions  | a transaction type posted on every date of a schedule                    |
| triggered transactions  | a transaction type posted whenever another one is                        |
| instalment              | a payment on a schedule, solved so a position or a named formula reaches zero on a date |

Clean constructors and `Default` implementations are available on configuration and input types:
[`AccountType::new`](crate::AccountType::new), [`TransactionType::new`](crate::TransactionType::new)
(with fluent `.credit(...)`, `.debit(...)`, `.set(...)`, `.frozen()`, `.internal()`, and
`.validate(...)`), [`ScheduleType::new`](crate::ScheduleType::new) / `ScheduleType::default()`, and
[`OpenParams::new`](crate::OpenParams::new) with fluent `.with_property(...)`, `.with_date(...)`,
`.with_schedule(...)`, `.with_rule(...)`, `.with_calendars([...])`, and `.with_calendars(...)`, plus
[`ScheduleType::with_adjustment`](crate::ScheduleType::with_adjustment) /
[`.with_calendars`](crate::ScheduleType::with_calendars). Properties accept [`PropertyValue`](crate::PropertyValue)
(`Scalar(Decimal)` or `PropertyValue::dated(...)`, with `From<Decimal>`), and dates accept
[`DateValue`](crate::DateValue) (`Plain(Date)` or `Dated(BTreeMap<Date, Date>)`, with `From<Date>`).

A **runtime** ([`AccountTypeRuntime`](crate::AccountTypeRuntime)) is a product with every formula
compiled, plus whatever functions, variables, objects and rate-table methods the application
registers via [`AccountTypeRuntime::builder`](crate::AccountTypeRuntime::builder)
([`RuntimeBuilder`](crate::RuntimeBuilder)). Building one checks every name and type in every formula,
so a typo fails here and not in the middle of a forecast. `RuntimeBuilder` supports:

* [`variable`](crate::RuntimeBuilder::variable): top-level variables computed from `&AccountCore`.
* [`function`](crate::RuntimeBuilder::function): standalone functions.
* [`calendar`](crate::RuntimeBuilder::calendar), [`calendar_calculator`](crate::RuntimeBuilder::calendar_calculator),
  and [`default_calendars`](crate::RuntimeBuilder::default_calendars): register named [`Calendar`](crate::Calendar)
  values or custom [`BusinessDayCalculator`](crate::BusinessDayCalculator) implementations for
  native business-day schedule adjustment (and runtime defaults).
* [`namespace`](crate::RuntimeBuilder::namespace): shared objects via `ObjectNamespace::shared`
  (or [`calendar_namespace`](crate::calendar_namespace) to expose any [`BusinessDayCalculator`](crate::BusinessDayCalculator)
  to product formulas) or per-account objects via [`per_account::<T>`](crate::per_account)
  (attached with `insert_extension`).
* [`rate_method`](crate::RuntimeBuilder::rate_method): custom methods on every product and
  account-local rate table.
* [`extension`](crate::RuntimeBuilder::extension): code with its own state per account; see
  [Extensions](#extensions).
* [`expression_cache_capacity`](crate::RuntimeBuilder::expression_cache_capacity): capacity of the
  bounded runtime-wide cache for compiled account-rule expressions (default `100_000`; `0` disables
  caching).

An **account** comes in two types over a shared [`AccountCore`](crate::AccountCore) expression
context:

* [`ForecastAccount`](crate::ForecastAccount) (opened with
  [`open`](crate::AccountTypeRuntime::open), reopened with
  [`reopen`](crate::AccountTypeRuntime::reopen)) for deterministic forecasts, payment solving, and
  explicit instalment slot fixing.
* [`LiveAccount`](crate::LiveAccount) (opened with
  [`open_live`](crate::AccountTypeRuntime::open_live) or loaded via
  [`load_state`](crate::AccountTypeRuntime::load_state)) for day-by-day live processing.

Both dereference (`Deref<Target = AccountCore>`) and convert (`AsRef<AccountCore>`) to
`AccountCore`, exposing read-only getters (`product()`, `start_date()`, `positions()`,
`properties()`, `dated_properties()`, `dates()`, `dated_dates()`, `schedules()`, `calendar_names()`,
`transactions()`, `extension::<T>()`) and shared runtime queries
([`position`](crate::AccountTypeRuntime::position), [`rules`](crate::AccountTypeRuntime::rules),
[`resolved_on`](crate::AccountTypeRuntime::resolved_on),
[`evaluate`](crate::AccountTypeRuntime::evaluate),
[`schedule`](crate::AccountTypeRuntime::schedule),
[`is_schedule_due`](crate::AccountTypeRuntime::is_schedule_due),
[`effective_calendar_names`](crate::AccountTypeRuntime::effective_calendar_names)). Live accounts additionally expose
[`business_date`](crate::LiveAccount::business_date) and
[`take_postings`](crate::AccountTypeRuntime::take_postings), which returns the postings as
`Result<Vec<Transaction>, Error>`.

```rust
use std::sync::Arc;
use transaction_rules::*;
use rust_decimal_macros::dec;

#[derive(Debug)]
struct Customer { tier_bonus: rust_decimal::Decimal }

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut cal = Calendar::new("US", true);
cal.add("New Year", d(2027, 1, 1));

let mut product = AccountType::new("configurable_saver");
product.add_position_type("balance");
product.add_property_type("base_margin");
product.add_date_type("review_date");
let mut dep = TransactionType::new("deposit", false);
dep.credit("balance");
product.transaction_types.push(dep);
product.add_schedule_type(ScheduleType {
    name: "daily".into(),
    frequency: Frequency::Daily,
    end_type: EndType::NoEnd,
    interval_expression: "1".into(),
    start_date_expression: "account.start_date".into(),
    ..Default::default()
});

let calendar_ns = ObjectNamespace::shared("calendar", Arc::new(cal))
    .method("is_business_day", Arity::Exact(1), |c: &Calendar, a| {
        Ok(Value::Bool(c.is_business_day(a[0].as_date()?)))
    });
let customer_ns = per_account::<Customer>("customer")
    .field("tier_bonus", |c: &Customer| Ok(Value::Num(c.tier_bonus)));

let rt = AccountTypeRuntime::builder(product)
    .expression_cache_capacity(1024)
    .variable("day_count_basis", |_| Ok(Value::Num(dec!(365))))
    .namespace(calendar_ns)
    .namespace(customer_ns)
    .build()?;

let params = OpenParams::new(d(2027, 1, 1))
    .with_property("base_margin", PropertyValue::dated([(d(2027, 1, 1), dec!(0.005))]))
    .with_date("review_date", DateValue::Plain(d(2027, 7, 1)));

let mut fc = rt.open(params.clone())?;
let mut live = rt.open_live(params)?;
fc.insert_extension(Customer { tier_bonus: dec!(0.0025) });
live.insert_extension(Customer { tier_bonus: dec!(0.0025) });

// Shared getters and runtime queries work identically on ForecastAccount and LiveAccount:
assert_eq!(fc.start_date(), live.start_date());
assert_eq!(fc.dates(), &[d(2027, 7, 1)]);
assert_eq!(rt.position(&fc, "balance")?, dec!(0));
assert_eq!(rt.position(&live, "balance")?, dec!(0));
assert_eq!(
    rt.evaluate(&live, "calendar.is_business_day(account.start_date)", d(2027, 1, 1))?,
    Value::Bool(false) // 2027-01-01 is a holiday
);
assert_eq!(
    rt.evaluate(&fc, "(account.base_margin + customer.tier_bonus) / day_count_basis", d(2027, 1, 1))?,
    rt.evaluate(&live, "(account.base_margin + customer.tier_bonus) / day_count_basis", d(2027, 1, 1))?,
);
assert!(rt.take_postings(&mut live)?.is_empty());
# Ok::<(), transaction_rules::Error>(())
```

## Formulas

Amounts, schedule dates and intervals are [safe-expr](safe_expr::language) expressions. They can
read:

| Name                                   | Value                                                       |
|----------------------------------------|-------------------------------------------------------------|
| `value_date`                           | the day being processed                                     |
| `account.<position>`                   | a position's balance at this point in the day               |
| `account.<property>`, `account.<date>` | the value in effect on `value_date`                         |
| `account.<property>[date]`, `account.<date>[date]` | the value in effect on the specified date         |
| `account.start_date`                   | the account's opening date (reserved across positions, properties and dates) |
| `account.<named formula>`              | the [named formula](#named-formulas), evaluated now         |
| `accountType.<rate>.get_rate(date, amount)` | the rate of the tier containing `amount` on `date`     |
| `accountType.<rate>.get_fee(date, from, to)` | the fee for the band `from..to`, tier by tier         |
| `accountType.<rate>.get_daily_fee(n, date)` | the monthly fee for `n` spread over the month's days   |
| `accountRate.<rate>.<method>(...)`     | in account-rule expressions only, an account-added rate table (`accountRate` is reserved) |
| `transaction.amount`                   | in a triggered transaction, the triggering amount           |
| `year_fraction(convention, from, to)`  | the part of a year between two dates, by a [day count](#day-counts) |
| `instalment_fraction(from, to, start_date, months)` | the same by Apache Fineract's 30/360 ([day counts](#day-counts)) |

Formulas are type-checked when the runtime is built. `account.start_date + 1` is refused there, and
so is an amount that gives a date: amounts, intervals and numbers of repeats must be numbers,
schedule dates must be dates, and validations and constraints must be bools. Account rules are
checked the same way when they are attached. Names registered with
[`variable`](crate::RuntimeBuilder::variable), [`function`](crate::RuntimeBuilder::function) and
[`rate_method`](crate::RuntimeBuilder::rate_method) have no declared type, so their use is checked
when the formula runs. To declare one, register it through
[`environment`](crate::RuntimeBuilder::environment) with `typed_variable` or `typed_function`.

In 0.3, `account.<property>` and `account.<date>` implicitly read the value in effect on
`value_date` (whether scalar/plain or value-dated), while `account.<name>[date]` lets formulas
query any specific date (for example `account.tax_rate[account.start_date]` or a future maturity).
Rate tables support [`get_rate`](crate::RateType::get_rate),
[`get_fee`](crate::RateType::get_fee) (`to <= from` returns `0`), and
[`get_daily_fee`](crate::RateType::get_daily_fee).

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut product = AccountType::new("tiered_usage");
product.add_position_type("billed");
product.add_property_type("seats");
product.add_date_type("renewal");
let fees = product.add_rate_type("seat_tiers");
fees.add_tier(d(2027, 1, 1), dec!(10), dec!(15));      // $15/seat for first 10 seats
fees.add_tier(d(2027, 1, 1), dec!(1000), dec!(10));    // $10/seat above 10 seats
product.add_transaction_type("bill", true).credit("billed");
let rt = AccountTypeRuntime::new(product)?;

let acc = rt.open(
    OpenParams::new(d(2027, 1, 1))
        .with_property("seats", PropertyValue::dated([
            (d(2027, 1, 1), dec!(10)),
            (d(2027, 2, 1), dec!(25)),
        ]))
        .with_date("renewal", DateValue::Dated([
            (d(2027, 1, 1), d(2028, 1, 1)),
            (d(2027, 6, 1), d(2029, 1, 1)),
        ].into())),
)?;

// Implicit value_date read vs explicit [date] lookup:
assert_eq!(rt.evaluate(&acc, "account.seats", d(2027, 1, 15))?, Value::Num(dec!(10)));
assert_eq!(rt.evaluate(&acc, "account.seats", d(2027, 2, 15))?, Value::Num(dec!(25)));
assert_eq!(
    rt.evaluate(&acc, "account.seats[date(2027, 1, 15)]", d(2027, 2, 15))?,
    Value::Num(dec!(10))
);
assert_eq!(
    rt.evaluate(&acc, "account.renewal", d(2027, 6, 1))?,
    Value::Date(d(2029, 1, 1))
);
assert_eq!(
    rt.evaluate(&acc, "account.renewal[account.start_date]", d(2027, 6, 1))?,
    Value::Date(d(2028, 1, 1))
);

// Tiered fee and daily fee built-ins:
// 25 seats = 10 * 15 + 15 * 10 = 300/month; Feb 2027 has 28 days -> 300 / 28
assert_eq!(
    rt.evaluate(&acc, "accountType.seat_tiers.get_fee(value_date, 0, account.seats)", d(2027, 2, 1))?,
    Value::Num(dec!(300))
);
assert_eq!(
    rt.evaluate(&acc, "round(accountType.seat_tiers.get_daily_fee(account.seats, value_date), 4)", d(2027, 2, 1))?,
    Value::Num(dec!(10.7143))
);
# Ok::<(), transaction_rules::Error>(())
```

### Named formulas

A sum that several formulas need can be defined once, with
[`add_named_formula`](crate::AccountType::add_named_formula), and read as `account.<name>` wherever
`account.*` can be read: in any product formula, in account rules and in
[`evaluate`](crate::AccountTypeRuntime::evaluate).

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let start = Date::new(2027, 1, 1).unwrap();
let mut product = AccountType::new("arrears");
product.add_position_type("principal_due");
product.add_position_type("interest_due");
product.add_named_formula("total_due", "account.principal_due + account.interest_due");
product.add_named_formula("in_arrears", "account.total_due > 0");
product.add_transaction_type("bill_principal", false).credit("principal_due");
product.add_transaction_type("bill_interest", false).credit("interest_due");
product.add_constraint("limit", "account.total_due <= 500", "over the limit");

let rt = AccountTypeRuntime::new(product)?;
let mut acc = rt.open_live(OpenParams::new(start))?;
for (kind, amount) in [("bill_principal", dec!(80)), ("bill_interest", dec!(20))] {
    let tx = ExternalTransaction { transaction_type: kind.into(), amount, value_date: start, detail: None };
    rt.post(&mut acc, &tx)?;
}
assert_eq!(rt.evaluate(&acc, "account.total_due", start)?, Value::Num(dec!(100)));
assert_eq!(rt.evaluate(&acc, "account.in_arrears", start)?, Value::Bool(true));
# Ok::<(), transaction_rules::Error>(())
```

* It is compiled once, when the runtime is built, and evaluated each time it is read, on the
  positions, properties and dates as they are then. Nothing is stored on the account.
* It may use other named formulas, declared in any order. A cycle is refused, with the names in it.
* Two fixed limits keep a product read from JSON from exhausting the stack or the processor. More is
  refused when the runtime is built.
  * A named formula, with those it reads, may be 90 levels deep. Each operator in a row, call or
    lambda is a level, and each named formula two; brackets and the parts of a sum side by side are
    not added up. So a sum of 50 products fits, and one of 100 does not. Split a long sum into
    several named formulas that do not read each other, and add those in one more.
  * With every read of another named formula written out in its place, it may have 1,000 parts: its
    operators, calls and lambdas, and 1 for each formula.
* The limit of 1,000 parts covers named formulas only. A long amount expression, validation or
  constraint that reads a named formula hundreds of times calculates it hundreds of times, on every
  day it runs. Read it once where you can.
* `safe-expr` limits how many collection elements one evaluation visits. Each read of a named
  formula is an evaluation of its own, with its own limit, so do not read a named formula that goes
  through a collection inside a lambda over another collection: the work multiplies.
* An error while it is evaluated names it, and every named formula it was read through, after the
  formula that read it.
* Its name is made of letters (a to z, either case), digits and `_`, and does not start with a
  digit. It must differ from every position, property, date and other named formula, and from
  `start_date`.
* `value_date`, and with it `account.<property>`, is that of the formula reading it.
* It cannot read `transaction`: it describes the account, and is read where there is no
  transaction. Write `transaction.amount` in the formula that uses it.
* It has no `[date]` form.
* Its type is that of its result, so `value_date + account.total_due` is refused when the runtime is
  built.
* An instalment can be solved for one that gives a number: see [Solving a payment](#solving-a-payment).
* It is saved with the product but, like every formula, is not part of the product's shape: saved
  accounts still load after it changes. Raise the product's `version` to keep old accounts out.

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
the balances left by everything posted before it. Triggers on the same transaction type run one after
another **in the order they were added to the product**, each after everything the ones before it
posted and triggered. A product can rely on that, for example to split a payment: one trigger takes
the fees from it, the next pays interest with what is left, and the last pays principal. An account
rule that replaces a trigger keeps its place, and triggers that rules add run after the product's, in
the order the rules were attached. The last day of a forecast runs the start of the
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
let mut account = runtime.open(OpenParams::new(day(1)))?;
let deposits = group_by_date(vec![ExternalTransaction {
    transaction_type: "deposit".into(),
    amount: Decimal::from(1000),
    value_date: day(1), detail: None,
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
  (`add_transaction_type(name, true)` or `TransactionType::new(name, true)`).
* Triggered transactions see the amount as posted: withholding tax is computed on the rounded
  interest.
* A scheduled amount that is zero after rounding is not posted, unless its transaction type sets
  a position (`Op::Set` via `TransactionType::set`), in which case `0` resets that position.
* Arithmetic is exact decimal throughout; nothing is converted to floating point except inside the
  payment solver's search (below), whose answer is checked with exact forecasts.

Accrual transaction types usually keep maximum precision, so daily interest is not rounded 365
times a year; the capitalisation that moves the accrued total is then rounded once.

## Day counts

Interest for part of a year depends on how its days are counted. In a formula,
`year_fraction(convention, from, to)` gives the part of a year between two dates, with the
convention named by its code:

```text
account.principal * account.rate * year_fraction('30E/360', value_date, value_date + days(1))
```

That is a daily accrual, posted at maximum precision. **Interest that is rounded to the cent, by the
formula or when it is posted, needs a second `round`**:

```text
round(round(account.principal * account.rate
    * year_fraction('30E/360', value_date, value_date + months(1)), 12), 2, 'half_up')
```

A month is 1/12 of a year, which has no exact decimal. The fraction is rounded to 28 digits before
it is multiplied, so interest of exactly half a cent comes out just beside it: 1,007.00 at 6 % for a
month is 5.035, and rounding once gives 5.03, not 5.04. Rounding to 12 digits first restores the half
cent. Daily accruals added up can miss it on either side too: capitalise
`round(account.accrued, 12)`, which the posting then rounds to the cent. `instalment_fraction` needs it too.

In Rust, [`DayCount::year_fraction`](crate::DayCount::year_fraction) gives it exactly, as a whole
numerator and denominator. A "night" is the time from one date to the next.

| Code | `DayCount` | A night counts | Night of 31 December | Month ends |
|---|---|---|---|---|
| `ACT/360` | `Actual360` | 1/360 | 1/360 | no special rule |
| `ACT/365F` | `Actual365Fixed` | 1/365, in leap years too | 1/365 | no special rule |
| `ACT/ACT ISDA` | `ActualActualIsda` | 1 over the length of the year it starts in | in the old year | no special rule |
| `ACT/ACT DAY-END` | `ActualActualDayEnd` | 1 over the length of the year it ends in | in the new year | no special rule |
| `30E/360` | `ThirtyE360` | 1/360 | 1/360 | day 31 is taken as day 30: the night of the 30th counts 0 days before a 31st; the last night of February counts 3, or 2 in a leap year |
| `30/360 CALENDAR-MONTH` | `Thirty360CalendarMonth` | 1/360 | 0 | the last night makes the month up to 30: the 28th counts 3 days, the 29th 2, the 30th 1, the 31st 0 |

Apache Fineract's 30/360 depends on the instalment periods too, so it is a separate function, in
formulas and in Rust: `instalment_fraction(from, to, start_date, months)`. Periods run from
`start_date` in steps of `months` (a whole number from 1 to 32,767), on the start's day or the last
day of a shorter month. Each counts as 30 days a month, spread evenly over its actual days. Dates
before `start_date` are counted in periods running back from it.

In formulas both give a decimal of at most 28 digits, so round a result before comparing it. Their results are numbers, so
`value_date + year_fraction(...)` is refused when the runtime is built. Their arguments, an unknown
convention included, are checked when the formula runs. A function the application registers under
the same name replaces the built-in one.

All of these are additive: the parts for consecutive periods add up to the part for the whole, so
interest accrued daily adds up to the interest for the period. US 30/360 is not, and is left out.

```rust
use transaction_rules::*;

let (from, to) = (Date::new(2024, 1, 31).unwrap(), Date::new(2024, 2, 29).unwrap());
let days = |code: &str| code.parse::<DayCount>().unwrap().year_fraction(from, to).numerator;
assert_eq!(days("ACT/360"), 29);
assert_eq!(days("30E/360"), 29);
assert_eq!(days("30/360 CALENDAR-MONTH"), 28);

// one whole instalment month: 30 days of 360
let month = instalment_fraction(from, to, from, 1)?;
assert_eq!((month.numerator, month.denominator), (1, 12));
# Ok::<(), transaction_rules::Error>(())
```

## Schedules

* A schedule starts on its start-date expression, evaluated when the account opens, and repeats
  every `interval` days or months. The interval must be at least 1.
* The engine re-evaluates product schedules on each date when a `DateValue::Dated` entry takes
  effect after opening. Each schedule applies until the next such date. Anchor a schedule to
  `account.start_date` to keep its original anchor, since `value_date` moves to each boundary.
  Supplied schedules keep their original definitions. Property changes alone do not start a segment.
* [`Frequency::Monthly`](crate::Frequency) dates fall on the schedule's day of month
  ([`with_day_of_month`](crate::ScheduleType::with_day_of_month)), or on the last day of a shorter
  month. It is an expression that must give a whole number from 1 to 31, and only a monthly schedule
  can have one. Without it, dates fall on the first date's own day. If the day is before the start
  date in the first month, the first date is one interval later.
* **A loan whose first payment is a month after its start needs the day of month**:

  ```text
  start  account.start_date + months(1)
  day    day(account.start_date)
  ```

  Started on 31 January 2024, it is due on 29 February, 31 March, 30 April, ... Without the day it
  would drift: the first date is 29 February, so every later one would be the 29th.
* **Month ends** are day 31: started on 10 February with
  `.with_day_of_month("31")`, a schedule is due on 28 February, 31 March, 30 April, ... Start it at
  `end_of_month(account.start_date) + days(1)` to begin with the month after the opening month.
* [`EndType::EndDate`](crate::EndType) includes its end date; `EndRepeats` produces that many dates;
  `NoEnd` stops at the horizon, [`HORIZON_YEARS`](crate::HORIZON_YEARS) (50) after the
  *schedule's* start, and so does an `EndDate` schedule without an end-date expression. A schedule
  that starts long before the account therefore stops before the account does: start it at
  `account.start_date`, or give it an end. The other two run to their own end. Instalments cover 50
  years from the account's start, and a forecast to a later date is refused, also for a projection of
  a live account. The live account itself goes on.
* Include and exclude dates add and remove single **posting/value dates** after business-day
  adjustment (`exclude_dates` takes precedence over both adjusted recurring dates and
  `include_dates`).
* **Native business-day adjustment:** Schedules support all five
  [`BusinessDayCalculation`](crate::BusinessDayCalculation) conventions (backed by
  [`business_calendar`](crate::business_calendar)):
  * `AnyDay` (default) — keep the nominal date; requires no calendar.
  * `NextBusinessDay` — move a non-business day to the next business day (Following).
  * `PreviousBusinessDay` — move to the previous business day (Preceding).
  * `ClosestBusinessDayOrNext` — move to the closest business day (equidistant ties go to the next
    business day).
  * `NextBusinessDayThisMonthOrPrevious` — move to the next business day if in the same year and
    month, otherwise the previous business day in that month (Modified Following).
* **Registering and selecting calendars:** Register concrete [`Calendar`](crate::Calendar) values
  with [`RuntimeBuilder::calendar`](crate::RuntimeBuilder::calendar) (if `is_default` is `true`, it
  becomes the implicit default) or any custom
  [`BusinessDayCalculator`](crate::BusinessDayCalculator) with
  [`RuntimeBuilder::calendar_calculator`](crate::RuntimeBuilder::calendar_calculator) (wrapped
  directly by reference in a [`CalendarIndex`](crate::CalendarIndex) without scanning the date
  range; custom calculators must be pure and deterministic). Implement
  `BusinessDayCalculator::fingerprint` if changing a custom calendar's availability should
  invalidate saved account bindings. An opaque calculator contributes no definition fingerprint.
  Optionally set
  runtime defaults with [`default_calendars`](crate::RuntimeBuilder::default_calendars). Select single or joint calendars
  on [`ScheduleType`](crate::ScheduleType) via `.with_adjustment` / `.with_calendars`, or per
  account via
  [`OpenParams::with_calendars`](crate::OpenParams::with_calendars). Multiple calendar names are
  canonicalised and intersected into a joint [`CalendarIndex`](crate::CalendarIndex) (a day is open
  only when open in every constituent calendar, including custom
  [`WeekendMask`](crate::WeekendMask) values such as `WeekendMask::FRIDAY_SATURDAY`).
* **Resolution precedence:** For any adjusted schedule (`adjustment != AnyDay`), calendars
  resolve in strict order: **(1) Schedule definition** (`ScheduleType::calendar_names`, which also
  applies to a schedule supplied in `OpenParams::schedules`), **(2) Account**
  (`OpenParams::calendar_names`), **(3) Runtime default**, or **(4) Error** (`InvalidProduct` /
  `InvalidParams` / `InvalidRule`). An opening occurrence whose adjustment shifts *before*
  `account.start_date` (and is not excluded) is rejected at open with `Error::InvalidParams`.
* **Nominal bounds, deduplication, and accrual vs. settlement:** `EndDate` and `EndRepeats`
  govern **nominal** dates *before* adjustment (so a weekend maturity nominal date still shifts onto
  Monday under `NextBusinessDay`, and `EndRepeats` counts nominal occurrences). When multiple nominal
  occurrences adjust onto the same business day, the schedule deduplicates them and posts **once**
  on that business day. **Keep daily accrual schedules unadjusted (`AnyDay`) and apply
  business-day adjustment only to settlement/cashflow schedules** (coupons, disbursements, fees,
  repayments) so daily interest is never skipped or collapsed across weekends/holidays.
* **Direct queries:** [`Schedule`](crate::Schedule) comes from
  [`business_calendar`](crate::business_calendar). [`Schedule::is_due`](crate::Schedule::is_due),
  [`Schedule::get_all_dates`](crate::Schedule::get_all_dates) and
  [`Schedule::occurrences`](crate::Schedule::occurrences) take an optional
  [`CalendarIndex`](crate::CalendarIndex) and return `Result<_, CalendarError>`: an adjusted
  schedule fails with `CalendarError::MissingCalendar` when no calendar is provided, or with the
  calendar's error on an unadjustable boundary or fully closed month. On an account, prefer
  [`AccountTypeRuntime::is_schedule_due`](crate::AccountTypeRuntime::is_schedule_due),
  [`schedule_dates`](crate::AccountTypeRuntime::schedule_dates), and
  [`effective_calendar_names`](crate::AccountTypeRuntime::effective_calendar_names), which apply the
  active rule version, date segment, and bound calendar automatically.

```rust
use std::sync::Arc;
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();

// US + Canada settlement calendars: Canada Day (Thu Jul 1) and US Independence Day Observed (Mon Jul 5)
let mut us = Calendar::new("US", false);
us.add("Independence Day (Observed)", d(2027, 7, 5));
let mut ca = Calendar::new("CA", false);
ca.add("Canada Day", d(2027, 7, 1));

// Daily interest stays unadjusted (`AnyDay`); redemption adjusts on joint ["US", "CA"]
let mut loan = AccountType::new("joint_settlement_loan");
for pos in ["principal", "accrued"] { loan.add_position_type(pos); }
loan.add_property_type("advance");
loan.add_date_type("maturity");
loan.add_rate_type("interest").add_tier(d(2027, 1, 1), rust_decimal::Decimal::MAX, dec!(0.073));
loan.add_transaction_type("advance", false).credit("principal");
loan.add_transaction_type("accrual", true).credit("accrued");
loan.add_transaction_type("cap", false).credit("principal").debit("accrued");
loan.add_transaction_type("repay", false).debit("principal");

loan.add_schedule_type(
    ScheduleType::new("init", Frequency::Daily, EndType::EndDate, "1", "account.start_date")
        .with_end_date("account.start_date"),
);
loan.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
loan.add_schedule_type(
    ScheduleType::new("settlement", Frequency::Monthly, EndType::EndDate, "1", "account.start_date + months(1)")
        .with_day_of_month("day(account.start_date)")
        .with_end_date("account.maturity")
        .with_adjustment(BusinessDayCalculation::NextBusinessDay),
);
loan.add_scheduled_transaction("init", "init", Timing::StartOfDay, "advance", "account.advance");
loan.add_scheduled_transaction(
    "accrual", "daily", Timing::EndOfDay, "accrual",
    "account.principal * accountType.interest.get_rate(value_date, account.principal) / 365",
);
loan.add_scheduled_transaction("cap", "settlement", Timing::EndOfDay, "cap", "account.accrued");
loan.add_instalment_type(InstalmentType {
    timing: Timing::EndOfDay,
    schedule: "settlement".into(),
    transaction_type: "repay".into(),
    solve_for_zero: "principal".into(),
    solve_for_date: "maturity".into(),
});

let rt = AccountTypeRuntime::builder(loan).calendar(us.clone()).calendar(ca).build()?;

// Account binds joint ["US", "CA"] via OpenParams::with_calendars; nominal maturity Sat 2027-07-03 shifts to Tue 2027-07-06
let mut acc = rt.open(
    OpenParams::new(d(2027, 1, 3))
        .with_property("advance", dec!(6_000))
        .with_date("maturity", d(2027, 7, 3))
        .with_calendars(["US", "CA"]),
)?;
assert_eq!(rt.effective_calendar_names(&acc, "settlement", d(2027, 7, 6))?, Some(["CA".into(), "US".into()].as_slice()));
assert!(!rt.is_schedule_due(&acc, "settlement", d(2027, 7, 3))?);
assert!(rt.is_schedule_due(&acc, "settlement", d(2027, 7, 6))?);
assert_eq!(rt.payment_cutoff(&acc)?, Some(d(2027, 7, 6)));

let solved = rt.calculate_payment(&mut acc, true)?;
assert_eq!(solved.balance, dec!(0));
rt.forecast(&mut acc, d(2027, 7, 7))?; // through shifted maturity cutoff EOD
assert_eq!(rt.position(&acc, "principal")?, dec!(0));

// US + Israel (Friday/Saturday weekend) with Modified Following (`NextBusinessDayThisMonthOrPrevious`):
let il = Calendar::new("IL", false).with_weekends(WeekendMask::FRIDAY_SATURDAY);
let joint_us_il = CalendarIndex::from_calculators(vec![Arc::new(us), Arc::new(il)]).unwrap();
let mod_following = Schedule::new(d(2027, 7, 31), EndType::EndDate, Frequency::Daily, 1)
    .with_adjustment(BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious);
assert_eq!(mod_following.get_all_dates(d(2027, 7, 31), Some(&joint_us_il)).unwrap(), vec![d(2027, 7, 29)]);
# Ok::<(), transaction_rules::Error>(())
```

For standalone date adjustment, `Calendar::to_index()` compiles a calendar directly.
Use `CalendarIndex::intersection` for compiled calendars and `CalendarIndex::from_calculators`
for custom calculators. The checked `try_get_previous_business_day`, `try_get_next_business_day`
and `try_get_calculated_business_day` methods return a `CalendarError` if adjustment fails.

## Solving a payment

[`calculate_payment`](crate::AccountTypeRuntime::calculate_payment) finds the instalment that
brings the balance in [`solve_for_zero`](crate::InstalmentType::solve_for_zero) to zero on its solve
date. That is a position, or a [named formula](#named-formulas) such as the total of principal and
interest owed. It must not grow as the payment grows.

1. Brent's method searches between −100,000,000 and 100,000,000, running a full forecast for each
   guess (13 or so for a 30-year mortgage). A formula that is zero for every payment that repays,
   such as `max(account.principal, 0)`, is searched by bisection instead (about 35 forecasts).
2. The root is rounded to the cent, and a whole-cent search with exact forecasts picks the
   **smallest payment that repays in full** (balance `<= 0`).
3. With `adjust_last_payment`, the final unfixed instalment on or before the solve date is reduced by
   the overpayment, repeating up to 5 times if interim interest shifts by a cent, so the balance
   ends at **exact zero** (or fails atomically with `Error::UnsolvablePayment` if exact zero cannot
   be reached). The last payment is always whole cents. This needs a balance that falls by exactly
   what is added to the last payment, below zero too, as a position or a sum of positions does. A
   formula that stays at zero when more is paid does not show the overpayment and is refused; one
   that falls at another rate, such as `account.principal * 2`, may not reach zero.

The account keeps the solved instalments; its positions are reset, ready to forecast.
End-of-day instalment schedules ([`Timing::EndOfDay`](crate::Timing)) evaluate through end-of-day
processing on the effective cutoff date so maturity-day EOD payments are included in the solve (public
[`forecast`](crate::AccountTypeRuntime::forecast) keeps the opening-of-day convention). When an
instalment schedule uses [`BusinessDayCalculation`](crate::BusinessDayCalculation) and its final
nominal occurrence shifts past contractual `maturity` onto a later business day, the solver extends
the solve window through [`payment_cutoff`](crate::AccountTypeRuntime::payment_cutoff)
(`max(maturity, latest eligible shifted maturity instalment)`) and checks that the cutoff does not
exceed the 50-year account horizon.

Version 0.3 adds partial re-solving and explicit slot control:

* [`calculate_payment_from`](crate::AccountTypeRuntime::calculate_payment_from) solves only the
  instalment slots on or after `from`, leaving earlier slots and user-fixed slots unchanged (and
  leaving the account unchanged on error).
* [`fix_instalment`](crate::AccountTypeRuntime::fix_instalment) and
  [`unfix_instalment`](crate::AccountTypeRuntime::unfix_instalment) lock and unlock individual
  payment dates. Unlike v0.2, `adjust_last_payment` adjusts the final slot without marking it fixed,
  so re-solving recalculates it cleanly.
* [`Solved::last_payment`](crate::Solved) always reports the actual final instalment on or before
  the solve date, including user-fixed final slots.
* When **every remaining slot to maturity is fixed**, solving leaves the slots unchanged and
  succeeds if `|balance| < 0.01`, or fails with [`Error::UnsolvablePayment`](crate::Error) naming
  the projected closing balance otherwise.
* [`instalments`](crate::AccountTypeRuntime::instalments) inspects the current `(Date, Decimal)`
  payment schedule, and [`apply_calculated_instalment`](crate::AccountTypeRuntime::apply_calculated_instalment)
  sets all unfixed slots directly while keeping fixed slots untouched.

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let day = |d| Date::new(2027, 1, d).unwrap();
let mut p = AccountType::new("short_eod_loan");
p.add_position_type("principal");
p.add_property_type("advance");
p.add_date_type("maturity");
p.add_transaction_type("advance", false).credit("principal");
p.add_transaction_type("repay", false).debit("principal");
p.add_schedule_type(ScheduleType::new("init", Frequency::Daily, EndType::EndDate, "1", "account.start_date")
    .with_end_date("account.start_date"));
p.add_schedule_type(ScheduleType::new("slots", Frequency::Daily, EndType::EndDate, "1", "account.start_date")
    .with_end_date("account.maturity"));
p.add_scheduled_transaction("init", "init", Timing::StartOfDay, "advance", "account.advance");
p.add_instalment_type(InstalmentType {
    timing: Timing::EndOfDay,
    schedule: "slots".into(),
    transaction_type: "repay".into(),
    solve_for_zero: "principal".into(),
    solve_for_date: "maturity".into(),
});

let rt = AccountTypeRuntime::new(p)?;
let mut acc = rt.open(
    OpenParams::new(day(1))
        .with_property("advance", dec!(100.01))
        .with_date("maturity", day(3)),
)?;

// 3 end-of-day instalments (Jan 1, 2, 3) solve to 33.34, 33.34, 33.33 = exact 0.00 balance:
let solved = rt.calculate_payment(&mut acc, true)?;
assert_eq!((solved.payment, solved.last_payment, solved.balance), (dec!(33.34), dec!(33.33), dec!(0)));
assert_eq!(
    rt.instalments(&acc),
    vec![(day(1), dec!(33.34)), (day(2), dec!(33.34)), (day(3), dec!(33.33))]
);

// Fix the maturity slot at 20.01 and re-solve only from day 2: day 1 stays 33.34, day 2 becomes 46.66:
rt.fix_instalment(&mut acc, day(3), dec!(20.01))?;
let partial = rt.calculate_payment_from(&mut acc, day(2), true)?;
assert_eq!((partial.payment, partial.last_payment), (dec!(46.66), dec!(20.01)));
assert_eq!(rt.instalments(&acc), vec![(day(1), dec!(33.34)), (day(2), dec!(46.66)), (day(3), dec!(20.01))]);

// Fixing every slot with a non-zero projected balance returns UnsolvablePayment:
rt.fix_instalment(&mut acc, day(1), dec!(30))?;
rt.fix_instalment(&mut acc, day(2), dec!(30))?;
assert!(matches!(rt.calculate_payment(&mut acc, true), Err(Error::UnsolvablePayment(_))));

// Unfixing day 2 allows re-solving from day 2 around fixed day 1 (30) and day 3 (20.01):
rt.unfix_instalment(&mut acc, day(2))?;
let res = rt.calculate_payment_from(&mut acc, day(2), true)?;
assert_eq!(res.payment, dec!(50.00));
rt.forecast(&mut acc, day(4))?; // day 4 start = after day 3 EOD
assert_eq!(rt.position(&acc, "principal")?, dec!(0));
# Ok::<(), transaction_rules::Error>(())
```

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

## Account types with strategies

Products are often variations of one kind of account: the same positions and transactions, but interest is added to
the balance in one and paid out in the other. Write what they share once, as an
[`AccountTypeDefinition`](crate::AccountTypeDefinition), and name what differs as a **strategy**. A
[`Product`](crate::Product) is then a small file with its choices. Both together give the full `AccountType`:

```text
account type (strategies)  +  product (choices)  --resolve-->  AccountType  -->  AccountTypeRuntime
```

```json
{
  "name": "deposit",
  "version": 1,
  "strategies": { "interest": ["capitalized", "paid"] },
  "scheduled_transactions": [
    { "name": "interest_accrued", "...": "..." },
    { "name": "interest_capitalized", "...": "...", "active_when": { "interest": "capitalized" } },
    { "name": "interest_paid", "...": "...", "active_when": { "interest": "paid" } }
  ]
}
```

```json
{
  "name": "income_saver", "version": 4,
  "account_type": "deposit", "account_type_version": 1,
  "choices": { "interest": "paid" }
}
```

The complete files are in [`examples/products/savings`][savings].

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let read = |name: &str| std::fs::read_to_string(
    format!("{}/examples/products/savings/{name}.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
let deposit: AccountTypeDefinition = serde_json::from_str(&read("account_type")).unwrap();
let d = |month, day| Date::new(2027, month, day).unwrap();

for (file, balance) in [("growth_saver", dec!(36_613.15)), ("income_saver", dec!(36_500))] {
    let product: Product = serde_json::from_str(&read(file)).unwrap();
    let rt = AccountTypeRuntime::new(deposit.resolve(&product)?)?;
    let mut acc = rt.open_live(OpenParams::new(d(1, 1)).with_property("annual_rate", dec!(0.0365)))?;
    rt.post(&mut acc, &ExternalTransaction::new("deposit", dec!(36_500), d(1, 1)))?;
    rt.advance(&mut acc, d(2, 1))?;                       // 31 nights at 3.65
    assert_eq!(rt.position(&acc, "balance")?, balance);   // 113.15 added, or paid out
}
# Ok::<(), transaction_rules::Error>(())
```

[savings]: https://github.com/FreeSideNomad/transaction-rules/tree/main/examples/products/savings

**In the account type**

- `strategies` lists each strategy with its choices, at least two.
- `active_when` can stand on a transaction type, a schedule, a scheduled or triggered transaction, a constraint, a named
  formula, a rate table, the instalment and a setting of an extension. Without it an item always applies. With several strategies all must hold;
  `{"fees": ["flat", "tiered"]}` means either choice.
- Two items of a kind can have one name if no product can have both. So a formula can have one form for each choice.
  Forms of one transaction type must stand next to each other.
- `values` are numbers that a product can set, with their usual ones: `"values": { "overdraft_limit": "0" }`. Formulas read
  them as `account.overdraft_limit`. Write them as strings: a JSON number such as `0.1234567890123456789` loses digits.
- `extensions` have a `config` that all products share. `settings` are those that depend on a choice, one entry for each
  form. `"optional": true` leaves the extension out of products that neither name it nor make one of its settings apply.
- In Rust, `Conditional::from(item).when("interest", "paid")` and `when_any("fees", &["flat", "tiered"])` do the same.

**In the product**

- `choices` has one choice for *every* strategy. There are no defaults, so a strategy added later is never overlooked.
- `values` and `extensions` replace those of the account type by name, each as a whole.
- A product names the version of its account type. Give the product a new `version` whenever you change its
  `account_type_version`. The crate cannot check this, and accounts save only the version of the product.

**All products of an account type have the same transaction types in the same order**, because a posting names its type by
number. One that a product does not have stays in the list with
[`inactive`](crate::TransactionType::inactive) set. Entering it is `Error::InvalidParams`, in a forecast too, and a product
in which something posts it is not built.

[`check`](crate::AccountTypeDefinition::check) finds the mistakes that do not depend on a product: unknown strategies, choices and
fields, a strategy on which nothing depends, two items that a product could have together, a value that no formula can read. `resolve` runs it
first. Run `resolve` and build a runtime for every product in a test of your product files: mistakes are found before an
account is opened. Two things are allowed and may not be what you meant: a formula that reads a position which nothing
fills with these choices reads zero, and a trigger on a type that the product does not have never runs.

**Changing a choice.** Give the product a new version and keep existing accounts on the old one, with a runtime for each
version in use. Do not list the old version in `compatible_versions` for this: the engine would run all days by the
new choice, also those before the change. To change one account from a date on, use
[account rules](#account-rules): `Suppress` one scheduled transaction and `Add` the other. The product must have the
transaction type that the added one posts, so leave `active_when` off types between which accounts may change.

## Saving and loading accounts

A [`ForecastAccount`](crate::ForecastAccount) serialises with serde too: parameters, positions,
schedules, posted transactions and instalment amounts. Working state the engine derives (due dates,
compiled lookups) is not saved, so a loaded forecast account must go through
[`reopen`](crate::AccountTypeRuntime::reopen) before it is forecast or solved. For live accounts,
prefer [`save_state`](crate::AccountTypeRuntime::save_state) and
[`load_state`](crate::AccountTypeRuntime::load_state); a directly deserialised
[`LiveAccount`](crate::LiveAccount) can be restored with
[`reopen_live`](crate::AccountTypeRuntime::reopen_live). Accounts use serde `flatten`, so 0.3
supports self-describing formats such as JSON (not non-self-describing binary formats such as
`postcard`). The compact forms do support those: [`AccountState`](crate::AccountState),
[`Transaction`](crate::Transaction), [`Details`](crate::Details), [`ExternalTransaction`](crate::ExternalTransaction) and
[`Pending`](crate::Pending). Deserialise each snapshot into its matching account type. Per-account objects
([`ForecastAccount::insert_extension`](crate::ForecastAccount::insert_extension) /
[`LiveAccount::insert_extension`](crate::LiveAccount::insert_extension)) are not saved either;
attach them again after loading.

An account records the name, product shape (`product_shape`) and runtime
id of the runtime that opened or reopened it, plus its resolved calendar selection and
[`AccountState::calendar_hash`](crate::AccountState) when any schedule uses calendars (`None` when
unadjusted). Every runtime method
(including `take_postings`, `position`, `schedule`, `is_schedule_due`, `evaluate` and
`resolved_on`, which returns `Result<Resolved, Error>`) rejects an account from another product or
runtime, and `reopen` / `reopen_live` / `load_state` rejects one whose product changed shape
(names, kinds, order, or field counts) or
whose resolved calendar bindings differ from the runtime's registered calendars.

For compatible product upgrades on live accounts (`version` and `compatible_versions`), `load_state`
loads states from listed product versions and re-validates attached rules against the new
product. If a compatible upgrade retired a frozen scheduled slot, replaying history over that day
refuses atomically with `Error::AccountMismatch` so stored frozen postings are never silently dropped.

An upgrade may also change what a transaction type does to the positions, for example a fee that now
credits `income` too. Days on which such a type was posted before the upgrade cannot be run again:
`post_back_valued`, `reverse` and a back-dated `apply_changes` that would include one are refused with
`Error::AccountMismatch`, which names the day. Running it again would change the balances without a
posting. The days after them can, and `max_back_value_days` after the upgrade no such day is left. To
correct an earlier day, post the correction on the business date. To avoid this, leave the type as it
is and add a new one. The same rules written in another order also count as a change.

Two changes are not noticed, so avoid them while days before the upgrade can still be run again:

* **Other position rules on an internal type.** Its postings are never issued, so the account has no
  record of them. A re-run of a day before the upgrade then uses the new rules, and the balances change
  without a posting.
* **Transaction types in another order.** Postings name their type by its place in the product. If two
  types with equal position rules swap places, a re-run takes the postings of one for the other's, with
  its triggers. Add new types at the end.

[`valuation_difference`](crate::valuation_difference) compares two transaction lists by
`(value_date, transaction_type)` and returns `Result<BTreeMap<Date, Vec<TransactionDifference>>, Error>`
(`Error::Arithmetic` on decimal overflow).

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

* **The business date** is the day a live account is on: start-of-day processing for it has run,
  external transactions can still be posted on it, and end-of-day processing hasn't run.
  `open_live` makes the start date the business date.
  Each day-end (`advance` or `roll`) moves it forward by one day, and nothing else moves it. It is not
  a *business day* as a calendar means it: day-ends run on weekends and holidays too.
* **`advance(acc, to)`** runs end-of-day for the business date, then start-of-day for the next, until
  `to` is the business date. `advance(acc, business date + 1)` is one day-end. The result is the same as a
  forecast to `to` with the same external transactions (end-of-day through the day before `to`).
* **`post(acc, tx)`** posts one external transaction on the business date: the type's validations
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
  transaction with a value date up to `max_back_value_days` before the business date. The account keeps
  the positions at the start of each of those days (snapshots). The engine restores the snapshot of
  the value date, checks the transaction type's validations against the account state on the value
  date immediately before posting the new transaction, and re-runs each day to the business date with the
  transaction included, re-posting the stored external postings passed in `history`. Scheduled and
  triggered postings are recomputed, except those of *frozen* types (capitalisation, tax, fees): a
  re-run posts exactly what `history` holds for them at their scheduled slot (and fails atomically
  with `Error::AccountMismatch` if a compatible product upgrade retired a frozen scheduled slot), so
  a closed period stays closed. Wherever a recomputed type's total for a value date differs from the
  stored total, the engine returns an **adjustment** posting for the difference (`positions_after`
  on adjustments reflects the balances on the business date after the re-run). Stored with the other postings,
  adjustments keep the stored totals equal to the account's current view, so a later back-dated
  posting adjusts only by its own effect.
* **Postings are never deleted.** Whatever is called, the engine only adds postings: one that was
  issued, taken or not, is never removed, changed or moved, and its `sequence` is never used again. A
  mistake is put right by further postings. So the application stores every posting it takes and
  deletes none, and after every call the postings, stored and untaken, add up to the account's
  positions (except positions that a type sets or an internal type changes).
* **Value date and action date.** Each posting has both: `value_date`, the day from which it counts,
  and `action_date`, the day on which it was booked. The engine sets the action date, it is not an
  input, and it never changes. A posting of the day being processed has the same date in both, on a
  live account, in `pending` and in a forecast. A back-valued posting, what it triggers, and every
  adjustment and reversal are booked on the business date, for an earlier value date. For example, a
  payment that is reversed because it bounced:

  | value date | action date | amount  | |
  |------------|-------------|---------|---|
  | 1 February | 1 February  | 100.00  | the payment |
  | 1 February | 10 February | -100.00 | its reversal, booked when it bounced |

  Interest is right from 1 February, and a report as of 9 February still shows the payment: select by
  value date for what the balance should have been, and by action date for what was known. The action
  date is never before the value date and never goes back from one `sequence` to the next.
* **Reversing a posting.** [`reverse`](crate::AccountTypeRuntime::reverse) takes out one external
  posting: a returned cheque, a bounced payment, a keying error. It must be on the business date or at most
  `max_back_value_days` before it. As in back-valuation, the days from its value date are run again,
  but without it. The next `take_postings` returns
  * a **reversal** of the posting and of every posting it triggered, frozen ones too: the same value
    date and type, the opposite amount, and `reverses`, the sequence of the posting it takes out;
  * an adjustment wherever else a recomputed type's total for a value date changed.

  The account is then as if the posting had never been made, except for
  * **frozen postings**, unless it triggered them. Those made stay, and those *not* made because it
    counted stay unmade. Say a frozen late fee is due on the 5th unless the customer has paid. A
    payment on the 1st stops it, and bounces on the 10th: the reversal does not bring the fee back.
    Post the fee yourself, back-valued to the 5th if it should count from then, or do not freeze the
    type: then the re-run posts it, as an adjustment;
  * **instalment amounts** solved while it counted: solve again if they should change;
  * **constraints**: a reversal is never rejected, so one such as `account.balance >= 0` can be false
    after it.

  Only external postings can be reversed. For an instalment that the schedule posted, see
  [Taking back an instalment](#taking-back-an-instalment). A reversal cannot itself be reversed: post the
  transaction again, back-valued if need be.

  A posting that has not been taken yet can be reversed too. The untaken postings then need not be
  passed; they stay as they are, and the reversals follow them.
* **What to pass as `history`.** For `post_back_valued`, `reverse` and a back-dated `apply_changes`:
  every stored posting whose value date is on or after the first day run again, whatever it is. A
  reversed posting and its reversal are both passed like the others; the re-run leaves out both. The
  account remembers how many postings it issued for each of those days, with a digest of them, and
  refuses any other history: with a posting missing, added, twice or changed. The message names the
  first value date that differs. So store every field exactly as it was returned, the amount with all
  its decimals. Only the order of the postings, trailing zeros and `positions_after` do not matter.
  The digests in a saved state are whole numbers of up to 64 bits: a store that reads JSON numbers as
  floating point, as JavaScript does, changes them, so keep the state as text there.
* **A day-end computed in advance.** [`pending`](crate::AccountTypeRuntime::pending) computes
  the business date's day-end now, as if nothing else is posted that day, without changing the
  account: its postings, the positions after them and the next day's snapshot, as a serialisable
  [`Pending`](crate::Pending). [`roll`](crate::AccountTypeRuntime::roll) later closes the day with
  exactly those figures and evaluates nothing: the account ends as `advance` to the next day would
  leave it, and the next `take_postings` returns the postings. `roll` refuses a `Pending` with
  [`Error::StalePending`](crate::Error::StalePending) carrying a structured
  [`PendingStaleReason`](crate::PendingStaleReason):
  * `BusinessDateMismatch(pending_day)` — computed for another business date.
  * `TermsChanged` — `terms_hash` changed (rules, dated dates/properties, schedules, `start_date`, or
    resolved calendar bindings).
  * `ProductChanged` — `product_version` or `product_shape` changed.
  * `AccountChanged` — positions, sequence, or untaken postings observed by custom namespaces via
    `acc.transactions()` (`base_untaken`) changed after `pending` was computed.
  * `ShapeMismatch` — position counts or sequence deltas do not match the account's product.

  Recompute `Pending` whenever a custom formula's host inputs change, such as per-account
  extensions or data held outside the runtime. The built-in checks cover recorded engine state.
* **State.** [`save_state`](crate::AccountTypeRuntime::save_state) gives an
  [`AccountState`](crate::AccountState): positions, properties, dates (including value-dated
  dates), account rules, schedules, optional `calendar_names` and `calendar_hash`, the business date, the
  next sequence, the snapshots, and the number and digest of the postings issued for each of those
  days, with no posting history. Loading checks the product's name,
  `version`, shape (names, order and kinds of positions, properties, dates, schedules and transaction
  types), calendar bindings, and re-checks the account's rules against the runtime; a product that
  changed shape must list the old version in `compatible_versions`.

  The state's `business_date` is a public field, but it must be the day the saved balances belong to.
  Load an account that is behind with the date it was saved with, then `advance` it, which runs every
  day-end. Changing the date before loading skips those day-ends, without an error: their interest and
  instalments are missing. They are not lost for good. Back-valuing to a day before the gap, or any
  other re-run from there, runs the skipped days too and books what they should have posted as
  adjustments, which can surprise much later. Back-valuing to a skipped day is refused, because it has
  no snapshot until then.

```rust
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

let mut acc = rt.open_live(OpenParams::new(date(2027, 1, 1)))?;
let deposit = |amount, day| ExternalTransaction { transaction_type: "deposit".into(), amount, value_date: day, detail: None };
assert_eq!(rt.post(&mut acc, &deposit(dec!(1000), date(2027, 1, 1)))?, PostOutcome::Posted);
rt.advance(&mut acc, date(2027, 1, 4))?;                  // day-ends for 1, 2 and 3 January
let stored = rt.take_postings(&mut acc)?;                  // the deposit and three accruals of 0.10

let withdrawal = ExternalTransaction { transaction_type: "withdrawal".into(), amount: dec!(5000), value_date: date(2027, 1, 4), detail: None };
assert!(matches!(rt.post(&mut acc, &withdrawal)?, PostOutcome::Rejected { .. }));

// a deposit back-dated to 2 January: itself, then adjustments for 2 and 3 January
rt.post_back_valued(&mut acc, &deposit(dec!(1000), date(2027, 1, 2)), &stored[2..])?;
let out = rt.take_postings(&mut acc)?;
assert_eq!(out.iter().filter(|t| t.adjustment).map(|t| t.amount).collect::<Vec<_>>(), vec![dec!(0.1), dec!(0.1)]);

// that deposit bounces: its reversal, then adjustments back; the host stores these too
let stored: Vec<_> = stored.into_iter().chain(out).collect();
let bounced = stored.iter().rfind(|t| !t.system_generated).unwrap();
let since = |v| stored.iter().filter(|t| t.value_date >= v).cloned().collect::<Vec<_>>();
rt.reverse(&mut acc, bounced.sequence, &since(bounced.value_date))?;
let out = rt.take_postings(&mut acc)?;
assert_eq!((out[0].amount, out[0].reverses), (dec!(-1000), Some(bounced.sequence)));
assert_eq!(out[1..].iter().map(|t| t.amount).collect::<Vec<_>>(), vec![dec!(-0.1), dec!(-0.1)]);

let state = rt.save_state(&acc)?;                          // on 4 January; loaded on 6 January:
let mut late = state.clone();
let mut acc = rt.load_state(state)?;
rt.advance(&mut acc, date(2027, 1, 6))?;                   // right: runs the day-ends of 4 and 5 January
assert_eq!(rt.position(&acc, "accrued")?, dec!(0.5));

late.business_date = date(2027, 1, 6);                     // WRONG: skips them, so their interest is missing
let acc = rt.load_state(late)?;
assert_eq!(rt.position(&acc, "accrued")?, dec!(0.3));
# Ok::<(), transaction_rules::Error>(())
```

The next example shows `pending` / `roll`, structured `Error::StalePending` matching, `terms_hash`,
and `reopen_live` + `valuation_difference`:

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("live_pending");
p.version = 1;
p.add_position_type("balance");
p.add_property_type("bonus");
p.add_transaction_type("deposit", false).credit("balance");
p.add_transaction_type("bonus", false).credit("balance");
p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_scheduled_transaction("bonus", "daily", Timing::EndOfDay, "bonus", "account.bonus");
let rt = AccountTypeRuntime::new(p)?;

let mut acc = rt.open_live(OpenParams::new(d(2027, 1, 1)).with_property("bonus", dec!(1)))?;
let pend = rt.pending(&acc)?;
assert_ne!(pend.terms_hash, 0);

// Changing account terms invalidates the Pending day-end with PendingStaleReason::TermsChanged:
rt.apply_changes(&mut acc, &[AccountChange::Property { name: "bonus".into(), from: d(2027, 1, 1), value: dec!(2) }], &[])?;
let err = rt.roll(&mut acc, &pend).unwrap_err();
assert!(matches!(
    err,
    Error::StalePending { business_date, reason: PendingStaleReason::TermsChanged } if business_date == d(2027, 1, 1)
));

// Recompute pending after the change, serialise/restore LiveAccount directly via reopen_live, then roll:
let pend2 = rt.pending(&acc)?;
let raw: LiveAccount = serde_json::from_str(&serde_json::to_string(&acc).unwrap()).unwrap();
let mut reopened = rt.reopen_live(raw)?;
rt.roll(&mut reopened, &pend2)?;
assert_eq!(reopened.business_date(), d(2027, 1, 2));
let postings = rt.take_postings(&mut reopened)?;
assert_eq!(rt.position(&reopened, "balance")?, dec!(2));

// valuation_difference compares two transaction lists by (date, type):
let diff = valuation_difference(rt.product(), &pend.postings, &postings)?;
assert_eq!(diff[&d(2027, 1, 1)][0].amount, dec!(1.00));
# Ok::<(), transaction_rules::Error>(())
```

### Live accounts with an instalment

A live account can hold a loan or mortgage. [`open_live`](crate::AccountTypeRuntime::open_live)
stores the instalment slots that [`open`](crate::AccountTypeRuntime::open) would derive, and
day-end processing posts each one on its (adjusted) date at its stored amount, as a forecast does.

* **Past instalments are history.** Slots on or before the business date, including an end-of-day slot
  on the business date itself that has not posted yet, cannot be solved, fixed or unfixed: the calls
  return `Error::InvalidParams`. Slots after the business date can.
* **Same calls as a forecast account.**
  [`calculate_payment`](crate::AccountTypeRuntime::calculate_payment),
  [`calculate_payment_from`](crate::AccountTypeRuntime::calculate_payment_from),
  [`fix_instalment`](crate::AccountTypeRuntime::fix_instalment),
  [`unfix_instalment`](crate::AccountTypeRuntime::unfix_instalment),
  [`apply_calculated_instalment`](crate::AccountTypeRuntime::apply_calculated_instalment),
  [`instalments`](crate::AccountTypeRuntime::instalments) and
  [`payment_cutoff`](crate::AccountTypeRuntime::payment_cutoff) take either account
  ([`ChangeableAccount`](crate::ChangeableAccount)). On a live account a solve starts from the live
  positions on the business date (after today's postings), not from the opening, and changes only the
  slots after the business date. Solved on the start date, a live account gets the payment a forecast
  account gets.
* **Forecasting from today.** [`projection`](crate::AccountTypeRuntime::projection) returns a
  [`ForecastAccount`](crate::ForecastAccount) that continues the live account from the business date's
  positions, with no postings; the live account is not changed. Forecast or solve it like any
  forecast account. [`ForecastAccount::forecast_from`](crate::ForecastAccount::forecast_from) names
  the business date it starts from.
  A projection cannot be changed: [`apply_changes`](crate::AccountTypeRuntime::apply_changes)
  refuses it with `Error::InvalidParams`. To see what a change would do, apply it to a clone of the
  live account and take a projection of that clone:

  ```text
  let mut changed = live.clone();
  rt.apply_changes(&mut changed, &changes, &history)?;
  let mut projection = rt.projection(&changed)?;
  ```
* **Changes.** `apply_changes` on a live account with an instalment re-derives the slots after the
  business date under the new terms and re-solves them from the batch's earliest affected date or the
  day after the business date, whichever is later, returning the result in
  [`Applied::solved`](crate::Applied::solved). A back-dated batch, like a back-valued posting,
  first re-runs the days within the back-valuation window; the re-run posts each past instalment
  at its stored amount (a frozen instalment type is reposted from `history`), so it never produces
  an instalment adjustment.
* **State.** [`AccountState::instalments`](crate::AccountState::instalments) holds the slots as
  `(date, amount, fixed)`; `load_state` and `reopen_live` refuse slots after the business date that are
  not the product's instalment dates under the account's terms. Solving, fixing or unfixing a slot
  makes an earlier [`Pending`](crate::Pending) stale (`PendingStaleReason::TermsChanged`).

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/products/mortgage.json")).unwrap();
let rt = AccountTypeRuntime::new(serde_json::from_str(&json).unwrap())?;
let d = |y, m, day| Date::new(y, m, day).unwrap();
let params = OpenParams::new(d(2025, 1, 15))
    .with_property("advance", dec!(500_000))
    .with_property("payment", dec!(0))
    .with_date("end_date", d(2055, 1, 15));

let mut live = rt.open_live(params)?;
let first = rt.calculate_payment(&mut live, true)?.payment;
rt.advance(&mut live, d(2025, 3, 20))?; // posts the 2025-02-15 and 2025-03-15 instalments
rt.take_postings(&mut live)?;

// Past instalments are history; a prepayment today lowers the future ones.
assert!(rt.fix_instalment(&mut live, d(2025, 3, 15), dec!(1)).is_err());
let prepay = ExternalTransaction { transaction_type: "redemption".into(), amount: dec!(50_000), value_date: d(2025, 3, 20), detail: None };
rt.post(&mut live, &prepay)?;
rt.take_postings(&mut live)?;
let solved = rt.calculate_payment(&mut live, true)?;
assert!(solved.payment < first);
assert_eq!(rt.instalments(&live)[1], (d(2025, 3, 15), first));

// A projection from today's positions leaves the live account alone.
let mut end = rt.projection(&live)?;
rt.forecast(&mut end, d(2055, 1, 15))?;
assert_eq!(rt.position(&end, "principal")?, dec!(0));
assert_eq!(live.business_date(), d(2025, 3, 20));
# Ok::<(), transaction_rules::Error>(())
```

### Taking back an instalment

`reverse` refuses an instalment that the schedule posted: the slot is still due, so running the day again
would only post it again. When the bank reports that such a direct debit failed, post the opposite
with an external type, back-valued to the day of the instalment. The interest is then as if nothing
had been paid, and a later re-run keeps both postings.

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |m, day| Date::new(2027, m, day).unwrap();
let mut p = AccountType::new("loan");
p.max_back_value_days = 30;
p.add_position_type("balance");
p.add_position_type("accrued");
p.add_date_type("maturity");
p.add_transaction_type("advance", false).credit("balance");
p.add_transaction_type("instalment", false).debit("balance");
p.add_transaction_type("failed_instalment", false).credit("balance"); // the opposite
p.add_transaction_type("accrual", true).credit("accrued");
p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_scheduled_transaction("accrual", "daily", Timing::EndOfDay, "accrual", "account.balance * 0.0001");
p.add_schedule_type(ScheduleType::new("monthly", Frequency::Monthly, EndType::EndDate, "1",
    "account.start_date + months(1)").with_end_date("account.maturity"));
p.add_instalment_type(InstalmentType {
    timing: Timing::StartOfDay,
    schedule: "monthly".into(),
    transaction_type: "instalment".into(),
    solve_for_zero: "balance".into(),
    solve_for_date: "maturity".into(),
});
let rt = AccountTypeRuntime::new(p)?;
let external = |name: &str, amount, value_date| ExternalTransaction { transaction_type: name.into(), amount, value_date, detail: None };

let mut acc = rt.open_live(OpenParams::new(d(1, 1)).with_date("maturity", d(12, 1)))?;
rt.post(&mut acc, &external("advance", dec!(1100), d(1, 1)))?;
assert_eq!(rt.calculate_payment(&mut acc, false)?.payment, dec!(100)); // 11 instalments
rt.advance(&mut acc, d(2, 5))?;
let stored = rt.take_postings(&mut acc)?;

// 5 February: the direct debit of 1 February failed
let failed = stored.iter().rfind(|t| t.system_generated && t.amount == dec!(100)).unwrap();
let history: Vec<_> = stored.iter().filter(|t| t.value_date >= failed.value_date).cloned().collect();
assert!(rt.reverse(&mut acc.clone(), failed.sequence, &history).is_err());
let back = external("failed_instalment", failed.amount, failed.value_date);
assert_eq!(rt.post_back_valued(&mut acc, &back, &history)?, PostOutcome::Posted);
assert_eq!(rt.position(&acc, "balance")?, dec!(1100));
// 35 days of interest on 1100: 31 in January and 4 in February
assert_eq!(rt.position(&acc, "accrued")?, dec!(3.85));
# Ok::<(), transaction_rules::Error>(())
```

The amount is owed again, but no slot collects it: take it with an external payment, or solve the
later instalments again with `calculate_payment`.

If payments often fail, let the product wait for real ones. The schedule then posts only what is due,
to a position of its own, for example an amount held as a property; the customer's payment is an
external type that debits both `due` and `balance`. A payment that fails is then an external posting
that `reverse` takes out, and `account.due` shows the arrears.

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
    "month_end", Frequency::Monthly, EndType::NoEnd, "1", "account.start_date",
).with_day_of_month("31"));
product.add_scheduled_transaction("monthly_fee", "month_end", Timing::EndOfDay, "monthly_fee", "5");

let rt = AccountTypeRuntime::new(product)?;
let mut acc = rt.open_live(OpenParams::new(date(2027, 1, 1)))?;
rt.post(&mut acc, &ExternalTransaction {
    transaction_type: "deposit".into(), amount: dec!(1000), value_date: date(2027, 1, 1), detail: None,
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
  * **Change from the business date or later (`A >= business_date`):** no recompute (`history` is ignored). The new
    terms apply from now on — later external postings today, today's end of day and all later days
    (and remain in effect if a later back-dated posting replays `business_date`). What today's start of
    day or earlier postings already posted is not revisited. `Pending` carries `terms_hash`, so
    `roll` still refuses any `Pending` computed before the change.
  * **Back-dated change (`A < business_date`):** re-runs from `A` through the business date through the
    back-valuation path (within `max_back_value_days`, using `history` for `A..=business_date`) and
    emits adjustment postings (with `parent: None`) wherever a non-frozen type's daily total
    changed. Product constraints never reject a change.
* **Frozen types.** During a back-dated re-run (`apply_changes`, `post_back_valued` or `reverse`), a frozen
  type always re-posts exactly what `history` holds for `(day, type)` at its scheduled slot,
  whether or not the rule is still active or due on that day under the new rules. A back-dated
  waiver of a frozen fee therefore leaves already-posted fees untouched (no adjustment).
  Because the re-run re-posts a day's stored postings of a frozen type in each phase that posts
  it, a frozen type may be scheduled at most once, and if the instalment also posts it, that
  scheduled transaction must use the instalment's timing. A product, or the union of its account
  rules, that breaks either rule is refused with `Error::InvalidProduct` (or `InvalidRule`). To
  post a scheduled amount in another phase, give it its own frozen type.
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
* **Instalment re-solving.** On a live account with an instalment, `apply_changes` re-solves only
  the slots after the business date (see "Live accounts with an instalment"). On a forecast account with
  an instalment, `apply_changes` re-derives the instalment slots from the resolved schedule and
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
* **Inspection, upgrades, calendar revisions and expression caching.** Use
  [`rules`](crate::AccountTypeRuntime::rules) to read attached versions,
  [`resolved_on`](crate::AccountTypeRuntime::resolved_on) to inspect the effective rules on a day
  ([`Resolved`](crate::Resolved), [`Source`](crate::Source)),
  [`check_rules`](crate::AccountTypeRuntime::check_rules) to validate
  stored accounts' rules against a candidate product version (and account-level calendar bindings)
  before deploying it, and [`is_schedule_due`](crate::AccountTypeRuntime::is_schedule_due) to test
  adjusted due dates under the active rule version and date segment. Keep registered calendars
  immutable by naming revisions explicitly (`US_2027_V1`, `US_2027_V2`) and switching accounts via
  `RuleAction::Replace(RuleBody::Schedule { ... })`: future changes preserve historical `frozen`
  postings, and back-dated `Replace` replays shift non-frozen schedules onto the new calendar while
  leaving frozen slots untouched. Account-rule expressions are compiled through a bounded
  runtime-wide cache keyed by text
  ([`RuntimeBuilder::expression_cache_capacity`](crate::RuntimeBuilder::expression_cache_capacity));
  plain decimal literals skip compilation and caching.

### Five account-rule recipes

#### 1. Atomic supersede (`Close` + `Attach`) in one batch

Add a capped standing order on an account schedule (`account:so`), then supersede it atomically at
`2027-04-15` without overlap or gap:

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("checking");
p.add_position_type("balance");
p.add_transaction_type("deposit", false).credit("balance");
p.add_transaction_type("standing_order_out", false).debit("balance");
p.add_constraint("covered", "account.balance >= 0", "insufficient_funds");
let rt = AccountTypeRuntime::new(p)?;

let mut acc = rt.open_live(OpenParams::new(d(2027, 3, 1)))?;
rt.post(&mut acc, &ExternalTransaction { transaction_type: "deposit".into(), amount: dec!(500), value_date: d(2027, 3, 1), detail: None })?;
rt.take_postings(&mut acc)?;

let sched = AccountRule {
    id: "so-sched".into(),
    effective_from: d(2027, 3, 15),
    effective_to: None,
    recorded_on: d(2027, 3, 1),
    action: RuleAction::Add(RuleBody::Schedule {
        definition: ScheduleType::new("so", Frequency::Monthly, EndType::NoEnd, "1", "date(2027, 3, 15)"),
        evaluated: None,
    }),
};
let so_rule = |id: &str, from, amount: &str| AccountRule {
    id: id.into(),
    effective_from: from,
    effective_to: None,
    recorded_on: from,
    action: RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
        name: "so".into(),
        schedule: "account:so".into(),
        timing: Timing::StartOfDay,
        transaction_type: "standing_order_out".into(),
        amount_expression: amount.into(),
    })),
};
rt.apply_changes(&mut acc, &[
    AccountChange::Attach(sched),
    AccountChange::Attach(so_rule("so-v1", d(2027, 3, 15), "min(200, max(0, account.balance))")),
], &[])?;

rt.advance(&mut acc, d(2027, 4, 1))?;
assert_eq!(rt.take_postings(&mut acc)?.len(), 1);
assert_eq!(rt.position(&acc, "balance")?, dec!(300));

// Atomic supersede: close v1 at Apr 15 and attach v2 from Apr 15 in one batch.
rt.apply_changes(&mut acc, &[
    AccountChange::Close { id: "so-v1".into(), effective_to: d(2027, 4, 15) },
    AccountChange::Attach(so_rule("so-v2", d(2027, 4, 15), "min(350, max(0, account.balance))")),
], &[])?;
rt.advance(&mut acc, d(2027, 4, 16))?;
// Capped at remaining balance (300), so balance stops at 0 rather than overdrawing:
assert_eq!(rt.position(&acc, "balance")?, dec!(0));
# Ok::<(), transaction_rules::Error>(())
```

#### 2. Negotiated rate override (`Replace` `Rate`) + account-local `accountRate` table (`Add` `Rate`)

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("treasury_saver");
p.add_position_type("balance");
p.add_position_type("accrued");
p.add_rate_type("interest").add_tier(d(2027, 1, 1), dec!(1_000_000_000), dec!(0.0365));
p.add_transaction_type("deposit", false).credit("balance");
p.add_transaction_type("accrual", true).credit("accrued");
p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_scheduled_transaction("accrual", "daily", Timing::EndOfDay, "accrual",
    "account.balance * accountType.interest.get_rate(value_date, account.balance) / 365");
let rt = AccountTypeRuntime::new(p)?;

let mut acc = rt.open_live(OpenParams::new(d(2027, 1, 1)))?;
rt.post(&mut acc, &ExternalTransaction { transaction_type: "deposit".into(), amount: dec!(1000), value_date: d(2027, 1, 1), detail: None })?;
rt.take_postings(&mut acc)?;

let negotiated = AccountRule {
    id: "neg-base".into(),
    effective_from: d(2027, 1, 2),
    effective_to: Some(d(2027, 1, 4)),
    recorded_on: d(2027, 1, 1),
    action: RuleAction::Replace(RuleBody::Rate {
        name: "interest".into(),
        tiers: vec![RateTier { from: dec!(0), to: dec!(1_000_000_000), rate: dec!(0.073) }],
    }),
};
let bonus_table = AccountRule {
    id: "bonus-tbl".into(),
    effective_from: d(2027, 1, 2),
    effective_to: Some(d(2027, 1, 4)),
    recorded_on: d(2027, 1, 1),
    action: RuleAction::Add(RuleBody::Rate {
        name: "bonus".into(),
        tiers: vec![RateTier { from: dec!(0), to: dec!(1_000_000_000), rate: dec!(0.0365) }],
    }),
};
let bonus_accrual = AccountRule {
    id: "bonus-accr".into(),
    effective_from: d(2027, 1, 2),
    effective_to: Some(d(2027, 1, 4)),
    recorded_on: d(2027, 1, 1),
    action: RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
        name: "bonus_accrual".into(),
        schedule: "daily".into(),
        timing: Timing::EndOfDay,
        transaction_type: "accrual".into(),
        amount_expression: "account.balance * accountRate.bonus.get_rate(value_date, account.balance) / 365".into(),
    })),
};
rt.apply_changes(&mut acc, &[
    AccountChange::Attach(negotiated),
    AccountChange::Attach(bonus_table),
    AccountChange::Attach(bonus_accrual),
], &[])?;

// Jan 1: 0.10; Jan 2 & 3: 0.20 (negotiated) + 0.10 (accountRate.bonus) each -> total 0.70
rt.advance(&mut acc, d(2027, 1, 4))?;
assert_eq!(rt.position(&acc, "accrued")?, dec!(0.7));
# Ok::<(), transaction_rules::Error>(())
```

#### 3. Forecast loan batch: payment holiday (`Suppress`) + maturity extension (`Date`) + margin (`Property`)

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/products/mortgage.json")).unwrap();
let mut p: AccountType = serde_json::from_str(&json).unwrap();
p.add_property_type("margin");
p.scheduled_transactions.iter_mut().find(|s| s.name == "interestAccrued").unwrap().amount_expression =
    "account.principal * (accountType.interest.get_rate(value_date, account.principal) + account.margin) / 365".into();
let rt = AccountTypeRuntime::new(p)?;

let mut acc = rt.open(
    OpenParams::new(d(2025, 1, 15))
        .with_property("advance", dec!(500_000))
        .with_property("payment", dec!(0))
        .with_property("margin", PropertyValue::dated([(d(2025, 1, 15), dec!(0))]))
        .with_date("end_date", d(2055, 1, 15)),
)?;
let initial = rt.calculate_payment(&mut acc, false)?.payment;

let holiday = AccountRule {
    id: "holiday-1".into(),
    effective_from: d(2026, 1, 15),
    effective_to: Some(d(2026, 4, 15)),
    recorded_on: d(2025, 12, 1),
    action: RuleAction::Suppress { kind: RuleKind::Schedule, name: "redemption".into() },
};
let applied = rt.apply_changes(&mut acc, &[
    AccountChange::Attach(holiday),
    AccountChange::Date { name: "end_date".into(), from: d(2026, 1, 15), value: d(2057, 1, 15) },
    AccountChange::Property { name: "margin".into(), from: d(2026, 1, 15), value: dec!(0.005) },
], &[])?;
let re_solved = applied.solved.expect("batch re-solved from 2026-01-15");
assert_ne!(re_solved.payment, initial);
assert!(!rt.instalments(&acc).iter().any(|(dt, _)| *dt >= d(2026, 1, 15) && *dt < d(2026, 4, 15)));
rt.forecast(&mut acc, d(2057, 1, 15))?;
assert!(rt.position(&acc, "principal")? <= dec!(0));
# Ok::<(), transaction_rules::Error>(())
```

#### 4. Back-dated live `apply_changes` emitting adjustment postings

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("non_frozen_fee");
p.max_back_value_days = 15;
p.add_position_type("balance");
p.add_transaction_type("deposit", false).credit("balance");
p.add_transaction_type("monthly_fee", false).debit("balance"); // non-frozen: back-dated waiver adjusts
p.add_schedule_type(ScheduleType::new("month_end", Frequency::Monthly, EndType::NoEnd, "1", "account.start_date").with_day_of_month("31"));
p.add_scheduled_transaction("monthly_fee", "month_end", Timing::EndOfDay, "monthly_fee", "10");
let rt = AccountTypeRuntime::new(p)?;

let mut acc = rt.open_live(OpenParams::new(d(2027, 1, 1)))?;
rt.post(&mut acc, &ExternalTransaction { transaction_type: "deposit".into(), amount: dec!(1000), value_date: d(2027, 1, 1), detail: None })?;
rt.advance(&mut acc, d(2027, 2, 3))?;
let stored = rt.take_postings(&mut acc)?;
let history: Vec<_> = stored.into_iter().filter(|t| t.value_date >= d(2027, 1, 25)).collect();

let back_waiver = AccountRule {
    id: "back-waive".into(),
    effective_from: d(2027, 1, 25),
    effective_to: None,
    recorded_on: d(2027, 2, 3),
    action: RuleAction::Suppress { kind: RuleKind::ScheduledTransaction, name: "monthly_fee".into() },
};
rt.apply_changes(&mut acc, &[AccountChange::Attach(back_waiver)], &history)?;
let adjustments = rt.take_postings(&mut acc)?;
assert_eq!(adjustments.len(), 1);
assert!(adjustments[0].adjustment);
assert_eq!(adjustments[0].parent, None);
assert_eq!(adjustments[0].amount, dec!(-10.00));
assert_eq!(rt.position(&acc, "balance")?, dec!(1000.00));
# Ok::<(), transaction_rules::Error>(())
```

#### 5. Pre-deploy `check_rules` and point-in-time `resolved_on` / `rules`

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("upgrade_check");
p.add_position_type("balance");
p.add_rate_type("interest").add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.02));
p.add_transaction_type("interest", false).credit("balance");
p.add_schedule_type(ScheduleType::new("monthly", Frequency::Monthly, EndType::NoEnd, "1", "account.start_date").with_day_of_month("31"));
p.add_scheduled_transaction("interest", "monthly", Timing::EndOfDay, "interest",
    "account.balance * accountType.interest.get_rate(value_date, account.balance) / 12");
let rt = AccountTypeRuntime::new(p)?;

let promo_rate = AccountRule {
    id: "promo-1".into(),
    effective_from: d(2027, 2, 1),
    effective_to: Some(d(2027, 4, 1)),
    recorded_on: d(2027, 1, 15),
    action: RuleAction::Replace(RuleBody::Rate {
        name: "interest".into(),
        tiers: vec![RateTier { from: dec!(0), to: dec!(1_000_000), rate: dec!(0.05) }],
    }),
};
// Validate stored rule sets against a candidate runtime before deploying:
rt.check_rules(&[promo_rate.clone()], &[])?;

let acc = rt.open_live(OpenParams::new(d(2027, 1, 1)).with_rule(promo_rate))?;
assert_eq!(rt.rules(&acc).len(), 1);
assert_eq!(rt.resolved_on(&acc, d(2027, 1, 31))?.rates, vec![("interest".into(), Source::Product)]);
assert_eq!(
    rt.resolved_on(&acc, d(2027, 2, 15))?.rates,
    vec![("interest".into(), Source::Replaced { id: "promo-1".into() })]
);
assert_eq!(rt.resolved_on(&acc, d(2027, 4, 1))?.rates, vec![("interest".into(), Source::Product)]);
# Ok::<(), transaction_rules::Error>(())
```

## Extensions

Some things do not fit in positions and formulas: a list of invoices, or which payment settled what.
An [`Extension`](crate::Extension) is code with its own typed state for each account. The application writes and
registers it; the product names it and holds its configuration. Use one when a product would otherwise need positions that are
no balances, or many triggers to keep them in step. If a formula or an
[account type with strategies](#account-types-with-strategies) can say it, prefer that.

This one keeps a customer's invoices. Each purchase is due after some days, and a payment settles the oldest first:

```rust
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde::{Deserialize, Serialize};
use transaction_rules::{*, jiff::ToSpan};

struct Invoices;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Terms { days: i64 }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Invoice { due: Date, open: Decimal }

impl Extension for Invoices {
    const NAME: &'static str = "invoices";
    const VERSION: u32 = 1;
    type Config = Terms;          // from the product
    type State = Vec<Invoice>;    // one for each account

    fn check(_: &Terms, product: &AccountType) -> Result<(), Error> {
        for needed in ["purchase", "payment", "overpaid"] {
            if !product.transaction_types.iter().any(|t| t.name == needed) {
                return Err(Error::InvalidProduct(format!("invoices need transaction type '{needed}'")));
            }
        }
        Ok(())
    }

    fn open(_: &Terms, _: &ExtensionContext) -> Result<Vec<Invoice>, Error> { Ok(Vec::new()) }

    fn on_event(terms: &Terms, context: &ExtensionContext, event: &ExtensionEvent, mut invoices: StateMut<Self>)
        -> Result<Vec<(String, Decimal)>, Error> {
        match *event {
            ExtensionEvent::Transaction { transaction_type: "purchase", amount, .. } => {
                let due = context.day().saturating_add(terms.days.days());
                invoices.push(Invoice { due, open: amount });
            }
            ExtensionEvent::Transaction { transaction_type: "payment", amount: mut left, .. } => {
                for invoice in invoices.iter_mut() {
                    let part = left.min(invoice.open);
                    invoice.open -= part;
                    left -= part;
                }
                invoices.retain(|i| !i.open.is_zero());   // keep only what is still open
                return Ok(vec![("overpaid".into(), left)]); // zero is not posted
            }
            _ => {}
        }
        Ok(Vec::new())
    }

    fn numbers(_: &Terms) -> Vec<String> { vec!["overdue".into()] }

    fn number(_: &Terms, invoices: &Vec<Invoice>, _: &str, day: Date) -> Decimal {
        invoices.iter().filter(|i| i.due < day).map(|i| i.open).sum()
    }
}

let mut p = AccountType::new("customer");
p.max_back_value_days = 60;
for name in ["owed", "credit", "late"] { p.add_position_type(name); }
p.add_transaction_type("purchase", false).credit("owed");
p.add_transaction_type("payment", false).debit("owed");
p.add_transaction_type("overpaid", false).credit("owed").credit("credit");
p.add_transaction_type("late", false).credit("late");
p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
// a formula reads what the extension knows
p.add_scheduled_transaction("late", "daily", Timing::EndOfDay, "late", "account.invoices.overdue * 0.001");
p.extensions.insert("invoices".into(),
    serde_json::from_str(r#"{ "version": 1, "config": { "days": 30 } }"#).unwrap());

let rt = AccountTypeRuntime::builder(p).extension::<Invoices>().build()?;
let d = |month, day| Date::new(2027, month, day).unwrap();
let mut acc = rt.open_live(OpenParams::new(d(1, 1)))?;
rt.post(&mut acc, &ExternalTransaction::new("purchase", dec!(1000), d(1, 1)))?; // due on 31 January
rt.advance(&mut acc, d(2, 5))?;
assert_eq!(rt.position(&acc, "late")?, dec!(4)); // the nights of 1 to 4 February
let stored = rt.take_postings(&mut acc)?;

// The payment was made on 3 February and comes in late: two nights are taken back.
let from = d(2, 3);
let history: Vec<_> = stored.into_iter().filter(|t| t.value_date >= from).collect();
rt.post_back_valued(&mut acc, &ExternalTransaction::new("payment", dec!(1200), from), &history)?;
assert_eq!(rt.position(&acc, "late")?, dec!(2));
assert_eq!(rt.position(&acc, "credit")?, dec!(200));
assert_eq!(acc.extension_state::<Invoices>(), Some(&vec![]));
# Ok::<(), transaction_rules::Error>(())
```

The extension has no code for corrections. The engine put its state back to 3 February and ran the days again, and the
differences became adjustments.

A product whose extension is not registered, has another version or refuses its configuration does not build.
Do not confuse this with [`insert_extension`](crate::LiveAccount::insert_extension), which attaches an object of the
application, such as customer data, that the engine neither saves nor takes back in time.

- **It hears events and answers with postings.** A day goes: `StartOfDay`, the transactions scheduled at
  the start of the day, those from outside, the transactions scheduled at its end, `EndOfDay`. Each
  posting is a `Transaction` event too, before its own triggers run. The answer is a list of transaction
  types and amounts. The engine posts them as it does triggered transactions, with rounding, position
  rules and triggers. No extension hears of these.
- **A transaction can say more.** The `detail` of an external transaction is JSON that only extensions
  read, such as the invoice that a payment is for. [`take_details`](crate::AccountTypeRuntime::take_details)
  returns it: store it with the postings and pass it with them in a
  [`PostingHistory::new`](crate::PostingHistory::new). A history with another detail, or without it, is refused. The
  store may change the order of keys but not a number, so write amounts as strings, as everywhere. `null` is no detail.
- **It knows** the day, the account's numbers and dates as formulas read them, and the due dates of
  schedules, also those to come. It cannot start a forecast.
- **It can look ahead**: `context.number_on("day_rate", day)` reads a named formula with `value_date` on
  another day, such as the interest that 1.00 costs on a day to come. The terms are those in force on
  the day of the event, as for due dates: a new rate counts from its own day, however late or early it
  is entered. A formula that reads a position or an extension, itself or through another formula, is
  refused. A function or namespace of the application that reads one is not noticed. List the formulas in [`reads_on`](crate::Extension::reads_on) to have that found when the
  product is built.
- **Formulas read its numbers** as `account.invoices.overdue`, so interest, validations and constraints
  stay formulas.
- **Terms stay in the account.** Read a property or a date from the context when it is needed. A copy of it in the state
  does not hear of a change on the opening day, and one entered later would then give another result.
- **It cannot reject an entry.** An error from it fails the call and changes nothing. It must not panic: if the application
  catches that, the account cannot be used any more. For a refusal with a reason, let a
  validation or constraint read one of its numbers.
- **Post only what the general ledger needs.** The state itself needs no postings.
- **Keep only what is still open, and write only what changes.** The account holds a copy of the state for
  each day on which it changed. What is settled can leave the state on the day it is settled, also if
  that day can still be changed: a late entry starts from a copy in which it is open. The postings tell
  the rest.
- **A product with more than one states their order**: `"extension_order": ["invoices", "arrears"]`, each
  name once. Each event goes to the first one, then what it answers is posted, then the event goes to the
  next.
- **An extension reads those before it**: `context.number("invoices.overdue")` and
  `context.date("invoices.oldest_due")`, or a formula with `account.invoices.overdue`. It lists the names
  in [`reads`](crate::Extension::reads), so that a product with the wrong order does not build. A read of
  one that runs later, or of itself, is an error, never the number from before the event. Where there may
  be no date, `context.date_if_any` tells that from an error. One thing to know: triggers and position
  rules of what an extension posts run at once, so a formula in them sees the later extensions as they
  were before the event.

**Changed numbers can be published next to changed positions.** An extension that posts nothing changes
without a sign. So the product lists the numbers that the outside wants to hear of, `"publish":
["level"]` beside `config`, and the application compares them around each call:

```rust,ignore
let before = rt.published_numbers(&acc)?;
rt.advance(&mut acc, tomorrow)?;
for change in rt.number_changes(&before, &acc)? {
    publish(change.name, change.before, change.after); // "arrears.level", 0, 1
}
```

It compares the values of the business date before and after the call. A late entry that runs many days
again is one change, that of today. List a level, not a count of days, which changes every day. For a new
account there is nothing to compare: read the numbers.

**The state is a copy and the transactions after it.** A live account keeps the state of now and, as far
back as `max_back_value_days`, the state before each day, one copy for all days on which it stays the
same. When a late entry, a reversal or a back-dated change of terms comes in, the engine takes the copy
for its date and runs the days from there, as it does with the balances. The history to pass and the
adjustments are the same as without an extension, and no earlier day is run again.

An extension must therefore do the same each time. [`check_run_again`](crate::AccountTypeRuntime::check_run_again)
runs an account's days again, compares the totals of each day, the balances and the states, and checks that the states can be saved: use it in the extension's
tests.

**Limits.** A product with an extension cannot have frozen transaction types. A saved state has the extension's
`VERSION`, and only that version loads: raise it when `Config` or `State` changes, and before the upgrade let accounts run on
the old code or convert the saved JSON (`extensions` and `extension_snapshots` of
[`AccountState`](crate::AccountState)) yourself. In the same way an existing account cannot get an extension that a new
version of its product adds, until its saved JSON has a state for it.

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
| building the runtime          | `Formula`, `InvalidProduct` | unknown names, wrong argument counts or type errors in a formula; duplicate rule names; invalid, duplicate or unregistered calendar names, conflicting defaults, or adjusted schedule with no calendars registered; reserved `accountRate` namespace; reserved `start_date` name; a named formula whose name is taken or that is too deep or too large, or whose name cannot be read; a cycle of triggers or named formulas; a day of month on a schedule that is not monthly; an extension that is not registered, has another version or refuses its configuration, and a wrong `extension_order`; something that posts an inactive transaction type |
| resolving a product           | `InvalidProduct` | an unknown or missing choice; another version of the account type; a setting that does not go with the choices; a formula that reads what is not active |
| opening an account            | `InvalidParams`, `InvalidRule`, `InvalidProduct`, `Formula` | missing `start_date` or property; unknown property or date; a schedule interval below 1 or day of month outside 1 to 31; unknown account calendar, unresolved adjusted schedule, opening occurrence shifting before `start_date`, or shifted maturity cutoff exceeding horizon; invalid `OpenParams::rules` |
| live accounts                 | `InvalidParams`, `UntakenPostings`, `OutsideBackValueWindow`, `StalePending`, `AccountMismatch`, `InvalidRule`, `Arithmetic` | a value date that isn't the business date (`post`) or is outside the back-valuation window; postings not taken before `post_back_valued`, `reverse`, `apply_changes` or `save_state`; reversing a posting that is unknown, already reversed or not external; a history that is not exactly what was issued, or lacks a detail; an inactive transaction type; details not taken before `save_state`; an error of an extension (`Formula`); a saved state without its extension or of another version of it (`AccountMismatch`); days posted under other position rules (`AccountMismatch`); a stale `Pending` in `roll` (`PendingStaleReason::BusinessDateMismatch(day)` etc.); a state whose `business_date` is before `start_date`, saved under another product, version, shape, mismatched `calendar_hash` or incompatible rules; instalment slots after the business date that don't match the product; solving, fixing or unfixing an instalment on or before the business date (`InvalidParams`) |
| account changes               | `InvalidRule`, `InvalidParams`, `UntakenPostings`, `OutsideBackValueWindow`, `UnsolvablePayment` | overlapping rule periods; unknown target rule, calendar or `accountRate` table; uncovered `accountRate` reader; trigger cycle or kind conflict; unsolvable loan batch |
| forecasting & schedule queries| `Formula`, `InvalidParams`, `Arithmetic` | a forecast to more than 50 years after the account's start; a formula fails on a date (`error calculating accrual on 2025-01-01: division by zero`), including a missing rate tier inside an expression (`Formula`; direct `RateType::get_rate`/`get_fee` returns `InvalidParams`); an external transaction of an unknown type; account schedule queries on an adjusted schedule with no calendar (`InvalidParams`); checked position/fee overflow or unadjustable calendar boundary / fully closed month (`Arithmetic`) |
| solving                       | `UnsolvablePayment`, `Formula` | the product has no instalment; all remaining instalments are fixed with a non-zero projected balance; adjusted solve fails to reach exact zero; Brent's method finds no sign change |
| any runtime method            | `AccountMismatch` | the account belongs to another product or runtime, or must be reopened after loading |

A failed forecast leaves the account part-way through; forecast it again after fixing the cause.
A failed live call (`advance`, `post`, `post_back_valued`, `reverse`), `apply_changes` or `calculate_payment`
leaves the account unchanged.

## Upgrading from 0.5 to 0.6

What 0.5 saved loads: products, account states, live accounts, postings and pending day-ends. In code:

* `ExternalTransaction` has a new field, `detail`. Use
  [`ExternalTransaction::new`](crate::ExternalTransaction::new), or add `detail: None`.
* `AccountType`, `TransactionType` and `AccountState` have new fields too. They matter if you write these structs
  out without `..Default::default()`.
* `post_back_valued`, `reverse` and `apply_changes` take anything that converts into a
  [`PostingHistory`](crate::PostingHistory): `&Vec<Transaction>`, `&[Transaction]` and `&[]` work as before. For all else,
  such as `&mut Vec<Transaction>` or `&Arc<Vec<Transaction>>`, pass a slice: `&history[..]`.

Coming from 0.4, read the changes of 0.5.0 in `CHANGELOG.md` first. They are the larger step.

## What's new in 0.3.0 / Upgrading from 0.2.0

See `CHANGELOG.md` for the full release notes and [`crate::products`](crate::products) for 20 worked
financial-product examples using these features. Key changes when upgrading from 0.2.0:

* **Two account types over `AccountCore`:** `Account` is split into
  [`ForecastAccount`](crate::ForecastAccount) (`open`, `reopen`) and
  [`LiveAccount`](crate::LiveAccount) (`open_live`, `load_state`, `reopen_live`). Both dereference
  to [`AccountCore`](crate::AccountCore) with read-only getters (`start_date()`, `positions()`,
  `transactions()`, ...). `Account::apply_calculated_instalment` moved to
  [`AccountTypeRuntime::apply_calculated_instalment`](crate::AccountTypeRuntime::apply_calculated_instalment).
* **Account rules and atomic batches:** [`AccountRule`](crate::AccountRule),
  [`AccountChange`](crate::AccountChange), [`AccountTypeRuntime::apply_changes`](crate::AccountTypeRuntime::apply_changes),
  `accountRate.<name>`, [`check_rules`](crate::AccountTypeRuntime::check_rules),
  [`rules`](crate::AccountTypeRuntime::rules), [`resolved_on`](crate::AccountTypeRuntime::resolved_on),
  and [`RuntimeBuilder::expression_cache_capacity`](crate::RuntimeBuilder::expression_cache_capacity).
* **Value-dated dates and implicit reads:** [`OpenParams::dates`](crate::OpenParams::dates) takes
  [`DateValue`](crate::DateValue); `account.<property>` and `account.<date>` now read the value on
  `value_date` directly (`account.<name>[date]` remains for explicit lookups). `start_date` is
  reserved.
* **Named transactions & native business-day adjustment:** [`ScheduledTransaction`](crate::ScheduledTransaction)
  and [`TriggeredTransaction`](crate::TriggeredTransaction) take a unique `name` first.
  [`BusinessDayCalculation`](crate::BusinessDayCalculation) adds
  `NextBusinessDayThisMonthOrPrevious` (Modified Following) and full runtime support via
  [`business_calendar`](crate::business_calendar) (`Calendar`, `WeekendMask`,
  `BusinessDayCalculation`, `BusinessDayCalculator`, `CalendarIndex`, `calendar_namespace`),
  `RuntimeBuilder::{calendar, calendar_calculator, default_calendar, default_calendars}`,
  `Schedule` / `ScheduleType` `.with_adjustment` / `.with_calendar` / `.with_calendars`,
  `OpenParams::{with_calendar, with_calendars}`,
  `AccountTypeRuntime::{is_schedule_due, effective_calendar_names, check_rules_with_calendars, payment_cutoff}`,
  and `AccountState::{calendar_names, calendar_hash}`. Direct `Schedule` queries
  (`is_due`, `is_due_on`, `get_all_dates`, plus `*_with`) now return `Result<_, Error>`.
* **Structured errors & hardened results:** `Error` replaces `safe_expr::Error`; `take_postings`,
  `resolved_on` and `valuation_difference` return `Result<_, Error>`; `Pending`, `Applied`,
  `Resolved`, `TransactionDifference` and `Source` are `#[non_exhaustive]`.
* **Persistence break:** Transaction-rules 0.3 rejects 0.2.0 account snapshots, compact state,
  and pending day-ends. Open accounts and compute new pending day-ends with 0.3.
