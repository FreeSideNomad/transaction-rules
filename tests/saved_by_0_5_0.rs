//! What the published 0.5.0 saved still loads, and gives the same answers.
//!
//! `fixtures/saved_by_0_5_0.json` was written by the program in `fixtures/saved_by_0_5_0.rs.txt`, built
//! with transaction-rules 0.5.0 from crates.io.
use serde::de::DeserializeOwned;
use serde_json::Value;
use transaction_rules::*;

fn part<T: DeserializeOwned>(saved: &Value, name: &str) -> T {
    serde_json::from_value(saved[name].clone()).unwrap()
}

#[test]
fn what_0_5_0_saved_goes_on_as_before() {
    let saved: Value = serde_json::from_str(include_str!("fixtures/saved_by_0_5_0.json")).unwrap();
    let product: AccountType = part(&saved, "product");
    // the product is written as it was, without a new field
    assert_eq!(
        serde_json::to_value(&product).unwrap()["transaction_types"],
        saved["product"]["transaction_types"]
    );
    let rt = AccountTypeRuntime::new(product).unwrap();
    let postings: Vec<Transaction> = part(&saved, "postings");
    let late: ExternalTransaction = part(&saved, "late");
    let answer: Vec<Transaction> = part(&saved, "answer");
    let pending: Pending = part(&saved, "pending");
    let after: AccountState = part(&saved, "state_after");
    let mut since = postings;
    since.retain(|t| t.value_date >= late.value_date);

    let loaded = rt.load_state(part(&saved, "state")).unwrap();
    let reopened = rt.reopen_live(part(&saved, "live")).unwrap();
    for mut acc in [loaded, reopened] {
        assert_eq!(rt.pending(&acc).unwrap(), pending);
        let mut rolled = acc.clone();
        rt.roll(&mut rolled, &pending).unwrap();
        rt.post_back_valued(&mut acc, &late, &since).unwrap();
        assert_eq!(rt.take_postings(&mut acc).unwrap(), answer);
        assert_eq!(rt.save_state(&acc).unwrap(), after);
    }
}
