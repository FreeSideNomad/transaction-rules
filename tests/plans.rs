mod common;
use common::deposit::*;
use transaction_rules::*;

#[test]
fn an_account_from_another_runtime_of_the_same_product_is_refused_by_live_calls() {
    let a = runtime();
    let b = runtime();
    let mut acc = opened(&a, d(2027, 1, 1));
    let e = b.advance(&mut acc, d(2027, 1, 2)).unwrap_err();
    assert!(matches!(e, Error::AccountMismatch(_)));
    assert_eq!(
        e.message(),
        "account was not opened or loaded by this runtime: use open_live or load_state"
    );
}

#[test]
fn a_deserialised_live_account_is_refused_until_loaded() {
    let rt = runtime();
    let acc = opened(&rt, d(2027, 1, 1));
    let json = serde_json::to_string(&acc).unwrap();
    let mut back: LiveAccount = serde_json::from_str(&json).unwrap();
    assert!(matches!(
        rt.advance(&mut back, d(2027, 1, 2)),
        Err(Error::AccountMismatch(_))
    ));
}

#[test]
fn account_rate_is_reserved_for_account_rate_tables() {
    let e = AccountTypeRuntime::builder(deposit_product())
        .namespace(per_account::<()>("accountRate"))
        .build()
        .unwrap_err();
    assert!(matches!(e, Error::InvalidProduct(_)));
    assert_eq!(
        e.message(),
        "the namespace root 'accountRate' is reserved for account rate tables"
    );
}
