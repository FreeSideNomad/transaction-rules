use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn d(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).unwrap()
}

fn product() -> AccountType {
    let mut p = AccountType::new("big");
    p.add_position_type("balance");
    p.add_property_type("big");
    p.add_transaction_type("deposit", true).credit("balance");
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_scheduled_transaction(
        "deposit",
        "daily",
        Timing::StartOfDay,
        "deposit",
        "account.big",
    );
    p
}

fn params(big: Decimal) -> OpenParams {
    OpenParams {
        start_date: Some(d(2025, 1, 1)),
        properties: vec![("big".into(), big.into())],
        ..Default::default()
    }
}

#[test]
fn position_overflow_is_an_error_not_a_panic() {
    let rt = AccountTypeRuntime::new(product()).unwrap();
    let mut acc = rt.open(params(Decimal::MAX)).unwrap();
    let e = rt.forecast(&mut acc, d(2025, 1, 2)).unwrap_err();
    assert!(matches!(e, Error::Arithmetic(_)));
    assert!(
        e.message().starts_with("overflow posting deposit of"),
        "{}",
        e.message()
    );
    assert!(e.message().ends_with("on 2025-01-02"), "{}", e.message());
}

#[test]
fn an_external_transaction_before_the_start_date_is_an_error() {
    let rt = AccountTypeRuntime::new(product()).unwrap();
    let mut acc = rt.open(params(dec!(1))).unwrap();
    let external = group_by_date(vec![ExternalTransaction {
        transaction_type: "deposit".into(),
        amount: dec!(5),
        value_date: d(2024, 12, 31),
        detail: None,
    }]);
    let e = rt
        .forecast_with_external(&mut acc, d(2025, 1, 3), &external)
        .unwrap_err();
    assert!(matches!(e, Error::InvalidParams(_)));
    assert_eq!(
        e.message(),
        "external transaction value date 2024-12-31 is before the start date 2025-01-01"
    );
}
