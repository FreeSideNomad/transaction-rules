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
    assert_eq!(acc.open_day(), d(2027, 1, 5));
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
        err,
        Error::StalePending {
            day: d(2027, 1, 5),
            reason: PendingStaleReason::TermsChanged,
        }
    );
    assert_eq!(
        err.message(),
        "the pending day-end for 2027-01-05 was computed under other account rules"
    );
    assert_eq!(acc.open_day(), d(2027, 1, 5));
    let fresh = rt.pending(&acc).unwrap();
    assert_ne!(fresh.terms_hash, 0);
    rt.roll(&mut acc, &fresh).unwrap();
    assert_eq!(acc.open_day(), d(2027, 1, 6));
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
    let mut acc = rt.reopen_live(acc).unwrap();
    assert!(rt.rules(&acc).is_empty());
    rt.advance(&mut acc, d(2027, 1, 6)).unwrap();
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(1000.00));
}

#[test]
fn a_0_2_serialised_live_account_reopens_with_valid_terms_hash() {
    let rt = runtime();
    let raw: LiveAccount = serde_json::from_str(include_str!("fixtures/0.2/account.json")).unwrap();
    let mut reopened = rt.reopen_live(raw).unwrap();
    let state: AccountState =
        serde_json::from_str(include_str!("fixtures/0.2/account_state.json")).unwrap();
    let loaded = rt.load_state(state).unwrap();
    let old: Pending = serde_json::from_str(include_str!("fixtures/0.2/pending.json")).unwrap();
    assert_eq!(
        rt.roll(&mut reopened, &old).unwrap_err(),
        Error::StalePending {
            day: d(2027, 1, 5),
            reason: PendingStaleReason::TermsChanged,
        }
    );
    let from_reopened = rt.pending(&reopened).unwrap();
    let from_loaded = rt.pending(&loaded).unwrap();
    assert_ne!(from_reopened.terms_hash, 0);
    assert_eq!(from_reopened.terms_hash, from_loaded.terms_hash);
    rt.roll(&mut reopened, &from_reopened).unwrap();
    assert_eq!(reopened.open_day(), d(2027, 1, 6));
}

#[test]
fn a_0_2_forecast_json_with_live_fields_deserialises_into_forecast_account_only() {
    let rt = AccountTypeRuntime::new(common::mortgage::product()).unwrap();
    let mut acc = rt.open(common::mortgage::params()).unwrap();
    let solved = rt.calculate_payment(&mut acc, true).unwrap();

    // Build a 0.2-shaped forecast JSON: add unused 0.2 live fields and drop 0.3 fields.
    let mut json = serde_json::to_value(&acc).unwrap();
    let obj = json.as_object_mut().unwrap();
    obj.remove("dated_dates");
    obj.remove("rules");
    obj.remove("supplied_schedules");
    obj.insert("open_day".into(), serde_json::Value::Null);
    obj.insert("next_sequence".into(), serde_json::json!(0));
    obj.insert("snapshots".into(), serde_json::json!([]));

    // Forecast JSON cannot deserialise into LiveAccount because open_day is null.
    assert!(serde_json::from_value::<LiveAccount>(json.clone()).is_err());

    // ForecastAccount ignores the unused live fields and reopens cleanly.
    let raw: ForecastAccount = serde_json::from_value(json).unwrap();
    let mut reopened = rt.reopen(raw).unwrap();
    assert!(rt.rules(&reopened).is_empty());
    rt.forecast(&mut reopened, common::mortgage::END).unwrap();
    assert_eq!(rt.position(&reopened, "principal").unwrap(), dec!(0));
    assert_eq!(rt.instalments(&reopened).first().unwrap().1, solved.payment);
}

#[test]
fn reopen_live_checks_product_instalments_snapshots_and_open_day() {
    let rt = runtime();
    let raw_json: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/0.2/account.json")).unwrap();

    // Rejects a product with an instalment.
    let mortgage_rt = AccountTypeRuntime::new(common::mortgage::product()).unwrap();
    let mut as_mortgage = raw_json.clone();
    as_mortgage["product"] = serde_json::json!("mortgage");
    let raw_mortgage: LiveAccount = serde_json::from_value(as_mortgage).unwrap();
    let err = mortgage_rt.reopen_live(raw_mortgage).unwrap_err();
    assert!(matches!(err, Error::InvalidProduct(_)));
    assert_eq!(err.message(), "live accounts do not support instalments");

    // Rejects a snapshot with the wrong number of positions.
    let mut bad_snap = raw_json.clone();
    bad_snap["snapshots"][0][1] = serde_json::json!(["0"]);
    let raw_snap: LiveAccount = serde_json::from_value(bad_snap).unwrap();
    let err = rt.reopen_live(raw_snap).unwrap_err();
    assert!(matches!(err, Error::AccountMismatch(_)));
    assert!(
        err.message()
            .contains("snapshot for 2027-01-01 has the wrong number of positions")
    );

    // Rejects an open_day before start_date.
    let mut bad_day = raw_json;
    bad_day["open_day"] = serde_json::json!("2026-12-31");
    let raw_day: LiveAccount = serde_json::from_value(bad_day).unwrap();
    let err = rt.reopen_live(raw_day).unwrap_err();
    assert!(matches!(err, Error::AccountMismatch(_)));
    assert_eq!(
        err.message(),
        "account's open day 2026-12-31 is before its start date 2027-01-01"
    );
}
