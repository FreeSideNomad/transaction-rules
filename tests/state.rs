mod common;
use common::deposit::*;
use rust_decimal_macros::dec;
use transaction_rules::*;

#[test]
fn the_shape_hash_is_stable() {
    let mut p = AccountType::new("x");
    p.add_position_type("a");
    assert_eq!(p.shape_hash(), 14947931702031599576);
}

#[test]
fn the_shape_hash_changes_with_names_order_and_kinds() {
    let base = deposit_product().shape_hash();
    let mut renamed = deposit_product();
    renamed.positions[1] = "accrued_interest".into();
    let mut frozen = deposit_product();
    frozen.transaction_types[2].frozen = true;
    let mut swapped = deposit_product();
    swapped.positions.swap(0, 1);
    for other in [renamed, frozen, swapped] {
        assert_ne!(other.shape_hash(), base);
    }
}

#[test]
fn a_saved_state_round_trips_through_json_and_carries_on_identically() {
    let rt = runtime();
    let mut acc = opened(&rt, d(2027, 1, 1));
    rt.post(&mut acc, &deposit(dec!(12345.67), d(2027, 1, 1)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 1, 20)).unwrap();
    rt.take_postings(&mut acc).unwrap();
    let state = rt.save_state(&acc).unwrap();
    let json = serde_json::to_string(&state).unwrap();
    let mut loaded = rt.load_state(serde_json::from_str(&json).unwrap()).unwrap();
    for a in [&mut acc, &mut loaded] {
        rt.advance(a, d(2027, 2, 3)).unwrap();
    }
    assert_eq!(
        rt.take_postings(&mut acc).unwrap(),
        rt.take_postings(&mut loaded).unwrap()
    );
    assert_eq!(acc.positions(), loaded.positions());
    assert_eq!(
        rt.save_state(&acc).unwrap(),
        rt.save_state(&loaded).unwrap()
    );
}

#[test]
fn saving_needs_a_live_account_with_nothing_untaken() {
    let rt = runtime();
    let mut acc = opened(&rt, d(2027, 1, 1));
    rt.post(&mut acc, &deposit(dec!(1), d(2027, 1, 1))).unwrap();
    let err = rt.save_state(&acc).unwrap_err();
    assert_eq!(err, Error::UntakenPostings);
    assert_eq!(err.message(), "take the postings of earlier calls first");
}

#[test]
fn loading_checks_product_version_and_shape() {
    let rt = runtime();
    let state = rt.save_state(&opened(&rt, d(2027, 1, 1))).unwrap();

    let mut other = deposit_product();
    other.name = "other".into();
    let err = AccountTypeRuntime::new(other)
        .unwrap()
        .load_state(state.clone())
        .unwrap_err();
    assert!(matches!(err, Error::AccountMismatch(_)));
    assert_eq!(
        err.message(),
        "state belongs to product 'everyday_savings', not 'other'"
    );

    let mut v2 = deposit_product();
    v2.version = 2;
    let rt2 = AccountTypeRuntime::new(v2.clone()).unwrap();
    let err = rt2.load_state(state.clone()).unwrap_err();
    assert!(matches!(err, Error::AccountMismatch(_)));
    assert_eq!(
        err.message(),
        "state was saved under version 1 of product 'everyday_savings'; version 2 does not declare it compatible"
    );
    v2.compatible_versions = vec![1];
    assert!(
        AccountTypeRuntime::new(v2)
            .unwrap()
            .load_state(state.clone())
            .is_ok()
    );

    let mut reshaped = deposit_product();
    reshaped.transaction_types[2].name = "interest_accrual".into();
    reshaped.scheduled_transactions[0].transaction_type = "interest_accrual".into();
    let err = AccountTypeRuntime::new(reshaped)
        .unwrap()
        .load_state(state.clone())
        .unwrap_err();
    assert!(matches!(err, Error::AccountMismatch(_)));
    assert_eq!(
        err.message(),
        "state's product shape differs from product 'everyday_savings' version 1"
    );

    let mut wider = deposit_product();
    wider.add_position_type("extra");
    wider.compatible_versions = vec![1];
    let err = AccountTypeRuntime::new(wider)
        .unwrap()
        .load_state(state)
        .unwrap_err();
    assert!(matches!(err, Error::AccountMismatch(_)));
    assert_eq!(
        err.message(),
        "state has 7 positions but product 'everyday_savings' has 8"
    );
}

#[test]
fn loading_rejects_mismatched_non_empty_dated_dates_slots() {
    let mut p = AccountType::new("dated_slots");
    p.add_position_type("balance");
    p.add_date_type("maturity");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let acc = rt
        .open_live(OpenParams::new(d(2027, 1, 1)).with_date("maturity", d(2028, 1, 1)))
        .unwrap();
    let mut state = rt.save_state(&acc).unwrap();
    state.dated_dates = vec![None, None];
    let err = rt.load_state(state).unwrap_err();
    assert!(matches!(err, Error::AccountMismatch(_)));
    assert_eq!(
        err.message(),
        "account has 2 value-dated date slots but product 'dated_slots' has 1"
    );
}
