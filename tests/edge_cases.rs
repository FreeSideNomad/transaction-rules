//! Error paths and less common configuration: set rules, repeat counts, value-dated properties,
//! fee methods in formulas, solver failures, serialisation details.
mod common;

use common::{d, mortgage};
use rust_decimal_macros::dec;
use safe_expr::Value;
use transaction_rules::*;

/// A balance, a monthly fee schedule that runs three times, a value-dated rate and a fee table.
fn product() -> AccountType {
    let mut p = AccountType::new("small");
    p.add_position_type("balance");
    p.add_position_type("paid");
    p.add_property_type("rate");
    p.add_property_type("fee");
    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("correction", false).set("balance");
    p.add_transaction_type("fee", false).debit("balance");
    p.add_transaction_type("payment", false).credit("paid");
    p.add_schedule_type(
        ScheduleType::new(
            "fees",
            Frequency::Monthly,
            EndType::EndRepeats,
            "1",
            "account.start_date + months(1)",
        )
        .with_repeats("3"),
    );
    p.add_scheduled_transaction(
        "fee",
        "fees",
        Timing::StartOfDay,
        "fee",
        "account.fee[value_date]",
    );
    p.add_rate_type("tiers")
        .add_tier(d(2025, 1, 1), dec!(10), dec!(5))
        .add_tier(d(2025, 1, 1), dec!(100), dec!(3));
    p
}

fn params() -> OpenParams {
    OpenParams {
        start_date: Some(d(2025, 1, 1)),
        properties: vec![
            (
                "rate".into(),
                PropertyValue::dated([(d(2025, 1, 1), dec!(0.01)), (d(2025, 6, 1), dec!(0.02))]),
            ),
            ("fee".into(), dec!(2).into()),
        ],
        ..Default::default()
    }
}

fn external(kind: &str, amount: rust_decimal::Decimal, day: i8) -> ExternalTransaction {
    ExternalTransaction {
        transaction_type: kind.into(),
        amount,
        value_date: d(2025, 1, day),
        detail: None,
    }
}

#[test]
fn a_set_rule_replaces_the_balance() {
    let rt = AccountTypeRuntime::new(product()).unwrap();
    let mut acc = rt.open(params()).unwrap();
    let ext = group_by_date(vec![
        external("deposit", dec!(100), 1),
        external("correction", dec!(30), 2),
        external("deposit", dec!(5), 3),
    ]);
    rt.forecast_with_external(&mut acc, d(2025, 1, 10), &ext)
        .unwrap();
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(35));
}

#[test]
fn a_repeat_count_limits_a_schedule() {
    let rt = AccountTypeRuntime::new(product()).unwrap();
    let acc = rt.open(params()).unwrap();
    assert_eq!(
        rt.schedule_dates(&acc, "fees").unwrap(),
        vec![d(2025, 2, 1), d(2025, 3, 1), d(2025, 4, 1)]
    );
    assert_eq!(rt.schedule(&acc, "fees").unwrap().number_of_repeats, 3);
    let err = rt.schedule(&acc, "nope").unwrap_err();
    assert!(matches!(err, Error::InvalidParams(_)));
    assert_eq!(err.message(), "unknown schedule 'nope'");
}

#[test]
fn value_dated_properties_default_to_the_value_date() {
    let rt = AccountTypeRuntime::new(product()).unwrap();
    let acc = rt.open(params()).unwrap();
    let day = d(2025, 7, 1);
    assert_eq!(
        rt.evaluate(&acc, "account.rate[value_date]", day).unwrap(),
        Value::Num(dec!(0.02))
    );
    assert_eq!(
        rt.evaluate(&acc, "account.rate[date(2025, 5, 31)]", day)
            .unwrap(),
        Value::Num(dec!(0.01))
    );
    assert_eq!(
        rt.evaluate(&acc, "account.fee[value_date] + account.fee", day)
            .unwrap(),
        Value::Num(dec!(4)),
        "plain properties can be read either way"
    );
    assert_eq!(
        rt.evaluate(&acc, "account.rate", day).unwrap(),
        Value::Num(dec!(0.02))
    );
    let err = rt
        .evaluate(&acc, "account.rate[date(2024, 12, 31)]", day)
        .unwrap_err();
    assert!(matches!(err, Error::Formula(_)));
    assert_eq!(err.message(), "no property value on or before 2024-12-31");
}

