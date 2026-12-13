mod common;
use common::deposit::*;
use transaction_rules::*;

#[test]
fn rejects_transaction_rules_0_2_snapshots() {
    const FORECAST: &str = include_str!("fixtures/0.2/forecast_account.json");
    const LIVE: &str = include_str!("fixtures/0.2/account.json");
    const STATE: &str = include_str!("fixtures/0.2/account_state.json");
    const DATED_STATE: &str = include_str!("fixtures/0.2/dated_product_state.json");
    const PENDING: &str = include_str!("fixtures/0.2/pending.json");

    assert!(serde_json::from_str::<LiveAccount>(LIVE).is_err());
    assert!(serde_json::from_str::<ForecastAccount>(FORECAST).is_err());
    assert!(serde_json::from_str::<AccountState>(STATE).is_err());
    assert!(serde_json::from_str::<AccountState>(DATED_STATE).is_err());
    assert!(serde_json::from_str::<Pending>(PENDING).is_err());
}

#[test]
fn reopen_live_checks_product_instalments_snapshots_and_open_day() {
    let rt = runtime();
    let acc = rt.open_live(OpenParams::new(d(2027, 1, 1))).unwrap();
    let raw_json = serde_json::to_value(&acc).unwrap();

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
