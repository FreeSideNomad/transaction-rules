mod common;
use common::deposit::*;
use rust_decimal_macros::dec;
use transaction_rules::*;

#[test]
fn open_live_sets_the_business_date_to_the_start_date() {
    let rt = runtime();
    let acc = opened(&rt, d(2027, 1, 1));
    assert_eq!(acc.business_date(), d(2027, 1, 1));
}

#[test]
fn post_credits_the_balance_and_returns_the_posting_with_a_sequence() {
    let rt = runtime();
    let mut acc = opened(&rt, d(2027, 1, 1));
    assert_eq!(
        rt.post(&mut acc, &deposit(dec!(100), d(2027, 1, 1)))
            .unwrap(),
        PostOutcome::Posted
    );
    let ts = rt.take_postings(&mut acc).unwrap();
    assert_eq!(ts.len(), 1);
    assert_eq!(
        (ts[0].sequence, ts[0].parent, ts[0].system_generated),
        (0, None, false)
    );
    assert_eq!(ts[0].positions_after, vec![(0, dec!(100))]);
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(100));
    assert!(rt.take_postings(&mut acc).unwrap().is_empty());
}

#[test]
fn post_on_another_day_is_an_error() {
    let rt = runtime();
    let mut acc = opened(&rt, d(2027, 1, 1));
    let e = rt
        .post(&mut acc, &deposit(dec!(1), d(2027, 1, 2)))
        .unwrap_err();
    assert!(matches!(e, Error::InvalidParams(_)));
    assert_eq!(
        e.message(),
        "value date 2027-01-02 is not the business date 2027-01-01: advance first, or use post_back_valued for an earlier date"
    );
}

#[test]
fn advance_runs_day_ends_and_internal_postings_are_not_returned() {
    let rt = runtime();
    let mut acc = opened(&rt, d(2027, 1, 1));
    rt.post(&mut acc, &deposit(dec!(500), d(2027, 1, 1)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 1, 4)).unwrap();
    assert_eq!(acc.business_date(), d(2027, 1, 4));
    let ts = rt.take_postings(&mut acc).unwrap();
    // deposit, then accruals for 1, 2, 3 January; track_breach (internal) is not returned
    assert_eq!(
        dates(&rt, &ts, "accrual"),
        vec![d(2027, 1, 1), d(2027, 1, 2), d(2027, 1, 3)]
    );
    assert_eq!(
        ts.iter().map(|t| t.sequence).collect::<Vec<_>>(),
        vec![0, 1, 2, 3]
    );
    assert!(ts.iter().all(|t| rt.product().transaction_type_name(t.transaction_type) != Some("track_breach")));
    assert_eq!(rt.position(&acc, "month_breach").unwrap(), dec!(1)); // the internal posting still moved its position
}

#[test]
fn advance_to_the_business_date_does_nothing_and_backwards_is_an_error() {
    let rt = runtime();
    let mut acc = opened(&rt, d(2027, 1, 5));
    rt.advance(&mut acc, d(2027, 1, 5)).unwrap();
    assert!(rt.take_postings(&mut acc).unwrap().is_empty());
    let e = rt.advance(&mut acc, d(2027, 1, 4)).unwrap_err();
    assert!(matches!(e, Error::InvalidParams(_)));
    assert_eq!(
        e.message(),
        "cannot advance to 2027-01-04: the business date is already 2027-01-05"
    );
}

