//! Golden tests for the 30-year mortgage. Expected values were produced once by Python
//! transaction-accounts 0.2.1 (the migration baseline); see spikes/FINDINGS.md.
mod common;

use common::mortgage;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::Date;
use transaction_rules::*;

fn d(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).unwrap()
}

fn fixed_payment_forecast(rt: &AccountTypeRuntime) -> ForecastAccount {
    let mut acc = rt.open(mortgage::params()).unwrap();
    rt.apply_calculated_instalment(&mut acc, dec!(2761.02))
        .unwrap();
    rt.forecast(&mut acc, mortgage::END).unwrap();
    acc
}

/// A deliberately *wrong* payment (0.67 below the solved one), so the forecast leaves principal
/// outstanding at maturity; 580.65 is what Python reports for the same fixed payment.
#[test]
fn forecast_matches_python_baseline() {
    let rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    let acc = fixed_payment_forecast(&rt);
    assert_eq!(acc.transactions().len(), 11677);
    assert_eq!(rt.position(&acc, "principal").unwrap(), dec!(580.65));
    assert_eq!(
        rt.position(&acc, "interest_capitalized").unwrap(),
        dec!(494547.85)
    );
}

fn principal_at_maturity(rt: &AccountTypeRuntime, payment: Decimal) -> Decimal {
    let mut acc = rt.open(mortgage::params()).unwrap();
    rt.apply_calculated_instalment(&mut acc, payment).unwrap();
    rt.forecast(&mut acc, mortgage::END).unwrap();
    rt.position(&acc, "principal").unwrap()
}

#[test]
fn payment_matches_python_baseline() {
    let rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    let mut acc = rt.open(mortgage::params()).unwrap();
    let solved = rt.calculate_payment(&mut acc, false).unwrap();
    assert_eq!(
        solved.rounded,
        dec!(2761.69),
        "Brent's root rounded to the cent, as Python"
    );
    assert_eq!(solved.payment, dec!(2761.69));
    assert_eq!(
        solved.forecasts, 15,
        "13 brentq steps, the same path as scipy, + 2 cent checks"
    );
}

#[test]
fn payment_is_the_smallest_cent_that_fully_repays() {
    let rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    let solved = rt
        .calculate_payment(&mut rt.open(mortgage::params()).unwrap(), false)
        .unwrap();
    assert!(
        principal_at_maturity(&rt, solved.payment) <= Decimal::ZERO,
        "repays in full"
    );
    assert!(
        principal_at_maturity(&rt, solved.payment - dec!(0.01)) > Decimal::ZERO,
        "one cent less does not"
    );
}

#[test]
fn without_adjustment_the_last_payment_overpays() {
    let rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    let mut acc = rt.open(mortgage::params()).unwrap();
    let solved = rt.calculate_payment(&mut acc, false).unwrap();
    assert_eq!(solved.last_payment, solved.payment);
    assert_eq!(
        solved.balance,
        dec!(-1.40),
        "2761.69 overpays by 1.40; 2761.68 would leave 7.27 owed"
    );
    rt.forecast(&mut acc, mortgage::END).unwrap();
    assert_eq!(rt.position(&acc, "principal").unwrap(), dec!(-1.40));
}

#[test]
fn adjusted_last_payment_brings_the_balance_to_exactly_zero() {
    let rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    let mut acc = rt.open(mortgage::params()).unwrap();
    let solved = rt.calculate_payment(&mut acc, true).unwrap();
    assert_eq!(solved.payment, dec!(2761.69));
    assert!(
        solved.last_payment < solved.payment,
        "last payment {} absorbs the overpayment",
        solved.last_payment
    );
    assert_eq!(solved.balance, Decimal::ZERO);
    rt.forecast(&mut acc, mortgage::END).unwrap();
    assert_eq!(
        rt.position(&acc, "principal").unwrap(),
        Decimal::ZERO,
        "the account is left with the adjusted schedule"
    );
}

#[test]
fn solving_again_replaces_an_earlier_adjustment() {
    let rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    let mut acc = rt.open(mortgage::params()).unwrap();
    rt.calculate_payment(&mut acc, true).unwrap();
    let solved = rt.calculate_payment(&mut acc, false).unwrap();
    assert_eq!(solved.last_payment, solved.payment);
    rt.forecast(&mut acc, mortgage::END).unwrap();
    assert_eq!(rt.position(&acc, "principal").unwrap(), dec!(-1.40));
}

#[test]
fn redemption_schedule_has_360_monthly_dates() {
    let rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    let acc = rt.open(mortgage::params()).unwrap();
    let dates = rt.schedule_dates(&acc, "redemption").unwrap();
    assert_eq!(dates.len(), 360);
    assert_eq!(dates[0], d(2025, 2, 15));
    assert_eq!(dates[359], d(2055, 1, 15));
}

#[test]
fn invalid_expression_fails_when_runtime_is_built() {
    let mut product = mortgage::product();
    product.scheduled_transactions[0].amount_expression = "account.principal * nope(1)".into();
    let err = AccountTypeRuntime::new(product).unwrap_err();
    assert!(matches!(err, Error::Formula(_)));
    let e = err.to_string();
    assert!(e.contains("nope"), "{e}");
}

#[test]
fn product_expression_can_call_a_registered_function() {
    let mut product = mortgage::product();
    product.scheduled_transactions[0].amount_expression =
        "account.principal * accountType.interest.get_rate(value_date, account.principal) / day_count_basis()".into();
    let rt = AccountTypeRuntime::builder(product)
        .function("day_count_basis", Arity::Exact(0), |_| {
            Ok(Value::Num(dec!(365)))
        })
        .build()
        .unwrap();
    assert_eq!(
        rt.position(&fixed_payment_forecast(&rt), "principal")
            .unwrap(),
        dec!(580.65)
    );
}

#[test]
fn product_expression_can_call_a_registered_rate_method() {
    let mut product = mortgage::product();
    product.scheduled_transactions[0].amount_expression =
        "account.principal * accountType.interest.daily_rate(value_date, account.principal)".into();
    let rt = AccountTypeRuntime::builder(product)
        .rate_method("daily_rate", Arity::Exact(2), |rate, args| {
            Ok(Value::Num(
                rate.get_rate(args[0].as_date()?, args[1].as_num()?)? / dec!(365),
            ))
        })
        .build()
        .unwrap();
    // r / 365 then * principal differs from principal * r / 365 only at the 28th digit
    assert_eq!(
        rt.position(&fixed_payment_forecast(&rt), "principal")
            .unwrap(),
        dec!(580.65)
    );
}

#[test]
fn unregistered_method_is_rejected_when_runtime_is_built() {
    let mut product = mortgage::product();
    product.scheduled_transactions[0].amount_expression =
        "accountType.interest.get_rat(value_date, account.principal)".into();
    let err = AccountTypeRuntime::new(product).unwrap_err();
    assert!(matches!(err, Error::Formula(_)));
    let e = err.to_string();
    assert!(e.contains("get_rat"), "{e}");
}

#[test]
fn unknown_names_in_lookups_are_errors_not_panics() {
    let rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    let acc = rt.open(mortgage::params()).unwrap();
    let err = rt.position(&acc, "principle").unwrap_err();
    assert!(matches!(err, Error::InvalidParams(_)));
    assert!(err.to_string().contains("principle"));
    assert!(matches!(
        rt.schedule(&acc, "nope"),
        Err(Error::InvalidParams(_))
    ));
    assert!(matches!(
        rt.schedule_dates(&acc, "nope"),
        Err(Error::InvalidParams(_))
    ));
}
