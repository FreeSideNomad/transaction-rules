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
        detail: None,
    }
}
/// Opened 1 Jan 2027 with 1,000.00; advanced to `to`; returns the account and every posting so far.
fn setup(rt: &AccountTypeRuntime, to: Date) -> (LiveAccount, Vec<Transaction>) {
    let mut acc = rt
        .open_live(OpenParams {
            start_date: Some(d(2027, 1, 1)),
            ..Default::default()
        })
        .unwrap();
    rt.post(&mut acc, &deposit(dec!(1000), d(2027, 1, 1)))
        .unwrap();
    rt.advance(&mut acc, to).unwrap();
    let stored = rt.take_postings(&mut acc).unwrap();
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
    assert!(rt.take_postings(&mut acc).unwrap().is_empty()); // no adjustment for fee or accrual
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
    let out = rt.take_postings(&mut acc).unwrap();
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
    let out = rt.take_postings(&mut acc).unwrap();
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
        by_type(
            &rt,
            &rt.take_postings(&mut acc).unwrap(),
            "standing_order_out"
        ),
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
    let so = by_type(
        &rt,
        &rt.take_postings(&mut acc).unwrap(),
        "standing_order_out",
    );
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
fn a_change_on_the_business_date_applies_from_now_on() {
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
    rt.take_postings(&mut acc).unwrap(); // 250.00 posted at start of day
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Close {
            id: "v1".into(),
            effective_to: d(2027, 3, 15),
        }],
        &[],
    )
    .unwrap();
    assert!(rt.take_postings(&mut acc).unwrap().is_empty());
    rt.advance(&mut acc, d(2027, 4, 16)).unwrap();
    assert!(
        by_type(
            &rt,
            &rt.take_postings(&mut acc).unwrap(),
            "standing_order_out"
        )
        .is_empty()
    );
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
    let out = rt.take_postings(&mut acc).unwrap();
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
    assert!(matches!(
        rt.apply_changes(
            &mut acc,
            &[AccountChange::Attach(ok), AccountChange::Attach(bad)],
            &[]
        ),
        Err(Error::InvalidRule(_))
    ));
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
        e,
        Error::OutsideBackValueWindow {
            value_date: d(2027, 1, 2),
            earliest: d(2027, 2, 3),
        }
    );
    assert_eq!(
        e.message(),
        "value date 2027-01-02 is before the earliest back-valuation date 2027-02-03"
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
    assert!(rt.take_postings(&mut acc).unwrap().is_empty());
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(995));
    rt.advance(&mut acc, d(2027, 2, 4)).unwrap();
    assert_eq!(
        by_type(&rt, &rt.take_postings(&mut acc).unwrap(), "monthly_fee"),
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
    assert!(rt.take_postings(&mut acc).unwrap().is_empty());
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
    let stored = rt.take_postings(&mut acc).unwrap();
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
        by_type(&rt, &rt.take_postings(&mut acc).unwrap(), "monthly_fee"),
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
    assert_eq!(err, Error::UntakenPostings);
    assert_eq!(err.message(), "take the postings of earlier calls first");
    assert!(rt.rules(&acc).is_empty());
    assert_eq!(
        by_type(&rt, &rt.take_postings(&mut acc).unwrap(), "deposit"),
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
    assert!(matches!(err, Error::Formula(_)));
    assert!(
        err.message()
            .contains("error calculating monthly_fee on 2027-01-31")
    );
    assert_eq!(serde_json::to_string(&acc).unwrap(), before);
    assert!(rt.take_postings(&mut acc).unwrap().is_empty());
}

#[test]
fn a_forward_change_makes_pending_stale() {
    let rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let (mut acc, _) = setup(&rt, d(2027, 1, 30));
    let pending = rt.pending(&acc).unwrap();
    let waiver = rule(
        "w",
        d(2027, 1, 31),
        None,
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    rt.apply_changes(&mut acc, &[AccountChange::Attach(waiver)], &[])
        .unwrap();
    let err = rt.roll(&mut acc, &pending).unwrap_err();
    assert_eq!(
        err,
        Error::StalePending {
            business_date: d(2027, 1, 30),
            reason: PendingStaleReason::TermsChanged,
        }
    );
    assert_eq!(
        err.message(),
        "the pending day-end for 2027-01-30 was computed under other account rules"
    );
    let fresh = rt.pending(&acc).unwrap();
    rt.roll(&mut acc, &fresh).unwrap();
    rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
    assert!(by_type(&rt, &rt.take_postings(&mut acc).unwrap(), "monthly_fee").is_empty());
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(1000));
}

#[test]
fn rules_survive_save_and_load() {
    let rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let (mut acc, _) = setup(&rt, d(2027, 1, 30));
    let waiver = rule(
        "w",
        d(2027, 1, 31),
        None,
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    rt.apply_changes(&mut acc, &[AccountChange::Attach(waiver.clone())], &[])
        .unwrap();
    let json = serde_json::to_string(&rt.save_state(&acc).unwrap()).unwrap();
    let mut back = rt.load_state(serde_json::from_str(&json).unwrap()).unwrap();
    assert_eq!(rt.rules(&back), &[waiver]);
    rt.advance(&mut back, d(2027, 2, 1)).unwrap();
    assert_eq!(rt.position(&back, "balance").unwrap(), dec!(1000));
}

#[test]
fn a_product_that_removes_a_targeted_rule_fails_to_load_the_account() {
    let rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let (mut acc, _) = setup(&rt, d(2027, 1, 30));
    let from = d(2027, 2, 1);
    let waiver = rule(
        "w",
        from,
        None,
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    let add = rule(
        "a",
        from,
        None,
        RuleAction::Add(scheduled(
            "extra",
            "daily",
            Timing::EndOfDay,
            "monthly_fee",
            "0",
        )),
    );
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Attach(waiver), AccountChange::Attach(add)],
        &[],
    )
    .unwrap();
    let state = rt.save_state(&acc).unwrap();
    let mut product = fee_test_product(false);
    product
        .scheduled_transactions
        .retain(|s| s.name != "monthly_fee");
    product.add_scheduled_transaction("extra", "daily", Timing::EndOfDay, "monthly_fee", "0");
    let changed = AccountTypeRuntime::new(product).unwrap();
    let expected = "rule w: the product has no scheduled transaction 'monthly_fee'";
    let err = changed.check_rules(&state.rules, &[]).unwrap_err();
    assert!(matches!(err, Error::InvalidRule(_)));
    assert_eq!(err.message(), expected);
    let err = changed.load_state(state).unwrap_err();
    assert!(matches!(err, Error::InvalidRule(_)));
    assert_eq!(err.message(), expected);
    let stored_account = serde_json::from_str(&serde_json::to_string(&acc).unwrap()).unwrap();
    let err = changed.reopen_live(stored_account).unwrap_err();
    assert!(matches!(err, Error::InvalidRule(_)));
    assert_eq!(err.message(), expected);
}

#[test]
fn an_account_add_named_like_a_new_product_rule_still_loads() {
    let rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let (mut acc, _) = setup(&rt, d(2027, 1, 30));
    let from = d(2027, 2, 1);
    let add = rule(
        "a",
        from,
        None,
        RuleAction::Add(scheduled(
            "extra",
            "daily",
            Timing::EndOfDay,
            "monthly_fee",
            "2",
        )),
    );
    rt.apply_changes(&mut acc, &[AccountChange::Attach(add)], &[])
        .unwrap();
    let state = rt.save_state(&acc).unwrap();
    let mut product = fee_test_product(false);
    product.add_scheduled_transaction("extra", "daily", Timing::EndOfDay, "monthly_fee", "3");
    let changed = AccountTypeRuntime::new(product).unwrap();
    let mut loaded = changed.load_state(state).unwrap();
    changed
        .advance(&mut loaded, from.tomorrow().unwrap())
        .unwrap();
    assert_eq!(
        by_type(
            &changed,
            &changed.take_postings(&mut loaded).unwrap(),
            "monthly_fee"
        ),
        vec![
            (d(2027, 1, 30), dec!(3), false),
            (d(2027, 1, 31), dec!(5), false),
            (d(2027, 1, 31), dec!(3), false),
            (from, dec!(3), false),
            (from, dec!(2), false),
        ]
    );
}

#[test]
fn restored_dated_dates_rebuild_segments_without_changing_supplied_schedules() {
    let mut product = fee_test_product(false);
    product.add_date_type("fee_start");
    product.schedule_types[1].start_date_expression = "account.fee_start".into();
    let rt = AccountTypeRuntime::new(product).unwrap();
    let start = d(2027, 1, 1);
    let from = d(2027, 2, 1);
    for supply_schedule in [false, true] {
        let mut params = OpenParams {
            start_date: Some(start),
            dates: vec![("fee_start".into(), start.into())],
            ..Default::default()
        };
        if supply_schedule {
            params.schedules.push((
                "month_end".into(),
                Schedule::new(start, EndType::NoEnd, Frequency::Monthly, 1).with_day_of_month(31),
            ));
        }
        let mut acc = rt.open_live(params).unwrap();
        rt.take_postings(&mut acc).unwrap();
        let pending = rt.pending(&acc).unwrap();
        rt.apply_changes(
            &mut acc,
            &[AccountChange::Date {
                name: "fee_start".into(),
                from,
                value: d(2027, 3, 1),
            }],
            &[],
        )
        .unwrap();
        let mut loaded = rt.load_state(rt.save_state(&acc).unwrap()).unwrap();
        let err = rt.roll(&mut loaded, &pending).unwrap_err();
        assert_eq!(
            err,
            Error::StalePending {
                business_date: start,
                reason: PendingStaleReason::TermsChanged,
            }
        );
        assert!(err.message().contains("other account rules"));
        rt.advance(&mut loaded, d(2027, 3, 1)).unwrap();
        let expected = if supply_schedule {
            vec![
                (d(2027, 1, 31), dec!(5), false),
                (d(2027, 2, 28), dec!(5), false),
            ]
        } else {
            vec![(d(2027, 1, 31), dec!(5), false)]
        };
        assert_eq!(
            by_type(&rt, &rt.take_postings(&mut loaded).unwrap(), "monthly_fee"),
            expected
        );
    }
}

#[test]
fn terms_hash_normalises_decimals_and_ignores_recorded_on() {
    let mut product = fee_test_product(false);
    product.add_property_type("margin");
    product.add_property_type("cap");
    let rt = AccountTypeRuntime::new(product).unwrap();
    let start = d(2027, 1, 1);
    let from = d(2027, 2, 1);
    let mut acc = rt
        .open_live(OpenParams {
            start_date: Some(start),
            properties: vec![
                ("margin".into(), dec!(0.0730).into()),
                ("cap".into(), dec!(50.00).into()),
            ],
            rules: vec![rule(
                "rate",
                from,
                None,
                RuleAction::Add(rate("bonus", &[(dec!(0.00), dec!(1000.00), dec!(0.0730))])),
            )],
            ..Default::default()
        })
        .unwrap();
    rt.take_postings(&mut acc).unwrap();
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Property {
            name: "margin".into(),
            from,
            value: dec!(0.0100),
        }],
        &[],
    )
    .unwrap();
    let pending = rt.pending(&acc).unwrap();
    let mut state = rt.save_state(&acc).unwrap();
    state.properties[1] = dec!(50);
    state.dated_properties[0]
        .as_mut()
        .unwrap()
        .insert(from, dec!(0.01));
    state.rules[0].recorded_on = start;
    let RuleAction::Add(RuleBody::Rate { tiers, .. }) = &mut state.rules[0].action else {
        panic!("expected an added rate");
    };
    tiers[0].from = dec!(0);
    tiers[0].to = dec!(1000);
    tiers[0].rate = dec!(0.073);
    let mut loaded = rt.load_state(state.clone()).unwrap();
    rt.roll(&mut loaded, &pending).unwrap();

    state.dated_properties[0]
        .as_mut()
        .unwrap()
        .insert(from, dec!(0.02));
    let mut loaded = rt.load_state(state).unwrap();
    let err = rt.roll(&mut loaded, &pending).unwrap_err();
    assert_eq!(
        err,
        Error::StalePending {
            business_date: start,
            reason: PendingStaleReason::TermsChanged,
        }
    );
    assert!(err.message().contains("other account rules"));
}

