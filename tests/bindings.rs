//! New object kinds and variables are added by registration on the runtime builder;
//! neither `safe-expr` nor `accounts` changes.
mod common;

use common::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use std::sync::Arc;
use transaction_rules::*;

#[derive(Debug)]
struct Customer {
    discount: Decimal,
}

fn customer() -> ObjectNamespace<Account, Customer> {
    per_account::<Customer>("customer").field("discount", |c: &Customer| Ok(Value::Num(c.discount)))
}

fn calendar() -> ObjectNamespace<Account, Calendar> {
    ObjectNamespace::shared("calendar", Arc::new(get_euro_calendar()))
        .field("name", |c: &Calendar| {
            Ok(Value::Str(c.name.as_str().into()))
        })
        .method("is_business_day", Arity::Exact(1), |c: &Calendar, a| {
            Ok(Value::Bool(c.is_business_day(a[0].as_date()?)))
        })
        .method("next_business_day", Arity::Exact(1), |c: &Calendar, a| {
            Ok(Value::Date(c.get_next_business_day(a[0].as_date()?)))
        })
}

fn forecast_principal(rt: &AccountTypeRuntime, acc: &mut Account) -> Decimal {
    acc.apply_calculated_instalment(dec!(2761.02));
    rt.forecast(acc, mortgage::END).unwrap();
    rt.position(acc, "principal").unwrap()
}

#[test]
fn top_level_variable_can_be_registered() {
    let mut product = mortgage::product();
    product.scheduled_transactions[0].amount_expression =
        "account.principal * accountType.interest.get_rate(value_date, account.principal) / basis"
            .into();
    let rt = AccountTypeRuntime::builder(product)
        .variable("basis", |_| Ok(Value::Num(dec!(365))))
        .build()
        .unwrap();
    let mut acc = rt.open(mortgage::params()).unwrap();
    assert_eq!(forecast_principal(&rt, &mut acc), dec!(580.65));
}

#[test]
fn shared_object_with_fields_and_methods_can_be_registered() {
    let rt = AccountTypeRuntime::builder(mortgage::product())
        .namespace(calendar())
        .build()
        .unwrap();
    let acc = rt.open(mortgage::params()).unwrap();
    let vd = mortgage::START;
    assert_eq!(
        rt.evaluate(&acc, "calendar.is_business_day(date(2019, 4, 19))", vd)
            .unwrap(),
        Value::Bool(false)
    );
    assert_eq!(
        rt.evaluate(&acc, "calendar.next_business_day(date(2019, 4, 19))", vd)
            .unwrap(),
        Value::Date(d(2019, 4, 23))
    );
    assert_eq!(
        rt.evaluate(&acc, "calendar.name == \"Euro Calendar\"", vd)
            .unwrap(),
        Value::Bool(true)
    );
}

#[test]
fn per_account_object_can_be_registered() {
    let rt = AccountTypeRuntime::builder(mortgage::product())
        .namespace(customer())
        .build()
        .unwrap();
    let mut acc = rt.open(mortgage::params()).unwrap();
    acc.insert_extension(Customer {
        discount: dec!(0.0025),
    });
    assert_eq!(
        rt.evaluate(&acc, "customer.discount * 2", mortgage::START)
            .unwrap(),
        Value::Num(dec!(0.0050))
    );
}

#[test]
fn per_account_object_feeds_product_expressions() {
    let mut product = mortgage::product();
    product.scheduled_transactions[0].amount_expression =
        "account.principal * (accountType.interest.get_rate(value_date, account.principal) - customer.discount) / 365".into();
    let rt = AccountTypeRuntime::builder(product)
        .namespace(customer())
        .build()
        .unwrap();

    let mut acc = rt.open(mortgage::params()).unwrap();
    acc.insert_extension(Customer { discount: dec!(0) });
    assert_eq!(
        forecast_principal(&rt, &mut acc),
        dec!(580.65),
        "zero discount matches the baseline"
    );

    let mut discounted = rt.open(mortgage::params()).unwrap();
    discounted.insert_extension(Customer {
        discount: dec!(0.0025),
    });
    assert!(
        forecast_principal(&rt, &mut discounted) < dec!(0),
        "lower rate, same payment: overpaid"
    );
}

#[test]
fn missing_per_account_object_is_an_error_not_a_panic() {
    let rt = AccountTypeRuntime::builder(mortgage::product())
        .namespace(customer())
        .build()
        .unwrap();
    let acc = rt.open(mortgage::params()).unwrap();
    let e = rt
        .evaluate(&acc, "customer.discount", mortgage::START)
        .unwrap_err()
        .to_string();
    assert!(e.contains("customer"), "{e}");
}

#[test]
fn unregistered_root_is_rejected_when_runtime_is_built() {
    let mut product = mortgage::product();
    product.scheduled_transactions[0].amount_expression = "branch.region".into();
    let e = AccountTypeRuntime::new(product).unwrap_err().to_string();
    assert!(e.contains("branch.region"), "{e}");
}

#[test]
fn unknown_field_on_registered_object_is_rejected() {
    let rt = AccountTypeRuntime::builder(mortgage::product())
        .namespace(calendar())
        .build()
        .unwrap();
    let acc = rt.open(mortgage::params()).unwrap();
    assert!(
        rt.evaluate(&acc, "calendar.colour", mortgage::START)
            .is_err()
    );
}

#[test]
fn registered_namespace_can_replace_a_built_in() {
    // e.g. an application exposing `account` differently: later registration wins
    let rt = AccountTypeRuntime::builder(mortgage::product())
        .environment(|env| {
            env.variable("value_date", |_: &Account| Ok(Value::Date(d(2000, 1, 1))));
        })
        .build()
        .unwrap();
    let acc = rt.open(mortgage::params()).unwrap();
    assert_eq!(
        rt.evaluate(&acc, "value_date", mortgage::START).unwrap(),
        Value::Date(d(2000, 1, 1))
    );
}
