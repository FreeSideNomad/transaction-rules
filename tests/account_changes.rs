mod common;
use common::rules::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn by_type(rt: &AccountTypeRuntime, ts: &[Transaction], name: &str) -> Vec<(Date, Decimal, bool)> {
    ts.iter()
        .filter(|t| rt.product().transaction_type_name(t.transaction_type) == Some(name))
        .map(|t| (t.value_date, t.amount, t.adjustment))
        .collect()
}
fn deposit(amount: Decimal, day: Date) -> ExternalTransaction {
    ExternalTransaction {
        transaction_type: "deposit".into(),
        amount,
        value_date: day,
    }
}
/// Opened 1 Jan 2027 with 1,000.00; advanced to `to`; returns the account and every posting so far.
fn setup(rt: &AccountTypeRuntime, to: Date) -> (Account, Vec<Transaction>) {
    let mut acc = rt
        .open_live(OpenParams {
            start_date: Some(d(2027, 1, 1)),
            ..Default::default()
        })
        .unwrap();
    rt.post(&mut acc, &deposit(dec!(1000), d(2027, 1, 1)))
        .unwrap();
    rt.advance(&mut acc, to).unwrap();
    let stored = rt.take_postings(&mut acc);
    (acc, stored)
}
fn since(ts: &[Transaction], from: Date) -> Vec<Transaction> {
    ts.iter()
        .filter(|t| t.value_date >= from)
        .cloned()
        .collect()
}

#[test]
fn back_dated_waiver_of_a_frozen_fee_changes_nothing_stored() {
    // example 2
    let rt = AccountTypeRuntime::new(fee_test_product(true)).unwrap();
    let (mut acc, stored) = setup(&rt, d(2027, 2, 3));
    let w = rule(
        "w",
        d(2027, 1, 25),
        None,
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Attach(w)],
        &since(&stored, d(2027, 1, 25)),
    )
    .unwrap();
    assert!(rt.take_postings(&mut acc).is_empty()); // no adjustment for fee or accrual
}

#[test]
fn back_dated_waiver_of_a_non_frozen_fee_adjusts() {
    // example 3
    let rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let (mut acc, stored) = setup(&rt, d(2027, 2, 3));
    let w = rule(
        "w",
        d(2027, 1, 25),
        None,
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Attach(w)],
        &since(&stored, d(2027, 1, 25)),
    )
    .unwrap();
    let out = rt.take_postings(&mut acc);
    assert_eq!(
        by_type(&rt, &out, "monthly_fee"),
        vec![(d(2027, 1, 31), dec!(-5), true)]
    );
    assert_eq!(
        by_type(&rt, &out, "accrual"),
        vec![
            (d(2027, 2, 1), dec!(0.0005), true),
            (d(2027, 2, 2), dec!(0.0005), true)
        ]
    );
    assert!(out.iter().all(|t| t.parent.is_none()));
}

#[test]
fn standing_order_supersede_in_one_batch() {
    // example 4
    let rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let (mut acc, _) = setup(&rt, d(2027, 3, 10));
    let sched = ScheduleType::new(
        "so-1",
        Frequency::Monthly,
        EndType::NoEnd,
        "1",
        "date(2027, 3, 15)",
    );
    let so = |id: &str, from, to, amount: &str| {
        rule(
            id,
            from,
            to,
            RuleAction::Add(scheduled(
                "so-1",
                "account:so-1",
                Timing::StartOfDay,
                "standing_order_out",
                amount,
            )),
        )
    };
    let s1 = rule(
        "s",
        d(2027, 3, 15),
        None,
        RuleAction::Add(RuleBody::Schedule {
            definition: sched,
            evaluated: None,
        }),
    );
    rt.apply_changes(
        &mut acc,
        &[
            AccountChange::Attach(s1),
            AccountChange::Attach(so(
                "v1",
                d(2027, 3, 15),
                None,
                "min(250, max(0, account.balance))",
            )),
        ],
        &[],
    )
    .unwrap();
    rt.advance(&mut acc, d(2027, 5, 10)).unwrap();
    let out = rt.take_postings(&mut acc);
    assert_eq!(
        by_type(&rt, &out, "standing_order_out"),
        vec![
            (d(2027, 3, 15), dec!(250), false),
            (d(2027, 4, 15), dec!(250), false)
        ]
    );
    rt.apply_changes(
        &mut acc,
        &[
            AccountChange::Close {
                id: "v1".into(),
                effective_to: d(2027, 5, 15),
            },
            AccountChange::Attach(so(
                "v2",
                d(2027, 5, 15),
                None,
                "min(300, max(0, account.balance))",
            )),
        ],
        &[],
    )
    .unwrap();
    rt.advance(&mut acc, d(2027, 5, 16)).unwrap();
    assert_eq!(
        by_type(&rt, &rt.take_postings(&mut acc), "standing_order_out"),
        vec![(d(2027, 5, 15), dec!(300), false)]
    );
}

