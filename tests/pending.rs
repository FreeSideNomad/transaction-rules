mod common;
use common::deposit::*;
use rust_decimal_macros::dec;
use transaction_rules::*;

#[test]
fn pending_leaves_the_account_unchanged() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(1500));
    rt.post(&mut acc, &deposit(dec!(100), d(2027, 1, 1)))
        .unwrap();
    let before = acc.clone();
    rt.pending(&acc).unwrap();
    assert_eq!(acc.open_day(), before.open_day());
    assert_eq!(acc.positions, before.positions);
    // the deposit is still untaken, and nothing else was added
    let ts = rt.take_postings(&mut acc);
    assert_eq!(amounts(&rt, &ts, "deposit"), vec![dec!(100)]);
    assert_eq!(ts.len(), 1);
}

#[test]
fn pending_holds_the_open_days_day_end_without_untaken_postings() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(1000));
    rt.post(&mut acc, &deposit(dec!(1000), d(2027, 1, 1)))
        .unwrap(); // untaken
    let p = rt.pending(&acc).unwrap();
    assert_eq!(p.day, d(2027, 1, 1));
    assert_eq!(dates(&rt, &p.postings, "accrual"), vec![d(2027, 1, 1)]);
    assert!(amounts(&rt, &p.postings, "deposit").is_empty());
    assert_eq!(p.base_positions, acc.positions);
    assert_eq!(p.next_sequence, p.base_sequence + p.postings.len() as u64);
}

#[test]
fn a_month_ends_pending_day_end_holds_its_capitalisation_tax_and_fee() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(800));
    rt.advance(&mut acc, d(2027, 1, 31)).unwrap();
    rt.take_postings(&mut acc);
    let p = rt.pending(&acc).unwrap();
    assert_eq!(p.day, d(2027, 1, 31));
    assert_eq!(dates(&rt, &p.postings, "capitalise"), vec![d(2027, 1, 31)]);
    assert_eq!(
        dates(&rt, &p.postings, "withholding_tax"),
        vec![d(2027, 1, 31)]
    );
    assert_eq!(amounts(&rt, &p.postings, "fee"), vec![dec!(5.00)]);
}

#[test]
fn a_failing_formula_makes_pending_an_error_and_leaves_the_account_unchanged() {
    let mut p = AccountType::new("fragile");
    p.add_position_type("balance");
    p.add_position_type("accrued");
    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("accrual", true).credit("accrued");
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_scheduled_transaction("daily", Timing::EndOfDay, "accrual", "10 / account.balance");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let acc = opened(&rt, d(2027, 1, 1));
    let before = rt.save_state(&acc).unwrap();
    assert!(rt.pending(&acc).is_err()); // the balance is zero
    assert_eq!(rt.save_state(&acc).unwrap(), before);
}
