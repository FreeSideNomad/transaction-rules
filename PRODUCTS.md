# Financial Product Catalog

Twenty complete, realistic financial products modeled with `transaction-rules` `0.3.0`. Every
product models interest, yield, or finance charges and includes its business overview, structural
blueprint (`AccountType` configuration), a runnable doc-test with exact assertions, and design
notes for production ledgers and loan origination systems.

## Summary Index

| # | Product | Category | Mode | Key `0.3.0` Features |
|---|---------|----------|------|----------------------|
| 1 | [Everyday Interest-Bearing Checking Account](#1-everyday-interest-bearing-checking-account) | Retail & Term Deposits | `LiveAccount` | Tiered `maximum_precision` credit interest + monthly cap, waivable `frozen` monthly fee, `balance >= 0` constraint, `RuleAction::Add` capped standing order (`account:<name>`), `Suppress` waiver |
| 2 | [Tiered High-Yield Savings Account with Withholding Tax](#2-tiered-high-yield-savings-account-with-withholding-tax) | Retail & Term Deposits | `LiveAccount` | Tiered `get_fee` interest, `maximum_precision` accrual, frozen capitalisation & triggered tax via dated `account.tax_rate`, `post_back_valued` |
| 3 | [Term Deposit / Certificate of Deposit (CD) with Early Withdrawal Penalty & Rollover](#3-term-deposit--certificate-of-deposit-cd-with-early-withdrawal-penalty--rollover) | Retail & Term Deposits | `LiveAccount` | Daily interest accrual, `account.maturity` dated date, triggered early-withdrawal penalty via `get_fee`, rollover via `AccountChange::Date` |
| 4 | [Bonus / Goal Saver with Conditional Bonus Interest](#4-bonus--goal-saver-with-conditional-bonus-interest) | Retail & Term Deposits | `LiveAccount` | Internal monthly tracker, `per_account` extension, conditional bonus accrual, promotional `Replace` `Rate` |
| 5 | [30-Year Fixed-Rate Amortising Mortgage](#5-30-year-fixed-rate-amortising-mortgage) | Mortgages | `ForecastAccount` | `calculate_payment(..., true)`, `fix_instalment`, payment holiday `Suppress`, maturity extension `AccountChange::Date` auto re-solve |
| 6 | [Adjustable-Rate / Tracker Mortgage](#6-adjustable-rate--tracker-mortgage) | Mortgages | `ForecastAccount` | Base rate + value-dated `account.margin` property, mid-term rate reset via `AccountChange::Property` re-solving from reset date |
| 7 | [Interest-Only-Then-Amortising Mortgage](#7-interest-only-then-amortising-mortgage) | Mortgages | `ForecastAccount` | Date-bounded IO interest payout, amortisation start after `io_end`, `calculate_payment_from` after IO expiry |
| 8 | [Balloon / Residual-Value Commercial Mortgage](#8-balloon--residual-value-commercial-mortgage) | Mortgages | `ForecastAccount` | Fixed final balloon via `fix_instalment` on maturity, `calculate_payment` solving level amortising instalments around the balloon |
| 9 | [Personal Instalment Loan with Origination Fee & Payment Holiday](#9-personal-instalment-loan-with-origination-fee--payment-holiday) | Consumer Loans & Leases | `ForecastAccount` | Triggered origination fee added to principal, `Timing::EndOfDay` maturity instalments, 2-month payment holiday via `Suppress` |
| 10 | [Auto / Equipment Finance Lease with Residual Buyout](#10-auto--equipment-finance-lease-with-residual-buyout) | Consumer Loans & Leases | `ForecastAccount` | Interest-bearing lease principal (`lease_rate`), fixed residual buyout via `fix_instalment`, level lease instalments + servicing fee |
| 11 | [Deferred-Interest Promotional Retail Financing](#11-deferred-interest-promotional-retail-financing) | Consumer Loans & Leases | `ForecastAccount` | Daily accrual into `deferred_interest`, waived when paid off by `account.promo_end`, capitalised if balance remains + `calculate_payment_from` |
| 12 | [Student Loan with Grace Period & Capitalised In-School Interest](#12-student-loan-with-grace-period--capitalised-in-school-interest) | Consumer Loans & Leases | `ForecastAccount` | In-school accrual before `account.repayment_start`, grace-end capitalisation, amortisation to `account.maturity`, grace extension via `AccountChange::Date` |
| 13 | [Overdraft Facility with Credit Limit Constraint & Tiered Usage Fee](#13-overdraft-facility-with-credit-limit-constraint--tiered-usage-fee) | Credit Cards & Revolving Credit | `LiveAccount` | `balance >= -account.overdraft_limit`, debit interest on negative balance, tiered `get_fee`, temporary limit increase via `AccountChange::Property` |
| 14 | [TSYS-Style Revolving Credit Card with Grace Period & Payment Waterfall](#14-tsys-style-revolving-credit-card-with-grace-period--payment-waterfall) | Credit Cards & Revolving Credit | `LiveAccount` | Separate `purchases`/`cash_advances`/`balance_transfers` plans, grace period vs immediate cash interest, 5-stage CARD Act payment waterfall triggers, 0% BT `Replace` `Rate`, limit `AccountChange::Property`, late-fee `Suppress` |
| 15 | [Revolving Credit Facility (RCF) with Undrawn Commitment Fee](#15-revolving-credit-facility-rcf-with-undrawn-commitment-fee) | Credit Cards & Revolving Credit | `LiveAccount` | Drawn interest + undrawn commitment fee against `account.facility_limit`, negotiated `Replace` `Rate` + `Add` `Rate` (`accountRate.<name>`) |
| 16 | [Trade Finance / Invoice Factoring Advance](#16-trade-finance--invoice-factoring-advance) | Credit Cards & Revolving Credit | `LiveAccount` | `advance` & `reserve` positions, daily discount fee on funded advance, triggered factoring commission on drawdown, settlement receipts |
| 17 | [Interest-Bearing Escrow / Trust Account with Joint Holiday Calendar](#17-interest-bearing-escrow--trust-account-with-joint-holiday-calendar) | Treasury Bonds, Escrow & Custody | `LiveAccount` | Daily escrow yield accrual + capitalisation, native `BusinessDayAdjustment::NextWorkingDay` on joint `["US", "CA"]` calendars + `calendar_namespace`, `frozen` custody fee |
| 18 | [Fixed-Coupon Treasury Bond](#18-fixed-coupon-treasury-bond) | Treasury Bonds, Escrow & Custody | `LiveAccount` | Face-value position, unadjusted daily coupon accrual, Modified Following (`NextWorkingDayThisMonthOrPrevious`) coupons + `NextWorkingDay` redemption via `OpenParams::with_calendars`, rollover via `AccountChange::Date` |
| 19 | [Brokerage Margin Account with Tiered Margin Interest & Custody Fee](#19-brokerage-margin-account-with-tiered-margin-interest--custody-fee) | Treasury Bonds, Escrow & Custody | `LiveAccount` | `cash` & `margin_loan` positions, daily margin interest, `RuleAction::Add` `Rate` (`accountRate.<name>`), tiered daily custody fee via `get_daily_fee`, back-dated `apply_changes` |
| 20 | [Treasury Target-Balance Sweeping Account](#20-treasury-target-balance-sweeping-account) | Treasury Bonds, Escrow & Custody | `LiveAccount` | `operating` & `sweep_reserve` positions, EOD excess sweep & shortfall pull-back with `min`/`max`, `accountRate` negotiated bonus tier |

---

## Category A — Retail Deposits, Term Deposits & Everyday Banking

### 1. Everyday Interest-Bearing Checking Account

* **Business overview:** An everyday consumer checking account earning tiered daily credit interest
  capitalised at month-end, with a non-negative balance constraint, a `frozen` monthly maintenance
  fee waivable via `Suppress`, and customer-configured standing orders capped at available funds.
* **Model blueprint:**
  * **Positions:** `balance`, `accrued`
  * **Rate tables:** `credit_interest` (`0..=5_000` at `0.73%`, `5_000..=1_000_000` at `1.46%`)
  * **Transaction types:** `deposit` (`Credit balance`), `withdrawal` (`Debit balance`),
    `accrual` (`Credit accrued`, `maximum_precision`), `capitalise` (`Credit balance`, `Debit accrued`,
    `frozen`), `monthly_fee` (`Debit balance`, `frozen`), `standing_order_out` (`Debit balance`)
  * **Constraints:** `covered`: `account.balance >= 0`

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("everyday_checking");
p.add_position_type("balance");
p.add_position_type("accrued");
let rate = p.add_rate_type("credit_interest");
rate.add_tier(d(2027, 1, 1), dec!(5_000), dec!(0.0073));
rate.add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.0146));

p.add_transaction_type("deposit", false).credit("balance")
    .validate("transaction.amount > 0", "positive_amount");
p.add_transaction_type("withdrawal", false).debit("balance");
p.add_transaction_type("accrual", true).credit("accrued");
p.add_transaction_type("capitalise", false).credit("balance").debit("accrued").frozen();
p.add_transaction_type("monthly_fee", false).debit("balance").frozen();
p.add_transaction_type("standing_order_out", false).debit("balance");
p.add_constraint("covered", "account.balance >= 0", "insufficient_funds");

p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_schedule_type(ScheduleType::new("month_end", Frequency::MonthEnd, EndType::NoEnd, "1", "account.start_date"));
p.add_scheduled_transaction(
    "accrual", "daily", Timing::EndOfDay, "accrual",
    "round(accountType.credit_interest.get_fee(value_date, 0, max(0, account.balance)) / 365, 10)",
);
p.add_scheduled_transaction("capitalise", "month_end", Timing::EndOfDay, "capitalise", "account.accrued");
p.add_scheduled_transaction("monthly_fee", "month_end", Timing::EndOfDay, "monthly_fee", "5");

let rt = AccountTypeRuntime::new(p)?;
let mut acc = rt.open_live(OpenParams::new(d(2027, 1, 1)))?;
assert_eq!(rt.post(&mut acc, &ExternalTransaction {
    transaction_type: "deposit".into(), amount: dec!(10_000), value_date: d(2027, 1, 1),
})?, PostOutcome::Posted);
assert_eq!(rt.take_postings(&mut acc)?.len(), 1);

// Attach a capped standing order (15th of each month) and waive the February fee.
let so_sched = AccountRule {
    id: "so-sched".into(),
    effective_from: d(2027, 1, 15),
    effective_to: None,
    recorded_on: d(2027, 1, 1),
    action: RuleAction::Add(RuleBody::Schedule {
        definition: ScheduleType::new("rent", Frequency::Monthly, EndType::NoEnd, "1", "date(2027, 1, 15)"),
        evaluated: None,
    }),
};
let so_tx = AccountRule {
    id: "so-tx".into(),
    effective_from: d(2027, 1, 15),
    effective_to: None,
    recorded_on: d(2027, 1, 1),
    action: RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
        name: "rent".into(),
        schedule: "account:rent".into(),
        timing: Timing::StartOfDay,
        transaction_type: "standing_order_out".into(),
        amount_expression: "min(6000, max(0, account.balance))".into(),
    })),
};
let feb_waiver = AccountRule {
    id: "waive-feb".into(),
    effective_from: d(2027, 2, 1),
    effective_to: Some(d(2027, 3, 1)),
    recorded_on: d(2027, 1, 1),
    action: RuleAction::Suppress { kind: RuleKind::ScheduledTransaction, name: "monthly_fee".into() },
};
rt.apply_changes(&mut acc, &[
    AccountChange::Attach(so_sched),
    AccountChange::Attach(so_tx),
    AccountChange::Attach(feb_waiver),
], &[])?;

rt.advance(&mut acc, d(2027, 3, 1))?;
// Jan 1..14 (14d): 10k earns 0.30/day = 4.20; Jan 15 SO -6000 -> 4000 earns 0.08/day * 17d = 1.36 -> Jan cap 5.56, fee -5 -> 4000.56.
// Feb 1..14 (14d): 4000.56 earns ~0.0800112/day; Feb 15 SO capped at 4000.56 -> 0.00; Feb 28 fee suppressed; Feb cap 1.12.
assert_eq!(rt.position(&acc, "balance")?, dec!(1.12));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** Because scheduled transactions are not checked against product
  constraints, always cap debiting standing-order formulas with `min(amount, max(0, account.balance))`.
  Marking `monthly_fee` and `capitalise` as `frozen()` keeps closed month-end postings immutable
  across later back-valued transactions.

---

### 2. Tiered High-Yield Savings Account with Withholding Tax

* **Business overview:** A savings account accruing progressive tiered interest daily at full
  decimal precision, capitalising interest at month-end, and deducting statutory withholding tax
  based on each customer's value-dated tax rate. Back-dated deposits adjust uncapitalised daily
  accruals automatically.
* **Model blueprint:**
  * **Positions:** `balance`, `accrued`, `tax_withheld`
  * **Properties:** `tax_rate` (value-dated)
  * **Rate tables:** `interest` (`0..=10_000` at `1.825%`, `10_000..=1_000_000` at `3.65%`)
  * **Transaction types:** `deposit`, `accrual` (`maximum_precision`), `capitalise` (`frozen`),
    `withholding_tax` (`frozen`)
  * **Triggers:** `capitalise` triggers `withholding_tax` (`transaction.amount * account.tax_rate`)

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("hys_tax");
p.max_back_value_days = 15;
for pos in ["balance", "accrued", "tax_withheld"] {
    p.add_position_type(pos);
}
p.add_property_type("tax_rate");
let rate = p.add_rate_type("interest");
rate.add_tier(d(2027, 1, 1), dec!(10_000), dec!(0.01825));
rate.add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.0365));

p.add_transaction_type("deposit", false).credit("balance");
p.add_transaction_type("accrual", true).credit("accrued");
p.add_transaction_type("capitalise", false).credit("balance").debit("accrued").frozen();
p.add_transaction_type("withholding_tax", false).debit("balance").credit("tax_withheld").frozen();

p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_schedule_type(ScheduleType::new("month_end", Frequency::MonthEnd, EndType::NoEnd, "1", "account.start_date"));
p.add_scheduled_transaction(
    "accrual", "daily", Timing::EndOfDay, "accrual",
    "round(accountType.interest.get_fee(value_date, 0, max(0, account.balance)) / 365, 10)",
);
p.add_scheduled_transaction("capitalise", "month_end", Timing::EndOfDay, "capitalise", "account.accrued");
p.add_trigger_transaction("wht", "capitalise", "withholding_tax", "transaction.amount * account.tax_rate");

let rt = AccountTypeRuntime::new(p)?;
let mut acc = rt.open_live(
    OpenParams::new(d(2027, 1, 1))
        .with_property("tax_rate", PropertyValue::dated([(d(2027, 1, 1), dec!(0.20))])),
)?;
let dep = |amt, day| ExternalTransaction { transaction_type: "deposit".into(), amount: amt, value_date: day };
rt.post(&mut acc, &dep(dec!(10_000), d(2027, 1, 1)))?;
rt.advance(&mut acc, d(2027, 1, 4))?; // 3 days * 0.50/day = 1.50 accrued
let stored = rt.take_postings(&mut acc)?;
assert_eq!(rt.position(&acc, "accrued")?, dec!(1.5));

// Back-dated deposit of 10,000 on Jan 2 moves into the 3.65% tier (+1.00/day for Jan 2 & Jan 3).
rt.post_back_valued(&mut acc, &dep(dec!(10_000), d(2027, 1, 2)), &stored[2..])?;
let back_out = rt.take_postings(&mut acc)?;
let adjs: Vec<_> = back_out.iter().filter(|t| t.adjustment).map(|t| t.amount).collect();
assert_eq!(adjs, vec![dec!(1.0), dec!(1.0)]);

rt.advance(&mut acc, d(2027, 2, 1))?;
// Jan 1: 0.50; Jan 2..31 (30 days): 1.50/day -> 45.50 total interest; 20% WHT = 9.10.
assert_eq!(rt.position(&acc, "tax_withheld")?, dec!(9.10));
assert_eq!(rt.position(&acc, "balance")?, dec!(20036.40));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** Progressive tiering uses `accountType.interest.get_fee(value_date, 0, balance)`
  rather than `get_rate`, so the first `$10,000` earns `1.825%` and only the excess earns `3.65%`.
  Both `capitalise` and `withholding_tax` must share `frozen()` status because frozen types can
  only trigger other frozen types.

---

### 3. Term Deposit / Certificate of Deposit (CD) with Early Withdrawal Penalty & Rollover

* **Business overview:** A fixed-term deposit (Certificate of Deposit) that locks principal until
  `account.maturity`, accrues daily interest, pays out principal and rounded interest on maturity,
  assesses a triggered percentage penalty on early redemptions, and supports rolling over the
  maturity date via `AccountChange::Date`.
* **Model blueprint:**
  * **Positions:** `principal`, `accrued`, `payouts`, `penalties`
  * **Dates:** `maturity` (value-dated)
  * **Rate tables:** `cd_rate` (`3.65%`), `early_penalty` (`2%`)
  * **Transaction types:** `fund`, `early_withdrawal` (triggers `penalty`), `accrual` (`maximum_precision`),
    `maturity_payout` (credits `payouts`, debits `principal` and `accrued`)
  * **Schedules:** `daily` accrual (`StartOfDay`) and `maturity_sched` (`start = "account.maturity"`, `end = "account.maturity"`, `EndOfDay`)

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("term_deposit_cd");
for pos in ["principal", "accrued", "payouts", "penalties"] {
    p.add_position_type(pos);
}
p.add_date_type("maturity");
p.add_rate_type("cd_rate").add_tier(d(2027, 1, 1), dec!(10_000_000), dec!(0.0365));
p.add_rate_type("early_penalty").add_tier(d(2027, 1, 1), dec!(10_000_000), dec!(0.02));

p.add_transaction_type("fund", false).credit("principal");
p.add_transaction_type("early_withdrawal", false).debit("principal")
    .validate("value_date < account.maturity", "use_maturity_payout")
    .validate("transaction.amount <= account.principal", "exceeds_principal");
p.add_transaction_type("penalty", false).debit("principal").credit("penalties");
p.add_transaction_type("accrual", true).credit("accrued");
p.add_transaction_type("maturity_principal", false).credit("payouts").debit("principal");
p.add_transaction_type("maturity_interest", false).credit("payouts").debit("accrued");

p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_schedule_type(ScheduleType::new("maturity_sched", Frequency::Daily, EndType::EndDate, "1", "account.maturity")
    .with_end_date("account.maturity"));

p.add_scheduled_transaction(
    "accrual", "daily", Timing::StartOfDay, "accrual",
    "account.principal * accountType.cd_rate.get_rate(value_date, account.principal) / 365",
);
p.add_scheduled_transaction(
    "maturity_principal", "maturity_sched", Timing::EndOfDay, "maturity_principal",
    "account.principal",
);
p.add_scheduled_transaction(
    "maturity_interest", "maturity_sched", Timing::EndOfDay, "maturity_interest",
    "round(account.accrued, 2)",
);
p.add_trigger_transaction(
    "early_pen", "early_withdrawal", "penalty",
    "accountType.early_penalty.get_fee(value_date, 0, transaction.amount)",
);

let rt = AccountTypeRuntime::new(p)?;
let mut acc = rt.open_live(
    OpenParams::new(d(2027, 1, 1)).with_date("maturity", d(2027, 1, 11)),
)?;
rt.post(&mut acc, &ExternalTransaction {
    transaction_type: "fund".into(), amount: dec!(10_000), value_date: d(2027, 1, 1),
})?;
rt.advance(&mut acc, d(2027, 1, 6))?;
// Take 1,000 early on Jan 6 -> 2% penalty (20) reduces principal from 9,000 to 8,980.
assert_eq!(rt.post(&mut acc, &ExternalTransaction {
    transaction_type: "early_withdrawal".into(), amount: dec!(1000), value_date: d(2027, 1, 6),
})?, PostOutcome::Posted);
assert_eq!(rt.position(&acc, "penalties")?, dec!(20));
assert_eq!(rt.position(&acc, "principal")?, dec!(8980));
rt.take_postings(&mut acc)?;

// Rollover maturity from Jan 11 to Jan 16 before Jan 11 arrives; payout schedule segment moves to Jan 16.
rt.apply_changes(&mut acc, &[AccountChange::Date {
    name: "maturity".into(), from: d(2027, 1, 6), value: d(2027, 1, 16),
}], &[])?;
rt.advance(&mut acc, d(2027, 1, 12))?;
assert_eq!(rt.position(&acc, "payouts")?, dec!(0)); // not paid on old maturity Jan 11

rt.advance(&mut acc, d(2027, 1, 17))?;
assert!(rt.position(&acc, "payouts")? > dec!(8980));
assert_eq!(rt.position(&acc, "principal")?, dec!(0));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** Placing `accrual` at `Timing::StartOfDay` and `maturity_payout` at
  `Timing::EndOfDay` guarantees that after `maturity_payout` closes out `principal`, the following
  day's accrual sees zero principal.

---

### 4. Bonus / Goal Saver with Conditional Bonus Interest

* **Business overview:** A goal-saver deposit account paying a base daily rate plus a conditional
  bonus rate only in months with no withdrawal (tracked via an `internal` flag position reset at
  month-end) and enhanced by a per-account customer loyalty tier via `per_account`, plus a
  promotional `Replace` `Rate` rule.
* **Model blueprint:**
  * **Positions:** `balance`, `accrued`, `withdrew_this_month`
  * **Rate tables:** `base_rate` (`1.825%`), `bonus_rate` (`1.825%`)
  * **Transaction types:** `deposit`, `withdrawal` (triggers `mark_withdrawal` `internal`),
    `accrual` (`maximum_precision`), `capitalise` (`frozen`), `bonus_payout` (`frozen`),
    `reset_flag` (`internal`)
  * **Extension:** `CustomerTier { loyalty_boost: Decimal }` via `per_account::<CustomerTier>("customer")`

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

#[derive(Debug)]
struct CustomerTier { loyalty_boost: rust_decimal::Decimal }

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("goal_saver");
for pos in ["balance", "accrued", "withdrew_this_month"] {
    p.add_position_type(pos);
}
p.add_rate_type("base_rate").add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.01825));
p.add_rate_type("bonus_rate").add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.01825));

p.add_transaction_type("deposit", false).credit("balance");
p.add_transaction_type("withdrawal", false).debit("balance");
p.add_transaction_type("mark_withdrawal", true).set("withdrew_this_month").internal();
p.add_transaction_type("reset_flag", true).set("withdrew_this_month").internal();
p.add_transaction_type("accrual", true).credit("accrued");
p.add_transaction_type("capitalise", false).credit("balance").debit("accrued").frozen();
p.add_transaction_type("bonus_payout", false).credit("balance").frozen();

p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_schedule_type(ScheduleType::new("month_end", Frequency::MonthEnd, EndType::NoEnd, "1", "account.start_date"));

p.add_trigger_transaction("flag_wd", "withdrawal", "mark_withdrawal", "1");
p.add_scheduled_transaction(
    "base_accrual", "daily", Timing::EndOfDay, "accrual",
    "account.balance * (accountType.base_rate.get_rate(value_date, account.balance) + customer.loyalty_boost) / 365",
);
p.add_scheduled_transaction(
    "bonus_payout", "month_end", Timing::EndOfDay, "bonus_payout",
    "account.withdrew_this_month == 0 ? round(account.balance * accountType.bonus_rate.get_rate(value_date, account.balance) / 12, 2) : 0",
);
p.add_scheduled_transaction("capitalise", "month_end", Timing::EndOfDay, "capitalise", "account.accrued");
p.add_scheduled_transaction("reset_flag", "month_end", Timing::EndOfDay, "reset_flag", "0");

let customer_ns = per_account::<CustomerTier>("customer")
    .field("loyalty_boost", |c: &CustomerTier| Ok(Value::Num(c.loyalty_boost)));
let rt = AccountTypeRuntime::builder(p).namespace(customer_ns).build()?;

let mut acc = rt.open_live(OpenParams::new(d(2027, 1, 1)))?;
acc.insert_extension(CustomerTier { loyalty_boost: dec!(0.00365) });
rt.post(&mut acc, &ExternalTransaction {
    transaction_type: "deposit".into(), amount: dec!(10_000), value_date: d(2027, 1, 1),
})?;
rt.take_postings(&mut acc)?;

// Promo boost on base_rate for January: 3.65% -> total daily rate (3.65% + 0.365%) = 1.10/day.
let promo = AccountRule {
    id: "promo-jan".into(),
    effective_from: d(2027, 1, 1),
    effective_to: Some(d(2027, 2, 1)),
    recorded_on: d(2027, 1, 1),
    action: RuleAction::Replace(RuleBody::Rate {
        name: "base_rate".into(),
        tiers: vec![RateTier { from: dec!(0), to: dec!(1_000_000), rate: dec!(0.0365) }],
    }),
};
rt.apply_changes(&mut acc, &[AccountChange::Attach(promo)], &[])?;
rt.advance(&mut acc, d(2027, 2, 1))?;
// 31 days * 1.10 = 34.10 base+loyalty + 10000 * 0.01825 / 12 (= 15.21) bonus = 49.31
assert_eq!(rt.position(&acc, "balance")?, dec!(10049.31));
assert_eq!(rt.position(&acc, "accrued")?, dec!(0));
assert_eq!(rt.position(&acc, "withdrew_this_month")?, dec!(0));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** Remember that `internal` postings (`mark_withdrawal`, `reset_flag`)
  never appear in `take_postings` and cannot trigger non-internal postings. Because per-account
  extensions are not serialised by `save_state`, re-attach `CustomerTier` via `insert_extension`
  after `load_state`.

---

## Category B — Mortgages & Long-Term Amortising Loans

### 5. 30-Year Fixed-Rate Amortising Mortgage

* **Business overview:** Standard 30-year fixed-rate residential mortgage with daily interest accrual,
  monthly capitalisation, level monthly repayments solved to exact zero balance, and full support
  for fixing custom slots, payment holidays (`Suppress`), and maturity extensions (`AccountChange::Date`).
* **Model blueprint:**
  * **Positions:** `principal`, `accrued`, `interest_capitalized`
  * **Properties / Dates:** `advance`, `payment`, `end_date`
  * **Rate tables:** `interest` (`5.25%`)
  * **Instalment:** `Timing::StartOfDay` on `redemption` solving `principal` to zero on `end_date`

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/products/mortgage.json")).unwrap();
let product: AccountType = serde_json::from_str(&json).unwrap();
let rt = AccountTypeRuntime::new(product)?;

let mut acc = rt.open(
    OpenParams::new(d(2025, 1, 15))
        .with_property("advance", dec!(500_000))
        .with_property("payment", dec!(0))
        .with_date("end_date", d(2055, 1, 15)),
)?;
let solved = rt.calculate_payment(&mut acc, true)?;
assert_eq!(solved.payment, dec!(2761.69));
assert_eq!(solved.last_payment, dec!(2760.29));

// Customer fixes first payment at 3,000, takes a 3-month payment holiday in 2026, and extends maturity by 2 years:
rt.fix_instalment(&mut acc, d(2025, 2, 15), dec!(3000))?;
let holiday = AccountRule {
    id: "hol-2026".into(),
    effective_from: d(2026, 1, 15),
    effective_to: Some(d(2026, 4, 15)),
    recorded_on: d(2025, 12, 1),
    action: RuleAction::Suppress { kind: RuleKind::Schedule, name: "redemption".into() },
};
let applied = rt.apply_changes(&mut acc, &[
    AccountChange::Attach(holiday),
    AccountChange::Date { name: "end_date".into(), from: d(2026, 1, 15), value: d(2057, 1, 15) },
], &[])?;
assert!(applied.solved.is_some());
assert_eq!(rt.instalments(&acc)[0], (d(2025, 2, 15), dec!(3000)));
rt.forecast(&mut acc, d(2057, 1, 15))?;
assert!(rt.position(&acc, "principal")? <= dec!(0));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** In 0.3, `fix_instalment` locks user-specified slots across
  subsequent re-solves, while `adjust_last_payment = true` adjusts the final slot without fixing it.
  `apply_changes` automatically re-derives slots from the batch's earliest affected date (`2026-01-15`)
  and re-solves to the new maturity (`2057-01-15`).

---

### 6. Adjustable-Rate / Tracker Mortgage

* **Business overview:** A mortgage whose daily interest rate equals a benchmark index rate table
  plus a customer-specific value-dated `margin` property. When the margin or tracker reset takes
  effect on a future date, `AccountChange::Property` re-solves only the instalments from that date
  forward.
* **Model blueprint:**
  * **Positions:** `principal`, `accrued`, `interest_capitalized`
  * **Properties / Dates:** `advance`, `payment`, `margin` (value-dated), `end_date`
  * **Accrual formula:** `account.principal * (accountType.interest.get_rate(value_date, account.principal) + account.margin) / 365`

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/products/mortgage.json")).unwrap();
let mut product: AccountType = serde_json::from_str(&json).unwrap();
product.name = "arm_mortgage".into();
product.add_property_type("margin");
product.scheduled_transactions.iter_mut().find(|s| s.name == "interestAccrued").unwrap().amount_expression =
    "account.principal * (accountType.interest.get_rate(value_date, account.principal) + account.margin) / 365".into();
let rt = AccountTypeRuntime::new(product)?;

let mut acc = rt.open(
    OpenParams::new(d(2025, 1, 15))
        .with_property("advance", dec!(400_000))
        .with_property("payment", dec!(0))
        .with_property("margin", PropertyValue::dated([(d(2025, 1, 15), dec!(0))]))
        .with_date("end_date", d(2055, 1, 15)),
)?;
let initial = rt.calculate_payment(&mut acc, false)?.payment;

// Rate reset on 2028-01-15 adds +1.00% margin; earlier 36 payments stay at `initial`.
let applied = rt.apply_changes(&mut acc, &[AccountChange::Property {
    name: "margin".into(), from: d(2028, 1, 15), value: dec!(0.01),
}], &[])?;
let reset_payment = applied.solved.unwrap().payment;
assert!(reset_payment > initial);
let slots = rt.instalments(&acc);
assert_eq!(slots[0].1, initial);
assert_eq!(slots[34].1, initial);
assert_eq!(slots[35].1, reset_payment);
rt.forecast(&mut acc, d(2055, 1, 15))?;
assert!(rt.position(&acc, "principal")? <= dec!(0));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** Implicit `account.margin` reads the latest value on or before
  `value_date`, so historic accruals before `2028-01-15` remain untouched when `calculate_payment_from`
  re-solves from `2028-01-15`.

---

### 7. Interest-Only-Then-Amortising Mortgage

* **Business overview:** A mortgage with an initial interest-only (IO) phase where monthly accrued
  interest is paid out directly without reducing principal, followed by an amortising phase solved
  via `calculate_payment_from` so principal reaches zero at maturity.
* **Model blueprint:**
  * **Positions:** `principal`, `accrued`, `io_paid`, `interest_capitalized`
  * **Properties / Dates:** `advance`, `io_end`, `end_date`
  * **Schedules:** `io_schedule` (`start = account.start_date + months(1)`, `end = account.io_end`)
    pays `io_payout` (`debit accrued`, `credit io_paid`); `amort_cap` (`start = account.io_end + months(1)`,
    `end = account.end_date`) capitalises `accrued -> principal`; `redemption` (`start = account.start_date + months(1)`,
    `end = account.end_date`) is suppressed during `start_date ..= io_end` via an `AccountRule`.

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("io_then_amort_mortgage");
for pos in ["principal", "accrued", "io_paid", "interest_capitalized"] {
    p.add_position_type(pos);
}
p.add_property_type("advance");
p.add_date_type("io_end");
p.add_date_type("end_date");
p.add_rate_type("interest").add_tier(d(2020, 1, 1), rust_decimal::Decimal::MAX, dec!(0.05));

p.add_transaction_type("advance", false).credit("principal");
p.add_transaction_type("accrual", true).credit("accrued");
p.add_transaction_type("io_payout", false).debit("accrued").credit("io_paid");
p.add_transaction_type("cap", false).credit("interest_capitalized").debit("accrued").credit("principal");
p.add_transaction_type("redemption", false).debit("principal");

p.add_schedule_type(ScheduleType::new("advance", Frequency::Daily, EndType::EndDate, "1", "account.start_date")
    .with_end_date("account.start_date"));
p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_schedule_type(ScheduleType::new("io_sched", Frequency::Monthly, EndType::EndDate, "1", "account.start_date + months(1)")
    .with_end_date("account.io_end"));
p.add_schedule_type(ScheduleType::new("amort_sched", Frequency::Monthly, EndType::EndDate, "1", "account.io_end + months(1)")
    .with_end_date("account.end_date"));
p.add_schedule_type(ScheduleType::new("redemption", Frequency::Monthly, EndType::EndDate, "1", "account.start_date + months(1)")
    .with_end_date("account.end_date"));

p.add_scheduled_transaction("advance", "advance", Timing::StartOfDay, "advance", "account.advance");
p.add_scheduled_transaction("accrual", "daily", Timing::EndOfDay, "accrual",
    "account.principal * accountType.interest.get_rate(value_date, account.principal) / 365");
p.add_scheduled_transaction("io_payout", "io_sched", Timing::EndOfDay, "io_payout", "account.accrued");
p.add_scheduled_transaction("cap", "amort_sched", Timing::EndOfDay, "cap", "account.accrued");
p.add_instalment_type(InstalmentType {
    timing: Timing::StartOfDay,
    schedule: "redemption".into(),
    transaction_type: "redemption".into(),
    solve_for_zero_position: "principal".into(),
    solve_for_date: "end_date".into(),
});

let rt = AccountTypeRuntime::new(p)?;
let io_suppress = AccountRule {
    id: "io-phase".into(),
    effective_from: d(2025, 1, 15),
    effective_to: Some(d(2026, 1, 16)),
    recorded_on: d(2025, 1, 15),
    action: RuleAction::Suppress { kind: RuleKind::Schedule, name: "redemption".into() },
};
let mut acc = rt.open(
    OpenParams::new(d(2025, 1, 15))
        .with_property("advance", dec!(300_000))
        .with_date("io_end", d(2026, 1, 15))
        .with_date("end_date", d(2035, 1, 15))
        .with_rule(io_suppress),
)?;

let solved = rt.calculate_payment_from(&mut acc, d(2026, 2, 15), true)?;
assert_eq!(rt.instalments(&acc).len(), 108); // 9 years * 12 amortising slots
assert!(solved.payment > dec!(3000));

// At the end of the 1-year IO phase, principal is still untouched at 300,000:
rt.forecast(&mut acc, d(2026, 1, 16))?;
assert_eq!(rt.position(&acc, "principal")?, dec!(300_000));
assert!(rt.position(&acc, "io_paid")? > dec!(14_000));

// At final maturity, principal reaches exact zero:
rt.forecast(&mut acc, d(2035, 1, 15))?;
assert_eq!(rt.position(&acc, "principal")?, dec!(0));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** Suppressing `redemption` during the IO phase keeps `amort_sched`
  and `redemption` cleanly aligned on `io_end + months(1)`, while `calculate_payment_from` solves
  only the remaining amortising slots.

---

### 8. Balloon / Residual-Value Commercial Mortgage

* **Business overview:** A 5-year commercial real estate mortgage amortising on a shorter cash-flow
  schedule with a large fixed final balloon payment on maturity, solved around the fixed balloon
  using `fix_instalment` and `calculate_payment`.
* **Model blueprint:**
  * **Positions:** `principal`, `accrued`, `interest_capitalized`
  * **Properties / Dates:** `advance`, `end_date`
  * **Instalment:** `Timing::StartOfDay` on `redemption`, with the final maturity slot fixed to the
    balloon principal (`$150,000`) via `fix_instalment`.

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/products/mortgage.json")).unwrap();
let mut p: AccountType = serde_json::from_str(&json).unwrap();
p.name = "commercial_balloon".into();
let rt = AccountTypeRuntime::new(p)?;

let mut acc = rt.open(
    OpenParams::new(d(2025, 1, 15))
        .with_property("advance", dec!(500_000))
        .with_property("payment", dec!(0))
        .with_date("end_date", d(2030, 1, 15)),
)?;

// Fix the maturity balloon at 150,000; solve the 59 prior monthly instalments around it.
rt.fix_instalment(&mut acc, d(2030, 1, 15), dec!(150_000))?;
let solved = rt.calculate_payment(&mut acc, true)?;
assert_eq!(solved.last_payment, dec!(150_000));
assert!(solved.payment < dec!(8000)); // much lower than full amortisation (~9493)
rt.forecast(&mut acc, d(2030, 1, 15))?;
assert_eq!(rt.position(&acc, "principal")?, dec!(0));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** Notice how `Solved::last_payment` reports the user-fixed final
  balloon (`150,000`), while `adjust_last_payment = true` adjusts the final *unfixed* slot
  (`2029-12-15`) by any rounding residual so the closing balance on `2030-01-15` is exact zero.

---

## Category C — Consumer Loans & Asset Finance Leases

### 9. Personal Instalment Loan with Origination Fee & Payment Holiday

* **Business overview:** An unsecured consumer instalment loan where disbursing the advance
  automatically triggers a percentage origination fee capitalised into principal, repayments occur
  at `Timing::EndOfDay` up to and including maturity, and a 2-month hardship payment holiday is
  applied via `Suppress`.
* **Model blueprint:**
  * **Positions:** `principal`, `accrued`, `origination_fees`
  * **Properties / Dates:** `advance`, `fee_rate`, `maturity`
  * **Triggers:** `disburse` triggers `origination_fee` (`transaction.amount * account.fee_rate`,
    crediting `principal` and `origination_fees`)
  * **Instalment:** `Timing::EndOfDay` on `repay` (`start = account.start_date + months(1)`,
    `end = account.maturity`)

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("personal_loan");
for pos in ["principal", "accrued", "origination_fees"] {
    p.add_position_type(pos);
}
p.add_property_type("advance");
p.add_property_type("fee_rate");
p.add_date_type("maturity");
p.add_rate_type("interest").add_tier(d(2020, 1, 1), rust_decimal::Decimal::MAX, dec!(0.09));

p.add_transaction_type("disburse", false).credit("principal");
p.add_transaction_type("origination_fee", false).credit("principal").credit("origination_fees");
p.add_transaction_type("accrual", true).credit("accrued");
p.add_transaction_type("cap", false).credit("principal").debit("accrued");
p.add_transaction_type("repay", false).debit("principal");

p.add_schedule_type(ScheduleType::new("init", Frequency::Daily, EndType::EndDate, "1", "account.start_date")
    .with_end_date("account.start_date"));
p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_schedule_type(ScheduleType::new("repay", Frequency::Monthly, EndType::EndDate, "1", "account.start_date + months(1)")
    .with_end_date("account.maturity"));

p.add_scheduled_transaction("disburse", "init", Timing::StartOfDay, "disburse", "account.advance");
p.add_scheduled_transaction("accrual", "daily", Timing::EndOfDay, "accrual",
    "account.principal * accountType.interest.get_rate(value_date, account.principal) / 365");
p.add_scheduled_transaction("cap", "repay", Timing::EndOfDay, "cap", "account.accrued");
p.add_trigger_transaction("orig_fee", "disburse", "origination_fee", "transaction.amount * account.fee_rate");
p.add_instalment_type(InstalmentType {
    timing: Timing::EndOfDay,
    schedule: "repay".into(),
    transaction_type: "repay".into(),
    solve_for_zero_position: "principal".into(),
    solve_for_date: "maturity".into(),
});

let rt = AccountTypeRuntime::new(p)?;
let mut acc = rt.open(
    OpenParams::new(d(2027, 1, 15))
        .with_property("advance", dec!(10_000))
        .with_property("fee_rate", dec!(0.03))
        .with_date("maturity", d(2028, 1, 15)),
)?;
let base = rt.calculate_payment(&mut acc, true)?;
assert_eq!(base.balance, dec!(0));

// Grant a 2-month payment holiday (Apr & May 2027) -> remaining slots re-solve higher.
let holiday = AccountRule {
    id: "hol-2m".into(),
    effective_from: d(2027, 4, 15),
    effective_to: Some(d(2027, 6, 15)),
    recorded_on: d(2027, 3, 20),
    action: RuleAction::Suppress { kind: RuleKind::Schedule, name: "repay".into() },
};
let after = rt.apply_changes(&mut acc, &[AccountChange::Attach(holiday)], &[])?.solved.unwrap();
assert!(after.payment > base.payment);
assert_eq!(rt.instalments(&acc).len(), 10);
// apply_changes re-solves with adjust_last_payment = false; call calculate_payment_from(..., true) for exact zero:
let exact = rt.calculate_payment_from(&mut acc, d(2027, 4, 15), true)?;
assert_eq!(exact.balance, dec!(0));
// Public forecast stops at start of `to`; advance 1 day past EOD maturity to observe closing 0:
rt.forecast(&mut acc, d(2028, 1, 16))?;
assert_eq!(rt.position(&acc, "principal")?, dec!(0));
assert_eq!(rt.position(&acc, "origination_fees")?, dec!(300.00));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** Because `Timing::EndOfDay` instalments execute during end-of-day
  processing on `maturity` (and `calculate_payment` includes maturity EOD in 0.3), always forecast
  to `maturity + 1 day` to observe the post-maturity-EOD zero balance.

---

### 10. Auto / Equipment Finance Lease with Residual Buyout

* **Business overview:** A closed-end vehicle or equipment finance lease funded at `capex - down_payment`,
  with daily lease-factor accrual, a fixed monthly servicing fee capitalised alongside the lease
  rental, and a guaranteed residual buyout fixed on the maturity date.
* **Model blueprint:**
  * **Positions:** `lease_receivable`, `accrued`, `fees_billed`
  * **Properties / Dates:** `capex`, `down_payment`, `monthly_admin_fee`, `maturity`
  * **Instalment:** `Timing::StartOfDay` on `lease_rent`, with maturity slot fixed to the residual buyout.

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("equipment_lease");
for pos in ["lease_receivable", "accrued", "fees_billed"] {
    p.add_position_type(pos);
}
p.add_property_type("capex");
p.add_property_type("down_payment");
p.add_property_type("monthly_admin_fee");
p.add_date_type("maturity");
p.add_rate_type("lease_rate").add_tier(d(2020, 1, 1), rust_decimal::Decimal::MAX, dec!(0.06));

p.add_transaction_type("fund_lease", false).credit("lease_receivable");
p.add_transaction_type("accrual", true).credit("accrued");
p.add_transaction_type("cap", false).credit("lease_receivable").debit("accrued");
p.add_transaction_type("admin_fee", false).credit("lease_receivable").credit("fees_billed");
p.add_transaction_type("rental", false).debit("lease_receivable");

p.add_schedule_type(ScheduleType::new("init", Frequency::Daily, EndType::EndDate, "1", "account.start_date")
    .with_end_date("account.start_date"));
p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_schedule_type(ScheduleType::new("monthly", Frequency::Monthly, EndType::EndDate, "1", "account.start_date + months(1)")
    .with_end_date("account.maturity"));

p.add_scheduled_transaction("fund", "init", Timing::StartOfDay, "fund_lease", "account.capex - account.down_payment");
p.add_scheduled_transaction("accrual", "daily", Timing::EndOfDay, "accrual",
    "account.lease_receivable * accountType.lease_rate.get_rate(value_date, account.lease_receivable) / 365");
p.add_scheduled_transaction("cap", "monthly", Timing::EndOfDay, "cap", "account.accrued");
p.add_scheduled_transaction("admin_fee", "monthly", Timing::StartOfDay, "admin_fee", "account.monthly_admin_fee");
p.add_instalment_type(InstalmentType {
    timing: Timing::StartOfDay,
    schedule: "monthly".into(),
    transaction_type: "rental".into(),
    solve_for_zero_position: "lease_receivable".into(),
    solve_for_date: "maturity".into(),
});

let rt = AccountTypeRuntime::new(p)?;
let mut acc = rt.open(
    OpenParams::new(d(2027, 1, 1))
        .with_property("capex", dec!(50_000))
        .with_property("down_payment", dec!(5_000))
        .with_property("monthly_admin_fee", dec!(15))
        .with_date("maturity", d(2030, 1, 1)),
)?;
// Fix 15,000 residual buyout on 2030-01-01; solve 35 monthly lease rentals.
rt.fix_instalment(&mut acc, d(2030, 1, 1), dec!(15_000))?;
let solved = rt.calculate_payment(&mut acc, true)?;
assert_eq!(solved.last_payment, dec!(15_000));
assert!(solved.payment > dec!(1000) && solved.payment < dec!(1150));

rt.forecast(&mut acc, d(2030, 1, 1))?;
assert_eq!(rt.position(&acc, "lease_receivable")?, dec!(0));
assert_eq!(rt.position(&acc, "fees_billed")?, dec!(540)); // 36 StartOfDay fees (Feb 2027..Jan 2030 inclusive)
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** `StartOfDay` `admin_fee` runs before `StartOfDay` `rental` on
  each monthly due date (including `maturity`), while `EndOfDay` `cap` on `maturity` has not yet run
  when `forecast(&mut acc, maturity)` returns at the start of `maturity`.

---

### 11. Deferred-Interest Promotional Retail Financing

* **Business overview:** A retail "No Interest If Paid in Full Within 6 Months" promotional financing
  plan: daily financing interest accrues into `deferred_interest` during the promo window; if the
  borrower repays principal to zero by `account.promo_end`, `deferred_interest` is waived to zero,
  whereas any remaining balance at `promo_end` capitalises all accrued deferred interest into
  `principal` and re-solves the post-promo amortising instalments via `calculate_payment_from`.
* **Model blueprint:**
  * **Positions:** `principal`, `deferred_interest`, `interest_charged`, `interest_waived`
  * **Properties / Dates:** `purchase_amount`, `promo_end`, `maturity`
  * **Schedules:** `promo_check` (`start = "account.promo_end"`, `end = "account.promo_end"`, EOD)
    either capitalises `deferred_interest` into `principal` (`principal > 0`) or waives it (`principal <= 0`).

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("deferred_interest_promo");
for pos in ["principal", "deferred_interest", "interest_charged", "interest_waived"] {
    p.add_position_type(pos);
}
p.add_property_type("purchase_amount");
p.add_date_type("promo_end");
p.add_date_type("maturity");
p.add_rate_type("promo_apr").add_tier(d(2027, 1, 1), rust_decimal::Decimal::MAX, dec!(0.219)); // 0.06%/day

p.add_transaction_type("purchase", false).credit("principal");
p.add_transaction_type("accrual", true).credit("deferred_interest");
p.add_transaction_type("cap_deferred", false)
    .credit("principal").credit("interest_charged").debit("deferred_interest");
p.add_transaction_type("waive_deferred", false)
    .credit("interest_waived").debit("deferred_interest");
p.add_transaction_type("repay", false).debit("principal");

p.add_schedule_type(ScheduleType::new("init", Frequency::Daily, EndType::EndDate, "1", "account.start_date")
    .with_end_date("account.start_date"));
p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_schedule_type(ScheduleType::new("promo_check", Frequency::Daily, EndType::EndDate, "1", "account.promo_end")
    .with_end_date("account.promo_end"));
p.add_schedule_type(ScheduleType::new("monthly", Frequency::Monthly, EndType::EndDate, "1", "account.start_date + months(1)")
    .with_end_date("account.maturity"));

p.add_scheduled_transaction("purchase", "init", Timing::StartOfDay, "purchase", "account.purchase_amount");
p.add_scheduled_transaction("accrual", "daily", Timing::EndOfDay, "accrual",
    "max(0, account.principal) * accountType.promo_apr.get_rate(value_date, account.principal) / 365");
p.add_scheduled_transaction("cap_def", "promo_check", Timing::EndOfDay, "cap_deferred",
    "account.principal > 0 ? account.deferred_interest : 0");
p.add_scheduled_transaction("waive_def", "promo_check", Timing::EndOfDay, "waive_deferred",
    "account.principal <= 0 ? account.deferred_interest : 0");
p.add_scheduled_transaction("post_promo_cap", "monthly", Timing::EndOfDay, "cap_deferred",
    "value_date > account.promo_end ? account.deferred_interest : 0");
p.add_instalment_type(InstalmentType {
    timing: Timing::StartOfDay,
    schedule: "monthly".into(),
    transaction_type: "repay".into(),
    solve_for_zero_position: "principal".into(),
    solve_for_date: "maturity".into(),
});

let rt = AccountTypeRuntime::new(p)?;
// Scenario A: Paid in full across the first 6 months (by promo_end = 2027-07-01) -> deferred interest waived!
let mut acc_waived = rt.open(
    OpenParams::new(d(2027, 1, 1))
        .with_property("purchase_amount", dec!(1200))
        .with_date("promo_end", d(2027, 7, 1))
        .with_date("maturity", d(2028, 1, 1)),
)?;
for m in 2..=7 {
    rt.fix_instalment(&mut acc_waived, d(2027, m, 1), dec!(200))?;
}
rt.forecast(&mut acc_waived, d(2027, 7, 2))?;
assert_eq!(rt.position(&acc_waived, "principal")?, dec!(0));
assert_eq!(rt.position(&acc_waived, "interest_charged")?, dec!(0));
assert!(rt.position(&acc_waived, "interest_waived")? > dec!(70));

// Scenario B: Smaller $100/mo promo payments leave $600 on promo_end -> deferred interest capitalises, then solve remaining 6 months!
let mut acc_cap = rt.open(
    OpenParams::new(d(2027, 1, 1))
        .with_property("purchase_amount", dec!(1200))
        .with_date("promo_end", d(2027, 7, 1))
        .with_date("maturity", d(2028, 1, 1)),
)?;
for m in 2..=7 {
    rt.fix_instalment(&mut acc_cap, d(2027, m, 1), dec!(100))?;
}
let solved = rt.calculate_payment_from(&mut acc_cap, d(2027, 8, 1), true)?;
assert!(solved.payment > dec!(120)); // repays remaining $600 + capitalised deferred interest + post-promo interest
rt.forecast(&mut acc_cap, d(2028, 1, 1))?;
assert_eq!(rt.position(&acc_cap, "principal")?, dec!(0));
assert!(rt.position(&acc_cap, "interest_charged")? > dec!(100));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** Because deferred-interest capitalisation introduces a step
  discontinuity at `principal == 0` on `promo_end`, solve the promo payoff branch via fixed
  equal principal instalments (Scenario A) and use `calculate_payment_from` after `promo_end` once
  the promo outcome is determined (Scenario B).

---

### 12. Student Loan with Grace Period & Capitalised In-School Interest

* **Business overview:** An education loan that accrues interest daily during an in-school grace
  period (`start_date` to `repayment_start`), capitalises accumulated grace interest once on
  `repayment_start`, then amortises to `maturity` — supporting grace extensions via
  `AccountChange::Date`.
* **Model blueprint:**
  * **Positions:** `principal`, `accrued`, `capitalised`
  * **Properties / Dates:** `advance`, `repayment_start`, `maturity`
  * **Schedules:** `grace_cap` (`start = account.repayment_start`, `end = account.repayment_start`),
    `repay` (`start = account.repayment_start + months(1)`, `end = account.maturity`)

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("student_loan");
for pos in ["principal", "accrued", "capitalised"] {
    p.add_position_type(pos);
}
p.add_property_type("advance");
p.add_date_type("repayment_start");
p.add_date_type("maturity");
p.add_rate_type("interest").add_tier(d(2020, 1, 1), rust_decimal::Decimal::MAX, dec!(0.05475)); // 0.015%/day

p.add_transaction_type("disburse", false).credit("principal");
p.add_transaction_type("accrual", true).credit("accrued");
p.add_transaction_type("cap", false).credit("principal").credit("capitalised").debit("accrued");
p.add_transaction_type("repay", false).debit("principal");

p.add_schedule_type(ScheduleType::new("init", Frequency::Daily, EndType::EndDate, "1", "account.start_date")
    .with_end_date("account.start_date"));
p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_schedule_type(ScheduleType::new("grace_cap", Frequency::Daily, EndType::EndDate, "1", "account.repayment_start")
    .with_end_date("account.repayment_start"));
p.add_schedule_type(ScheduleType::new("repay", Frequency::Monthly, EndType::EndDate, "1", "account.repayment_start + months(1)")
    .with_end_date("account.maturity"));

p.add_scheduled_transaction("disburse", "init", Timing::StartOfDay, "disburse", "account.advance");
p.add_scheduled_transaction("accrual", "daily", Timing::EndOfDay, "accrual",
    "account.principal * accountType.interest.get_rate(value_date, account.principal) / 365");
p.add_scheduled_transaction("grace_cap", "grace_cap", Timing::StartOfDay, "cap", "account.accrued");
p.add_scheduled_transaction("repay_cap", "repay", Timing::EndOfDay, "cap", "account.accrued");
p.add_instalment_type(InstalmentType {
    timing: Timing::StartOfDay,
    schedule: "repay".into(),
    transaction_type: "repay".into(),
    solve_for_zero_position: "principal".into(),
    solve_for_date: "maturity".into(),
});

let rt = AccountTypeRuntime::new(p)?;
let mut acc = rt.open(
    OpenParams::new(d(2025, 9, 1))
        .with_property("advance", dec!(20_000))
        .with_date("repayment_start", d(2026, 3, 1))
        .with_date("maturity", d(2029, 3, 1)),
)?;
let initial = rt.calculate_payment(&mut acc, true)?;

// Extend grace period by 3 months (effective 2025-12-01) -> grace_cap and repay schedules shift together.
let ext = rt.apply_changes(&mut acc, &[AccountChange::Date {
    name: "repayment_start".into(), from: d(2025, 12, 1), value: d(2026, 6, 1),
}], &[])?;
let extended = ext.solved.unwrap();
assert!(extended.payment > initial.payment); // more grace interest capitalised, fewer repayment months
assert_eq!(rt.instalments(&acc)[0].0, d(2026, 7, 1));
rt.calculate_payment_from(&mut acc, d(2025, 12, 1), true)?;
rt.forecast(&mut acc, d(2029, 3, 1))?;
assert_eq!(rt.position(&acc, "principal")?, dec!(0));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** Placing `grace_cap` at `Timing::StartOfDay` capitalises grace
  interest accumulated before `repayment_start` into `principal` cleanly at the start of
  repayment, and schedule segmentation shifts both `grace_cap` and `repay` automatically when
  `repayment_start` moves.

---

## Category D — Credit Cards, Overdrafts & Commercial Revolving Credit

### 13. Overdraft Facility with Credit Limit Constraint & Tiered Usage Fee

* **Business overview:** A checking/current account with an authorised overdraft limit enforced by
  `account.balance >= -account.overdraft_limit`, accruing daily debit interest on negative balances,
  charging a tiered usage fee via `get_fee`, and supporting temporary limit increases via
  `AccountChange::Property`.
* **Model blueprint:**
  * **Positions:** `balance`, `debit_interest`, `fees`
  * **Properties:** `overdraft_limit` (value-dated)
  * **Rate tables:** `overdraft_apr` (`14.60%` = `0.04%/day`), `usage_fee` (tiered `0..=500` at `0%`,
    `500..=5000` at `1%` per draw)
  * **Constraints:** `within_limit`: `account.balance >= -account.overdraft_limit`

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("overdraft_facility");
for pos in ["balance", "debit_interest", "fees"] {
    p.add_position_type(pos);
}
p.add_property_type("overdraft_limit");
p.add_rate_type("overdraft_apr").add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.146));
let ufee = p.add_rate_type("usage_fee");
ufee.add_tier(d(2027, 1, 1), dec!(500), dec!(0));
ufee.add_tier(d(2027, 1, 1), dec!(50_000), dec!(0.01));

p.add_transaction_type("deposit", false).credit("balance");
p.add_transaction_type("withdrawal", false).debit("balance");
p.add_transaction_type("od_interest", true).credit("debit_interest");
p.add_transaction_type("cap_od_interest", false).debit("balance").debit("debit_interest").frozen();
p.add_transaction_type("draw_fee", false).debit("balance").credit("fees");
p.add_constraint("within_limit", "account.balance >= -account.overdraft_limit", "overdraft_limit_exceeded");

p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_schedule_type(ScheduleType::new("month_end", Frequency::MonthEnd, EndType::NoEnd, "1", "account.start_date"));
p.add_scheduled_transaction(
    "od_accrual", "daily", Timing::EndOfDay, "od_interest",
    "max(0, -account.balance) * accountType.overdraft_apr.get_rate(value_date, max(0, -account.balance)) / 365",
);
p.add_scheduled_transaction("cap_od", "month_end", Timing::EndOfDay, "cap_od_interest", "account.debit_interest");
p.add_trigger_transaction(
    "usage_fee_trig", "withdrawal", "draw_fee",
    "accountType.usage_fee.get_fee(value_date, 0, transaction.amount)",
);

let rt = AccountTypeRuntime::new(p)?;
let mut acc = rt.open_live(
    OpenParams::new(d(2027, 1, 1))
        .with_property("overdraft_limit", PropertyValue::dated([(d(2027, 1, 1), dec!(1000))])),
)?;
// Withdrawing 1000 triggers a $5 draw fee (1% above $500), which pushes balance to -1005 -> rejected!
assert!(matches!(
    rt.post(&mut acc, &ExternalTransaction {
        transaction_type: "withdrawal".into(), amount: dec!(1000), value_date: d(2027, 1, 1),
    })?,
    PostOutcome::Rejected { reason, .. } if reason == "overdraft_limit_exceeded"
));

// Temporary limit increase to 2,000 allows the withdrawal + $5 fee (balance -1005).
rt.apply_changes(&mut acc, &[AccountChange::Property {
    name: "overdraft_limit".into(), from: d(2027, 1, 1), value: dec!(2000),
}], &[])?;
assert_eq!(rt.post(&mut acc, &ExternalTransaction {
    transaction_type: "withdrawal".into(), amount: dec!(1000), value_date: d(2027, 1, 1),
})?, PostOutcome::Posted);
assert_eq!(rt.position(&acc, "balance")?, dec!(-1005));
assert_eq!(rt.position(&acc, "fees")?, dec!(5));
rt.advance(&mut acc, d(2027, 1, 11))?; // 10 days * 1005 * 0.146 / 365 = 4.02
assert_eq!(rt.position(&acc, "debit_interest")?, dec!(4.02));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** Product constraints run *after* an external posting and all of its
  triggered fees, so a withdrawal whose fee pushes the account over its authorised limit is rolled
  back atomically (`PostOutcome::Rejected`).

---

### 14. TSYS-Style Revolving Credit Card with Grace Period & Payment Waterfall

* **Business overview:** A full TSYS-style revolving credit card with separate balance plans
  (`purchases`, `cash_advances`, `balance_transfers`, `billed_interest`, `fees`), `maximum_precision`
  daily accrual buckets, purchase grace period (accrued purchase interest is waived when
  `cycle_payments >= statement_balance`, otherwise capitalised), immediate cash-advance interest +
  triggered fee, a 5-stage CARD Act payment allocation waterfall (`billed_interest` -> `fees` ->
  `cash_advances` -> `purchases` -> `balance_transfers`), statement cut & due-date late fee,
  0% Balance Transfer promo (`Replace` `Rate`), limit increase (`AccountChange::Property`), and
  hardship late-fee waiver (`Suppress`).
* **Model blueprint:**
  * **Positions:** `purchases`, `cash_advances`, `balance_transfers`, `billed_interest`, `fees`,
    `payment_clearing`, `accrued_purchase_interest`, `accrued_cash_interest`, `accrued_bt_interest`,
    `statement_balance`, `cycle_payments`
  * **Properties:** `credit_limit` (value-dated), `min_due_floor`
  * **Rate tables:** `purchase_apr` (`18.25%`), `cash_apr` (`25.55%`), `bt_apr` (`14.60%`),
    `cash_advance_fee` (`3%`)
  * **Constraints:** `credit_limit`:
    `account.purchases + account.cash_advances + account.balance_transfers + account.fees + account.billed_interest <= account.credit_limit`

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("tsys_credit_card");
for pos in [
    "purchases", "cash_advances", "balance_transfers", "billed_interest", "fees",
    "payment_clearing", "accrued_purchase_interest", "accrued_cash_interest",
    "accrued_bt_interest", "statement_balance", "cycle_payments",
] {
    p.add_position_type(pos);
}
p.add_property_type("credit_limit");
p.add_property_type("min_due_floor");
p.add_rate_type("purchase_apr").add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.1825)); // 0.05%/day
p.add_rate_type("cash_apr").add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.2555));     // 0.07%/day
p.add_rate_type("bt_apr").add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.1460));       // 0.04%/day
p.add_rate_type("cash_advance_fee").add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.03));