#[test]
fn a_capped_standing_order_never_overdraws() {
    // example 4, last sentence; R6.2
    let rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let (mut acc, _) = setup(&rt, d(2027, 3, 10));
    let sched = ScheduleType::new(
        "so-1",
        Frequency::Monthly,
        EndType::NoEnd,
        "1",
        "date(2027, 3, 15)",
    );
    rt.apply_changes(
        &mut acc,
        &[
            AccountChange::Attach(rule(
                "s",
                d(2027, 3, 15),
                None,
                RuleAction::Add(RuleBody::Schedule {
                    definition: sched,
                    evaluated: None,
                }),
            )),
            AccountChange::Attach(rule(
                "v",
                d(2027, 3, 15),
                None,
                RuleAction::Add(scheduled(
                    "so-1",
                    "account:so-1",
                    Timing::StartOfDay,
                    "standing_order_out",
                    "min(600, max(0, account.balance))",
                )),
            )),
        ],
        &[],
    )
    .unwrap();
    rt.advance(&mut acc, d(2027, 4, 16)).unwrap();
    let so = by_type(&rt, &rt.take_postings(&mut acc), "standing_order_out");
    assert_eq!(
        so,
        vec![
            (d(2027, 3, 15), dec!(600), false),
            (d(2027, 4, 15), dec!(385), false)
        ]
    );
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(0));
}

#[test]
fn a_change_on_the_open_day_applies_from_now_on() {
    // example 5, R5.3
    let rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let (mut acc, _) = setup(&rt, d(2027, 3, 10));
    let sched = ScheduleType::new(
        "so-1",
        Frequency::Monthly,
        EndType::NoEnd,
        "1",
        "date(2027, 3, 15)",
    );
    rt.apply_changes(
        &mut acc,
        &[
            AccountChange::Attach(rule(
                "s",
                d(2027, 3, 15),
                None,
                RuleAction::Add(RuleBody::Schedule {
                    definition: sched,
                    evaluated: None,
                }),
            )),
            AccountChange::Attach(rule(
                "v1",
                d(2027, 3, 15),
                None,
                RuleAction::Add(scheduled(
                    "so-1",
                    "account:so-1",
                    Timing::StartOfDay,
                    "standing_order_out",
                    "250",
                )),
            )),
        ],
        &[],
    )
    .unwrap();
    rt.advance(&mut acc, d(2027, 3, 15)).unwrap();
    rt.take_postings(&mut acc); // 250.00 posted at start of day
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Close {
            id: "v1".into(),
            effective_to: d(2027, 3, 15),
        }],
        &[],
    )
    .unwrap();
    assert!(rt.take_postings(&mut acc).is_empty());
    rt.advance(&mut acc, d(2027, 4, 16)).unwrap();
    assert!(by_type(&rt, &rt.take_postings(&mut acc), "standing_order_out").is_empty());
}

