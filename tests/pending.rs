mod common;
use common::deposit::*;
use rust_decimal::Decimal;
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
    assert_eq!(acc.business_date(), before.business_date());
    assert_eq!(acc.positions(), before.positions());
    // the deposit is still untaken, and nothing else was added
    let ts = rt.take_postings(&mut acc).unwrap();
    assert_eq!(amounts(&rt, &ts, "deposit"), vec![dec!(100)]);
    assert_eq!(ts.len(), 1);
}

#[test]
fn pending_holds_the_business_dates_day_end_without_untaken_postings() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(1000));
    rt.post(&mut acc, &deposit(dec!(1000), d(2027, 1, 1)))
        .unwrap(); // untaken
    let p = rt.pending(&acc).unwrap();
    assert_eq!(p.business_date, d(2027, 1, 1));
    assert_eq!(dates(&rt, &p.postings, "accrual"), vec![d(2027, 1, 1)]);
    assert!(amounts(&rt, &p.postings, "deposit").is_empty());
    assert_eq!(p.base_positions, acc.positions());
    assert_eq!(p.next_sequence, p.base_sequence + p.postings.len() as u64);
}

#[test]
fn a_month_ends_pending_day_end_holds_its_capitalisation_tax_and_fee() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(800));
    rt.advance(&mut acc, d(2027, 1, 31)).unwrap();
    rt.take_postings(&mut acc).unwrap();
    let p = rt.pending(&acc).unwrap();
    assert_eq!(p.business_date, d(2027, 1, 31));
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
    p.add_scheduled_transaction(
        "accrual",
        "daily",
        Timing::EndOfDay,
        "accrual",
        "10 / account.balance",
    );
    let rt = AccountTypeRuntime::new(p).unwrap();
    let acc = opened(&rt, d(2027, 1, 1));
    let before = rt.save_state(&acc).unwrap();
    assert!(matches!(rt.pending(&acc), Err(Error::Formula(_)))); // the balance is zero
    assert_eq!(rt.save_state(&acc).unwrap(), before);
}

#[test]
fn rolling_a_pending_day_end_equals_advancing() {
    let rt = runtime();
    let mut a = january(&rt, dec!(800));
    let mut b = a.clone();
    let p = rt.pending(&b).unwrap();
    rt.advance(&mut a, d(2027, 1, 2)).unwrap();
    rt.roll(&mut b, &p).unwrap();
    assert_eq!(
        rt.take_postings(&mut a).unwrap(),
        rt.take_postings(&mut b).unwrap()
    );
    assert_eq!(rt.save_state(&a).unwrap(), rt.save_state(&b).unwrap());
}