p.add_transaction_type("purchase", false).credit("purchases")
    .validate("transaction.amount > 0", "positive_amount");
p.add_transaction_type("cash_advance", false).credit("cash_advances")
    .validate("transaction.amount > 0", "positive_amount");
p.add_transaction_type("balance_transfer", false).credit("balance_transfers")
    .validate("transaction.amount > 0", "positive_amount");
p.add_transaction_type("cash_adv_fee", false).credit("fees");
p.add_transaction_type("late_fee", false).credit("fees").frozen();
p.add_transaction_type("payment", false).credit("payment_clearing").credit("cycle_payments")
    .validate("transaction.amount > 0", "positive_amount");

// 5-stage TSYS / CARD Act payment allocation waterfall (depth-1 triggers, zero cycles):
p.add_transaction_type("pay_billed_interest", false).debit("billed_interest").debit("payment_clearing");
p.add_transaction_type("pay_fees", false).debit("fees").debit("payment_clearing");
p.add_transaction_type("pay_cash", false).debit("cash_advances").debit("payment_clearing");
p.add_transaction_type("pay_purchases", false).debit("purchases").debit("payment_clearing");
p.add_transaction_type("pay_bt", false).debit("balance_transfers").debit("payment_clearing");

p.add_transaction_type("accrue_purch", true).credit("accrued_purchase_interest");
p.add_transaction_type("accrue_cash", true).credit("accrued_cash_interest");
p.add_transaction_type("accrue_bt", true).credit("accrued_bt_interest");
p.add_transaction_type("cap_purch_int", false).credit("billed_interest").debit("accrued_purchase_interest").frozen();
p.add_transaction_type("waive_purch_int", true).debit("accrued_purchase_interest").internal();
p.add_transaction_type("cap_cash_int", false).credit("billed_interest").debit("accrued_cash_interest").frozen();
p.add_transaction_type("cap_bt_int", false).credit("billed_interest").debit("accrued_bt_interest").frozen();
p.add_transaction_type("snapshot_stmt", false).set("statement_balance").internal();
p.add_transaction_type("reset_cycle_pmt", false).set("cycle_payments").internal();

