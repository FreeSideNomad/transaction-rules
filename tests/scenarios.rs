//! End-to-end behaviour of a small deposit product: opening, external transactions, triggers,
//! rate changes, repeated forecasts and per-account objects.
mod common;

use common::d;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

/// Deposits pay a fee (`fee_rate` of the deposit), fees pay 10 % tax; the balance accrues
/// interest daily at 3.65 %, doubling to 7.30 % from 11 January 2025.
fn deposit_product() -> AccountType {
    let mut p = AccountType::new("deposit");
    for pos in ["balance", "interest", "fees", "tax"] {
        p.add_position_type(pos);
    }
    p.add_property_type("fee_rate");
    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("fee", true)
        .credit("fees")
        .debit("balance");
    p.add_transaction_type("tax", true).credit("tax");
    p.add_transaction_type("accrual", true).credit("interest");
    p.add_transaction_type("bonus", false).credit("balance");
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_scheduled_transaction(
        "accrual",
        "daily",
        Timing::EndOfDay,
        "accrual",
        "account.balance * accountType.interest.get_rate(value_date, account.balance) / 365",
    );
    p.add_rate_type("interest")
        .add_tier(d(2025, 1, 1), dec!(1000000), dec!(0.0365))
        .add_tier(d(2025, 1, 11), dec!(1000000), dec!(0.073));
    p.add_trigger_transaction(
        "deposit_fee",
        "deposit",
        "fee",
        "transaction.amount * account.fee_rate",
    );
    p.add_trigger_transaction("fee_tax", "fee", "tax", "transaction.amount * 0.1");
    p
}

fn params(fee_rate: Decimal) -> OpenParams {
    OpenParams {
        start_date: Some(d(2025, 1, 1)),
        properties: vec![("fee_rate".into(), fee_rate.into())],
        dates: vec![],
        ..Default::default()
    }
}

fn deposit(amount: Decimal) -> std::collections::BTreeMap<Date, Vec<ExternalTransaction>> {
    group_by_date(vec![ExternalTransaction {
        transaction_type: "deposit".into(),
        amount,
        value_date: d(2025, 1, 1),
        detail: None,
    }])
}

fn position(rt: &AccountTypeRuntime, acc: &AccountCore, name: &str) -> Decimal {
    rt.position(acc, name).unwrap()
}

#[test]
fn triggers_chain_and_are_marked_as_system_generated() {
    let rt = AccountTypeRuntime::new(deposit_product()).unwrap();
    let mut acc = rt.open(params(dec!(0.01))).unwrap();
    rt.forecast_with_external(&mut acc, d(2025, 1, 1), &deposit(dec!(1000)))
        .unwrap();
    assert_eq!(position(&rt, &acc, "balance"), dec!(990));
    assert_eq!(position(&rt, &acc, "fees"), dec!(10));
    assert_eq!(position(&rt, &acc, "tax"), dec!(1));
    let posted: Vec<_> = acc
        .transactions()
        .iter()
        .map(|t| (t.amount, t.system_generated))
        .collect();
    assert_eq!(
        posted,
        vec![(dec!(1000), false), (dec!(10), true), (dec!(1), true)]
    );
    let names: Vec<_> = acc
        .transactions()
        .iter()
        .map(|t| {
            rt.product()
                .transaction_type_name(t.transaction_type)
                .unwrap()
        })
        .collect();
    assert_eq!(names, ["deposit", "fee", "tax"]);
    assert_eq!(rt.product().transaction_type_name(99), None);
}

#[test]
fn a_transaction_type_can_trigger_several_others() {
    let mut p = deposit_product();
    p.add_trigger_transaction("deposit_bonus", "deposit", "bonus", "5");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let mut acc = rt.open(params(dec!(0.01))).unwrap();
    rt.forecast_with_external(&mut acc, d(2025, 1, 1), &deposit(dec!(1000)))
        .unwrap();
    assert_eq!(position(&rt, &acc, "fees"), dec!(10));
    assert_eq!(position(&rt, &acc, "balance"), dec!(995));
}

#[test]
fn a_trigger_cycle_is_rejected_when_the_runtime_is_built() {
    let mut p = deposit_product();
    p.add_trigger_transaction("tax_fee", "tax", "fee", "1");
    let e = AccountTypeRuntime::new(p).unwrap_err();
    assert!(matches!(e, Error::InvalidProduct(_)));
    assert_eq!(
        e.message(),
        "triggered transactions form a cycle: fee -> tax -> fee"
    );
    let mut p = deposit_product();
    p.add_trigger_transaction("bonus_bonus", "bonus", "bonus", "1");
    let e = AccountTypeRuntime::new(p).unwrap_err();
    assert!(matches!(e, Error::InvalidProduct(_)));
    assert_eq!(
        e.message(),
        "triggered transactions form a cycle: bonus -> bonus"
    );
}

#[test]
fn a_rate_change_applies_from_its_date() {
    let rt = AccountTypeRuntime::new(deposit_product()).unwrap();
    let mut acc = rt.open(params(dec!(0.01))).unwrap();
    rt.forecast_with_external(&mut acc, d(2025, 1, 20), &deposit(dec!(1000)))
        .unwrap();
    // 990 a day: 10 days at 3.65 % (0.099), then 9 days at 7.30 % (0.198), end of day 1..19 Jan
    assert_eq!(position(&rt, &acc, "interest"), dec!(2.772));
}

#[test]
fn forecasting_again_starts_over() {
    let rt = AccountTypeRuntime::new(deposit_product()).unwrap();
    let mut acc = rt.open(params(dec!(0.01))).unwrap();
    rt.forecast_with_external(&mut acc, d(2025, 1, 20), &deposit(dec!(1000)))
        .unwrap();
    let (positions, posted) = (acc.positions().to_vec(), acc.transactions().len());
    rt.forecast_with_external(&mut acc, d(2025, 1, 20), &deposit(dec!(1000)))
        .unwrap();
    assert_eq!(acc.positions(), positions);
    assert_eq!(acc.transactions().len(), posted);
}