#[test]
fn pending_is_refused_after_every_change_kind_and_kept_after_failed_batch() {
    let mut product = fee_test_product(false);
    product.add_property_type("margin");
    product.add_date_type("review");
    let rt = AccountTypeRuntime::new(product).unwrap();
    let start = d(2027, 1, 1);
    let mut acc = rt
        .open_live(OpenParams {
            start_date: Some(start),
            properties: vec![("margin".into(), dec!(0.01).into())],
            dates: vec![("review".into(), d(2027, 6, 1).into())],
            ..Default::default()
        })
        .unwrap();
    rt.take_postings(&mut acc).unwrap();

    // Failed batch must leave cached terms_hash untouched so earlier Pending still rolls.
    let before_fail = rt.pending(&acc).unwrap();
    assert!(matches!(
        rt.apply_changes(
            &mut acc,
            &[
                AccountChange::Attach(rule(
                    "w1",
                    d(2027, 2, 1),
                    None,
                    suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
                )),
                AccountChange::Close {
                    id: "missing".into(),
                    effective_to: d(2027, 3, 1),
                },
            ],
            &[],
        ),
        Err(Error::InvalidRule(_))
    ));
    let mut probe = acc.clone();
    rt.roll(&mut probe, &before_fail).unwrap();

    // Every successful change kind invalidates an earlier Pending.
    let changes = [
        AccountChange::Attach(rule(
            "w1",
            d(2027, 2, 1),
            None,
            suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
        )),
        AccountChange::Close {
            id: "w1".into(),
            effective_to: d(2027, 3, 1),
        },
        AccountChange::Date {
            name: "review".into(),
            from: d(2027, 2, 1),
            value: d(2027, 9, 1),
        },
        AccountChange::Property {
            name: "margin".into(),
            from: d(2027, 2, 1),
            value: dec!(0.02),
        },
    ];
    for change in changes {
        let stale = rt.pending(&acc).unwrap();
        rt.apply_changes(&mut acc, &[change], &[]).unwrap();
        let err = rt.roll(&mut acc, &stale).unwrap_err();
        assert_eq!(
            err,
            Error::StalePending {
                business_date: start,
                reason: PendingStaleReason::TermsChanged,
            }
        );
        assert!(err.message().contains("other account rules"));
    }
    let fresh = rt.pending(&acc).unwrap();
    rt.roll(&mut acc, &fresh).unwrap();
}

