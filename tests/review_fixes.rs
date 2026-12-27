//! Regression tests for the engine 0.2 plan review (docs/reviews/plan-review-engine-0-2.md).
mod common;
use common::deposit::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use std::collections::BTreeMap;
use transaction_rules::*;

#[test]
fn m3_a_frozen_type_on_two_scheduled_entries_is_refused() {
    let mut p = deposit_product();
    let mut cap = p
        .scheduled_transactions
        .iter()
        .find(|s| s.transaction_type == "capitalise")
        .unwrap()
        .clone();
    cap.name = "capitalise_month_end_duplicate".into();
    p.scheduled_transactions.push(cap);
    let e = AccountTypeRuntime::new(p).err().unwrap();
    assert!(matches!(e, Error::InvalidProduct(_)));
    assert!(
        e.message().contains("frozen type 'capitalise'"),
        "{}",
        e.message()
    );
}

#[test]
fn m4_an_account_restored_with_serde_is_refused_not_a_panic() {
    let rt = AccountTypeRuntime::new(deposit_product()).unwrap();
    let start = d(2027, 1, 1);
    let mut acc = opened(&rt, start);
    rt.post(&mut acc, &deposit(dec!(100), start)).unwrap();
    rt.take_postings(&mut acc).unwrap();
    let mut back: LiveAccount =
        serde_json::from_str(&serde_json::to_string(&acc).unwrap()).unwrap();
    assert!(matches!(
        rt.post(&mut back, &deposit(dec!(1), start)),
        Err(Error::AccountMismatch(_))
    ));
    assert!(matches!(
        rt.advance(&mut back, d(2027, 1, 5)),
        Err(Error::AccountMismatch(_))
    ));
    assert!(matches!(
        rt.save_state(&back),
        Err(Error::AccountMismatch(_))
    ));
    // an account of the same product from another runtime is refused too
    let other = AccountTypeRuntime::new(deposit_product()).unwrap();
    assert!(matches!(
        other.post(&mut acc, &deposit(dec!(1), start)),
        Err(Error::AccountMismatch(_))
    ));
}

#[test]
fn m1_external_postings_of_internal_types_are_errors() {
    let rt = AccountTypeRuntime::new(deposit_product()).unwrap();
    let start = d(2027, 1, 1);
    let mut acc = opened(&rt, start);
    rt.post(&mut acc, &deposit(dec!(100), start)).unwrap();
    let internal = rt
        .product()
        .transaction_types
        .iter()
        .find(|t| t.internal)
        .unwrap()
        .name
        .clone();
    let tx = ExternalTransaction {
        transaction_type: internal,
        amount: dec!(1),
        value_date: start,
        detail: None,
    };
    assert!(matches!(
        rt.post(&mut acc, &tx),
        Err(Error::InvalidParams(_))
    ));
}

#[test]
fn m4_load_state_refuses_a_state_that_does_not_fit_a_product_with_an_instalment() {
    let rt = AccountTypeRuntime::new(deposit_product()).unwrap();
    let start = d(2027, 1, 1);
    let mut acc = opened(&rt, start);
    rt.take_postings(&mut acc).unwrap();
    let state = rt.save_state(&acc).unwrap();
    let mut p2 = deposit_product();
    p2.version = 2;
    p2.compatible_versions = vec![1];
    p2.instalment = Some(InstalmentType {
        timing: p2.scheduled_transactions[0].timing,
        schedule: p2.scheduled_transactions[0].schedule.clone(),
        transaction_type: "withdrawal".into(),
        solve_for_zero: "balance".into(),
        solve_for_date: "end_date".into(),
    });
    p2.dates.push("end_date".into());
    let rt2 = AccountTypeRuntime::new(p2).unwrap();
    // Live accounts support instalments, but this state has no slots and no `end_date`.
    let e = rt2.load_state(state).err().unwrap();
    assert!(matches!(e, Error::AccountMismatch(_)), "{e:?}");
}

/// The stored ledger reconciles with every position no internal type and no `Set` rule touches,
/// after repeated back-dating across a month end (frozen capitalise and fee re-posted).
#[test]
fn m2_back_dating_across_a_month_end_keeps_the_ledger_reconciled() {
    let mut p = deposit_product();
    for t in &mut p.transaction_types {
        t.validations.clear();
    }
    let rt = AccountTypeRuntime::new(p).unwrap();
    let start = d(2027, 1, 20);
    let mut acc = opened(&rt, start);
    rt.post(&mut acc, &deposit(dec!(900), start)).unwrap();
    let mut stored = rt.take_postings(&mut acc).unwrap();
    for (to, v, amount) in [
        (d(2027, 2, 2), d(2027, 1, 29), dec!(150)),
        (d(2027, 2, 3), d(2027, 1, 31), dec!(5000)),
        (d(2027, 2, 5), d(2027, 1, 30), dec!(0.37)),
        (d(2027, 3, 2), d(2027, 2, 27), dec!(80)),
    ] {
        rt.advance(&mut acc, to).unwrap();
        stored.extend(rt.take_postings(&mut acc).unwrap());
        let history: Vec<Transaction> = stored
            .iter()
            .filter(|t| t.value_date >= v)
            .cloned()
            .collect();
        assert_eq!(
            rt.post_back_valued(&mut acc, &deposit(amount, v), &history)
                .unwrap(),
            PostOutcome::Posted
        );
        stored.extend(rt.take_postings(&mut acc).unwrap());
    }
    let p = rt.product();
    let mut untracked = std::collections::HashSet::new();
    for t in &p.transaction_types {
        for (op, pos) in &t.rules {
            if t.internal || matches!(op, Op::Set) {
                untracked.insert(pos.clone());
            }
        }
    }
    let mut sums: BTreeMap<String, Decimal> = BTreeMap::new();
    for t in &stored {
        let ty = &p.transaction_types[usize::from(t.transaction_type)];
        for (op, pos) in &ty.rules {
            let e = sums.entry(pos.clone()).or_default();
            match op {
                Op::Credit => *e += t.amount,
                Op::Debit => *e -= t.amount,
                _ => {}
            }
        }
    }
    let mut checked = 0;
    for name in &p.positions {
        if untracked.contains(name) {
            continue;
        }
        let s = sums.get(name).copied().unwrap_or_default();
        assert_eq!(rt.position(&acc, name).unwrap(), s, "position {name}");
        checked += 1;
    }
    assert!(checked >= 3);
    assert!(
        stored
            .iter()
            .any(|t| t.adjustment && t.value_date == d(2027, 1, 31))
    );
}
