//! The Everyday Savings product (docs/design/deposit-product.md) and helpers.
#![allow(dead_code)]
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

pub fn d(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).unwrap()
}

pub fn deposit_product() -> AccountType {
    let mut p = AccountType::new("everyday_savings");
    p.version = 1;
    p.max_back_value_days = 10;
    for pos in [
        "balance",
        "accrued",
        "interest_paid",
        "tax_withheld",
        "fees_charged",
        "fees_waived",
        "month_breach",
    ] {
        p.add_position_type(pos);
    }
    let r = p.add_rate_type("interest");
    r.add_tier(d(2026, 1, 1), dec!(10000), dec!(0.015));
    r.add_tier(d(2026, 1, 1), dec!(50000), dec!(0.020));
    r.add_tier(d(2026, 1, 1), dec!(1000000000000), dec!(0.025));
    let amount_ok = "transaction.amount > 0 && round(transaction.amount, 2) == transaction.amount";
    p.add_transaction_type("deposit", false)
        .credit("balance")
        .validate(amount_ok, "invalid_amount");
    p.add_transaction_type("withdrawal", false)
        .debit("balance")
        .validate(amount_ok, "invalid_amount");
    p.add_transaction_type("accrual", true).credit("accrued");
    p.add_transaction_type("capitalise", false)
        .credit("balance")
        .debit("accrued")
        .credit("interest_paid")
        .frozen();
    p.add_transaction_type("withholding_tax", false)
        .debit("balance")
        .credit("tax_withheld")
        .frozen();
    p.add_transaction_type("fee_waived", false)
        .credit("fees_waived")
        .frozen();
    p.add_transaction_type("fee", false)
        .debit("balance")
        .credit("fees_charged")
        .frozen();
    p.add_transaction_type("track_breach", true)
        .set("month_breach")
        .internal();
    p.add_transaction_type("reset_breach", true)
        .debit("month_breach")
        .internal();
    p.add_constraint(
        "non_negative_balance",
        "account.balance >= 0",
        "insufficient_funds",
    );
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "month_end",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "account.start_date",
        )
        .with_day_of_month("31"),
    );
    p.add_schedule_type(
        ScheduleType::new(
            "fee_month_end",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "end_of_month(account.start_date) + days(1)",
        )
        .with_day_of_month("31"),
    );
    let eod = Timing::EndOfDay;
    p.add_scheduled_transaction(
        "accrual",
        "daily",
        eod,
        "accrual",
        "round(accountType.interest.get_fee(value_date, 0, max(0, account.balance)) / 365, 10)",
    );
    p.add_scheduled_transaction(
        "capitalise",
        "month_end",
        eod,
        "capitalise",
        "account.accrued",
    );
    p.add_scheduled_transaction(
        "track_breach",
        "daily",
        eod,
        "track_breach",
        "max(account.month_breach, account.balance < 1000 ? 1 : 0)",
    );
    p.add_scheduled_transaction(
        "fee_waived",
        "fee_month_end",
        eod,
        "fee_waived",
        "account.month_breach == 1 ? max(0, 5 - account.balance) : 5",
    );
    p.add_scheduled_transaction(
        "fee",
        "fee_month_end",
        eod,
        "fee",
        "account.month_breach == 1 ? min(5, account.balance) : 0",
    );
    p.add_scheduled_transaction(
        "reset_breach",
        "month_end",
        eod,
        "reset_breach",
        "account.month_breach",
    );
    p.add_trigger_transaction(
        "capitalise_withholding_tax",
        "capitalise",
        "withholding_tax",
        "transaction.amount * 0.20",
    );
    p
}

pub fn runtime() -> AccountTypeRuntime {
    AccountTypeRuntime::new(deposit_product()).unwrap()
}

pub fn deposit(amount: Decimal, value_date: Date) -> ExternalTransaction {
    ExternalTransaction {
        transaction_type: "deposit".into(),
        amount,
        value_date,
        detail: None,
    }
}

pub fn withdrawal(amount: Decimal, value_date: Date) -> ExternalTransaction {
    ExternalTransaction {
        transaction_type: "withdrawal".into(),
        amount,
        value_date,
        detail: None,
    }
}

/// Amounts of the postings of one type, in posting order.
pub fn amounts(rt: &AccountTypeRuntime, ts: &[Transaction], name: &str) -> Vec<Decimal> {
    of(rt, ts, name).map(|t| t.amount).collect()
}

/// Value dates of the postings of one type, in posting order.
pub fn dates(rt: &AccountTypeRuntime, ts: &[Transaction], name: &str) -> Vec<Date> {
    of(rt, ts, name).map(|t| t.value_date).collect()
}

fn of<'a>(
    rt: &'a AccountTypeRuntime,
    ts: &'a [Transaction],
    name: &'a str,
) -> impl Iterator<Item = &'a Transaction> {
    ts.iter()
        .filter(move |t| rt.product().transaction_type_name(t.transaction_type) == Some(name))
}

pub fn opened(rt: &AccountTypeRuntime, start: Date) -> LiveAccount {
    rt.open_live(OpenParams {
        start_date: Some(start),
        ..Default::default()
    })
    .unwrap()
}

/// The worked examples' starting point: opened in December, business date 1 January 2027, `balance`
/// and nothing else.
pub fn january(rt: &AccountTypeRuntime, balance: Decimal) -> LiveAccount {
    let acc = opened(rt, d(2026, 12, 1));
    let mut s = rt.save_state(&acc).unwrap();
    s.business_date = d(2027, 1, 1);
    s.positions = vec![Decimal::ZERO; s.positions.len()];
    s.positions[0] = balance;
    s.snapshots = vec![(d(2027, 1, 1), s.positions.clone())];
    rt.load_state(s).unwrap()
}
