//! A re-run accepts exactly the postings that the account issued, and no other history.
mod common;
use common::deposit::d;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn ext(name: &str, amount: Decimal, value_date: Date) -> ExternalTransaction {
    ExternalTransaction {
        transaction_type: name.into(),
        amount,
        value_date,
        detail: None,
    }
}

/// Savings at 0.01% a day, end of day. Nothing ever posts `write_off`, which sets the balance.
fn savings() -> AccountType {
    let mut p = AccountType::new("savings");
    p.max_back_value_days = 5;
    for name in ["balance", "accrued", "fees"] {
        p.add_position_type(name);
    }
    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("withdrawal", false).debit("balance");
    p.add_transaction_type("fee", false).debit("balance");
    p.add_transaction_type("accrual", true).credit("accrued");
    p.add_transaction_type("write_off", false).set("balance");
    p.add_trigger_transaction("fee", "withdrawal", "fee", "1");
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
        "account.balance * 0.0001",
    );
    p
}

fn runtime() -> AccountTypeRuntime {
    AccountTypeRuntime::new(savings()).unwrap()
}

/// On 5 January: 0 deposit 100 and 1 accrual (1 Jan), 2 deposit 1000 and 3 accrual (2 Jan),
/// 4 withdrawal 1000, 5 its fee and 6 accrual (3 Jan), 7 accrual (4 Jan).
fn account(rt: &AccountTypeRuntime) -> (LiveAccount, Vec<Transaction>) {
    let mut acc = rt.open_live(OpenParams::new(d(2027, 1, 1))).unwrap();
    for (day, name, amount) in [
        (1, "deposit", dec!(100)),
        (2, "deposit", dec!(1000)),
        (3, "withdrawal", dec!(1000)),
    ] {
        let date = d(2027, 1, day);
        rt.advance(&mut acc, date).unwrap();
        rt.post(&mut acc, &ext(name, amount, date)).unwrap();
    }
    rt.advance(&mut acc, d(2027, 1, 5)).unwrap();
    let stored = rt.take_postings(&mut acc).unwrap();
    assert_eq!(stored.len(), 8);
    (acc, stored)
}

/// Post 1.00 back-dated to `day` January.
fn back_value(
    rt: &AccountTypeRuntime,
    acc: &mut LiveAccount,
    day: i8,
    history: &[Transaction],
) -> Result<PostOutcome, Error> {
    rt.post_back_valued(acc, &ext("deposit", dec!(1), d(2027, 1, day)), history)
}

/// The history is refused with a message that starts as given, and the account is unchanged.
fn refused(rt: &AccountTypeRuntime, acc: &LiveAccount, history: &[Transaction], reason: &str) {
    let mut copy = acc.clone();
    let e = back_value(rt, &mut copy, 1, history).unwrap_err();
    assert!(matches!(e, Error::InvalidParams(_)));
    let start = format!("the history is not what was issued for value date 2027-01-{reason}. Pass");
    assert!(e.message().starts_with(&start), "{e}");
    let json = |acc| serde_json::to_string(acc).unwrap();
    assert_eq!(json(&copy), json(acc));
}

#[test]
fn a_missing_posting_is_seen_though_a_type_sets_the_position() {
    let rt = runtime();
    let (acc, mut stored) = account(&rt);
    stored.remove(2);
    let reason = "02: 2 postings were issued and it has 1 (1 missing)";
    refused(&rt, &acc, &stored, reason);
}

#[test]
fn missing_postings_that_cancel_out_are_seen() {
    let rt = runtime();
    let (acc, mut stored) = account(&rt);
    // the deposit of 1000, its withdrawal and the fee
    stored.retain(|t| ![2, 4, 5].contains(&t.sequence));
    refused(
        &rt,
        &acc,
        &stored,
        "02: 2 postings were issued and it has 1 (1 missing)",
    );
    refused(
        &rt,
        &acc,
        &[],
        "01: 2 postings were issued and it has 0 (2 missing)",
    );
}