#[test]
fn an_external_transaction_of_an_unknown_type_is_an_error() {
    let rt = AccountTypeRuntime::new(deposit_product()).unwrap();
    let mut acc = rt.open(params(dec!(0))).unwrap();
    let external = group_by_date(vec![ExternalTransaction {
        transaction_type: "withdrawal".into(),
        amount: dec!(1),
        value_date: d(2025, 1, 5),
        detail: None,
    }]);
    let e = rt
        .forecast_with_external(&mut acc, d(2025, 1, 10), &external)
        .unwrap_err();
    assert!(matches!(e, Error::InvalidParams(_)));
    assert_eq!(e.message(), "unknown transaction type 'withdrawal'");
}

#[test]
fn open_checks_its_parameters() {
    let rt = AccountTypeRuntime::new(deposit_product()).unwrap();
    let open = |f: &dyn Fn(&mut OpenParams)| {
        let mut p = params(dec!(0));
        f(&mut p);
        let e = rt.open(p).unwrap_err();
        assert!(matches!(e, Error::InvalidParams(_)));
        e.message().to_string()
    };
    assert_eq!(open(&|p| p.start_date = None), "start_date is required");
    assert_eq!(
        open(&|p| p.properties.clear()),
        "property fee_rate is required for account type deposit"
    );
    assert_eq!(
        open(&|p| p.properties.push(("colour".into(), dec!(1).into()))),
        "unknown property 'colour'"
    );
    assert_eq!(
        open(&|p| p.dates.push(("maturity".into(), d(2026, 1, 1).into()))),
        "unknown date 'maturity'"
    );
}

#[test]
fn a_schedule_that_does_not_move_forward_is_rejected_at_open() {
    let mut p = deposit_product();
    p.schedule_types[0].interval_expression = "0".into();
    let rt = AccountTypeRuntime::new(p).unwrap();
    let e = rt.open(params(dec!(0))).unwrap_err();
    assert!(matches!(e, Error::InvalidParams(_)));
    assert_eq!(
        e.message(),
        "schedule 'daily' interval must be at least 1, got 0"
    );
}

#[test]
fn errors_in_scheduled_amounts_name_the_transaction_and_date() {
    let mut p = deposit_product();
    p.scheduled_transactions[0].amount_expression = "account.balance / 0".into();
    let rt = AccountTypeRuntime::new(p).unwrap();
    let mut acc = rt.open(params(dec!(0))).unwrap();
    let e = rt.forecast(&mut acc, d(2025, 1, 2)).unwrap_err();
    assert!(matches!(e, Error::Formula(_)));
    assert_eq!(
        e.message(),
        "error calculating accrual on 2025-01-01: division by zero"
    );
}

struct Promotion {
    bonus: Decimal,
}

#[test]
fn a_per_account_object_can_be_replaced() {
    let rt = AccountTypeRuntime::builder(deposit_product())
        .namespace(
            per_account::<Promotion>("promotion")
                .field("bonus", |p: &Promotion| Ok(safe_expr::Value::Num(p.bonus))),
        )
        .build()
        .unwrap();
    let mut acc = rt.open(params(dec!(0))).unwrap();
    let day = d(2025, 1, 1);
    let e = rt.evaluate(&acc, "promotion.bonus", day).unwrap_err();
    assert!(matches!(e, Error::Formula(_)));
    assert_eq!(e.message(), "no 'promotion' object is available here");
    acc.insert_extension(Promotion { bonus: dec!(5) });
    acc.insert_extension(Promotion { bonus: dec!(7) });
    assert_eq!(acc.extension::<Promotion>().unwrap().bonus, dec!(7));
    assert_eq!(
        rt.evaluate(&acc, "promotion.bonus", day).unwrap(),
        safe_expr::Value::Num(dec!(7))
    );
}

#[test]
fn a_product_loads_from_its_json_description() {
    let json = include_str!("../examples/products/mortgage.json");
    let product: AccountType = serde_json::from_str(json).unwrap();
    assert_eq!(product, common::mortgage::product());
    let rt = AccountTypeRuntime::new(product).unwrap();
    let mut acc = rt.open(common::mortgage::params()).unwrap();
    assert_eq!(
        rt.calculate_payment(&mut acc, false).unwrap().payment,
        dec!(2761.69)
    );
}

#[test]
fn every_posting_is_rounded_as_its_transaction_type_says() {
    let mut p = deposit_product();
    p.add_transaction_type("cashback", false).credit("balance");
    p.add_trigger_transaction(
        "deposit_cashback",
        "deposit",
        "cashback",
        "transaction.amount * 0.012345",
    );
    let rt = AccountTypeRuntime::new(p).unwrap();
    let mut acc = rt.open(params(dec!(0.00001234))).unwrap();
    rt.forecast_with_external(&mut acc, d(2025, 1, 1), &deposit(dec!(1000.005)))
        .unwrap();
    let posted: Vec<_> = acc
        .transactions()
        .iter()
        .map(|t| {
            (
                rt.product()
                    .transaction_type_name(t.transaction_type)
                    .unwrap(),
                t.amount,
            )
        })
        .collect();
    assert_eq!(
        posted,
        vec![
            ("deposit", dec!(1000.00)), // external, rounded half to even
            ("fee", dec!(0.0123400)),   // maximum precision: kept
            ("tax", dec!(0.00123400)),  // maximum precision: kept
            ("cashback", dec!(12.34)),  // triggered 12.345, rounded half to even
        ]
    );
}