#[test]
fn a_trigger_carries_its_parents_sequence() {
    let rt = runtime();
    let mut acc = opened(&rt, d(2027, 1, 1));
    rt.post(&mut acc, &deposit(dec!(25000), d(2027, 1, 1)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
    let ts = rt.take_postings(&mut acc).unwrap();
    let cap = ts
        .iter()
        .find(|t| rt.product().transaction_type_name(t.transaction_type) == Some("capitalise"))
        .unwrap();
    let tax = ts
        .iter()
        .find(|t| rt.product().transaction_type_name(t.transaction_type) == Some("withholding_tax"))
        .unwrap();
    assert_eq!(tax.parent, Some(cap.sequence));
    assert_eq!(tax.sequence, cap.sequence + 1);
}

#[test]
fn a_validation_failure_rejects_and_leaves_the_account_unchanged() {
    let rt = runtime();
    let mut acc = opened(&rt, d(2027, 1, 1));
    let r = rt
        .post(&mut acc, &deposit(dec!(1.005), d(2027, 1, 1)))
        .unwrap();
    assert_eq!(
        r,
        PostOutcome::Rejected {
            reason: "invalid_amount".into(),
            rule: "transaction.amount > 0 && round(transaction.amount, 2) == transaction.amount"
                .into(),
        }
    );
    assert!(rt.take_postings(&mut acc).unwrap().is_empty());
}

#[test]
fn a_constraint_failure_rejects_keeps_earlier_untaken_postings_and_restores_positions() {
    let rt = runtime();
    let mut acc = opened(&rt, d(2027, 1, 1));
    rt.post(&mut acc, &deposit(dec!(300), d(2027, 1, 1)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 1, 2)).unwrap();
    let before = acc.positions().to_vec();
    let r = rt
        .post(&mut acc, &withdrawal(dec!(500), d(2027, 1, 2)))
        .unwrap();
    assert_eq!(
        r,
        PostOutcome::Rejected {
            reason: "insufficient_funds".into(),
            rule: "non_negative_balance".into()
        }
    );
    assert_eq!(acc.positions(), before);
    let ts = rt.take_postings(&mut acc).unwrap();
    assert_eq!(ts.len(), 2); // the deposit and 1 January's accrual, still there
    // the rejected posting consumed no sequence
    rt.post(&mut acc, &withdrawal(dec!(100), d(2027, 1, 2)))
        .unwrap();
    assert_eq!(rt.take_postings(&mut acc).unwrap()[0].sequence, 2);
}

#[test]
fn an_error_during_advance_leaves_the_account_unchanged() {
    let mut p = deposit_product();
    // a rate table that ends on 2 January: accrual for 3 January fails
    p.rates[0].tiers.clear();
    p.rates[0].add_tier(
        d(2027, 1, 1),
        rust_decimal_macros::dec!(1000000000000),
        dec!(0.01),
    );
    p.add_scheduled_transaction(
        "accrual_daily_failure",
        "daily",
        Timing::EndOfDay,
        "accrual",
        "value_date >= date(2027, 1, 3) ? 1 / 0 : 0",
    );
    let rt = AccountTypeRuntime::new(p).unwrap();
    let mut acc = opened(&rt, d(2027, 1, 1));
    rt.post(&mut acc, &deposit(dec!(100), d(2027, 1, 1)))
        .unwrap();
    let before = (acc.positions().to_vec(), acc.business_date());
    let e = rt.advance(&mut acc, d(2027, 1, 5)).unwrap_err();
    assert!(matches!(e, Error::Formula(_)));
    assert!(
        e.message()
            .contains("error calculating accrual on 2027-01-03"),
        "{}",
        e.message()
    );
    assert_eq!((acc.positions().to_vec(), acc.business_date()), before);
    assert_eq!(rt.take_postings(&mut acc).unwrap().len(), 1); // only the deposit
}

#[test]
fn live_accounts_support_instalments() {
    let mut p = deposit_product();
    p.add_instalment_type(InstalmentType {
        timing: Timing::StartOfDay,
        schedule: "month_end".into(),
        transaction_type: "withdrawal".into(),
        solve_for_zero: "balance".into(),
        solve_for_date: "end".into(),
    });
    p.add_date_type("end");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let acc = rt
        .open_live(OpenParams {
            start_date: Some(d(2027, 1, 1)),
            dates: vec![("end".into(), d(2027, 12, 31).into())],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(rt.payment_cutoff(&acc).unwrap(), Some(d(2027, 12, 31)));
    assert!(!rt.instalments(&acc).is_empty());
}
