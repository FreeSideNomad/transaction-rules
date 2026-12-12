mod common;
use common::deposit::*;
use rust_decimal_macros::dec;
use transaction_rules::*;

#[test]
fn a_0_2_state_loads_with_no_rules() {
    let rt = runtime();
    let state = serde_json::from_str(include_str!("fixtures/0.2/account_state.json")).unwrap();
    let acc = rt.load_state(state).unwrap();
    assert!(rt.rules(&acc).is_empty());
    assert_eq!(acc.open_day(), Some(d(2027, 1, 5)));
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(1000.00));
}

#[test]
fn a_0_2_pending_is_refused_once() {
    let rt = runtime();
    let state = serde_json::from_str(include_str!("fixtures/0.2/account_state.json")).unwrap();
    let mut acc = rt.load_state(state).unwrap();
    let old: Pending = serde_json::from_str(include_str!("fixtures/0.2/pending.json")).unwrap();
    assert_eq!(old.terms_hash, 0);
    let err = rt.roll(&mut acc, &old).unwrap_err();
    assert_eq!(
        err.message(),
        "the pending day-end for 2027-01-05 was computed under other account rules"
    );
    assert_eq!(acc.open_day(), Some(d(2027, 1, 5)));
    let fresh = rt.pending(&acc).unwrap();
    assert_ne!(fresh.terms_hash, 0);
    rt.roll(&mut acc, &fresh).unwrap();
    assert_eq!(acc.open_day(), Some(d(2027, 1, 6)));
}

#[test]
fn a_0_2_state_with_a_date_loads_and_reads_it() {
    let mut p = AccountType::new("dated");
    p.add_position_type("balance");
    p.add_date_type("maturity");
    p.add_transaction_type("tick", true).credit("balance");
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_scheduled_transaction(
        "tick",
        "daily",
        Timing::EndOfDay,
        "tick",
        "days_between(value_date, account.maturity)",
    );
    let rt = AccountTypeRuntime::new(p).unwrap();
    let state =
        serde_json::from_str(include_str!("fixtures/0.2/dated_product_state.json")).unwrap();
    let mut acc = rt.load_state(state).unwrap();
    rt.advance(&mut acc, d(2027, 1, 2)).unwrap();
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(9));
}

#[test]
fn a_0_2_serialised_account_reopens() {
    let rt = runtime();
    let acc = serde_json::from_str(include_str!("fixtures/0.2/account.json")).unwrap();
    let mut acc = rt.reopen(acc).unwrap();
    assert!(rt.rules(&acc).is_empty());
    rt.advance(&mut acc, d(2027, 1, 6)).unwrap();
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(1000.00));
}

#[test]
fn a_0_2_serialised_live_account_reopens_with_valid_terms_hash() {
    let rt = runtime();
    let raw: Account = serde_json::from_str(include_str!("fixtures/0.2/account.json")).unwrap();
    let mut reopened = rt.reopen(raw).unwrap();
    let state: AccountState =
        serde_json::from_str(include_str!("fixtures/0.2/account_state.json")).unwrap();
    let loaded = rt.load_state(state).unwrap();
    let old: Pending = serde_json::from_str(include_str!("fixtures/0.2/pending.json")).unwrap();
    assert!(rt.roll(&mut reopened, &old).is_err());
    let from_reopened = rt.pending(&reopened).unwrap();
    let from_loaded = rt.pending(&loaded).unwrap();
    assert_ne!(from_reopened.terms_hash, 0);
    assert_eq!(from_reopened.terms_hash, from_loaded.terms_hash);
    rt.roll(&mut reopened, &from_reopened).unwrap();
    assert_eq!(reopened.open_day(), Some(d(2027, 1, 6)));
}