#[test]
fn a_change_on_the_business_date_does_not_recompute_earlier_postings() {
    // R5.3: A == business_date ignores history and keeps postings already made today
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
    rt.take_postings(&mut acc).unwrap();
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(740));

    // Close effective on the business date itself with empty history: balance stays 740.
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Close {
            id: "v1".into(),
            effective_to: d(2027, 3, 15),
        }],
        &[],
    )
    .unwrap();
    assert!(rt.take_postings(&mut acc).unwrap().is_empty());
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(740));
}

#[test]
fn back_dated_recompute_keeps_unique_snapshots() {
    let rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let (mut acc, history) = setup(&rt, d(2027, 2, 3));
    let from = d(2027, 1, 25);
    let waiver = rule(
        "w",
        from,
        None,
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Attach(waiver)],
        &since(&history, from),
    )
    .unwrap();
    rt.take_postings(&mut acc).unwrap();
    let state = rt.save_state(&acc).unwrap();
    let dates: Vec<Date> = state.snapshots.iter().map(|(d, _)| *d).collect();
    assert!(
        dates.windows(2).all(|w| w[0] < w[1]),
        "snapshots must have strictly increasing unique dates: {dates:?}"
    );
    assert_eq!(dates.iter().filter(|&&d| d == from).count(), 1);
}