p.add_constraint(
    "credit_limit",
    "account.purchases + account.cash_advances + account.balance_transfers + account.fees + account.billed_interest <= account.credit_limit",
    "credit_limit_exceeded",
);

p.add_trigger_transaction("cash_fee", "cash_advance", "cash_adv_fee",
    "max(10, accountType.cash_advance_fee.get_fee(value_date, 0, transaction.amount))");
p.add_trigger_transaction("alloc_1_int", "payment", "pay_billed_interest",
    "min(account.payment_clearing, max(0, account.billed_interest))");
p.add_trigger_transaction("alloc_2_fee", "payment", "pay_fees",
    "min(account.payment_clearing, max(0, account.fees))");
p.add_trigger_transaction("alloc_3_cash", "payment", "pay_cash",
    "min(account.payment_clearing, max(0, account.cash_advances))");
p.add_trigger_transaction("alloc_4_purch", "payment", "pay_purchases",
    "min(account.payment_clearing, max(0, account.purchases))");
p.add_trigger_transaction("alloc_5_bt", "payment", "pay_bt",
    "min(account.payment_clearing, max(0, account.balance_transfers))");

p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_schedule_type(ScheduleType::new("cycle_cut", Frequency::MonthEnd, EndType::NoEnd, "1", "account.start_date"));
p.add_schedule_type(ScheduleType::new("due_date", Frequency::Monthly, EndType::NoEnd, "1", "account.start_date + months(1) + days(14)"));

