mod common;
use common::deposit::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use std::collections::BTreeMap;
use transaction_rules::*;

/// The deposit product without amount validations (E13 needs zero amounts).
fn unvalidated() -> AccountTypeRuntime {
    let mut p = deposit_product();
    for t in &mut p.transaction_types {
        t.validations.clear();
    }
    AccountTypeRuntime::new(p).unwrap()
}

/// An account opened on `start` with `balance` deposited, advanced to `to`; all postings so far.
fn ledger(
    rt: &AccountTypeRuntime,
    start: Date,
    balance: Decimal,
    to: Date,
) -> (LiveAccount, Vec<Transaction>) {
    let mut acc = opened(rt, start);
    rt.post(&mut acc, &deposit(balance, start)).unwrap();
    rt.advance(&mut acc, to).unwrap();
    let ts = rt.take_postings(&mut acc).unwrap();
    (acc, ts)
}

fn since(ts: &[Transaction], v: Date) -> Vec<Transaction> {
    ts.iter().filter(|t| t.value_date >= v).cloned().collect()
}

#[test]
fn the_window_is_checked() {
    let rt = runtime();
    let (mut acc, ts) = ledger(&rt, d(2027, 1, 1), dec!(1000), d(2027, 1, 20));
    let err = |acc: &mut LiveAccount, v: Date| {
        rt.post_back_valued(acc, &deposit(dec!(1), v), &since(&ts, v))
            .unwrap_err()
    };
    let on_open = err(&mut acc, d(2027, 1, 20));
    assert!(matches!(on_open, Error::InvalidParams(_)));
    assert_eq!(
        on_open.message(),
        "value date 2027-01-20 is not before the business date 2027-01-20: use post"
    );
    let too_old = err(&mut acc, d(2027, 1, 9));
    assert_eq!(
        too_old,
        Error::OutsideBackValueWindow {
            value_date: d(2027, 1, 9),
            earliest: d(2027, 1, 10),
        }
    );
    assert_eq!(
        too_old.message(),
        "value date 2027-01-09 is before the earliest back-valuation date 2027-01-10"
    );
    let (mut young, yts) = ledger(&rt, d(2027, 1, 5), dec!(1000), d(2027, 1, 8));
    let before_start = rt
        .post_back_valued(&mut young, &deposit(dec!(1), d(2027, 1, 4)), &yts)
        .unwrap_err();
    assert_eq!(
        before_start,
        Error::OutsideBackValueWindow {
            value_date: d(2027, 1, 4),
            earliest: d(2027, 1, 5),
        }
    );
    assert_eq!(
        before_start.message(),
        "value date 2027-01-04 is before the earliest back-valuation date 2027-01-05"
    );
}

#[test]
fn untaken_postings_and_history_outside_the_window_are_errors() {
    let rt = runtime();
    let (mut acc, ts) = ledger(&rt, d(2027, 1, 1), dec!(1000), d(2027, 1, 10));
    rt.advance(&mut acc, d(2027, 1, 11)).unwrap(); // untaken accrual
    let untaken = rt
        .post_back_valued(
            &mut acc,
            &deposit(dec!(1), d(2027, 1, 8)),
            &since(&ts, d(2027, 1, 8)),
        )
        .unwrap_err();
    assert_eq!(untaken, Error::UntakenPostings);
    assert_eq!(
        untaken.message(),
        "take the postings of earlier calls first"
    );
    rt.take_postings(&mut acc).unwrap();
    let outside_history = rt
        .post_back_valued(&mut acc, &deposit(dec!(1), d(2027, 1, 8)), &ts)
        .unwrap_err();
    assert!(matches!(outside_history, Error::InvalidParams(_)));
    assert!(outside_history.message().starts_with(
        "history posting 0 has value date 2027-01-01, outside 2027-01-08..=2027-01-11"
    ));
}

#[test]
fn a_back_dated_deposit_returns_itself_and_adjustments_for_the_earlier_days() {
    // business example 4 on an account opened 1 January with 9,000.00
    let rt = runtime();
    let (mut acc, ts) = ledger(&rt, d(2027, 1, 1), dec!(9000), d(2027, 1, 10));
    let r = rt
        .post_back_valued(
            &mut acc,
            &deposit(dec!(2000), d(2027, 1, 7)),
            &since(&ts, d(2027, 1, 7)),
        )
        .unwrap();
    assert_eq!(r, PostOutcome::Posted);
    let out = rt.take_postings(&mut acc).unwrap();
    assert_eq!(out[0].amount, dec!(2000));
    assert!(!out[0].adjustment);
    let adj: Vec<_> = out[1..]
        .iter()
        .map(|t| (t.value_date, t.amount, t.adjustment, t.parent))
        .collect();
    let s = Some(out[0].sequence);
    assert_eq!(
        adj,
        vec![
            (d(2027, 1, 7), dec!(0.0958904110), true, s),
            (d(2027, 1, 8), dec!(0.0958904110), true, s),
            (d(2027, 1, 9), dec!(0.0958904110), true, s),
        ]
    );
    assert_eq!(
        out.iter().map(|t| t.sequence).collect::<Vec<_>>(),
        (ts.len() as u64..ts.len() as u64 + 4).collect::<Vec<_>>()
    );
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(11000));
}

