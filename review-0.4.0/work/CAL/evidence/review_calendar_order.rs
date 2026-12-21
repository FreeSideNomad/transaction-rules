use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn d(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).unwrap()
}

#[test]
fn leap_month_end_value_date_order_is_visible() {
    let mut p = AccountType::new("calendar-order");
    p.add_position_type("balance");
    p.add_position_type("audit");
    p.add_transaction_type("start", false).credit("balance");
    p.add_transaction_type("external", false).credit("balance");
    p.add_transaction_type("accrue", false).credit("balance");
    p.add_transaction_type("audit", false).credit("audit");
    p.add_transaction_type("close", false).credit("balance");
    p.add_schedule_type(
        ScheduleType::new(
            "monthend",
            Frequency::MonthEnd,
            EndType::EndRepeats,
            "1",
            "account.start_date",
        )
        .with_repeats("3")
        .with_adjustment(BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious),
    );
    p.add_rate_type("dated")
        .add_tier(d(2024, 1, 1), dec!(1_000), dec!(0.01))
        .add_tier(d(2024, 2, 29), dec!(1_000), dec!(0.02));
    p.add_scheduled_transaction("start", "monthend", Timing::StartOfDay, "start", "10");
    p.add_scheduled_transaction(
        "accrue",
        "monthend",
        Timing::EndOfDay,
        "accrue",
        "account.balance * accountType.dated.get_rate(value_date, account.balance)",
    );
    p.add_trigger_transaction("audit_interest", "accrue", "audit", "transaction.amount");
    p.add_scheduled_transaction(
        "close",
        "monthend",
        Timing::EndOfDay,
        "close",
        "account.audit",
    );
    let rt = AccountTypeRuntime::builder(p)
        .calendar(Calendar::new("std", false))
        .default_calendars(["std"])
        .build()
        .unwrap();
    let mut a = rt.open(OpenParams::new(d(2024, 2, 1))).unwrap();
    let dates = rt.schedule_dates(&a, "monthend").unwrap();
    assert_eq!(dates, vec![d(2024, 2, 29), d(2024, 3, 29), d(2024, 4, 30)]);
    let leap = d(2024, 2, 29);
    let external = group_by_date(vec![ExternalTransaction {
        transaction_type: "external".into(),
        amount: dec!(90),
        value_date: leap,
    }]);
    rt.forecast_with_external(&mut a, leap, &external).unwrap();
    assert_eq!(rt.position(&a, "balance").unwrap(), dec!(100));
    assert_eq!(rt.position(&a, "audit").unwrap(), Decimal::ZERO);
    rt.forecast_with_external(&mut a, d(2024, 3, 1), &external)
        .unwrap();
    assert_eq!(rt.position(&a, "balance").unwrap(), dec!(104));
    assert_eq!(rt.position(&a, "audit").unwrap(), dec!(2));
    let postings: Vec<_> = a
        .transactions()
        .iter()
        .map(|t| (t.value_date, t.transaction_type, t.amount))
        .collect();
    println!("monthend {dates:?}, posting order {postings:?}");
    assert_eq!(
        postings,
        vec![
            (leap, 0, dec!(10)),
            (leap, 1, dec!(90)),
            (leap, 2, dec!(2)),
            (leap, 3, dec!(2)),
            (leap, 4, dec!(2))
        ]
    );
}

#[test]
fn fresh_forecast_projects_opening_posting_before_start() {
    let start = d(2024, 2, 29);
    let before = d(2024, 2, 28);
    let mut p = AccountType::new("opening");
    p.add_position_type("balance");
    p.add_transaction_type("fund", false).credit("balance");
    p.add_schedule_type(
        ScheduleType::new(
            "only",
            Frequency::Daily,
            EndType::EndRepeats,
            "1",
            "account.start_date",
        )
        .with_repeats("1"),
    );
    p.add_scheduled_transaction("fund", "only", Timing::StartOfDay, "fund", "100");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let mut fresh = rt.open(OpenParams::new(start)).unwrap();
    rt.forecast(&mut fresh, before).unwrap();
    assert_eq!(rt.position(&fresh, "balance").unwrap(), dec!(100));
    assert_eq!(fresh.transactions()[0].value_date, start);
    let live = rt.open_live(OpenParams::new(start)).unwrap();
    let mut resumed = rt.projection(&live).unwrap();
    let error = rt.forecast(&mut resumed, before).unwrap_err();
    assert!(matches!(error, Error::InvalidParams(_)));
    println!(
        "fresh forecast to {before} posts {:?}; projection rejects: {error}",
        fresh.transactions()
    );
}