p.add_scheduled_transaction("accrue_purch", "daily", Timing::EndOfDay, "accrue_purch",
    "account.purchases * accountType.purchase_apr.get_rate(value_date, account.purchases) / 365");
p.add_scheduled_transaction("accrue_cash", "daily", Timing::EndOfDay, "accrue_cash",
    "account.cash_advances * accountType.cash_apr.get_rate(value_date, account.cash_advances) / 365");
p.add_scheduled_transaction("accrue_bt", "daily", Timing::EndOfDay, "accrue_bt",
    "account.balance_transfers * accountType.bt_apr.get_rate(value_date, account.balance_transfers) / 365");
p.add_scheduled_transaction("cap_purch", "cycle_cut", Timing::EndOfDay, "cap_purch_int",
    "account.cycle_payments < account.statement_balance ? account.accrued_purchase_interest : 0");
p.add_scheduled_transaction("waive_purch", "cycle_cut", Timing::EndOfDay, "waive_purch_int",
    "account.cycle_payments >= account.statement_balance ? account.accrued_purchase_interest : 0");
p.add_scheduled_transaction("cap_cash", "cycle_cut", Timing::EndOfDay, "cap_cash_int", "account.accrued_cash_interest");
p.add_scheduled_transaction("cap_bt", "cycle_cut", Timing::EndOfDay, "cap_bt_int", "account.accrued_bt_interest");
p.add_scheduled_transaction("snap_stmt", "cycle_cut", Timing::EndOfDay, "snapshot_stmt",
    "account.purchases + account.cash_advances + account.balance_transfers + account.fees + account.billed_interest");
