use rust_decimal::Decimal;

use rust_decimal_macros::dec;
use transaction_rules::*;

fn d(day: i8) -> Date {
    Date::new(2024, 2, day).unwrap()
}

fn schedule(name: &str, start: &str, end: &str) -> ScheduleType {
    ScheduleType::new(name, Frequency::Daily, EndType::EndDate, "1", start).with_end_date(end)
}

fn loan(advance: &str, end: i8, extra: Option<&str>) -> (AccountTypeRuntime, OpenParams) {
    let mut p = AccountType::new("oracle");
    p.add_position_type("principal");
    p.add_date_type("maturity");
    p.add_transaction_type("advance", true).credit("principal");
    p.add_transaction_type("payment", false).debit("principal");
    p.add_transaction_type("rebate", false).debit("principal");
    p.add_schedule_type(schedule(
        "opening",
        "account.start_date",
        "account.start_date",
    ));
    p.add_schedule_type(schedule(
        "repay",
        "account.start_date + days(1)",
        "account.maturity",
    ));
    p.add_scheduled_transaction("advance", "opening", Timing::StartOfDay, "advance", advance);
    if let Some(extra) = extra {
        p.add_trigger_transaction("rebate", "payment", "rebate", extra);
    }
    p.add_instalment_type(InstalmentType {
        timing: Timing::StartOfDay,
        schedule: "repay".into(),
        transaction_type: "payment".into(),
        solve_for_zero_position: "principal".into(),
        solve_for_date: "maturity".into(),
    });
    (
        AccountTypeRuntime::new(p).unwrap(),
        OpenParams::new(d(1)).with_date("maturity", d(end)),
    )
}

#[test]
fn monotone_integer_cents_match_every_candidate_in_bound() {
    let (rt, params) = loan("10.01", 4, None);
    let mut smallest = None;
    for cents in 0..=1001 {
        let mut a = rt.open(params.clone()).unwrap();
        rt.apply_calculated_instalment(&mut a, Decimal::new(cents, 2))
            .unwrap();
        rt.forecast(&mut a, d(4)).unwrap();
        let expected = Decimal::new(1001 - 3 * cents, 2);
        assert_eq!(rt.position(&a, "principal").unwrap(), expected);
        if expected <= Decimal::ZERO && smallest.is_none() {
            smallest = Some(Decimal::new(cents, 2));
        }
    }
    let mut a = rt.open(params).unwrap();
    let solved = rt.calculate_payment(&mut a, true).unwrap();
    println!("monotone: independent minimum {smallest:?}, engine {solved:?}");
    assert_eq!(Some(solved.payment), smallest);
    assert_eq!(solved.last_payment, dec!(3.33));
    rt.forecast(&mut a, d(4)).unwrap();
    assert_eq!(rt.position(&a, "principal").unwrap(), Decimal::ZERO);
}

#[test]
fn nonmonotone_promotion_breaks_published_minimum() {
    let (rt, params) = loan(
        "10",
        2,
        Some("transaction.amount >= 2 && transaction.amount < 3 ? 8 : 0"),
    );
    let mut smallest = None;
    for cents in 0..=1100 {
        let mut a = rt.open(params.clone()).unwrap();
        rt.apply_calculated_instalment(&mut a, Decimal::new(cents, 2))
            .unwrap();
        rt.forecast(&mut a, d(2)).unwrap();
        let rebate = if (200..300).contains(&cents) { 800 } else { 0 };
        let expected = Decimal::new(1000 - cents - rebate, 2);
        assert_eq!(rt.position(&a, "principal").unwrap(), expected);
        if expected <= Decimal::ZERO && smallest.is_none() {
            smallest = Some(Decimal::new(cents, 2));
        }
    }
    let mut a = rt.open(params).unwrap();
    let solved = rt.calculate_payment(&mut a, true).unwrap();
    println!("promotion: independent minimum {smallest:?}, engine {solved:?}");
    assert_eq!(smallest, Some(dec!(2)));
    assert_eq!(solved.payment, dec!(10));
    assert_eq!(solved.balance, Decimal::ZERO);
}

#[test]
fn fixed_only_subcent_balance_returns_success_for_exact_solve() {
    let (rt, params) = loan("10.001", 2, None);
    let mut a = rt.open(params).unwrap();
    rt.fix_instalment(&mut a, d(2), dec!(10)).unwrap();
    let solved = rt.calculate_payment(&mut a, true).unwrap();
    println!("fixed-only: requires exact zero, engine {solved:?}");
    assert_eq!(solved.balance, dec!(0.001));
    rt.forecast(&mut a, d(2)).unwrap();
    assert_eq!(rt.position(&a, "principal").unwrap(), dec!(0.001));
}