/// Two accounts get the same commands for three months, with some deposits back-dated: one
/// advances at each day-end, the other recomputes its pending day-end after every command and
/// rolls it. Every day their postings and saved states are equal.
#[test]
fn rolling_after_every_command_equals_advancing_across_month_ends() {
    let rt = runtime();
    let mut seed: u64 = 0x2011;
    let mut next = |n: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    let mut rolled_month_ends = 0;
    for _account in 0..20 {
        let start = d(2026, 12, 31);
        let mut a = opened(&rt, start);
        let opening = deposit(Decimal::new(next(300_000) as i64 + 1, 2), start);
        rt.post(&mut a, &opening).unwrap();
        let mut b = a.clone();
        let (mut stored_a, mut stored_b) = (
            rt.take_postings(&mut a).unwrap(),
            rt.take_postings(&mut b).unwrap(),
        );
        let mut pending = rt.pending(&b).unwrap();
        let mut day = start;
        while day < d(2027, 3, 31) {
            let tomorrow = day.tomorrow().unwrap();
            rt.advance(&mut a, tomorrow).unwrap();
            rt.roll(&mut b, &pending).unwrap();
            stored_a.extend(rt.take_postings(&mut a).unwrap());
            stored_b.extend(rt.take_postings(&mut b).unwrap());
            if day.day() == day.last_of_month().day() {
                rolled_month_ends += 1;
            }
            day = tomorrow;
            pending = rt.pending(&b).unwrap();
            for _ in 0..next(3) {
                let amount = Decimal::new(next(150_000) as i64 + 1, 2);
                let back = next(4).min(u64::try_from((day - start).get_days()).unwrap());
                let value = day
                    .checked_sub(jiff::Span::new().days(back as i64))
                    .unwrap();
                let (oa, ob) = if next(2) == 0 {
                    let tx = withdrawal(amount, day);
                    (rt.post(&mut a, &tx).unwrap(), rt.post(&mut b, &tx).unwrap())
                } else if value == day {
                    let tx = deposit(amount, day);
                    (rt.post(&mut a, &tx).unwrap(), rt.post(&mut b, &tx).unwrap())
                } else {
                    let tx = deposit(amount, value);
                    let ha: Vec<_> = stored_a
                        .iter()
                        .filter(|t| t.value_date >= value)
                        .cloned()
                        .collect();
                    let hb: Vec<_> = stored_b
                        .iter()
                        .filter(|t| t.value_date >= value)
                        .cloned()
                        .collect();
                    (
                        rt.post_back_valued(&mut a, &tx, &ha).unwrap(),
                        rt.post_back_valued(&mut b, &tx, &hb).unwrap(),
                    )
                };
                assert_eq!(oa, ob);
                pending = rt.pending(&b).unwrap();
                stored_a.extend(rt.take_postings(&mut a).unwrap());
                stored_b.extend(rt.take_postings(&mut b).unwrap());
            }
            assert_eq!(stored_a, stored_b, "postings on {day}");
            assert_eq!(
                rt.save_state(&a).unwrap(),
                rt.save_state(&b).unwrap(),
                "state on {day}"
            );
        }
    }
    assert_eq!(rolled_month_ends, 20 * 3);
}

#[test]
fn roll_refuses_a_stale_pending_day_end_and_leaves_the_account_unchanged() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(1500));
    let p = rt.pending(&acc).unwrap();
    rt.post(&mut acc, &deposit(dec!(100), d(2027, 1, 1)))
        .unwrap();
    rt.take_postings(&mut acc).unwrap();
    let before = rt.save_state(&acc).unwrap();
    let e = rt.roll(&mut acc, &p).unwrap_err();
    assert_eq!(
        e,
        Error::StalePending {
            business_date: d(2027, 1, 1),
            reason: PendingStaleReason::AccountChanged,
        }
    );
    assert_eq!(
        e.message(),
        "the pending day-end for 2027-01-01 is stale: the account changed after it was computed"
    );
    assert_eq!(rt.save_state(&acc).unwrap(), before);
}

#[test]
fn roll_refuses_a_pending_day_end_for_another_day() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(1500));
    let p = rt.pending(&acc).unwrap();
    rt.advance(&mut acc, d(2027, 1, 2)).unwrap();
    rt.take_postings(&mut acc).unwrap();
    let before = rt.save_state(&acc).unwrap();
    let e = rt.roll(&mut acc, &p).unwrap_err();
    assert_eq!(
        e,
        Error::StalePending {
            business_date: d(2027, 1, 2),
            reason: PendingStaleReason::BusinessDateMismatch(d(2027, 1, 1)),
        }
    );
    assert_eq!(
        e.message(),
        "the pending day-end is for 2027-01-01, the business date is 2027-01-02"
    );
    assert_eq!(acc.business_date(), d(2027, 1, 2));
    assert_eq!(rt.save_state(&acc).unwrap(), before);
}

#[test]
fn roll_refuses_a_pending_day_end_whose_sequences_dont_add_up() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(1500));
    let mut p = rt.pending(&acc).unwrap();
    p.postings.clear(); // the accrual is missing, but next_sequence still counts it
    let before = rt.save_state(&acc).unwrap();
    let e = rt.roll(&mut acc, &p).unwrap_err();
    assert_eq!(
        e,
        Error::StalePending {
            business_date: d(2027, 1, 1),
            reason: PendingStaleReason::ShapeMismatch,
        }
    );
    assert_eq!(
        e.message(),
        "the pending day-end for 2027-01-01 doesn't match the account's product"
    );
    assert_eq!(acc.business_date(), d(2027, 1, 1));
    assert_eq!(rt.save_state(&acc).unwrap(), before);
}