p.add_scheduled_transaction("reset_pmt", "cycle_cut", Timing::EndOfDay, "reset_cycle_pmt", "0");
p.add_scheduled_transaction("late_fee", "due_date", Timing::EndOfDay, "late_fee",
    "account.statement_balance > 0 && account.cycle_payments < min(account.statement_balance, max(account.min_due_floor, round(account.statement_balance * 0.03, 2))) ? 35 : 0");

let rt = AccountTypeRuntime::new(p)?;
let mut acc = rt.open_live(
    OpenParams::new(d(2027, 1, 1))
        .with_property("credit_limit", PropertyValue::dated([(d(2027, 1, 1), dec!(2500))]))
        .with_property("min_due_floor", dec!(25)),
)?;

// Cycle 1: Purchase $1,000 -> Jan 31 cycle cut waives purchase interest (prior statement = 0), sets statement_balance = 1,000.
rt.post(&mut acc, &ExternalTransaction { transaction_type: "purchase".into(), amount: dec!(1000), value_date: d(2027, 1, 1) })?;
rt.advance(&mut acc, d(2027, 2, 1))?;
assert_eq!(rt.position(&acc, "billed_interest")?, dec!(0));
assert_eq!(rt.position(&acc, "statement_balance")?, dec!(1000));
rt.take_postings(&mut acc)?;