#[test]
fn exact_final_payment_can_exist_when_adjustment_fails() {
    let (rt, params) = loan("10.02", 3, Some("transaction.amount"));
    let mut exact = rt.open(params.clone()).unwrap();
    rt.apply_calculated_instalment(&mut exact, dec!(2.51))
        .unwrap();
    rt.fix_instalment(&mut exact, d(3), dec!(2.50)).unwrap();
    rt.forecast(&mut exact, d(3)).unwrap();
    assert_eq!(rt.position(&exact, "principal").unwrap(), Decimal::ZERO);
    let mut a = rt.open(params).unwrap();
    let original = serde_json::to_string(&a).unwrap();
    let e = rt.calculate_payment(&mut a, true).unwrap_err();
    println!("double debit: exact schedule [2.51, 2.50], engine {e}");
    assert!(matches!(e, Error::UnsolvablePayment(_)));
    assert_eq!(serde_json::to_string(&a).unwrap(), original);
}

#[test]
fn bankers_rounding_trigger_pin_and_tier_date_boundary() {
    let mut p = AccountType::new("post");
    p.add_position_type("rounded");
    p.add_position_type("seen");
    p.add_transaction_type("in", false).credit("rounded");
    p.add_transaction_type("echo", true).credit("seen");
    p.add_trigger_transaction("echo", "in", "echo", "transaction.amount");
    let rt = AccountTypeRuntime::new(p).unwrap();
    for (raw, want) in [
        (dec!(2.005), dec!(2)),
        (dec!(2.015), dec!(2.02)),
        (dec!(-2.005), dec!(-2)),
        (dec!(-2.015), dec!(-2.02)),
    ] {
        let mut a = rt.open(OpenParams::new(d(1))).unwrap();
        let e = group_by_date(vec![ExternalTransaction {
            transaction_type: "in".into(),
            amount: raw,
            value_date: d(1),
        }]);
        rt.forecast_with_external(&mut a, d(1), &e).unwrap();
        assert_eq!(rt.position(&a, "rounded").unwrap(), want);
        assert_eq!(rt.position(&a, "seen").unwrap(), want);
    }

    let mut r = RateType::new("r");
    r.add_tier(d(1), dec!(100), dec!(0.01))
        .add_tier(d(1), dec!(200), dec!(0.03))
        .add_tier(d(29), dec!(200), dec!(-0.02));
    assert_eq!(r.get_rate(d(28), dec!(100)).unwrap(), dec!(0.01));
    assert_eq!(r.get_rate(d(28), dec!(100.01)).unwrap(), dec!(0.03));
    assert_eq!(r.get_fee(d(28), dec!(95), dec!(105)).unwrap(), dec!(0.20));
    assert_eq!(r.get_rate(d(29), dec!(105)).unwrap(), dec!(-0.02));
    assert_eq!(r.get_rate(d(29), dec!(-1)).unwrap(), Decimal::ZERO);
}

#[test]
fn actual_365_fixed_accrues_leap_day_negative_rate_after_early_repayment() {
    let mut p = AccountType::new("leap-actual-365");
    p.add_position_type("principal");
    p.add_position_type("accrued");
    p.add_transaction_type("advance", false).credit("principal");
    p.add_transaction_type("prepay", false).debit("principal");
    p.add_transaction_type("accrue", true).credit("accrued");
    p.add_transaction_type("cap", false)
        .debit("accrued")
        .credit("principal");
    p.add_schedule_type(schedule("open", "account.start_date", "account.start_date"));
    p.add_schedule_type(schedule("daily", "date(2024, 2, 28)", "date(2024, 2, 29)"));
    p.add_schedule_type(schedule("cap", "date(2024, 2, 29)", "date(2024, 2, 29)"));
    p.add_rate_type("annual")
        .add_tier(d(28), dec!(100000), dec!(0.05))
        .add_tier(d(29), dec!(100000), dec!(-0.02));
    p.add_scheduled_transaction("advance", "open", Timing::StartOfDay, "advance", "36500");
    p.add_scheduled_transaction(
        "accrue",
        "daily",
        Timing::EndOfDay,
        "accrue",
        "account.principal * accountType.annual.get_rate(value_date, account.principal) / 365",
    );
    p.add_scheduled_transaction("cap", "cap", Timing::EndOfDay, "cap", "account.accrued");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let mut a = rt.open(OpenParams::new(d(28))).unwrap();
    let external = group_by_date(vec![ExternalTransaction {
        transaction_type: "prepay".into(),
        amount: dec!(3650),
        value_date: d(28),
    }]);
    rt.forecast_with_external(&mut a, d(29), &external).unwrap();
    assert_eq!(rt.position(&a, "principal").unwrap(), dec!(32850));
    assert_eq!(rt.position(&a, "accrued").unwrap(), dec!(4.5));
    rt.forecast_with_external(&mut a, d(29).tomorrow().unwrap(), &external)
        .unwrap();
    assert_eq!(rt.position(&a, "principal").unwrap(), dec!(32852.70));
    assert_eq!(rt.position(&a, "accrued").unwrap(), Decimal::ZERO);
}
