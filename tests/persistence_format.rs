mod common;
use common::deposit::*;
use rust_decimal_macros::dec;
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

/// `Frequency::MonthEnd` is gone: a product that still uses it is refused, not read as something else.
#[test]
fn rejects_the_month_end_frequency_of_0_4_products() {
    let json = serde_json::to_string(&deposit_product()).unwrap();
    let old = json.replacen(r#""frequency":"Monthly""#, r#""frequency":"MonthEnd""#, 1);
    assert_ne!(old, json);
    serde_json::from_str::<AccountType>(&json).unwrap();
    let e = serde_json::from_str::<AccountType>(&old).unwrap_err();
    assert!(e.to_string().contains("MonthEnd"), "{e}");
}

#[test]
fn reopen_live_checks_product_snapshots_and_business_date() {
    let rt = runtime();
    let acc = rt.open_live(OpenParams::new(d(2027, 1, 1))).unwrap();
    let raw_json = serde_json::to_value(&acc).unwrap();

    // Rejects an account of another product.
    let mortgage_rt = AccountTypeRuntime::new(common::mortgage::product()).unwrap();
    let raw: LiveAccount = serde_json::from_value(raw_json.clone()).unwrap();
    let err = mortgage_rt.reopen_live(raw).unwrap_err();
    assert!(matches!(err, Error::AccountMismatch(_)));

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

    // Rejects a business_date before start_date.
    let mut bad_day = raw_json;
    bad_day["business_date"] = serde_json::json!("2026-12-31");
    let raw_day: LiveAccount = serde_json::from_value(bad_day).unwrap();
    let err = rt.reopen_live(raw_day).unwrap_err();
    assert!(matches!(err, Error::AccountMismatch(_)));
    assert_eq!(
        err.message(),
        "account's business date 2026-12-31 is before its start date 2027-01-01"
    );
}

/// An account saved on 5 February and loaded on 10 February catches up as if it had never been
/// saved. With the later date written into the state, it loses the interest of five days.
#[test]
fn an_account_that_is_behind_is_loaded_with_its_date_and_advanced() {
    let rt = runtime();
    let mut never_saved = opened(&rt, d(2027, 1, 1));
    rt.post(&mut never_saved, &deposit(dec!(9000), d(2027, 1, 1)))
        .unwrap();
    rt.advance(&mut never_saved, d(2027, 2, 5)).unwrap();
    rt.take_postings(&mut never_saved).unwrap();
    let saved = serde_json::to_string(&rt.save_state(&never_saved).unwrap()).unwrap();
    let state = || serde_json::from_str::<AccountState>(&saved).unwrap();
    let today = d(2027, 2, 10);

    let mut loaded = rt.load_state(state()).unwrap();
    assert_eq!(loaded.business_date(), d(2027, 2, 5));
    for acc in [&mut never_saved, &mut loaded] {
        rt.advance(acc, today).unwrap();
    }
    let postings = rt.take_postings(&mut loaded).unwrap();
    assert_eq!(postings, rt.take_postings(&mut never_saved).unwrap());
    assert_eq!(amounts(&rt, &postings, "accrual").len(), 5);
    assert_eq!(
        rt.save_state(&loaded).unwrap(),
        rt.save_state(&never_saved).unwrap()
    );

    let mut wrong = state();
    wrong.business_date = today;
    let wrong = rt.load_state(wrong).unwrap();
    assert_eq!(wrong.business_date(), today);
    assert_eq!(wrong.positions(), state().positions);
}

/// Only a day-end moves the business date, by one day, and nothing moves it back.
#[test]
fn the_business_date_never_goes_back() {
    let rt = runtime();
    let mut acc = opened(&rt, d(2027, 1, 1));
    assert_eq!(acc.business_date(), d(2027, 1, 1));
    let pending = rt.pending(&acc).unwrap();
    rt.roll(&mut acc, &pending).unwrap();
    assert_eq!(acc.business_date(), d(2027, 1, 2));
    rt.roll(&mut acc, &pending).unwrap_err();
    rt.advance(&mut acc, d(2027, 1, 5)).unwrap();
    rt.advance(&mut acc, d(2027, 1, 4)).unwrap_err();
    assert_eq!(acc.business_date(), d(2027, 1, 5));

    // nor can a saved account be loaded on a day before its balances
    rt.take_postings(&mut acc).unwrap();
    let mut state = rt.save_state(&acc).unwrap();
    state.business_date = d(2027, 1, 4);
    let e = rt.load_state(state).unwrap_err();
    assert!(
        e.message()
            .contains("snapshot for 2027-01-05 is after its business date 2027-01-04"),
        "{e}"
    );
    let mut json = serde_json::to_value(&acc).unwrap();
    json["business_date"] = "2027-01-04".into();
    rt.reopen_live(serde_json::from_value(json).unwrap())
        .unwrap_err();
}