// Cycle 2: 0% BT promo for Feb (Replace Rate), limit increase to 5,000, $1,000 BT, $200 cash advance ($10 fee).
let bt_promo = AccountRule {
    id: "bt-0pct".into(),
    effective_from: d(2027, 2, 1),
    effective_to: Some(d(2027, 3, 1)),
    recorded_on: d(2027, 2, 1),
    action: RuleAction::Replace(RuleBody::Rate {
        name: "bt_apr".into(),
        tiers: vec![RateTier { from: dec!(0), to: dec!(1_000_000), rate: dec!(0) }],
    }),
};
rt.apply_changes(&mut acc, &[
    AccountChange::Attach(bt_promo),
    AccountChange::Property { name: "credit_limit".into(), from: d(2027, 2, 1), value: dec!(5000) },
], &[])?;
rt.post(&mut acc, &ExternalTransaction { transaction_type: "balance_transfer".into(), amount: dec!(1000), value_date: d(2027, 2, 1) })?;
rt.post(&mut acc, &ExternalTransaction { transaction_type: "cash_advance".into(), amount: dec!(200), value_date: d(2027, 2, 1) })?;
assert_eq!(rt.position(&acc, "fees")?, dec!(10));

// Customer pays $100 on Feb 10 -> waterfall clears $10 fees, then $90 cash_advances (leaving 110 cash_advances).
rt.advance(&mut acc, d(2027, 2, 10))?;
rt.post(&mut acc, &ExternalTransaction { transaction_type: "payment".into(), amount: dec!(100), value_date: d(2027, 2, 10) })?;
assert_eq!(rt.position(&acc, "fees")?, dec!(0));
assert_eq!(rt.position(&acc, "cash_advances")?, dec!(110));
assert_eq!(rt.position(&acc, "purchases")?, dec!(1000));

// Cycle 2 ends Feb 28: $100 >= $30 min due (no late fee), but < $1,000 statement_balance -> purchase & cash interest capitalise; BT 0%!
rt.advance(&mut acc, d(2027, 3, 1))?;
assert_eq!(rt.position(&acc, "fees")?, dec!(0));
// Purchase: 28d * 1000 * 0.0005 = 14.00; Cash: 9d * 200 * 0.0007 (1.26) + 19d * 110 * 0.0007 (1.463) = 2.72 -> total 16.72
assert_eq!(rt.position(&acc, "billed_interest")?, dec!(16.72));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** Because `live.rs` evaluates triggers in insertion order and
  updates `account.payment_clearing` immediately after each trigger posting, a 5-stage depth-1
  trigger waterfall allocates payments deterministically with zero trigger cycles. Hardship late-fee
  waivers attach cleanly via `RuleAction::Suppress { kind: RuleKind::ScheduledTransaction, name: "late_fee".into() }`.

---

### 15. Revolving Credit Facility (RCF) with Undrawn Commitment Fee

* **Business overview:** A corporate Revolving Credit Facility where the borrower draws and repays
  up to `facility_limit`, paying drawn interest on the funded balance plus an undrawn commitment fee
  on unused capacity, and showcasing both a negotiated `Replace` `Rate` and an account-local
  `accountRate` facility fee table (`RuleAction::Add` `Rate`).
* **Model blueprint:**
  * **Positions:** `drawn`, `accrued_interest`, `accrued_commitment`
  * **Properties:** `facility_limit`
  * **Rate tables:** `drawn_rate` (`7.30%`), `commitment_rate` (`0.73%`)
  * **Constraints:** `within_limit`: `account.drawn >= 0 && account.drawn <= account.facility_limit`

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("corporate_rcf");
for pos in ["drawn", "accrued_interest", "accrued_commitment"] {
    p.add_position_type(pos);
}
p.add_property_type("facility_limit");
p.add_rate_type("drawn_rate").add_tier(d(2027, 1, 1), dec!(100_000_000), dec!(0.073));
p.add_rate_type("commitment_rate").add_tier(d(2027, 1, 1), dec!(100_000_000), dec!(0.0073));

p.add_transaction_type("draw", false).credit("drawn");
p.add_transaction_type("repay", false).debit("drawn");
p.add_transaction_type("accrue_int", true).credit("accrued_interest");
p.add_transaction_type("accrue_comm", true).credit("accrued_commitment");
p.add_constraint("within_limit", "account.drawn >= 0 && account.drawn <= account.facility_limit", "facility_breach");

p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_scheduled_transaction(
    "drawn_int", "daily", Timing::EndOfDay, "accrue_int",
    "account.drawn * accountType.drawn_rate.get_rate(value_date, account.drawn) / 365",
);
p.add_scheduled_transaction(
    "undrawn_comm", "daily", Timing::EndOfDay, "accrue_comm",
    "max(0, account.facility_limit - account.drawn) * accountType.commitment_rate.get_rate(value_date, account.facility_limit) / 365",
);

let rt = AccountTypeRuntime::new(p)?;
let mut acc = rt.open_live(OpenParams::new(d(2027, 1, 1)).with_property("facility_limit", dec!(1_000_000)))?;
rt.post(&mut acc, &ExternalTransaction {
    transaction_type: "draw".into(), amount: dec!(400_000), value_date: d(2027, 1, 1),
})?;
rt.take_postings(&mut acc)?;

// Negotiated drawn rate override (3.65%) + account-local utilization surcharge table via accountRate.
let neg_drawn = AccountRule {
    id: "neg-drawn".into(),
    effective_from: d(2027, 1, 2),
    effective_to: None,
    recorded_on: d(2027, 1, 1),
    action: RuleAction::Replace(RuleBody::Rate {
        name: "drawn_rate".into(),
        tiers: vec![RateTier { from: dec!(0), to: dec!(100_000_000), rate: dec!(0.0365) }],
    }),
};
let util_tbl = AccountRule {
    id: "util-tbl".into(),
    effective_from: d(2027, 1, 2),
    effective_to: None,
    recorded_on: d(2027, 1, 1),
    action: RuleAction::Add(RuleBody::Rate {
        name: "util_fee".into(),
        tiers: vec![RateTier { from: dec!(0), to: dec!(100_000_000), rate: dec!(0.00365) }],
    }),
};
let util_tx = AccountRule {
    id: "util-tx".into(),
    effective_from: d(2027, 1, 2),
    effective_to: None,
    recorded_on: d(2027, 1, 1),
    action: RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
        name: "util_surcharge".into(),
        schedule: "daily".into(),
        timing: Timing::EndOfDay,
        transaction_type: "accrue_int".into(),
        amount_expression: "account.drawn * accountRate.util_fee.get_rate(value_date, account.drawn) / 365".into(),
    })),
};
rt.apply_changes(&mut acc, &[
    AccountChange::Attach(neg_drawn),
    AccountChange::Attach(util_tbl),
    AccountChange::Attach(util_tx),
], &[])?;

rt.advance(&mut acc, d(2027, 1, 3))?;
// Jan 1: 400k * 7.3%/365 = 80; Jan 2: 400k * (3.65%+0.365%)/365 = 44 -> 124 interest;
// Undrawn 600k * 0.73%/365 = 12/day * 2 days = 24 commitment fee.
assert_eq!(rt.position(&acc, "accrued_interest")?, dec!(124));
assert_eq!(rt.position(&acc, "accrued_commitment")?, dec!(24));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** Every rule reading `accountRate.util_fee` must be covered across
  its entire `[effective_from, effective_to)` period by versions of `util_fee`; closing `util_tbl`
  early without closing `util_tx` fails validation cleanly.

---

### 16. Trade Finance / Invoice Factoring Advance

* **Business overview:** An invoice factoring facility that advances working capital against
  assigned receivables (`advance`), sets aside a holdback (`reserve`), charges a triggered upfront
  factoring commission on every funded invoice, and accrues a daily discount fee on the outstanding
  advance until buyer settlement.
* **Model blueprint:**
  * **Positions:** `advance`, `reserve`, `commission_earned`, `discount_accrued`
  * **Properties:** `advance_rate` (`0.80`), `commission_rate` (`0.015`)
  * **Triggers:** `fund_invoice` triggers `hold_reserve` and `commission`

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("invoice_factoring");
for pos in ["advance", "reserve", "commission_earned", "discount_accrued"] {
    p.add_position_type(pos);
}
p.add_property_type("advance_rate");
p.add_property_type("commission_rate");
p.add_rate_type("discount_rate").add_tier(d(2027, 1, 1), dec!(10_000_000), dec!(0.073)); // 0.02%/day