#[test]
fn a_posting_too_many_is_seen() {
    let rt = runtime();
    let (acc, mut stored) = account(&rt);
    stored.push(stored[7].clone());
    refused(
        &rt,
        &acc,
        &stored,
        "04: 1 postings were issued and it has 2 (1 too many)",
    );
    stored[8].value_date = d(2027, 1, 5); // nothing was issued for it
    refused(
        &rt,
        &acc,
        &stored,
        "05: 0 postings were issued and it has 1 (1 too many)",
    );
}

#[test]
fn the_smallest_amount_counts() {
    let mut p = AccountType::new("coin");
    p.max_back_value_days = 5;
    p.add_position_type("balance");
    p.add_transaction_type("deposit", true).credit("balance");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let start = d(2027, 1, 1);
    let mut acc = rt.open_live(OpenParams::new(start)).unwrap();
    rt.post(&mut acc, &ext("deposit", dec!(0.00000001), start))
        .unwrap();
    rt.take_postings(&mut acc).unwrap();
    rt.advance(&mut acc, d(2027, 1, 2)).unwrap();
    refused(
        &rt,
        &acc,
        &[],
        "01: 1 postings were issued and it has 0 (1 missing)",
    );
}

#[test]
fn every_field_that_matters_is_compared() {
    let rt = runtime();
    let (acc, stored) = account(&rt);
    let edits: [fn(&mut Transaction); 10] = [
        |t| t.sequence = 100,
        |t| t.transaction_type = 0,
        |t| t.amount = dec!(1.0000000001),
        |t| t.amount = dec!(-1),
        |t| t.amount = dec!(10),
        |t| t.action_date = d(2027, 1, 4),
        |t| t.system_generated = false,
        |t| t.adjustment = true,
        |t| t.parent = None,
        |t| t.reverses = Some(4),
    ];
    for (n, edit) in edits.into_iter().enumerate() {
        let mut history = stored.clone();
        edit(&mut history[5]); // the fee of 1 on 3 January
        assert_ne!(history, stored, "{n}");
        let reason = "03: 3 postings were issued and it has 3 (at least one changed)";
        refused(&rt, &acc, &history, reason);
    }
    let mut early = stored;
    early[2].value_date = d(2027, 1, 1);
    refused(
        &rt,
        &acc,
        &early,
        "01: 2 postings were issued and it has 3 (1 too many)",
    );
}

/// Two changes on one day do not hide each other, such as two amounts exchanged.
#[test]
fn exchanged_amounts_are_seen() {
    let rt = runtime();
    let (acc, mut stored) = account(&rt);
    (stored[4].amount, stored[5].amount) = (stored[5].amount, stored[4].amount);
    let reason = "03: 3 postings were issued and it has 3 (at least one changed)";
    refused(&rt, &acc, &stored, reason);
}

#[test]
fn order_trailing_zeros_and_positions_after_do_not_matter() {
    let rt = runtime();
    let (mut acc, mut stored) = account(&rt);
    stored.reverse();
    for t in &mut stored {
        t.amount.rescale(12);
        t.positions_after = Default::default();
    }
    assert_eq!(
        back_value(&rt, &mut acc, 1, &stored).unwrap(),
        PostOutcome::Posted
    );
}

/// A seventh keeps all its digits, so a sum of several depends on the order they are added in.
#[test]
fn the_order_does_not_change_the_smallest_digit_of_an_adjustment() {
    let mut p = AccountType::new("points");
    p.max_back_value_days = 5;
    p.add_position_type("balance");
    p.add_position_type("points");
    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("reward", true).credit("points");
    p.add_trigger_transaction("reward", "deposit", "reward", "transaction.amount / 7");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let mut acc = rt.open_live(OpenParams::new(d(2027, 1, 1))).unwrap();
    for amount in [dec!(1), dec!(10), dec!(100), dec!(55)] {
        rt.post(&mut acc, &ext("deposit", amount, d(2027, 1, 1)))
            .unwrap();
    }
    rt.advance(&mut acc, d(2027, 1, 3)).unwrap();
    let stored = rt.take_postings(&mut acc).unwrap();
    let reversed: Vec<Transaction> = stored.iter().rev().cloned().collect();
    let issued = |history: &[Transaction]| {
        let mut acc = acc.clone();
        back_value(&rt, &mut acc, 1, history).unwrap();
        rt.take_postings(&mut acc).unwrap()
    };
    assert_eq!(issued(&stored), issued(&reversed));
}

