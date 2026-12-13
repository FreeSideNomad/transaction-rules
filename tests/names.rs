use transaction_rules::*;

fn base() -> AccountType {
    let mut p = AccountType::new("p");
    p.add_position_type("balance");
    p.add_transaction_type("fee", false).debit("balance");
    p.add_transaction_type("tax", false).debit("balance");
    p.add_schedule_type(ScheduleType::new(
        "monthly",
        Frequency::Monthly,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p
}

#[test]
fn scheduled_and_triggered_transactions_carry_names() {
    let mut p = base();
    p.add_scheduled_transaction("monthly_fee", "monthly", Timing::EndOfDay, "fee", "5");
    p.add_trigger_transaction("fee_tax", "fee", "tax", "transaction.amount * 0.1");
    assert_eq!(p.scheduled_transactions[0].name, "monthly_fee");
    assert_eq!(p.triggered_transactions[0].name, "fee_tax");
    AccountTypeRuntime::new(p).unwrap();
}

#[test]
fn duplicate_names_are_refused_per_kind() {
    let mut p = base();
    p.add_scheduled_transaction("x", "monthly", Timing::EndOfDay, "fee", "5");
    p.add_scheduled_transaction("x", "monthly", Timing::EndOfDay, "tax", "1");
    let e = AccountTypeRuntime::new(p).unwrap_err();
    assert!(matches!(e, Error::InvalidProduct(_)));
    assert_eq!(e.message(), "two scheduled transactions are named 'x'");

    let mut p = base();
    p.add_schedule_type(ScheduleType::new(
        "monthly",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    let e = AccountTypeRuntime::new(p).unwrap_err();
    assert!(matches!(e, Error::InvalidProduct(_)));
    assert_eq!(e.message(), "two schedules are named 'monthly'");

    let mut p = base();
    p.add_trigger_transaction("t", "fee", "tax", "1");
    p.add_trigger_transaction("t", "tax", "fee", "1");
    let e = AccountTypeRuntime::new(p).unwrap_err();
    assert!(matches!(e, Error::InvalidProduct(_)));
    assert_eq!(e.message(), "two triggered transactions are named 't'");

    let mut p = base();
    p.add_rate_type("interest");
    p.add_rate_type("interest");
    let e = AccountTypeRuntime::new(p).unwrap_err();
    assert!(matches!(e, Error::InvalidProduct(_)));
    assert_eq!(e.message(), "two rate tables are named 'interest'");

    // The same name in different kinds is fine.
    let mut p = base();
    p.add_scheduled_transaction("monthly", "monthly", Timing::EndOfDay, "fee", "5");
    AccountTypeRuntime::new(p).unwrap();
}

#[test]
fn product_json_without_names_does_not_load() {
    let scheduled = r#"{"name":"p","positions":[],"properties":[],"dates":[],"rates":[],
        "transaction_types":[],"schedule_types":[],
        "scheduled_transactions":[{"schedule":"s","timing":"EndOfDay","transaction_type":"t","amount_expression":"1"}],
        "triggered_transactions":[],"instalment":null}"#;
    let triggered = r#"{"name":"p","positions":[],"properties":[],"dates":[],"rates":[],
        "transaction_types":[],"schedule_types":[],"scheduled_transactions":[],
        "triggered_transactions":[{"trigger":"t","generated":"g","amount_expression":"1"}],
        "instalment":null}"#;
    for json in [scheduled, triggered] {
        let e = serde_json::from_str::<AccountType>(json).unwrap_err();
        assert!(e.to_string().contains("missing field `name`"), "{e}");
    }
}

#[test]
fn rule_names_do_not_change_the_product_shape() {
    let mut p = base();
    p.add_scheduled_transaction("monthly_fee", "monthly", Timing::EndOfDay, "fee", "5");
    p.add_trigger_transaction("fee_tax", "fee", "tax", "transaction.amount * 0.1");
    let shape = p.shape_hash();

    p.scheduled_transactions[0].name = "fee".into();
    p.triggered_transactions[0].name = "tax".into();
    assert_eq!(p.shape_hash(), shape);
}