p.add_transaction_type("fund_invoice", false).credit("advance");
p.add_transaction_type("hold_reserve", false).credit("reserve");
p.add_transaction_type("commission", false).debit("reserve").credit("commission_earned");
p.add_transaction_type("discount_accrual", true).credit("discount_accrued");
p.add_transaction_type("settle_invoice", false).debit("advance");

p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_scheduled_transaction(
    "discount", "daily", Timing::EndOfDay, "discount_accrual",
    "max(0, account.advance) * accountType.discount_rate.get_rate(value_date, account.advance) / 365",
);
p.add_trigger_transaction(
    "reserve_trig", "fund_invoice", "hold_reserve",
    "transaction.amount * (1 - account.advance_rate) / account.advance_rate",
);
p.add_trigger_transaction(
    "comm_trig", "fund_invoice", "commission",
    "(transaction.amount / account.advance_rate) * account.commission_rate",
);

let rt = AccountTypeRuntime::new(p)?;
let mut acc = rt.open_live(
    OpenParams::new(d(2027, 2, 1))
        .with_property("advance_rate", dec!(0.80))
        .with_property("commission_rate", dec!(0.015)),
)?;
// Advance 80,000 on a 100,000 invoice -> reserve = 20,000, commission = 1,500 (from reserve -> 18,500 net reserve).
rt.post(&mut acc, &ExternalTransaction {
    transaction_type: "fund_invoice".into(), amount: dec!(80_000), value_date: d(2027, 2, 1),
})?;
assert_eq!(rt.position(&acc, "advance")?, dec!(80_000));
assert_eq!(rt.position(&acc, "commission_earned")?, dec!(1500));
assert_eq!(rt.position(&acc, "reserve")?, dec!(18_500));

rt.advance(&mut acc, d(2027, 2, 11))?; // 10 days * 80,000 * 0.0002 = 160 discount fee
assert_eq!(rt.position(&acc, "discount_accrued")?, dec!(160));
rt.post(&mut acc, &ExternalTransaction {
    transaction_type: "settle_invoice".into(), amount: dec!(80_000), value_date: d(2027, 2, 11),
})?;
assert_eq!(rt.position(&acc, "advance")?, dec!(0));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** Modeling the gross-up from funded advance (`80,000`) to invoice
  face value (`100,000`) in triggered rules keeps external drawdowns simple while preserving full
  auditability (`parent` sequences link `hold_reserve` and `commission` back to `fund_invoice`).

---

## Category E — Treasury Bonds, Escrow, Custody & Cash Management

### 17. Interest-Bearing Escrow / Trust Account with Joint Holiday Calendar

* **Business overview:** A real-estate or M&A escrow account earning daily trust yield (accrued at
  `maximum_precision` and capitalised at month-end), charging a `frozen` monthly custody fee, and
  automatically shifting scheduled disbursement off weekends and joint US/Canada holidays using
  native [`BusinessDayAdjustment::NextWorkingDay`](crate::BusinessDayAdjustment), alongside
  formula-level [`calendar_namespace`](crate::calendar_namespace) over an
  [`AggregateCalendar`](crate::AggregateCalendar).
* **Model blueprint:**
  * **Positions:** `escrow_balance`, `accrued`, `disbursed`, `custody_fees`
  * **Dates:** `release_date`
  * **Rate tables:** `escrow_yield` (`3.65%`)
  * **Schedules:** `daily` (`NoAdjustment`), `month_end` (`NoAdjustment`, `capitalise` & `custody_fee`),
    `release` (`NextWorkingDay` on joint `["US", "CA"]` calendars)
  * **Registered calendars & formula object:** `RuntimeBuilder::calendar(us).calendar(ca)` +
    `calendar_namespace("joint_cal", ...)`

```rust
use std::sync::Arc;
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut us = Calendar::new("US", false);
us.add("Memorial Day", d(2027, 5, 31)); // Monday holiday; May 29 is Saturday, May 30 is Sunday
let mut ca = Calendar::new("CA", false);
ca.add("Victoria Day", d(2027, 5, 24)); // Canadian Monday holiday

let mut p = AccountType::new("escrow_trust");
for pos in ["escrow_balance", "accrued", "disbursed", "custody_fees"] {
    p.add_position_type(pos);
}
p.add_date_type("release_date");
p.add_rate_type("escrow_yield").add_tier(d(2027, 1, 1), dec!(100_000_000), dec!(0.0365));

p.add_transaction_type("deposit", false).credit("escrow_balance");
p.add_transaction_type("accrual", true).credit("accrued");
p.add_transaction_type("capitalise", false).credit("escrow_balance").debit("accrued").frozen();
p.add_transaction_type("custody_fee", false).debit("escrow_balance").credit("custody_fees").frozen();
p.add_transaction_type("release", false).debit("escrow_balance").credit("disbursed");

p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_schedule_type(ScheduleType::new("month_end", Frequency::MonthEnd, EndType::NoEnd, "1", "account.start_date"));
p.add_schedule_type(
    ScheduleType::new("release", Frequency::Daily, EndType::EndDate, "1", "account.release_date")
        .with_end_date("account.release_date")
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
        .with_calendars(["US", "CA"]),
);

p.add_scheduled_transaction(
    "accrual", "daily", Timing::EndOfDay, "accrual",
    "account.escrow_balance * accountType.escrow_yield.get_rate(value_date, account.escrow_balance) / 365",
);
p.add_scheduled_transaction("capitalise", "month_end", Timing::EndOfDay, "capitalise", "account.accrued");
p.add_scheduled_transaction("custody_fee", "month_end", Timing::EndOfDay, "custody_fee", "25");
p.add_scheduled_transaction("release", "release", Timing::StartOfDay, "release", "account.escrow_balance");

let joint_calc = Arc::new(AggregateCalendar::new(vec![Arc::new(us.clone()), Arc::new(ca.clone())]).unwrap());
let rt = AccountTypeRuntime::builder(p)
    .calendar(us)
    .calendar(ca)
    .namespace(calendar_namespace("joint_cal", joint_calc))
    .build()?;

// Target release is Saturday 2027-05-29 -> weekend + US Memorial Day pushes disbursement to Tuesday 2027-06-01 (StartOfDay).
let mut acc = rt.open_live(OpenParams::new(d(2027, 5, 1)).with_date("release_date", d(2027, 5, 29)))?;
assert_eq!(
    rt.evaluate(&acc, "joint_cal.next_business_day(date(2027, 5, 22))", d(2027, 5, 1))?,
    Value::Date(d(2027, 5, 25)) // Sat May 22 + Sun May 23 + Canadian Victoria Day May 24 -> Tue May 25
);
assert!(!rt.is_schedule_due(&acc, "release", d(2027, 5, 29))?);
assert!(!rt.is_schedule_due(&acc, "release", d(2027, 5, 31))?);
assert!(rt.is_schedule_due(&acc, "release", d(2027, 6, 1))?);

rt.post(&mut acc, &ExternalTransaction {
    transaction_type: "deposit".into(), amount: dec!(100_000), value_date: d(2027, 5, 1),
})?;
rt.advance(&mut acc, d(2027, 5, 31))?;
assert_eq!(rt.position(&acc, "escrow_balance")?, dec!(100_000));

// Advancing to 2027-06-01 runs May 31 EOD (+310 interest, -25 fee) and June 1 StartOfDay release (100,285).
rt.advance(&mut acc, d(2027, 6, 1))?;
assert_eq!(rt.position(&acc, "custody_fees")?, dec!(25));
assert_eq!(rt.position(&acc, "escrow_balance")?, dec!(0));
assert_eq!(rt.position(&acc, "disbursed")?, dec!(100_285));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** Daily yield accrual (`daily`) stays unadjusted
  (`BusinessDayAdjustment::NoAdjustment`) so interest accrues on every calendar day, while the
  `release` settlement schedule uses `BusinessDayAdjustment::NextWorkingDay` with joint `["US", "CA"]`
  calendars. Exposing the same `AggregateCalendar` through [`calendar_namespace`](crate::calendar_namespace)
  also lets product formulas query `joint_cal.is_business_day(...)` and `joint_cal.next_business_day(...)`
  while keeping `AccountType` pure serialisable data.

---

### 18. Fixed-Coupon Treasury Bond

* **Business overview:** A fixed-coupon Treasury Bond ledger tracking par `face_value`,
  unadjusted `maximum_precision` daily coupon accrual (`accrued_coupon`), semi-annual coupon payouts
  adjusted with Modified Following ([`BusinessDayAdjustment::NextWorkingDayThisMonthOrPrevious`](crate::BusinessDayAdjustment)),
  par redemption at `account.maturity` adjusted with [`BusinessDayAdjustment::NextWorkingDay`](crate::BusinessDayAdjustment)
  on account-bound joint `["US", "CA"]` calendars, secondary-market dirty-price valuation via
  `evaluate`, and maturity rollover via `AccountChange::Date`.
* **Model blueprint:**
  * **Positions:** `face_value`, `accrued_coupon`, `coupons_paid`, `redemption_paid`
  * **Properties / Dates:** `par`, `coupon_rate`, `maturity`
  * **Schedules:** `issue` (start date, `NoAdjustment`), `daily` (accrual, `NoAdjustment`),
    `coupon_dates` (`Frequency::Monthly`, interval `"6"`, `NextWorkingDayThisMonthOrPrevious`),
    `maturity` (`NextWorkingDay`, `start = "account.maturity"`, `end = "account.maturity"`)
  * **Account calendars:** `OpenParams::with_calendars(["US", "CA"])`

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut us = Calendar::new("US", false);
us.add("MLK Day", d(2028, 1, 17)); // Monday holiday; Jan 15, 2028 is Saturday
let mut ca = Calendar::new("CA", false);
ca.add("Canada Day", d(2027, 7, 1));

let mut p = AccountType::new("treasury_bond");
for pos in ["face_value", "accrued_coupon", "coupons_paid", "redemption_paid"] {
    p.add_position_type(pos);
}
p.add_property_type("par");
p.add_property_type("coupon_rate");
p.add_date_type("maturity");

p.add_transaction_type("issue", false).credit("face_value");
p.add_transaction_type("accrual", true).credit("accrued_coupon");
p.add_transaction_type("coupon_payout", false).credit("coupons_paid");
p.add_transaction_type("reset_coupon", true).set("accrued_coupon").internal();
p.add_transaction_type("redeem", false).debit("face_value").credit("redemption_paid");

p.add_schedule_type(ScheduleType::new("issue", Frequency::Daily, EndType::EndDate, "1", "account.start_date")
    .with_end_date("account.start_date"));
p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_schedule_type(
    ScheduleType::new("coupon_dates", Frequency::Monthly, EndType::EndDate, "6", "account.start_date + months(6)")
        .with_end_date("account.maturity")
        .with_adjustment(BusinessDayAdjustment::NextWorkingDayThisMonthOrPrevious),
);
p.add_schedule_type(
    ScheduleType::new("maturity", Frequency::Daily, EndType::EndDate, "1", "account.maturity")
        .with_end_date("account.maturity")
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay),
);

p.add_scheduled_transaction("issue", "issue", Timing::StartOfDay, "issue", "account.par");
p.add_scheduled_transaction(
    "accrual", "daily", Timing::StartOfDay, "accrual",
    "account.face_value * account.coupon_rate / 365",
);
p.add_scheduled_transaction(
    "coupon", "coupon_dates", Timing::EndOfDay, "coupon_payout",
    "round(account.face_value * account.coupon_rate / 2, 2)",
);
p.add_scheduled_transaction("reset_coupon", "coupon_dates", Timing::EndOfDay, "reset_coupon", "0");
p.add_scheduled_transaction("redeem", "maturity", Timing::EndOfDay, "redeem", "account.face_value");

let rt = AccountTypeRuntime::builder(p).calendar(us).calendar(ca).build()?;
let mut acc = rt.open_live(
    OpenParams::new(d(2027, 1, 15))
        .with_property("par", dec!(100_000))
        .with_property("coupon_rate", dec!(0.05))
        .with_date("maturity", d(2028, 1, 15))
        .with_calendars(["US", "CA"]),
)?;
// Secondary-market dirty price after 11 StartOfDay accruals (Jan 15..=25: 11 * 100k * 5% / 365):
rt.advance(&mut acc, d(2027, 1, 25))?;
let dirty = rt.evaluate(&acc, "round(account.face_value + account.accrued_coupon, 2)", d(2027, 1, 25))?;
assert_eq!(dirty, Value::Num(dec!(100150.68)));
rt.take_postings(&mut acc)?;

// Rollover / extend bond maturity by 6 months to Sat 2028-07-15 via AccountChange::Date:
rt.apply_changes(&mut acc, &[AccountChange::Date {
    name: "maturity".into(), from: d(2027, 1, 25), value: d(2028, 7, 15),
}], &[])?;

// Coupon 1 pays Thu 2027-07-15; nominal coupon 2 (Sat 2028-01-15) skips Mon MLK Day and pays Tue 2028-01-18.
assert!(!rt.is_schedule_due(&acc, "coupon_dates", d(2028, 1, 17))?);
assert!(rt.is_schedule_due(&acc, "coupon_dates", d(2028, 1, 18))?);
rt.advance(&mut acc, d(2028, 1, 18))?;
assert_eq!(rt.position(&acc, "coupons_paid")?, dec!(2500.00));
rt.advance(&mut acc, d(2028, 1, 19))?;
assert_eq!(rt.position(&acc, "coupons_paid")?, dec!(5000.00));
assert_eq!(rt.position(&acc, "face_value")?, dec!(100_000));

// Nominal maturity Sat 2028-07-15 shifts to Mon 2028-07-17 EOD: third coupon + full par redemption -> face_value 0.
assert!(rt.is_schedule_due(&acc, "maturity", d(2028, 7, 17))?);
rt.advance(&mut acc, d(2028, 7, 18))?;
assert_eq!(rt.position(&acc, "coupons_paid")?, dec!(7500.00));
assert_eq!(rt.position(&acc, "redemption_paid")?, dec!(100_000.00));
assert_eq!(rt.position(&acc, "face_value")?, dec!(0));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** Keeping `daily` unadjusted ensures continuous daily accrual while
  `coupon_dates` (`NextWorkingDayThisMonthOrPrevious`) and `maturity` (`NextWorkingDay`) settle on
  joint US+CA business days via `OpenParams::with_calendars(["US", "CA"])`. Using an `internal`
  `reset_coupon` (`Op::Set` `"0"`) immediately after `coupon_payout` zeroes `accrued_coupon` cleanly
  on every adjusted coupon date without emitting spurious zero-reset postings in `take_postings`.

---

### 19. Brokerage Margin Account with Tiered Margin Interest & Custody Fee

* **Business overview:** A securities brokerage margin account tracking `cash` and `margin_loan`
  positions alongside a value-dated `custody_aum` portfolio valuation, accruing daily margin debit
  interest (including an account-local negotiated `accountRate` tier override) and a tiered daily
  custody fee via `get_daily_fee(account.custody_aum, value_date)`, with back-dated AUM correction
  through `apply_changes`.
* **Model blueprint:**
  * **Positions:** `cash`, `margin_loan`, `accrued_margin_interest`, `accrued_custody_fee`
  * **Properties:** `custody_aum` (value-dated)
  * **Rate tables:** `margin_rate` (`7.30%`), `custody_fee` (`0..=100_000` at `$28/100k` or `$0.00028`?
    Here tiered per `$1,000` AUM units or direct `custody_units`: `0..=10` units at `$28/unit/mo`,
    `10..=1000` units at `$14/unit/mo`)

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("brokerage_margin");
p.max_back_value_days = 31;
for pos in ["cash", "margin_loan", "accrued_margin_interest", "accrued_custody_fee"] {
    p.add_position_type(pos);
}
p.add_property_type("custody_units"); // e.g., $10k AUM blocks
p.add_rate_type("margin_rate").add_tier(d(2027, 1, 1), dec!(10_000_000), dec!(0.073)); // 0.02%/day
let custody = p.add_rate_type("custody_fee");
custody.add_tier(d(2027, 1, 1), dec!(10), dec!(28));
custody.add_tier(d(2027, 1, 1), dec!(1000), dec!(14));

p.add_transaction_type("deposit_cash", false).credit("cash");
p.add_transaction_type("margin_borrow", false).credit("margin_loan").credit("cash");
p.add_transaction_type("margin_repay", false).debit("margin_loan").debit("cash");
p.add_transaction_type("margin_accrual", true).credit("accrued_margin_interest");
p.add_transaction_type("custody_accrual", true).credit("accrued_custody_fee");

p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_scheduled_transaction(
    "margin_int", "daily", Timing::EndOfDay, "margin_accrual",
    "max(0, account.margin_loan) * accountType.margin_rate.get_rate(value_date, account.margin_loan) / 365",
);
p.add_scheduled_transaction(
    "custody_fee", "daily", Timing::EndOfDay, "custody_accrual",
    "accountType.custody_fee.get_daily_fee(account.custody_units, value_date)",
);

let rt = AccountTypeRuntime::new(p)?;
// Attach a negotiated account-local margin rebate table via RuleAction::Add Rate (`accountRate`).
let rebate_tbl = AccountRule {
    id: "vip-rebate-tbl".into(),
    effective_from: d(2027, 2, 1),
    effective_to: None,
    recorded_on: d(2027, 2, 1),
    action: RuleAction::Add(RuleBody::Rate {
        name: "vip_rebate".into(),
        tiers: vec![RateTier { from: dec!(0), to: dec!(10_000_000), rate: dec!(-0.0365) }],
    }),
};
let rebate_tx = AccountRule {
    id: "vip-rebate-tx".into(),
    effective_from: d(2027, 2, 1),
    effective_to: None,
    recorded_on: d(2027, 2, 1),
    action: RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
        name: "vip_margin_rebate".into(),
        schedule: "daily".into(),
        timing: Timing::EndOfDay,
        transaction_type: "margin_accrual".into(),
        amount_expression: "max(0, account.margin_loan) * accountRate.vip_rebate.get_rate(value_date, account.margin_loan) / 365".into(),
    })),
};

let mut acc = rt.open_live(
    OpenParams::new(d(2027, 2, 1))
        .with_property("custody_units", PropertyValue::dated([(d(2027, 2, 1), dec!(10))]))
        .with_rule(rebate_tbl)
        .with_rule(rebate_tx),
)?;
rt.post(&mut acc, &ExternalTransaction {
    transaction_type: "margin_borrow".into(), amount: dec!(50_000), value_date: d(2027, 2, 1),
})?;
// Feb 2027 has 28 days: 10 custody units * $28 = $280/mo = $10/day; net margin 50k * (7.3%-3.65%)/365 = $5/day.
rt.advance(&mut acc, d(2027, 2, 15))?; // 14 days
let stored = rt.take_postings(&mut acc)?;
assert_eq!(rt.position(&acc, "accrued_margin_interest")?, dec!(70));
assert_eq!(rt.position(&acc, "accrued_custody_fee")?, dec!(140));

// Back-dated AUM increase to 20 custody units from Feb 11 (20 units = 10*28 + 10*14 = $420/mo = $15/day).
let history: Vec<_> = stored.into_iter().filter(|t| t.value_date >= d(2027, 2, 11)).collect();
rt.apply_changes(&mut acc, &[AccountChange::Property {
    name: "custody_units".into(), from: d(2027, 2, 11), value: dec!(20),
}], &history)?;
let adj = rt.take_postings(&mut acc)?;
assert_eq!(adj.len(), 4); // +$5/day custody adjustment for Feb 11..14 = +$20
assert_eq!(rt.position(&acc, "accrued_custody_fee")?, dec!(160));
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** `get_daily_fee` divides the monthly tiered fee by
  `value_date.days_in_month()` automatically (28 in Feb 2027, 29 in leap years). Negative
  `RateTier` rates in `accountRate.vip_rebate` allow modeling negotiated basis-point rebates cleanly
  on top of product margin schedules.

---

### 20. Treasury Target-Balance Sweeping Account

* **Business overview:** A corporate cash-management account maintaining an `operating` balance at
  a `target_balance` by sweeping excess cash end-of-day into a yield-bearing `sweep_reserve` and
  pulling funds back automatically when operating cash dips below target — plus an account-local
  negotiated sweep bonus rate table via `RuleAction::Add` `Rate` (`accountRate.<name>`).
* **Model blueprint:**
  * **Positions:** `operating`, `sweep_reserve`, `accrued`
  * **Properties:** `target_balance`
  * **Rate tables:** `reserve_yield` (`3.65%`)
  * **Scheduled EOD order:** `sweep_excess` (`max(0, account.operating - account.target_balance)`),
    `pull_shortfall` (`min(account.sweep_reserve, max(0, account.target_balance - account.operating))`),
    `accrual` on `sweep_reserve`

```rust
use transaction_rules::*;
use rust_decimal_macros::dec;