#[test]
fn sweep_trigger_posts_and_constraints_run_after_both() {
    // example 6
    let mut product = fee_test_product(false);
    product.add_constraint("swept", "account.balance <= 10000", "sweep_required");
    let rt = AccountTypeRuntime::new(product).unwrap();
    let (mut acc, _) = setup(&rt, d(2027, 1, 5));
    let sweep = rule(
        "sw",
        d(2027, 1, 5),
        None,
        RuleAction::Add(trigger(
            "sweep-1",
            "deposit",
            "sweep_out",
            "max(account.balance - 10000, 0)",
        )),
    );
    rt.apply_changes(&mut acc, &[AccountChange::Attach(sweep)], &[])
        .unwrap();
    assert_eq!(
        rt.post(&mut acc, &deposit(dec!(12000), d(2027, 1, 5)))
            .unwrap(),
        PostOutcome::Posted
    );
    let out = rt.take_postings(&mut acc);
    assert_eq!(
        by_type(&rt, &out, "sweep_out"),
        vec![(d(2027, 1, 5), dec!(3000), false)]
    );
    assert_eq!(
        by_type(&rt, &out, "deposit"),
        vec![(d(2027, 1, 5), dec!(12000), false)]
    );
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(10000));
}

#[test]
fn a_failed_batch_leaves_the_account_byte_identical() {
    // example 9
    let rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let (mut acc, _) = setup(&rt, d(2027, 2, 3));
    let before = serde_json::to_string(&rt.save_state(&acc).unwrap()).unwrap();
    let ok = rule(
        "a",
        d(2027, 3, 1),
        None,
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    let bad = rule(
        "b",
        d(2027, 4, 1),
        None,
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    assert!(
        rt.apply_changes(
            &mut acc,
            &[AccountChange::Attach(ok), AccountChange::Attach(bad)],
            &[]
        )
        .is_err()
    );
    assert_eq!(
        serde_json::to_string(&rt.save_state(&acc).unwrap()).unwrap(),
        before
    );
}

#[test]
fn a_change_is_never_rejected_by_a_constraint() {
    // R5.6
    let rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let (mut acc, stored) = setup(&rt, d(2027, 2, 3));
    // a back-dated charge that would overdraw is still recorded
    let charge = rule(
        "c",
        d(2027, 1, 31),
        None,
        RuleAction::Replace(scheduled(
            "monthly_fee",
            "month_end",
            Timing::EndOfDay,
            "monthly_fee",
            "5000",
        )),
    );
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Attach(charge)],
        &since(&stored, d(2027, 1, 31)),
    )
    .unwrap();
    assert!(rt.position(&acc, "balance").unwrap() < dec!(0));
}

#[test]
fn back_dated_change_outside_the_window_is_refused() {
    let rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let (mut acc, _) = setup(&rt, d(2027, 3, 15));
    let w = rule(
        "w",
        d(2027, 1, 2),
        None,
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    let e = rt
        .apply_changes(&mut acc, &[AccountChange::Attach(w)], &[])
        .unwrap_err();
    assert_eq!(
        e.message(),
        "value date 2027-01-02 is more than 40 days before the open day 2027-03-15"
    );
}

#[test]
fn back_dated_replacement_reposts_the_frozen_fee_once_at_its_slot() {
    let rt = AccountTypeRuntime::new(fee_test_product(true)).unwrap();
    let (mut acc, stored) = setup(&rt, d(2027, 2, 3));
    let replacement = rule(
        "fee-v2",
        d(2027, 1, 25),
        None,
        RuleAction::Replace(scheduled(
            "monthly_fee",
            "daily",
            Timing::EndOfDay,
            "monthly_fee",
            "8",
        )),
    );
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Attach(replacement)],
        &since(&stored, d(2027, 1, 25)),
    )
    .unwrap();
    assert!(rt.take_postings(&mut acc).is_empty());
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(995));
    rt.advance(&mut acc, d(2027, 2, 4)).unwrap();
    assert_eq!(
        by_type(&rt, &rt.take_postings(&mut acc), "monthly_fee"),
        vec![(d(2027, 2, 3), dec!(8), false)]
    );
}

