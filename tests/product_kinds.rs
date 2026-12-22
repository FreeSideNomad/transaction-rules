use transaction_rules::*;

fn base() -> AccountType {
    let mut p = AccountType::new("kinds");
    p.add_position_type("balance");
    p.add_position_type("flag");
    p.add_transaction_type("deposit", false)
        .credit("balance")
        .validate("transaction.amount > 0", "invalid_amount");
    p.add_transaction_type("cap", false)
        .credit("balance")
        .frozen();
    p.add_transaction_type("tax", false)
        .debit("balance")
        .frozen();
    p.add_transaction_type("flag", true).set("flag").internal();
    p.add_constraint("non_negative", "account.balance >= 0", "insufficient_funds");
    p
}

#[test]
fn new_fields_round_trip_and_default_when_missing() {
    let mut p = base();
    p.version = 3;
    p.compatible_versions = vec![2];
    p.max_back_value_days = 10;
    let json = serde_json::to_string(&p).unwrap();
    let back: AccountType = serde_json::from_str(&json).unwrap();
    assert_eq!(back, p);
    let old = r#"{"name":"old","positions":[],"properties":[],"dates":[],"rates":[],
        "transaction_types":[{"name":"t","rules":[],"maximum_precision":false}],
        "schedule_types":[],"scheduled_transactions":[],"triggered_transactions":[],"instalment":null}"#;
    let o: AccountType = serde_json::from_str(old).unwrap();
    assert_eq!(
        (o.version, o.max_back_value_days, o.constraints.len()),
        (0, 0, 0)
    );
    assert!(!o.transaction_types[0].frozen && !o.transaction_types[0].internal);
}

#[test]
fn validation_and_constraint_expressions_are_compiled_when_built() {
    let mut p = base();
    p.add_constraint("bad", "account.nope >= 0", "x");
    let e = AccountTypeRuntime::new(p).unwrap_err();
    assert!(matches!(e, Error::Formula(_)));
    assert!(e.message().contains("account.nope"), "{}", e.message());
}

#[test]
fn a_type_cannot_be_frozen_and_internal() {
    let mut p = base();
    p.add_transaction_type("both", true)
        .set("flag")
        .frozen()
        .internal();
    let e = AccountTypeRuntime::new(p).unwrap_err();
    assert!(matches!(e, Error::InvalidProduct(_)));
    assert_eq!(
        e.message(),
        "transaction type 'both' cannot be both frozen and internal"
    );
}

#[test]
fn frozen_types_trigger_and_are_triggered_only_by_frozen_types() {
    let mut p = base();
    p.add_trigger_transaction("cap_tax", "cap", "tax", "transaction.amount * 0.2");
    assert!(AccountTypeRuntime::new(p).is_ok());

    let mut p = base();
    p.add_trigger_transaction("cap_deposit", "cap", "deposit", "1");
    let e = AccountTypeRuntime::new(p).unwrap_err();
    assert!(matches!(e, Error::InvalidProduct(_)));
    assert_eq!(
        e.message(),
        "frozen type 'cap' may trigger only frozen types; it triggers 'deposit'"
    );

    let mut p = base();
    p.add_trigger_transaction("deposit_tax", "deposit", "tax", "1");
    let e = AccountTypeRuntime::new(p).unwrap_err();
    assert!(matches!(e, Error::InvalidProduct(_)));
    assert_eq!(
        e.message(),
        "frozen type 'tax' may be triggered only by frozen types; 'deposit' triggers it"
    );
}

#[test]
fn internal_types_trigger_only_internal_types() {
    let mut p = base();
    p.add_trigger_transaction("flag_deposit", "flag", "deposit", "1");
    let e = AccountTypeRuntime::new(p).unwrap_err();
    assert!(matches!(e, Error::InvalidProduct(_)));
    assert_eq!(
        e.message(),
        "internal type 'flag' may trigger only internal types; it triggers 'deposit'"
    );
}

#[test]
fn position_names_resolve_from_indexes() {
    let p = base();
    assert_eq!(p.position_name(1), Some("flag"));
    assert_eq!(p.position_name(9), None);
}

#[test]
fn a_saved_posting_needs_both_dates_but_not_the_live_fields() {
    let mut json = serde_json::json!({
        "value_date": "2025-01-01",
        "transaction_type": 0,
        "amount": "1",
        "system_generated": false,
    });
    let e = serde_json::from_value::<Transaction>(json.clone()).unwrap_err();
    assert_eq!(e.to_string(), "missing field `action_date`");
    json["action_date"] = "2025-01-02".into();
    let t: Transaction = serde_json::from_value(json).unwrap();
    assert_eq!(t.action_date, Date::new(2025, 1, 2).unwrap());
    assert_eq!(t.reverses, None);
    assert_eq!(
        (t.sequence, t.parent, t.adjustment, t.positions_after.len()),
        (0, None, false, 0)
    );
}