let d = |y, m, day| Date::new(y, m, day).unwrap();
let mut p = AccountType::new("treasury_zba_sweep");
for pos in ["operating", "sweep_reserve", "accrued"] {
    p.add_position_type(pos);
}
p.add_property_type("target_balance");
p.add_rate_type("reserve_yield").add_tier(d(2027, 1, 1), dec!(100_000_000), dec!(0.0365));

p.add_transaction_type("cash_in", false).credit("operating");
p.add_transaction_type("cash_out", false).debit("operating");
p.add_transaction_type("sweep_out", false).debit("operating").credit("sweep_reserve");
p.add_transaction_type("sweep_in", false).debit("sweep_reserve").credit("operating");
p.add_transaction_type("accrual", true).credit("accrued");

p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
p.add_scheduled_transaction(
    "sweep_excess", "daily", Timing::EndOfDay, "sweep_out",
    "max(0, account.operating - account.target_balance)",
);
p.add_scheduled_transaction(
    "pull_shortfall", "daily", Timing::EndOfDay, "sweep_in",
    "min(account.sweep_reserve, max(0, account.target_balance - account.operating))",
);
p.add_scheduled_transaction(
    "accrual", "daily", Timing::EndOfDay, "accrual",
    "account.sweep_reserve * accountType.reserve_yield.get_rate(value_date, account.sweep_reserve) / 365",
);

let rt = AccountTypeRuntime::new(p)?;
let bonus_tbl = AccountRule {
    id: "bonus-tbl".into(),
    effective_from: d(2027, 1, 1),
    effective_to: None,
    recorded_on: d(2027, 1, 1),
    action: RuleAction::Add(RuleBody::Rate {
        name: "sweep_bonus".into(),
        tiers: vec![RateTier { from: dec!(0), to: dec!(100_000_000), rate: dec!(0.0365) }],
    }),
};
let bonus_tx = AccountRule {
    id: "bonus-accr".into(),
    effective_from: d(2027, 1, 1),
    effective_to: None,
    recorded_on: d(2027, 1, 1),
    action: RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
        name: "bonus_accrual".into(),
        schedule: "daily".into(),
        timing: Timing::EndOfDay,
        transaction_type: "accrual".into(),
        amount_expression: "account.sweep_reserve * accountRate.sweep_bonus.get_rate(value_date, account.sweep_reserve) / 365".into(),
    })),
};
let mut acc = rt.open_live(
    OpenParams::new(d(2027, 1, 1))
        .with_property("target_balance", dec!(10_000))
        .with_rule(bonus_tbl)
        .with_rule(bonus_tx),
)?;

rt.post(&mut acc, &ExternalTransaction {
    transaction_type: "cash_in".into(), amount: dec!(60_000), value_date: d(2027, 1, 1),
})?;
rt.advance(&mut acc, d(2027, 1, 2))?;
// EOD Jan 1: 50,000 swept to reserve (operating = 10,000); reserve earns 3.65% + 3.65% = 7.30% -> 10.00.
assert_eq!(rt.position(&acc, "operating")?, dec!(10_000));
assert_eq!(rt.position(&acc, "sweep_reserve")?, dec!(50_000));
assert_eq!(rt.position(&acc, "accrued")?, dec!(10));

// Jan 2 wire out of 8,000 drops operating to 2,000 -> EOD pulls 8,000 back from sweep_reserve.
rt.post(&mut acc, &ExternalTransaction {
    transaction_type: "cash_out".into(), amount: dec!(8_000), value_date: d(2027, 1, 2),
})?;
rt.advance(&mut acc, d(2027, 1, 3))?;
assert_eq!(rt.position(&acc, "operating")?, dec!(10_000));
assert_eq!(rt.position(&acc, "sweep_reserve")?, dec!(42_000));
assert_eq!(rt.position(&acc, "accrued")?, dec!(18.4)); // 10.00 + 8.40
# Ok::<(), transaction_rules::Error>(())
```

* **Design & production notes:** Scheduled transactions execute in insertion order at `Timing::EndOfDay`,
  so `accrual` automatically earns interest on the post-sweep `sweep_reserve` balance at the close
  of each business day. Zero-balance accounts (`ZBA`) are the special case where `target_balance` is `0`.
