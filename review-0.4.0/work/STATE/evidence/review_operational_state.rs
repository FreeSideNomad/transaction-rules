mod common;
use common::deposit::*;
use rust_decimal_macros::dec;
use transaction_rules::*;

#[test]
fn checkpoint_recovers_pending_and_subsequent_back_valuation() {
    let rt = runtime();
    let from = d(2027, 1, 29);
    let checkpoint = d(2027, 1, 31);
    let mut uninterrupted = opened(&rt, from);
    rt.post(&mut uninterrupted, &deposit(dec!(12000), from))
        .unwrap();
    rt.advance(&mut uninterrupted, checkpoint).unwrap();
    assert_eq!(
        rt.save_state(&uninterrupted).unwrap_err(),
        Error::UntakenPostings
    );
    let mut history = rt.take_postings(&mut uninterrupted).unwrap();
    let compact = serde_json::to_vec(&rt.save_state(&uninterrupted).unwrap()).unwrap();
    let full = serde_json::to_vec(&uninterrupted).unwrap();
    let prepared = serde_json::to_vec(&rt.pending(&uninterrupted).unwrap()).unwrap();
    let mut recovered_compact = rt
        .load_state(serde_json::from_slice(&compact).unwrap())
        .unwrap();
    let mut recovered_full = rt
        .reopen_live(serde_json::from_slice(&full).unwrap())
        .unwrap();
    let prepared = serde_json::from_slice(&prepared).unwrap();
    let next = d(2027, 2, 1);
    rt.advance(&mut uninterrupted, next).unwrap();
    let day_end = rt.take_postings(&mut uninterrupted).unwrap();
    history.extend(day_end.clone());
    for a in [&mut recovered_compact, &mut recovered_full] {
        rt.roll(a, &prepared).unwrap();
        assert_eq!(rt.take_postings(a).unwrap(), day_end);
    }
    let back_valued = deposit(dec!(100), from);
    let results: Vec<_> = [
        &mut uninterrupted,
        &mut recovered_compact,
        &mut recovered_full,
    ]
    .into_iter()
    .map(|a| {
        assert_eq!(
            rt.post_back_valued(a, &back_valued, &history).unwrap(),
            PostOutcome::Posted
        );
        (rt.take_postings(a).unwrap(), rt.save_state(a).unwrap())
    })
    .collect();
    assert_eq!(results[0], results[1]);
    assert_eq!(results[0], results[2]);
    println!(
        "restored through month end, {} correction postings, final positions {:?}",
        results[0].0.len(),
        results[0].1.positions
    );
}

#[test]
fn declared_compatibility_reinterprets_position_slots_after_reorder() {
    let start = d(2027, 1, 1);
    let mut p = AccountType::new("reordered");
    p.version = 1;
    p.add_position_type("balance");
    p.add_position_type("reserve");
    p.add_transaction_type("fund", false).credit("balance");
    let old = AccountTypeRuntime::new(p.clone()).unwrap();
    let mut original = old.open_live(OpenParams::new(start)).unwrap();
    let tx = ExternalTransaction {
        transaction_type: "fund".into(),
        amount: dec!(100),
        value_date: start,
    };
    old.post(&mut original, &tx).unwrap();
    old.take_postings(&mut original).unwrap();
    let state = old.save_state(&original).unwrap();
    p.version = 2;
    p.positions.swap(0, 1);
    let strict = AccountTypeRuntime::new(p.clone()).unwrap();
    assert!(matches!(
        strict.load_state(state.clone()),
        Err(Error::AccountMismatch(_))
    ));
    p.compatible_versions.push(1);
    let compatible = AccountTypeRuntime::new(p).unwrap();
    let loaded = compatible.load_state(state).unwrap();
    let balance = compatible.position(&loaded, "balance").unwrap();
    let reserve = compatible.position(&loaded, "reserve").unwrap();
    println!(
        "with explicit compatibility v1 -> v2, balance= {balance}, reserve= {reserve}; v1 had balance=100 reserve=0"
    );
    assert_eq!((balance, reserve), (dec!(0), dec!(100)));
}

#[test]
fn missing_snapshot_is_detected_only_when_replay_needs_it() {
    let rt = runtime();
    let from = d(2027, 1, 1);
    let open = d(2027, 1, 2);
    let mut acc = opened(&rt, from);
    rt.advance(&mut acc, open).unwrap();
    rt.take_postings(&mut acc).unwrap();
    let mut state = rt.save_state(&acc).unwrap();
    assert!(state.snapshots.iter().any(|(d, _)| *d == from));
    state.snapshots.retain(|(d, _)| *d != from);
    let mut loaded = rt.load_state(state).unwrap();
    let before = rt.save_state(&loaded).unwrap();
    let result = rt.post_back_valued(&mut loaded, &deposit(dec!(1), from), &[]);
    assert!(matches!(result, Err(Error::InvalidParams(ref m)) if m.contains("no snapshot")));
    assert_eq!(rt.save_state(&loaded).unwrap(), before);
    println!(
        "load accepted missing snapshot; replay refused unchanged: {}",
        result.unwrap_err()
    );
}