#[test]
fn a_rejection_leaves_the_account_unchanged() {
    let rt = runtime();
    let (mut acc, ts) = ledger(&rt, d(2027, 1, 1), dec!(300), d(2027, 1, 10));
    let before = (acc.positions().to_vec(), rt.save_state(&acc).unwrap());
    let r = rt
        .post_back_valued(
            &mut acc,
            &withdrawal(dec!(500), d(2027, 1, 7)),
            &since(&ts, d(2027, 1, 7)),
        )
        .unwrap();
    assert_eq!(
        r,
        PostOutcome::Rejected {
            reason: "insufficient_funds".into(),
            rule: "non_negative_balance".into()
        }
    );
    assert_eq!(
        (acc.positions().to_vec(), rt.save_state(&acc).unwrap()),
        before
    );
    assert!(rt.take_postings(&mut acc).unwrap().is_empty());
}

#[test]
fn a_zero_amount_produces_no_adjustments() {
    let rt = unvalidated();
    let (mut acc, ts) = ledger(&rt, d(2027, 1, 1), dec!(20000), d(2027, 1, 10));
    rt.post_back_valued(
        &mut acc,
        &deposit(Decimal::ZERO, d(2027, 1, 5)),
        &since(&ts, d(2027, 1, 5)),
    )
    .unwrap();
    let out = rt.take_postings(&mut acc).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].amount, Decimal::ZERO);
}

#[test]
fn a_back_dated_posting_on_the_start_date_uses_the_start_snapshot() {
    let rt = runtime();
    let (mut acc, ts) = ledger(&rt, d(2027, 1, 5), dec!(1000), d(2027, 1, 8));
    rt.post_back_valued(
        &mut acc,
        &deposit(dec!(500), d(2027, 1, 5)),
        &since(&ts, d(2027, 1, 5)),
    )
    .unwrap();
    let out = rt.take_postings(&mut acc).unwrap();
    assert_eq!(out.iter().filter(|t| t.adjustment).count(), 3); // 5, 6, 7 January
}

/// E13: after several back-dated postings, the stored totals per (value date, non-frozen type) and
/// the final positions equal a from-scratch forecast with all the postings.
#[test]
fn repeated_back_dating_never_double_counts() {
    let rt = unvalidated();
    let start = d(2027, 1, 1);
    let mut acc = opened(&rt, start);
    let mut stored: Vec<Transaction> = Vec::new();
    let post = |acc: &mut LiveAccount, stored: &mut Vec<Transaction>, tx: ExternalTransaction| {
        assert_eq!(rt.post(acc, &tx).unwrap(), PostOutcome::Posted);
        stored.extend(rt.take_postings(acc).unwrap());
    };
    post(&mut acc, &mut stored, deposit(dec!(9500), start));
    for (day, tx_day, amount) in [
        (15, 12, dec!(2000)),
        (18, 9, dec!(41000)),
        (20, 19, dec!(0)),
        (22, 12, dec!(7.77)),
    ] {
        rt.advance(&mut acc, d(2027, 1, day)).unwrap();
        stored.extend(rt.take_postings(&mut acc).unwrap());
        let v = d(2027, 1, tx_day);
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
    let end = d(2027, 1, 22);
    // the forecast: every external posting at its value date, in the order stored
    let mut external: BTreeMap<Date, Vec<ExternalTransaction>> = BTreeMap::new();
    for t in stored.iter().filter(|t| !t.system_generated) {
        external
            .entry(t.value_date)
            .or_default()
            .push(ExternalTransaction {
                transaction_type: "deposit".into(),
                amount: t.amount,
                value_date: t.value_date,
                detail: None,
            });
    }
    let mut f = rt
        .open(OpenParams {
            start_date: Some(start),
            ..Default::default()
        })
        .unwrap();
    rt.forecast_with_external(&mut f, end, &external).unwrap();
    let totals = |ts: &mut dyn Iterator<Item = &Transaction>| {
        let mut m: BTreeMap<(Date, u16), Decimal> = BTreeMap::new();
        for t in ts {
            let ty = &rt.product().transaction_types[usize::from(t.transaction_type)];
            if !ty.frozen && !ty.internal {
                *m.entry((t.value_date, t.transaction_type)).or_default() += t.amount;
            }
        }
        m.retain(|_, v| !v.is_zero());
        m
    };
    assert_eq!(
        totals(&mut stored.iter()),
        totals(&mut f.transactions().iter())
    );
    assert_eq!(acc.positions(), f.positions());
}
