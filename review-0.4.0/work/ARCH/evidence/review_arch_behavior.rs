use rust_decimal::Decimal;
use transaction_rules::{
    AccountType, AccountTypeRuntime, Date, ExternalTransaction, OpenParams, PostOutcome,
    group_by_date,
};

fn day() -> Date {
    Date::new(2025, 1, 2).unwrap()
}

fn opening() -> OpenParams {
    OpenParams::new(day())
}

#[test]
fn forecast_assumes_authorized_external_inputs() {
    let mut product = AccountType::new("review-gated-withdrawal");
    product.add_position_type("balance");
    product
        .add_transaction_type("withdrawal", false)
        .debit("balance")
        .validate(
            "transaction.amount <= account.balance",
            "insufficient balance",
        );
    let rt = AccountTypeRuntime::new(product).unwrap();
    let mut live = rt.open_live(opening()).unwrap();
    let mut forecast = rt.open(opening()).unwrap();
    let tx = ExternalTransaction {
        transaction_type: "withdrawal".into(),
        amount: Decimal::ONE,
        value_date: day(),
    };
    assert!(matches!(
        rt.post(&mut live, &tx).unwrap(),
        PostOutcome::Rejected { .. }
    ));
    rt.forecast_with_external(&mut forecast, day(), &group_by_date(vec![tx]))
        .unwrap();
    assert_eq!(rt.position(&live, "balance").unwrap(), Decimal::ZERO);
    assert_eq!(rt.position(&forecast, "balance").unwrap(), -Decimal::ONE);
}

#[test]
fn forecast_returns_internal_scheduled_postings() {
    use transaction_rules::{EndType, Frequency, ScheduleType, Timing};
    let mut product = AccountType::new("review-internal-posting");
    product.add_position_type("flag");
    product
        .add_transaction_type("set_flag", false)
        .set("flag")
        .internal();
    product.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    product.add_scheduled_transaction("flag", "daily", Timing::StartOfDay, "set_flag", "1");
    let rt = AccountTypeRuntime::new(product).unwrap();
    let mut live = rt.open_live(opening()).unwrap();
    let mut forecast = rt.open(opening()).unwrap();
    rt.forecast(&mut forecast, day()).unwrap();
    assert_eq!(rt.position(&live, "flag").unwrap(), Decimal::ONE);
    assert_eq!(rt.position(&forecast, "flag").unwrap(), Decimal::ONE);
    assert!(rt.take_postings(&mut live).unwrap().is_empty());
    assert_eq!(forecast.transactions().len(), 1);
}
