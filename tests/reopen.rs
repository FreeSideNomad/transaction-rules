//! Accounts outlive the process that opened them: they are serialised, loaded again and must be
//! reopened with the runtime of the product that opened them.
mod common;

use common::mortgage;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn round_trip(acc: &ForecastAccount) -> ForecastAccount {
    serde_json::from_str(&serde_json::to_string(acc).unwrap()).unwrap()
}

#[test]
fn a_loaded_account_must_be_reopened_before_it_is_forecast_or_solved() {
    let rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    let mut loaded = round_trip(&rt.open(mortgage::params()).unwrap());
    let msg = "account must be reopened with AccountTypeRuntime::reopen after loading";
    assert_eq!(
        rt.forecast(&mut loaded, mortgage::END)
            .unwrap_err()
            .message(),
        msg
    );
    assert_eq!(
        rt.calculate_payment(&mut loaded, true)
            .unwrap_err()
            .message(),
        msg
    );
    assert_eq!(
        rt.schedule_dates(&loaded, "redemption")
            .unwrap_err()
            .message(),
        msg
    );
    assert_eq!(
        rt.apply_calculated_instalment(&mut loaded, dec!(2761.69))
            .unwrap_err()
            .message(),
        msg
    );
}

#[test]
fn a_reopened_account_keeps_its_solved_payment_and_forecasts_identically() {
    let rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    let mut original = rt.open(mortgage::params()).unwrap();
    let solved = rt.calculate_payment(&mut original, true).unwrap();

    let mut reopened = rt.reopen(round_trip(&original)).unwrap();
    rt.forecast(&mut original, mortgage::END).unwrap();
    rt.forecast(&mut reopened, mortgage::END).unwrap();

    assert_eq!(rt.position(&reopened, "principal").unwrap(), dec!(0));
    assert_eq!(reopened.positions(), original.positions());
    assert_eq!(reopened.transactions().len(), original.transactions().len());
    assert_eq!(
        rt.schedule_dates(&reopened, "redemption").unwrap(),
        rt.schedule_dates(&original, "redemption").unwrap()
    );
    assert_ne!(solved.last_payment, solved.payment);
}

#[test]
fn reopening_an_open_account_is_harmless() {
    let rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    let mut acc = rt.open(mortgage::params()).unwrap();
    rt.apply_calculated_instalment(&mut acc, dec!(2761.69))
        .unwrap();
    let mut acc = rt.reopen(acc).unwrap();
    rt.forecast(&mut acc, mortgage::END).unwrap();
    assert!(rt.position(&acc, "principal").unwrap() <= dec!(0));
}

#[test]
fn an_account_cannot_be_used_with_another_products_runtime() {
    let mortgage_rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    let loan_rt = AccountTypeRuntime::new(common::create_loan_given_account()).unwrap();
    let mut acc = mortgage_rt.open(mortgage::params()).unwrap();
    assert_eq!(acc.product(), "mortgage");

    let msg = "account was opened with product 'mortgage', not 'Loan'";
    assert_eq!(
        loan_rt
            .forecast(&mut acc, mortgage::END)
            .unwrap_err()
            .message(),
        msg
    );
    assert_eq!(
        loan_rt
            .calculate_payment(&mut acc, false)
            .unwrap_err()
            .message(),
        msg
    );
    assert_eq!(
        loan_rt.position(&acc, "principal").unwrap_err().message(),
        msg
    );
    assert_eq!(
        loan_rt
            .evaluate(&acc, "1", mortgage::END)
            .unwrap_err()
            .message(),
        msg
    );
    assert_eq!(
        loan_rt
            .apply_calculated_instalment(&mut acc, dec!(2761.69))
            .unwrap_err()
            .message(),
        msg
    );
    assert_eq!(loan_rt.reopen(acc).unwrap_err().message(), msg);
}

#[test]
fn an_account_cannot_be_reopened_after_its_product_changed_shape() {
    let rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    let loaded = round_trip(&rt.open(mortgage::params()).unwrap());
    let mut changed = mortgage::product();
    changed.add_position_type("fees");
    let changed_rt = AccountTypeRuntime::new(changed).unwrap();
    assert_eq!(
        changed_rt.reopen(loaded).unwrap_err().message(),
        "account has 3 positions but product 'mortgage' has 4; it was opened with a different version of the product"
    );
}
