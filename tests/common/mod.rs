//! Port of transaction-accounts tests/test_config.py (product fixtures).
#![allow(dead_code)]
pub mod euro_holidays;
pub mod mortgage;
pub mod rules;
pub mod study;

use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::Date;
use transaction_rules::{
    AccountType, Calendar, EndType, Frequency, InstalmentType, ScheduleType, Timing,
};

pub fn d(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).unwrap()
}

/// `create_savings_account()`.
///
/// Python's compounding start is `account.start_date + relativedelta(month=+1) + relativedelta(days=-1)`.
/// `month=` (singular) *sets* the month to January, so for a 1 January start it yields 31 December
/// of the previous year. Anchored on a 31st, that produces the same month-end due dates as
/// `account.start_date + months(1) - days(1)`, which is what the expression means to say.
pub fn create_savings_account() -> AccountType {
    let mut acc = AccountType::new("savingsAccount");
    acc.add_position_type("current");
    acc.add_position_type("accrued");
    acc.add_position_type("withholding");
    acc.add_property_type("monthlyFee");
    acc.add_property_type("withholdingTax");

    acc.add_transaction_type("deposit", false).credit("current");
    acc.add_transaction_type("fee", false).debit("current");
    acc.add_transaction_type("interestAccrued", true)
        .credit("accrued");
    acc.add_transaction_type("capitalized", false)
        .credit("current")
        .debit("accrued");
    acc.add_transaction_type("withholdingTax", false)
        .credit("withholding");

    acc.add_schedule_type(ScheduleType::new(
        "accrual",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    acc.add_schedule_type(ScheduleType::new(
        "compounding",
        Frequency::Monthly,
        EndType::NoEnd,
        "1",
        "account.start_date + months(1) - days(1)",
    ));

    acc.add_scheduled_transaction(
        "fee",
        "compounding",
        Timing::EndOfDay,
        "fee",
        "account.monthlyFee[value_date]",
    );
    acc.add_scheduled_transaction(
        "interestAccrued",
        "accrual",
        Timing::EndOfDay,
        "interestAccrued",
        "account.current * accountType.interest.get_rate(value_date, account.current) / 365",
    );
    acc.add_scheduled_transaction(
        "capitalized",
        "compounding",
        Timing::EndOfDay,
        "capitalized",
        "account.accrued",
    );

    acc.add_rate_type("interest")
        .add_tier(d(2019, 1, 1), dec!(10000), dec!(0.03))
        .add_tier(d(2019, 1, 1), dec!(100000), dec!(0.035))
        .add_tier(d(2019, 1, 1), dec!(50000), dec!(0.04));

    acc.add_trigger_transaction(
        "capitalized_withholdingTax",
        "capitalized",
        "withholdingTax",
        "transaction.amount * account.withholdingTax[value_date]",
    );
    acc
}

/// `create_loan_given_account()`.
/// The top tier is `Decimal(1E30)` in Python, beyond rust_decimal's range; `Decimal::MAX` is equivalent here.
pub fn create_loan_given_account() -> AccountType {
    let mut l = AccountType::new("Loan");
    for p in [
        "conversion_interest",
        "early_redemption_fee",
        "accrued",
        "interest_capitalized",
        "principal",
    ] {
        l.add_position_type(p);
    }
    l.add_date_type("accrual_start");
    l.add_date_type("end_date");

    l.add_schedule_type(ScheduleType::new(
        "accrual",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    l.add_schedule_type(
        ScheduleType::new(
            "interest",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "account.start_date",
        )
        .with_end_date("account.end_date"),
    );
    l.add_schedule_type(
        ScheduleType::new(
            "redemption",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "account.start_date + months(1)",
        )
        .with_end_date("account.end_date"),
    );
    l.add_schedule_type(
        ScheduleType::new(
            "advance",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.start_date",
        )
        .with_end_date("account.start_date"),
    );

    l.add_transaction_type("interestAccrued", true)
        .credit("accrued");
    l.add_transaction_type("interestCapitalized", false)
        .credit("interest_capitalized")
        .debit("accrued")
        .credit("principal");
    l.add_transaction_type("earlyRedemptionFee", false)
        .credit("early_redemption_fee");
    l.add_transaction_type("conversionInterest", false)
        .credit("conversion_interest");
    l.add_transaction_type("redemption", false)
        .debit("principal");
    l.add_transaction_type("advance", false).credit("principal");
    l.add_transaction_type("additionalAdvance", false)
        .credit("principal");
    l.add_transaction_type("interestPayment", false)
        .debit("accrued");

    l.add_scheduled_transaction(
        "interestAccrued",
        "accrual",
        Timing::EndOfDay,
        "interestAccrued",
        "account.principal * accountType.interest.get_rate(value_date, account.principal) / 365",
    );
    l.add_scheduled_transaction(
        "interestCapitalized",
        "interest",
        Timing::EndOfDay,
        "interestCapitalized",
        "account.accrued",
    );
    l.add_scheduled_transaction(
        "advance",
        "advance",
        Timing::StartOfDay,
        "advance",
        "account.advance",
    );

    l.add_instalment_type(InstalmentType {
        timing: Timing::StartOfDay,
        schedule: "redemption".into(),
        transaction_type: "redemption".into(),
        solve_for_zero_position: "principal".into(),
        solve_for_date: "end_date".into(),
    });
    l.add_property_type("advance");
    l.add_property_type("payment");

    l.add_rate_type("interest")
        .add_tier(d(2000, 1, 1), dec!(2000000), dec!(0.0304))
        .add_tier(d(2000, 1, 1), dec!(10000000), dec!(0.025))
        .add_tier(d(2000, 1, 1), Decimal::MAX, dec!(0.02));
    l
}

/// `get_euro_calendar()`.
pub fn get_euro_calendar() -> Calendar {
    let mut c = Calendar::new("Euro Calendar", true);
    for (name, y, m, day) in euro_holidays::EURO_HOLIDAYS {
        c.add(name, d(y, m, day));
    }
    c
}
pub mod deposit;

/// A projection of a live account, forecast to `to` (what 0.3.2's `forecast_live` returned).
#[allow(dead_code)]
pub fn project(
    rt: &transaction_rules::AccountTypeRuntime,
    acc: &transaction_rules::LiveAccount,
    to: jiff::civil::Date,
) -> Result<transaction_rules::ForecastAccount, transaction_rules::Error> {
    project_with(rt, acc, to, &std::collections::BTreeMap::new())
}

/// [`project`] with external transactions.
#[allow(dead_code)]
pub fn project_with(
    rt: &transaction_rules::AccountTypeRuntime,
    acc: &transaction_rules::LiveAccount,
    to: jiff::civil::Date,
    external: &std::collections::BTreeMap<
        jiff::civil::Date,
        Vec<transaction_rules::ExternalTransaction>,
    >,
) -> Result<transaction_rules::ForecastAccount, transaction_rules::Error> {
    let mut p = rt.projection(acc)?;
    rt.forecast_with_external(&mut p, to, external)?;
    Ok(p)
}
