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

fn customer() -> ObjectNamespace<AccountCore, Customer> {
    per_account::<Customer>("customer").field("discount", |c: &Customer| Ok(Value::Num(c.discount)))
}

fn calendar() -> ObjectNamespace<AccountCore, Calendar> {
    ObjectNamespace::shared("calendar", Arc::new(get_euro_calendar()))
        .field("name", |c: &Calendar| {
            Ok(Value::Str(c.name.as_str().into()))
        })
        .method("is_business_day", Arity::Exact(1), |c: &Calendar, a| {
            Ok(Value::Bool(c.is_business_day(a[0].as_date()?)))
        })
        .method("next_business_day", Arity::Exact(1), |c: &Calendar, a| {
            c.try_get_next_business_day(a[0].as_date()?)
                .map(Value::Date)
                .map_err(|e| safe_expr::Error::new(e.to_string()))
        })
}

fn forecast_principal(rt: &AccountTypeRuntime, acc: &mut ForecastAccount) -> Decimal {
    rt.apply_calculated_instalment(acc, dec!(2761.02)).unwrap();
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
    let err = rt
        .evaluate(&acc, "customer.discount", mortgage::START)
        .unwrap_err();
    assert!(matches!(err, Error::Formula(_)));
    let e = err.to_string();
    assert!(e.contains("customer"), "{e}");
}

#[test]
fn unregistered_root_is_rejected_when_runtime_is_built() {
    let mut product = mortgage::product();
    product.scheduled_transactions[0].amount_expression = "branch.region".into();
    let err = AccountTypeRuntime::new(product).unwrap_err();
    assert!(matches!(err, Error::Formula(_)));
    let e = err.to_string();
    assert!(e.contains("branch.region"), "{e}");
}

#[test]
fn unknown_field_on_registered_object_is_rejected() {
    let rt = AccountTypeRuntime::builder(mortgage::product())
        .namespace(calendar())
        .build()
        .unwrap();
    let acc = rt.open(mortgage::params()).unwrap();
    assert!(matches!(
        rt.evaluate(&acc, "calendar.colour", mortgage::START),
        Err(Error::Formula(_))
    ));
}

#[test]
fn registered_namespace_can_replace_a_built_in() {
    // e.g. an application exposing `account` differently: later registration wins
    let rt = AccountTypeRuntime::builder(mortgage::product())
        .environment(|env| {
            env.variable("value_date", |_: &AccountCore| {
                Ok(Value::Date(d(2000, 1, 1)))
            });
        })
        .build()
        .unwrap();
    let acc = rt.open(mortgage::params()).unwrap();
    assert_eq!(
        rt.evaluate(&acc, "value_date", mortgage::START).unwrap(),
        Value::Date(d(2000, 1, 1))
    );
}

#[test]
fn shared_expression_context_and_queries_work_for_both_live_and_forecast_accounts() {
    let mut product = deposit::deposit_product();
    product.add_property_type("margin");
    let rt = AccountTypeRuntime::builder(product)
        .variable("account_start", |a: &AccountCore| {
            Ok(Value::Date(a.start_date()))
        })
        .namespace(customer())
        .namespace(calendar())
        .build()
        .unwrap();

    let start = d(2027, 1, 1);
    let params = OpenParams::new(start).with_property("margin", dec!(0.005));
    let mut forecast = rt.open(params.clone()).unwrap();
    let mut live = rt.open_live(params).unwrap();

    forecast.insert_extension(Customer {
        discount: dec!(0.001),
    });
    live.insert_extension(Customer {
        discount: dec!(0.002),
    });

    // Shared runtime queries and expression evaluation work on both types via AccountCore.
    assert_eq!(
        rt.evaluate(&forecast, "customer.discount", start).unwrap(),
        Value::Num(dec!(0.001))
    );
    assert_eq!(
        rt.evaluate(&live, "customer.discount", start).unwrap(),
        Value::Num(dec!(0.002))
    );
    assert_eq!(
        rt.evaluate(&forecast, "account_start", start).unwrap(),
        Value::Date(start)
    );
    assert_eq!(
        rt.evaluate(&live, "account_start", start).unwrap(),
        Value::Date(start)
    );
    assert_eq!(rt.position(&forecast, "balance").unwrap(), dec!(0));
    assert_eq!(rt.position(&live, "balance").unwrap(), dec!(0));
    assert!(rt.rules(&forecast).is_empty());
    assert!(rt.rules(&live).is_empty());
    assert_eq!(
        rt.resolved_on(&forecast, start).unwrap(),
        rt.resolved_on(&live, start).unwrap()
    );
    assert_eq!(
        rt.schedule(&forecast, "daily").unwrap(),
        rt.schedule(&live, "daily").unwrap()
    );
}