/// Whatever issues postings, the full history is accepted afterwards, and one without its last
/// posting is not.
#[test]
fn everything_issued_is_remembered() {
    let rt = runtime();
    let (mut acc, mut stored) = account(&rt);
    let check = |acc: &mut LiveAccount, stored: &mut Vec<Transaction>, step: &str| {
        let taken = rt.take_postings(acc).unwrap();
        assert!(!taken.is_empty(), "{step}");
        stored.extend(taken);
        let earliest = d(2027, 1, 2);
        let mut history: Vec<_> = stored.clone();
        history.retain(|t| t.value_date >= earliest);
        let mut copy = acc.clone();
        back_value(&rt, &mut copy, 2, &history).unwrap_or_else(|e| panic!("{step}: {e}"));
        history.pop();
        let e = back_value(&rt, &mut acc.clone(), 2, &history).unwrap_err();
        assert!(e.message().contains("1 missing"), "{step}: {e}");
    };

    back_value(&rt, &mut acc, 3, &stored[4..]).unwrap();
    check(&mut acc, &mut stored, "back-valued posting and adjustments");
    let since = |stored: &[Transaction], day| -> Vec<Transaction> {
        let v = d(2027, 1, day);
        let kept = stored.iter().filter(|t| t.value_date >= v);
        kept.cloned().collect()
    };
    rt.reverse(&mut acc, 4, &since(&stored, 3)).unwrap();
    check(&mut acc, &mut stored, "reversal");

    let today = ext("withdrawal", dec!(10), d(2027, 1, 5));
    rt.post(&mut acc, &today).unwrap();
    check(&mut acc, &mut stored, "posting with a trigger");

    let day_end = rt.pending(&acc).unwrap();
    rt.roll(&mut acc, &day_end).unwrap();
    check(&mut acc, &mut stored, "pending and roll");

    let state = serde_json::to_string(&rt.save_state(&acc).unwrap()).unwrap();
    acc = rt
        .load_state(serde_json::from_str(&state).unwrap())
        .unwrap();
    rt.advance(&mut acc, d(2027, 1, 7)).unwrap();
    check(&mut acc, &mut stored, "day-end after loading a state");

    let json = serde_json::to_string(&acc).unwrap();
    acc = rt
        .reopen_live(serde_json::from_str(&json).unwrap())
        .unwrap();
    let rule = AccountChange::Attach(AccountRule {
        id: "bonus".into(),
        effective_from: d(2027, 1, 6),
        effective_to: None,
        recorded_on: d(2027, 1, 7),
        action: RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
            name: "bonus".into(),
            schedule: "daily".into(),
            timing: Timing::EndOfDay,
            transaction_type: "deposit".into(),
            amount_expression: "5".into(),
        })),
    });
    let history = since(&stored, 6);
    rt.apply_changes(&mut acc, &[rule], &history).unwrap();
    check(&mut acc, &mut stored, "back-dated change");
}

/// A posting that is rejected or fails was not issued.
#[test]
fn what_is_not_issued_is_not_remembered() {
    let mut p = savings();
    p.add_constraint("covered", "account.balance >= 0", "insufficient_funds");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let (acc, stored) = account(&rt);
    let mut copy = acc.clone();
    let too_much = ext("withdrawal", dec!(5000), d(2027, 1, 5));
    let outcome = rt.post(&mut copy, &too_much).unwrap();
    assert!(matches!(outcome, PostOutcome::Rejected { .. }));
    let too_much = ext("withdrawal", dec!(5000), d(2027, 1, 1));
    let outcome = rt.post_back_valued(&mut copy, &too_much, &stored).unwrap();
    assert!(matches!(outcome, PostOutcome::Rejected { .. }));
    let json = |acc| serde_json::to_string(acc).unwrap();
    assert_eq!(json(&copy), json(&acc));
}