#[test]
fn replaying_a_frozen_external_keeps_its_stored_trigger_children() {
    let mut product = fee_test_product(true);
    product
        .transaction_types
        .iter_mut()
        .find(|t| t.name == "deposit")
        .unwrap()
        .frozen();
    product.add_trigger_transaction("deposit_fee", "deposit", "monthly_fee", "5");
    let rt = AccountTypeRuntime::new(product).unwrap();
    let (mut acc, stored) = setup(&rt, d(2027, 1, 3));
    let waiver = rule(
        "w",
        d(2027, 1, 1),
        None,
        suppress(RuleKind::Trigger, "deposit_fee"),
    );
    rt.apply_changes(&mut acc, &[AccountChange::Attach(waiver)], &stored)
        .unwrap();
    assert!(rt.take_postings(&mut acc).is_empty());
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(995));
    assert_eq!(rt.position(&acc, "accrued").unwrap(), dec!(0.199));
}

#[test]
fn dated_changes_use_the_earliest_day_and_rebuild_product_schedule_segments() {
    let mut product = fee_test_product(false);
    product.add_date_type("fee_start");
    product.add_property_type("fee_amount");
    product.schedule_types[1].start_date_expression = "account.fee_start".into();
    product.scheduled_transactions[1].amount_expression = "account.fee_amount".into();
    let rt = AccountTypeRuntime::new(product).unwrap();
    let mut acc = rt
        .open_live(OpenParams {
            start_date: Some(d(2027, 1, 1)),
            dates: vec![("fee_start".into(), d(2027, 1, 1).into())],
            properties: vec![("fee_amount".into(), dec!(5).into())],
            ..Default::default()
        })
        .unwrap();
    rt.post(&mut acc, &deposit(dec!(1000), d(2027, 1, 1)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 3, 3)).unwrap();
    let stored = rt.take_postings(&mut acc);
    let from = d(2027, 1, 31);
    rt.apply_changes(
        &mut acc,
        &[
            AccountChange::Date {
                name: "fee_start".into(),
                from: d(2027, 2, 1),
                value: d(2027, 3, 1),
            },
            AccountChange::Property {
                name: "fee_amount".into(),
                from,
                value: dec!(7),
            },
        ],
        &since(&stored, from),
    )
    .unwrap();
    assert_eq!(
        by_type(&rt, &rt.take_postings(&mut acc), "monthly_fee"),
        vec![
            (d(2027, 1, 31), dec!(2), true),
            (d(2027, 2, 28), dec!(-5), true),
        ]
    );
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(993));
}

#[test]
fn untaken_postings_block_forward_changes() {
    let rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let (mut acc, _) = setup(&rt, d(2027, 1, 5));
    rt.post(&mut acc, &deposit(dec!(20), d(2027, 1, 5)))
        .unwrap();
    let waiver = rule(
        "w",
        d(2027, 1, 6),
        None,
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    let err = rt
        .apply_changes(&mut acc, &[AccountChange::Attach(waiver)], &[])
        .unwrap_err();
    assert_eq!(
        err.message(),
        "take the postings of earlier calls before apply_changes"
    );
    assert!(rt.rules(&acc).is_empty());
    assert_eq!(
        by_type(&rt, &rt.take_postings(&mut acc), "deposit"),
        vec![(d(2027, 1, 5), dec!(20), false)]
    );
}

#[test]
fn a_replay_formula_error_leaves_the_account_unchanged() {
    let rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let (mut acc, stored) = setup(&rt, d(2027, 2, 3));
    let before = serde_json::to_string(&acc).unwrap();
    let from = d(2027, 1, 31);
    let bad = rule(
        "bad",
        from,
        None,
        RuleAction::Replace(scheduled(
            "monthly_fee",
            "month_end",
            Timing::EndOfDay,
            "monthly_fee",
            "1 / (account.balance - 1000)",
        )),
    );
    let err = rt
        .apply_changes(
            &mut acc,
            &[AccountChange::Attach(bad)],
            &since(&stored, from),
        )
        .unwrap_err();
    assert!(
        err.message()
            .contains("error calculating monthly_fee on 2027-01-31")
    );
    assert_eq!(serde_json::to_string(&acc).unwrap(), before);
    assert!(rt.take_postings(&mut acc).is_empty());
}