#[test]
fn fee_methods_are_available_to_formulas() {
    let rt = AccountTypeRuntime::new(product()).unwrap();
    let acc = rt.open(params()).unwrap();
    let day = d(2025, 2, 1);
    assert_eq!(
        rt.evaluate(&acc, "accountType.tiers.get_fee(value_date, 0, 11)", day)
            .unwrap(),
        Value::Num(dec!(53))
    );
    assert_eq!(
        rt.evaluate(&acc, "accountType.tiers.get_daily_fee(10, value_date)", day)
            .unwrap(),
        Value::Num(dec!(50) / dec!(28))
    );
}

#[test]
fn the_triggering_amount_exists_only_in_triggered_transactions() {
    let rt = AccountTypeRuntime::new(product()).unwrap();
    let acc = rt.open(params()).unwrap();
    let err = rt
        .evaluate(&acc, "transaction.amount", d(2025, 1, 1))
        .unwrap_err();
    assert!(matches!(err, Error::Formula(_)));
    assert_eq!(
        err.message(),
        "transaction.amount is only available in triggered transactions"
    );
}

#[test]
fn solving_needs_an_instalment() {
    let rt = AccountTypeRuntime::new(product()).unwrap();
    let mut acc = rt.open(params()).unwrap();
    let err = rt.calculate_payment(&mut acc, false).unwrap_err();
    assert!(matches!(err, Error::UnsolvablePayment(_)));
    assert_eq!(err.message(), "account type has no instalment");
}

#[test]
fn solving_fails_when_the_instalment_does_not_move_the_position() {
    let mut p = product();
    p.add_date_type("end_date");
    p.add_schedule_type(
        ScheduleType::new(
            "monthly",
            Frequency::Monthly,
            EndType::EndDate,
            "1",
            "account.start_date + months(1)",
        )
        .with_end_date("account.end_date"),
    );
    p.add_instalment_type(InstalmentType {
        timing: Timing::StartOfDay,
        schedule: "monthly".into(),
        transaction_type: "payment".into(), // moves `paid`, not `balance`
        solve_for_zero: "balance".into(),
        solve_for_date: "end_date".into(),
    });
    let rt = AccountTypeRuntime::new(p).unwrap();
    let mut open = params();
    open.dates = vec![("end_date".into(), d(2026, 1, 1).into())];
    let mut acc = rt.open(open).unwrap();
    let err = rt.calculate_payment(&mut acc, true).unwrap_err();
    assert!(matches!(err, Error::UnsolvablePayment(_)));
    assert_eq!(
        err.message(),
        "the balance has the same sign at both ends of the search range"
    );
}

#[test]
fn a_formula_failing_while_solving_is_reported() {
    let mut p = mortgage::product();
    let tiers = std::mem::take(&mut p.rates[0].tiers);
    p.rates[0].tiers = tiers.into_values().map(|t| (d(2030, 1, 1), t)).collect(); // no rates before 2030
    let rt = AccountTypeRuntime::new(p).unwrap();
    let mut acc = rt.open(mortgage::params()).unwrap();
    let err = rt.calculate_payment(&mut acc, false).unwrap_err();
    assert!(matches!(err, Error::Formula(_)));
    assert_eq!(
        err.message(),
        "error calculating interestAccrued on 2025-01-15: no rate tiers for 2025-01-15 in rate table interest"
    );
}

#[test]
fn reopen_rejects_transactions_of_types_the_product_lacks() {
    let rt = AccountTypeRuntime::new(product()).unwrap();
    let acc = rt.open(params()).unwrap();
    let mut json = serde_json::to_value(&acc).unwrap();
    json["transactions"].as_array_mut().unwrap().push(
        serde_json::to_value(Transaction {
            value_date: d(2025, 1, 1),
            transaction_type: 9,
            amount: dec!(1),
            system_generated: false,
            ..Default::default()
        })
        .unwrap(),
    );
    let acc: ForecastAccount = serde_json::from_value(json).unwrap();
    let err = rt.reopen(acc).unwrap_err();
    assert!(matches!(err, Error::AccountMismatch(_)));
    assert_eq!(
        err.message(),
        "account has a transaction of type 9 but product 'small' has 4 transaction types; it was opened with a different version of the product"
    );
}