/// Only the days that can be run again are remembered, whether passed one at a time or at once.
#[test]
fn only_the_window_is_kept() {
    let rt = runtime();
    let (acc, _) = account(&rt);
    let issued = |mut acc: LiveAccount, days: &[i8]| {
        for &day in days {
            rt.advance(&mut acc, d(2027, 1, day)).unwrap();
        }
        rt.take_postings(&mut acc).unwrap();
        rt.save_state(&acc).unwrap().issued
    };
    let at_once = issued(acc.clone(), &[20]);
    assert_eq!(at_once, issued(acc, &[6, 7, 13, 20]));
    // five day-ends of one accrual; nothing yet on the business date
    let days: Vec<_> = at_once.iter().map(|i| (i.value_date, i.count)).collect();
    assert_eq!(days, [15, 16, 17, 18, 19].map(|day| (d(2027, 1, day), 1)));
}

/// A posting is added to its day by a search that needs the order.
#[test]
fn an_issued_record_out_of_order_is_refused() {
    let rt = runtime();
    let (acc, _) = account(&rt);
    let state = rt.save_state(&acc).unwrap();
    for twice in [false, true] {
        let mut bad = state.clone();
        if twice {
            bad.issued[1] = bad.issued[0];
        } else {
            bad.issued.swap(0, 1);
        }
        let e = rt.load_state(bad).unwrap_err();
        assert!(matches!(e, Error::AccountMismatch(_)));
        let reason = "issued postings are not in strictly increasing date order";
        assert!(e.message().contains(reason), "{e}");
    }
}

// ---- product versions ----------------------------------------------------------------------

/// Version 2 credits the fee to a position too, or takes it from no position.
#[test]
fn days_posted_under_other_position_rules_cannot_be_run_again() {
    let v1 = runtime();
    let (acc, mut stored) = account(&v1);
    let state = v1.save_state(&acc).unwrap();
    let edits: [fn(&mut TransactionType); 3] = [
        |fee| {
            fee.credit("fees");
        },
        |fee| fee.rules[0].0 = Op::Credit,
        |fee| fee.rules[0].1 = "fees".into(),
    ];
    let mut upgraded = Vec::new();
    for edit in edits {
        let mut p = savings();
        edit(&mut p.transaction_types[2]);
        p.version = 1;
        p.compatible_versions = vec![0];
        let v2 = AccountTypeRuntime::new(p).unwrap();
        let acc = v2.load_state(state.clone()).unwrap();
        for result in [
            back_value(&v2, &mut acc.clone(), 1, &stored).map(|_| ()),
            v2.reverse(&mut acc.clone(), 0, &stored),
        ] {
            let e = result.unwrap_err();
            assert!(matches!(e, Error::AccountMismatch(_)));
            let start = "2027-01-03 cannot be run again: it was posted under an earlier version";
            assert!(e.message().starts_with(start), "{e}");
        }
        // 4 January has no fee
        back_value(&v2, &mut acc.clone(), 4, &stored[7..]).unwrap();
        // a wrong history is still the host's mistake
        refused(
            &v2,
            &acc,
            &stored[1..],
            "01: 2 postings were issued and it has 1 (1 missing)",
        );
        upgraded.push((v2, acc));
    }

    // days posted under version 2 can be run again
    let (v2, mut acc) = upgraded.remove(0);
    let today = ext("withdrawal", dec!(10), d(2027, 1, 5));
    v2.post(&mut acc, &today).unwrap();
    v2.advance(&mut acc, d(2027, 1, 6)).unwrap();
    stored.extend(v2.take_postings(&mut acc).unwrap());
    let fees = v2.position(&acc, "fees").unwrap();
    assert_eq!(fees, dec!(1));
    v2.reverse(&mut acc, 8, &stored[8..]).unwrap();
    assert_eq!(v2.position(&acc, "fees").unwrap(), dec!(0));
}