#[test]
fn roll_refuses_a_pending_day_end_with_a_changed_sequence() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(1500));
    let mut p = rt.pending(&acc).unwrap();
    p.base_sequence += 1; // positions unchanged
    let before = rt.save_state(&acc).unwrap();
    let e = rt.roll(&mut acc, &p).unwrap_err();
    assert_eq!(
        e,
        Error::StalePending {
            business_date: d(2027, 1, 1),
            reason: PendingStaleReason::AccountChanged,
        }
    );
    assert_eq!(
        e.message(),
        "the pending day-end for 2027-01-01 is stale: the account changed after it was computed"
    );
    assert_eq!(rt.save_state(&acc).unwrap(), before);
}

#[test]
fn roll_refuses_a_pending_day_end_with_the_wrong_number_of_positions() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(1500));
    let before = rt.save_state(&acc).unwrap();
    let msg = "the pending day-end for 2027-01-01 doesn't match the account's product";
    let mut p = rt.pending(&acc).unwrap();
    p.positions.pop();
    let e = rt.roll(&mut acc, &p).unwrap_err();
    assert_eq!(
        e,
        Error::StalePending {
            business_date: d(2027, 1, 1),
            reason: PendingStaleReason::ShapeMismatch,
        }
    );
    assert_eq!(e.message(), msg);
    assert_eq!(rt.save_state(&acc).unwrap(), before);
    let mut p = rt.pending(&acc).unwrap();
    p.snapshot.push(Decimal::ZERO);
    let e = rt.roll(&mut acc, &p).unwrap_err();
    assert_eq!(
        e,
        Error::StalePending {
            business_date: d(2027, 1, 1),
            reason: PendingStaleReason::ShapeMismatch,
        }
    );
    assert_eq!(e.message(), msg);
    assert_eq!(rt.save_state(&acc).unwrap(), before);
}

#[test]
fn roll_refuses_a_pending_day_end_from_another_product_version() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(1500));
    let before = rt.save_state(&acc).unwrap();
    let msg = "the pending day-end for 2027-01-01 was computed under another product version";
    let mut p = rt.pending(&acc).unwrap();
    p.product_version += 1;
    let e = rt.roll(&mut acc, &p).unwrap_err();
    assert_eq!(
        e,
        Error::StalePending {
            business_date: d(2027, 1, 1),
            reason: PendingStaleReason::ProductChanged,
        }
    );
    assert_eq!(e.message(), msg);
    assert_eq!(rt.save_state(&acc).unwrap(), before);
    let mut p = rt.pending(&acc).unwrap();
    p.product_shape ^= 1;
    let e = rt.roll(&mut acc, &p).unwrap_err();
    assert_eq!(
        e,
        Error::StalePending {
            business_date: d(2027, 1, 1),
            reason: PendingStaleReason::ProductChanged,
        }
    );
    assert_eq!(e.message(), msg);
    assert_eq!(rt.save_state(&acc).unwrap(), before);
}

#[test]
fn a_pending_day_end_survives_storage_as_json() {
    let rt = runtime();
    let mut a = january(&rt, dec!(1500));
    let mut b = a.clone();
    let p = rt.pending(&a).unwrap();
    let stored: Pending = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    assert_eq!(stored, p);
    assert_eq!(
        serde_json::to_string(&stored).unwrap(),
        serde_json::to_string(&p).unwrap()
    );
    rt.roll(&mut a, &p).unwrap();
    rt.roll(&mut b, &stored).unwrap();
    assert_eq!(
        rt.take_postings(&mut a).unwrap(),
        rt.take_postings(&mut b).unwrap()
    );
    assert_eq!(rt.save_state(&a).unwrap(), rt.save_state(&b).unwrap());
}