#[test]
fn a_calendar_round_trips_through_json() {
    let mut c = Calendar::new("test", true);
    c.add("New Year", d(2025, 1, 1));
    let loaded: Calendar = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
    assert_eq!(loaded.name, "test");
    assert!(loaded.is_default);
    assert!(!loaded.is_business_day(d(2025, 1, 1)));
    assert!(loaded.is_business_day(d(2025, 1, 2)));
}

#[test]
fn runtimes_are_shareable_and_describe_themselves() {
    fn shareable<T: Send + Sync>(_: &T) {}
    let rt = AccountTypeRuntime::new(product()).unwrap();
    shareable(&rt);
    let acc = rt.open(params()).unwrap();
    assert!(format!("{rt:?}").starts_with("AccountTypeRuntime(small, Expressions("));
    assert!(format!("{acc:?}").contains("Extensions(0)"));
}

#[test]
fn an_account_must_fit_its_horizon_within_the_calendar() {
    let rt = AccountTypeRuntime::new(product()).unwrap();
    let mut late = params();
    late.start_date = Some(d(9990, 1, 1));
    let err = rt.open(late).unwrap_err();
    assert!(matches!(err, Error::InvalidParams(_)));
    assert_eq!(
        err.message(),
        "start_date 9990-01-01 is too late: accounts are processed for 50 years"
    );
}

#[test]
fn a_schedule_stepping_past_the_last_date_stops() {
    let s = Schedule::new(d(2025, 1, 1), EndType::NoEnd, Frequency::Monthly, 1_000_000);
    assert_eq!(
        s.get_all_dates(d(9999, 12, 31), None).unwrap(),
        vec![d(2025, 1, 1)]
    );
}

#[test]
fn schedules_run_to_the_last_day_of_the_horizon() {
    let mut p = product();
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    let rt = AccountTypeRuntime::new(p).unwrap();
    let acc = rt.open(params()).unwrap();
    let dates = rt.schedule_dates(&acc, "daily").unwrap();
    assert_eq!(dates.first(), Some(&d(2025, 1, 1)));
    assert_eq!(
        dates.last(),
        Some(&d(2075, 1, 1)),
        "{HORIZON_YEARS} years, inclusive"
    );
}

#[test]
fn a_daily_schedule_can_be_limited_to_a_number_of_repeats() {
    let mut p = product();
    p.add_schedule_type(
        ScheduleType::new(
            "three",
            Frequency::Daily,
            EndType::EndRepeats,
            "1",
            "account.start_date",
        )
        .with_repeats("3"),
    );
    let rt = AccountTypeRuntime::new(p).unwrap();
    let acc = rt.open(params()).unwrap();
    assert_eq!(
        rt.schedule_dates(&acc, "three").unwrap(),
        vec![d(2025, 1, 1), d(2025, 1, 2), d(2025, 1, 3)]
    );
}

#[test]
fn an_amount_below_the_first_tier_has_no_rate_unless_negative() {
    let mut r = RateType::new("bands");
    r.tiers.insert(
        d(2025, 1, 1),
        vec![RateTier {
            from: dec!(100),
            to: dec!(200),
            rate: dec!(0.01),
        }],
    );
    let err = r.get_rate(d(2025, 1, 1), dec!(0)).unwrap_err();
    assert!(matches!(err, Error::InvalidParams(_)));
    assert_eq!(
        err.message(),
        "no rate tier for amount 0 on 2025-01-01 in bands"
    );
    assert_eq!(r.get_rate(d(2025, 1, 1), dec!(-1)).unwrap(), dec!(0));
}

#[test]
fn the_solve_date_must_lie_within_the_account_horizon() {
    let rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    for (end, msg) in [
        (
            d(2080, 1, 15),
            "end_date 2080-01-15 must be between the start date 2025-01-15 and the account horizon 2075-01-15",
        ),
        (
            d(2020, 1, 15),
            "end_date 2020-01-15 must be between the start date 2025-01-15 and the account horizon 2075-01-15",
        ),
    ] {
        let mut p = mortgage::params();
        p.dates = vec![("end_date".into(), end.into())];
        let err = rt.open(p).unwrap_err();
        assert!(matches!(err, Error::InvalidParams(_)));
        assert_eq!(err.message(), msg);
    }
}

#[test]
fn the_solve_date_may_be_the_start_date_or_the_last_day_of_the_horizon() {
    let rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    for end in [mortgage::START, d(2075, 1, 15)] {
        let mut p = mortgage::params();
        p.dates = vec![("end_date".into(), end.into())];
        assert!(rt.open(p).is_ok(), "{end}");
    }
}