#[test]
fn pending_is_refused_when_dated_dates_or_account_schedules_change() {
    // R8.3: terms_hash includes date values, schedule kind, and evaluated schedules.
    let mut product = fee_test_product(false);
    product.add_date_type("review");
    let rt = AccountTypeRuntime::new(product).unwrap();
    let start = d(2027, 1, 1);
    let mut acc = rt
        .open_live(OpenParams {
            start_date: Some(start),
            dates: vec![(
                "review".into(),
                DateValue::Dated([(start, d(2027, 6, 1)), (d(2027, 2, 1), d(2027, 9, 1))].into()),
            )],
            rules: vec![
                rule(
                    "w1",
                    d(2027, 2, 1),
                    Some(d(2027, 5, 1)),
                    suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
                ),
                rule(
                    "s1",
                    d(2027, 2, 1),
                    None,
                    RuleAction::Add(RuleBody::Schedule {
                        definition: ScheduleType::new(
                            "custom",
                            Frequency::Monthly,
                            EndType::NoEnd,
                            "1",
                            "account.start_date",
                        ),
                        evaluated: None,
                    }),
                ),
            ],
            ..Default::default()
        })
        .unwrap();
    rt.take_postings(&mut acc).unwrap();

    // 1. Overwriting an existing dated-date entry (same key count, different date value)
    //    invalidates an earlier Pending.
    let pending = rt.pending(&acc).unwrap();
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Date {
            name: "review".into(),
            from: d(2027, 2, 1),
            value: d(2027, 10, 1),
        }],
        &[],
    )
    .unwrap();
    assert_eq!(
        rt.roll(&mut acc, &pending).unwrap_err(),
        Error::StalePending {
            business_date: start,
            reason: PendingStaleReason::TermsChanged,
        }
    );

    // 2. Shortening an already-closed rule's effective_to (Some -> Some with different date)
    //    invalidates an earlier Pending.
    let pending = rt.pending(&acc).unwrap();
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Close {
            id: "w1".into(),
            effective_to: d(2027, 4, 1),
        }],
        &[],
    )
    .unwrap();
    assert_eq!(
        rt.roll(&mut acc, &pending).unwrap_err(),
        Error::StalePending {
            business_date: start,
            reason: PendingStaleReason::TermsChanged,
        }
    );

    // 3. Changing an account schedule rule's frequency (same expressions, dates, interval)
    //    invalidates an earlier Pending.
    let pending = rt.pending(&acc).unwrap();
    let mut state = rt.save_state(&acc).unwrap();
    if let RuleAction::Add(RuleBody::Schedule {
        definition,
        evaluated,
    }) = &mut state.rules[1].action
    {
        definition.frequency = Frequency::Daily;
        evaluated.as_mut().unwrap().frequency = Frequency::Daily;
    } else {
        panic!("expected added schedule rule");
    }
    let mut loaded = rt.load_state(state).unwrap();
    assert_eq!(
        rt.roll(&mut loaded, &pending).unwrap_err(),
        Error::StalePending {
            business_date: start,
            reason: PendingStaleReason::TermsChanged,
        }
    );

    // 4. Changing only the evaluated schedule of an account schedule rule invalidates Pending.
    let mut state = rt.save_state(&acc).unwrap();
    if let RuleAction::Add(RuleBody::Schedule { evaluated, .. }) = &mut state.rules[1].action {
        evaluated.as_mut().unwrap().interval = 2;
    } else {
        panic!("expected added schedule rule");
    }
    let mut loaded = rt.load_state(state).unwrap();
    assert_eq!(
        rt.roll(&mut loaded, &pending).unwrap_err(),
        Error::StalePending {
            business_date: start,
            reason: PendingStaleReason::TermsChanged,
        }
    );
}
