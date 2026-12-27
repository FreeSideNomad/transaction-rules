mod common;
use common::rules::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

#[test]
fn r4_4a_forecast_date_change_on_start_date_reevaluates_product_schedules() {
    let rt = AccountTypeRuntime::new(mortgage_test_product()).unwrap();
    let start = d(2025, 1, 15);
    let open_loan = || {
        rt.open(OpenParams {
            start_date: Some(start),
            properties: vec![
                ("advance".into(), dec!(500000).into()),
                ("payment".into(), dec!(0).into()),
                ("margin".into(), dec!(0).into()),
            ],
            dates: vec![("end_date".into(), d(2055, 1, 15).into())],
            ..Default::default()
        })
        .unwrap()
    };

    // Shorten 30y -> 20y effective from start_date.
    let mut short = open_loan();
    let applied = rt
        .apply_changes(
            &mut short,
            &[AccountChange::Date {
                name: "end_date".into(),
                from: start,
                value: d(2045, 1, 15),
            }],
            &[],
        )
        .unwrap();
    let solved = applied.solved.unwrap();
    let slots = rt.instalments(&short);
    assert_eq!(slots.len(), 240);
    assert_eq!(slots.last().unwrap().0, d(2045, 1, 15));
    assert_eq!(
        rt.schedule_dates(&short, "redemption").unwrap().last(),
        Some(&d(2045, 1, 15))
    );
    rt.forecast(&mut short, d(2045, 1, 15)).unwrap();
    assert!(rt.position(&short, "principal").unwrap() <= dec!(0));
    assert_eq!(solved.balance, rt.position(&short, "principal").unwrap());

    // Extend 30y -> 35y effective from start_date.
    let mut ext = open_loan();
    let applied_ext = rt
        .apply_changes(
            &mut ext,
            &[AccountChange::Date {
                name: "end_date".into(),
                from: start,
                value: d(2060, 1, 15),
            }],
            &[],
        )
        .unwrap();
    assert_eq!(rt.instalments(&ext).len(), 420);
    assert_eq!(rt.instalments(&ext).last().unwrap().0, d(2060, 1, 15));
    assert!(applied_ext.solved.unwrap().payment < solved.payment);
    rt.forecast(&mut ext, d(2060, 1, 15)).unwrap();
    assert!(rt.position(&ext, "principal").unwrap() <= dec!(0));
}

#[test]
fn r4_4a_live_date_change_on_start_date_reevaluates_and_persists() {
    let mut p = AccountType::new("live_end");
    p.max_back_value_days = 10;
    p.add_position_type("balance");
    p.add_date_type("end_date");
    p.add_transaction_type("tick", false).credit("balance");
    p.add_schedule_type(
        ScheduleType::new(
            "daily_until_end",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.start_date",
        )
        .with_end_date("account.end_date"),
    );
    p.add_scheduled_transaction("tick", "daily_until_end", Timing::EndOfDay, "tick", "10");
    let rt = AccountTypeRuntime::new(p).unwrap();

    let s0 = d(2027, 1, 1);
    let mut live = rt
        .open_live(OpenParams::new(s0).with_date("end_date", d(2027, 1, 2)))
        .unwrap();
    rt.advance(&mut live, d(2027, 1, 5)).unwrap();
    let history = rt.take_postings(&mut live).unwrap();
    assert_eq!(rt.position(&live, "balance").unwrap(), dec!(20));

    rt.apply_changes(
        &mut live,
        &[AccountChange::Date {
            name: "end_date".into(),
            from: s0,
            value: d(2027, 1, 4),
        }],
        &history,
    )
    .unwrap();
    let adjustments = rt.take_postings(&mut live).unwrap();
    assert_eq!(adjustments.len(), 2);
    assert_eq!(rt.position(&live, "balance").unwrap(), dec!(40));

    let reloaded = rt.load_state(rt.save_state(&live).unwrap()).unwrap();
    assert_eq!(
        rt.schedule(&reloaded, "daily_until_end").unwrap().end_date,
        Some(d(2027, 1, 4))
    );
}

#[test]
fn r10_4a_runtime_id_checked_across_forecast_and_shared_queries() {
    let p1 = fee_test_product(false);
    let mut p2 = fee_test_product(false);
    p2.add_position_type("extra");
    let rt1 = AccountTypeRuntime::new(p1).unwrap();
    let rt2 = AccountTypeRuntime::new(p2).unwrap();

    let start = d(2027, 2, 1);
    let mut f1 = rt1.open(OpenParams::new(start)).unwrap();
    let f1_raw: ForecastAccount =
        serde_json::from_str(&serde_json::to_string(&f1).unwrap()).unwrap();

    for err in [
        rt2.forecast(&mut f1, d(2027, 2, 5)).unwrap_err(),
        rt2.schedule_dates(&f1, "daily").unwrap_err(),
        rt2.apply_changes(
            &mut f1,
            &[AccountChange::Attach(rule(
                "w",
                start,
                None,
                suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
            ))],
            &[],
        )
        .unwrap_err(),
        rt2.position(&f1, "extra").unwrap_err(),
        rt2.schedule(&f1, "daily").unwrap_err(),
        rt2.evaluate(&f1, "1", start).unwrap_err(),
        rt2.resolved_on(&f1, start).unwrap_err(),
        rt1.position(&f1_raw, "balance").unwrap_err(),
        rt1.schedule(&f1_raw, "daily").unwrap_err(),
        rt1.evaluate(&f1_raw, "1", start).unwrap_err(),
        rt1.resolved_on(&f1_raw, start).unwrap_err(),
    ] {
        assert!(matches!(err, Error::AccountMismatch(_)), "got {err:?}");
    }

    let l1 = rt1.open_live(OpenParams::new(start)).unwrap();
    let l1_raw: LiveAccount = serde_json::from_str(&serde_json::to_string(&l1).unwrap()).unwrap();
    for err in [
        rt2.position(&l1, "extra").unwrap_err(),
        rt2.resolved_on(&l1, start).unwrap_err(),
        rt1.position(&l1_raw, "balance").unwrap_err(),
        rt1.resolved_on(&l1_raw, start).unwrap_err(),
    ] {
        assert!(matches!(err, Error::AccountMismatch(_)), "got {err:?}");
    }

    let oob = rt1.expressions().eval(999_999, &f1).unwrap_err();
    assert!(matches!(oob, Error::InvalidParams(_)));
}

#[test]
fn r1_4_build_checks_duplicates_u16_limits_and_eager_plan() {
    let mut dup_pos = AccountType::new("p");
    dup_pos.add_position_type("b");
    dup_pos.add_position_type("b");
    assert!(matches!(
        AccountTypeRuntime::new(dup_pos).unwrap_err(),
        Error::InvalidProduct(_)
    ));

    let mut dup_prop = AccountType::new("p");
    dup_prop.add_property_type("x");
    dup_prop.add_property_type("x");
    assert!(matches!(
        AccountTypeRuntime::new(dup_prop).unwrap_err(),
        Error::InvalidProduct(_)
    ));

    let mut dup_date = AccountType::new("p");
    dup_date.add_date_type("d");
    dup_date.add_date_type("d");
    assert!(matches!(
        AccountTypeRuntime::new(dup_date).unwrap_err(),
        Error::InvalidProduct(_)
    ));

    let mut dup_tx = AccountType::new("p");
    dup_tx.add_transaction_type("t", false);
    dup_tx.add_transaction_type("t", false);
    assert!(matches!(
        AccountTypeRuntime::new(dup_tx).unwrap_err(),
        Error::InvalidProduct(_)
    ));

    let mut max_pos = AccountType::new("p");
    max_pos.positions = (0..usize::from(u16::MAX))
        .map(|i| format!("p{i}"))
        .collect();
    AccountTypeRuntime::new(max_pos).unwrap();

    let mut too_many = AccountType::new("p");
    too_many.positions = (0..=usize::from(u16::MAX))
        .map(|i| format!("p{i}"))
        .collect();
    assert!(matches!(
        AccountTypeRuntime::new(too_many).unwrap_err(),
        Error::InvalidProduct(_)
    ));

    let mut max_tx = AccountType::new("p");
    max_tx.transaction_types = (0..usize::from(u16::MAX))
        .map(|i| TransactionType::new(&format!("t{i}"), false))
        .collect();
    AccountTypeRuntime::new(max_tx).unwrap();

    let mut too_many_tx = AccountType::new("p");
    too_many_tx.transaction_types = (0..=usize::from(u16::MAX))
        .map(|i| TransactionType::new(&format!("t{i}"), false))
        .collect();
    assert!(matches!(
        AccountTypeRuntime::new(too_many_tx).unwrap_err(),
        Error::InvalidProduct(_)
    ));

    // Unknown instalment schedule fails at build, not open.
    let mut bad_inst = AccountType::new("p");
    bad_inst.add_position_type("b");
    bad_inst.add_date_type("end");
    bad_inst.add_transaction_type("pay", false).debit("b");
    bad_inst.add_instalment_type(InstalmentType {
        timing: Timing::StartOfDay,
        schedule: "missing".into(),
        transaction_type: "pay".into(),
        solve_for_zero: "b".into(),
        solve_for_date: "end".into(),
    });
    assert!(matches!(
        AccountTypeRuntime::new(bad_inst).unwrap_err(),
        Error::InvalidProduct(_)
    ));
}

#[test]
fn r9_4_and_r3_10a_hardening_serde_fee_snapshots_history_and_cancelled_schedules() {
    // sparse_instalments rejects giant offsets and usize::MAX without OOM/panic.
    let rt = AccountTypeRuntime::new(mortgage_test_product()).unwrap();
    let acc = rt
        .open(
            OpenParams::new(d(2025, 1, 15))
                .with_property("advance", dec!(1000))
                .with_property("payment", dec!(0))
                .with_property("margin", dec!(0))
                .with_date("end_date", d(2026, 1, 15)),
        )
        .unwrap();
    let mut json: serde_json::Value = serde_json::to_value(&acc).unwrap();
    let max_offset = HORIZON_YEARS as usize * 366 + 2;
    json["instalments"] = serde_json::json!([[max_offset, "1", false]]);
    let ok_bound: ForecastAccount = serde_json::from_value(json.clone()).unwrap();
    assert!(ok_bound.transactions().is_empty());
    json["instalments"] = serde_json::json!([[max_offset + 1, "1", false]]);
    assert!(serde_json::from_value::<ForecastAccount>(json.clone()).is_err());
    json["instalments"] = serde_json::json!([[usize::MAX, "1", false]]);
    assert!(serde_json::from_value::<ForecastAccount>(json).is_err());

    // RateType::get_fee: to <= from => 0, and overflow => Error::Arithmetic.
    let mut r = RateType::new("fee");
    r.add_tier(d(2025, 1, 1), Decimal::MAX, dec!(10));
    assert_eq!(
        r.get_fee(d(2025, 1, 1), dec!(100), dec!(50)).unwrap(),
        dec!(0)
    );
    assert_eq!(
        r.get_fee(d(2025, 1, 1), dec!(50), dec!(50)).unwrap(),
        dec!(0)
    );
    assert!(matches!(
        r.get_fee(d(2025, 1, 1), dec!(0), Decimal::MAX),
        Err(Error::Arithmetic(_))
    ));

    // load_state snapshot validation and business_date < start_date => AccountMismatch.
    let fee_rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let start = d(2027, 1, 1);
    let mut live = fee_rt.open_live(OpenParams::new(start)).unwrap();
    fee_rt.advance(&mut live, d(2027, 1, 3)).unwrap();
    let history = fee_rt.take_postings(&mut live).unwrap();
    let base_state = fee_rt.save_state(&live).unwrap();

    let mut bad_open = base_state.clone();
    bad_open.business_date = d(2026, 12, 31);
    assert!(matches!(
        fee_rt.load_state(bad_open),
        Err(Error::AccountMismatch(_))
    ));

    let mut unsorted = base_state.clone();
    unsorted.snapshots.swap(0, 1);
    assert!(matches!(
        fee_rt.load_state(unsorted),
        Err(Error::AccountMismatch(_))
    ));

    let mut future_snap = base_state.clone();
    future_snap
        .snapshots
        .push((d(2027, 1, 10), vec![dec!(0), dec!(0)]));
    assert!(matches!(
        fee_rt.load_state(future_snap),
        Err(Error::AccountMismatch(_))
    ));

    let mut bad_sched_interval = base_state.clone();
    bad_sched_interval.schedules[0].interval = 0;
    assert!(matches!(
        fee_rt.load_state(bad_sched_interval),
        Err(Error::InvalidParams(_))
    ));

    // History cyclic/duplicate sequence guard in post_back_valued.
    if let Some(first) = history.first().cloned() {
        let mut dup = first.clone();
        dup.value_date = d(2027, 1, 2);
        let err = fee_rt
            .post_back_valued(
                &mut live,
                &ExternalTransaction {
                    transaction_type: "deposit".into(),
                    amount: dec!(10),
                    value_date: d(2027, 1, 2),
                    detail: None,
                },
                &[first.clone(), dup],
            )
            .unwrap_err();
        assert!(matches!(err, Error::InvalidParams(_)));

        let mut self_parent = first;
        self_parent.parent = Some(self_parent.sequence);
        let err = fee_rt
            .post_back_valued(
                &mut live,
                &ExternalTransaction {
                    transaction_type: "deposit".into(),
                    amount: dec!(10),
                    value_date: d(2027, 1, 2),
                    detail: None,
                },
                &[self_parent],
            )
            .unwrap_err();
        assert!(matches!(err, Error::InvalidParams(_)));
    }

    // R3.10a: active schedule with evaluated: None refused; cancelled schedule reading cancelled accountRate allowed.
    let active_missing_eval = rule(
        "s1",
        start,
        None,
        RuleAction::Add(RuleBody::Schedule {
            definition: ScheduleType::new(
                "so",
                Frequency::Daily,
                EndType::NoEnd,
                "1",
                "account.start_date",
            ),
            evaluated: None,
        }),
    );
    let err = fee_rt.check_rules(&[active_missing_eval], &[]).unwrap_err();
    assert!(matches!(err, Error::InvalidRule(_)));
    assert!(err.message().contains("s1"));

    let mar1 = d(2027, 3, 1);
    let cancelled_rate = rule(
        "r_cancel",
        mar1,
        Some(mar1),
        RuleAction::Add(rate("bonus", &[(dec!(0), dec!(1000000000000), dec!(0.02))])),
    );
    let cancelled_sched = rule(
        "s_cancel",
        mar1,
        Some(mar1),
        RuleAction::Add(RuleBody::Schedule {
            definition: ScheduleType::new(
                "so",
                Frequency::Daily,
                EndType::NoEnd,
                "1",
                "accountRate.bonus.get_rate(value_date, 1) > 0 ? account.start_date : account.start_date",
            ),
            evaluated: None,
        }),
    );
    let with_cancelled = fee_rt
        .open_live(
            OpenParams::new(start)
                .with_rule(cancelled_rate)
                .with_rule(cancelled_sched),
        )
        .unwrap();
    let reloaded = fee_rt
        .load_state(fee_rt.save_state(&with_cancelled).unwrap())
        .unwrap();
    assert_eq!(fee_rt.rules(&reloaded).len(), 2);
}

#[test]
fn r6_5a_back_valued_validation_uses_value_date_positions() {
    let mut p = AccountType::new("bv_val");
    p.max_back_value_days = 10;
    p.add_position_type("balance");
    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("withdrawal", false)
        .debit("balance")
        .validate(
            "account.balance >= transaction.amount",
            "insufficient_funds_on_day",
        );
    let rt = AccountTypeRuntime::new(p).unwrap();

    let day1 = d(2027, 1, 1);
    let day2 = d(2027, 1, 2);
    let day3 = d(2027, 1, 3);
    let mut acc = rt.open_live(OpenParams::new(day1)).unwrap();
    rt.post(
        &mut acc,
        &ExternalTransaction {
            transaction_type: "deposit".into(),
            amount: dec!(100),
            value_date: day1,
            detail: None,
        },
    )
    .unwrap();
    let mut stored = rt.take_postings(&mut acc).unwrap();
    rt.advance(&mut acc, day2).unwrap();
    stored.extend(rt.take_postings(&mut acc).unwrap());
    rt.post(
        &mut acc,
        &ExternalTransaction {
            transaction_type: "withdrawal".into(),
            amount: dec!(80),
            value_date: day2,
            detail: None,
        },
    )
    .unwrap();
    stored.extend(rt.take_postings(&mut acc).unwrap());
    rt.advance(&mut acc, day3).unwrap();
    stored.extend(rt.take_postings(&mut acc).unwrap());
    // Balance on day3 is 20, while balance on day1 was 100.
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(20));

    // A back-valued withdrawal of 50 on day1 is valid on day1 (100 >= 50), even though day3 is 20!
    let history: Vec<_> = stored
        .iter()
        .filter(|t| t.value_date >= day1)
        .cloned()
        .collect();
    assert_eq!(
        rt.post_back_valued(
            &mut acc,
            &ExternalTransaction {
                transaction_type: "withdrawal".into(),
                amount: dec!(50),
                value_date: day1,
                detail: None
            },
            &history,
        )
        .unwrap(),
        PostOutcome::Posted
    );
    rt.take_postings(&mut acc).unwrap();
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(-30));

    // Conversely, on day2 after the 50+80 withdrawals (balance -30), a back-valued 40 fails validation on day2!
    let mut acc2 = rt.open_live(OpenParams::new(day1)).unwrap();
    rt.advance(&mut acc2, day2).unwrap();
    let h2 = rt.take_postings(&mut acc2).unwrap();
    // Day2 has balance 0; day3 gets deposit 100.
    rt.advance(&mut acc2, day3).unwrap();
    let mut stored2 = h2;
    stored2.extend(rt.take_postings(&mut acc2).unwrap());
    rt.post(
        &mut acc2,
        &ExternalTransaction {
            transaction_type: "deposit".into(),
            amount: dec!(100),
            value_date: day3,
            detail: None,
        },
    )
    .unwrap();
    stored2.extend(rt.take_postings(&mut acc2).unwrap());
    // Now business_date (day3) balance is 100, but day2 balance was 0 -> withdrawal on day2 rejects!
    let h_day2: Vec<_> = stored2
        .iter()
        .filter(|t| t.value_date >= day2)
        .cloned()
        .collect();
    assert_eq!(
        rt.post_back_valued(
            &mut acc2,
            &ExternalTransaction {
                transaction_type: "withdrawal".into(),
                amount: dec!(50),
                value_date: day2,
                detail: None
            },
            &h_day2,
        )
        .unwrap(),
        PostOutcome::Rejected {
            reason: "insufficient_funds_on_day".into(),
            rule: "account.balance >= transaction.amount".into(),
        }
    );
    assert_eq!(rt.position(&acc2, "balance").unwrap(), dec!(100));
}

#[test]
fn r10_3a_strict_literals_and_length_limit() {
    let rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let start = d(2027, 1, 1);

    for bad in [
        "+250".to_string(),
        ".5".to_string(),
        "250.".to_string(),
        "1e2".to_string(),
        format!("{}42", " ".repeat(8191)),
    ] {
        let r = rule(
            "bad",
            start,
            None,
            RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
                name: "bad".into(),
                schedule: "month_end".into(),
                timing: Timing::EndOfDay,
                transaction_type: "monthly_fee".into(),
                amount_expression: bad.clone(),
            })),
        );
        let err = rt.check_rules(&[r], &[]).unwrap_err();
        assert!(
            matches!(err, Error::InvalidRule(_)) && err.message().contains("in expression"),
            "for {bad:?}: {err:?}"
        );
    }

    for good in ["-0.50", " 42 "] {
        let r = rule(
            "good",
            start,
            None,
            RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
                name: "good".into(),
                schedule: "month_end".into(),
                timing: Timing::EndOfDay,
                transaction_type: "monthly_fee".into(),
                amount_expression: good.into(),
            })),
        );
        rt.check_rules(&[r], &[]).unwrap();
    }
}

#[test]
fn r4_1a_open_params_duplicates_unknown_schedule_and_promotion() {
    let mut p = fee_test_product(false);
    p.add_property_type("margin");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let start = d(2027, 1, 1);
    let later = d(2027, 2, 1);

    // Scalar overridden by Dated zeroes properties()[i].
    let dated_wins = rt
        .open_live(OpenParams {
            start_date: Some(start),
            properties: vec![
                ("margin".into(), dec!(0.05).into()),
                ("margin".into(), PropertyValue::dated([(start, dec!(0.02))])),
            ],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(dated_wins.properties(), &[dec!(0)]);
    assert!(dated_wins.dated_properties()[0].is_some());

    // Dated overridden by Scalar clears dated_properties()[i].
    let scalar_wins = rt
        .open_live(OpenParams {
            start_date: Some(start),
            properties: vec![
                ("margin".into(), PropertyValue::dated([(start, dec!(0.02))])),
                ("margin".into(), dec!(0.05).into()),
            ],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(scalar_wins.properties(), &[dec!(0.05)]);
    assert!(scalar_wins.dated_properties().is_empty());

    // Unknown schedule name in OpenParams::schedules fails at open.
    let mut bad_sched = OpenParams::new(start).with_property("margin", dec!(0.05));
    bad_sched.schedules.push((
        "unknown_schedule".into(),
        Schedule::new(start, EndType::NoEnd, Frequency::Daily, 1),
    ));
    assert!(matches!(
        rt.open_live(bad_sched),
        Err(Error::InvalidParams(_))
    ));

    // AccountChange::Property promoting a scalar property zeroes properties()[i].
    let mut promoted = scalar_wins;
    rt.apply_changes(
        &mut promoted,
        &[AccountChange::Property {
            name: "margin".into(),
            from: later,
            value: dec!(0.08),
        }],
        &[],
    )
    .unwrap();
    assert_eq!(promoted.properties(), &[dec!(0)]);
    assert_eq!(promoted.dated_properties()[0].as_ref().unwrap().len(), 2);
}

#[test]
fn r8_4_pending_sees_untaken_transactions_and_returns_only_new_postings() {
    use safe_expr::Value;

    let mut p = AccountType::new("pending_untaken");
    p.add_position_type("balance");
    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("bonus", false).credit("balance");
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_scheduled_transaction("b", "daily", Timing::EndOfDay, "bonus", "ext.tx_count * 10");

    struct ExtNs;
    impl Namespace<AccountCore> for ExtNs {
        fn root(&self) -> &str {
            "ext"
        }
        fn field(&self, rest: &[&str]) -> Option<safe_expr::Reader<AccountCore>> {
            (rest == ["tx_count"]).then(|| {
                std::sync::Arc::new(|acc: &AccountCore| {
                    Ok(Value::Num(Decimal::from(acc.transactions().len())))
                }) as safe_expr::Reader<AccountCore>
            })
        }
    }

    let rt = AccountTypeRuntime::builder(p)
        .namespace(ExtNs)
        .build()
        .unwrap();

    let day1 = d(2027, 1, 1);
    let mut acc = rt.open_live(OpenParams::new(day1)).unwrap();
    rt.post(
        &mut acc,
        &ExternalTransaction {
            transaction_type: "deposit".into(),
            amount: dec!(100),
            value_date: day1,
            detail: None,
        },
    )
    .unwrap();

    // Pending without taking the deposit sees tx_count == 1 and returns only the new bonus posting.
    let pending = rt.pending(&acc).unwrap();
    assert_eq!(pending.postings.len(), 1);
    assert_eq!(pending.postings[0].amount, dec!(10));
    assert_eq!(pending.positions[0], dec!(110));

    let mut advanced = acc.clone();
    rt.advance(&mut advanced, d(2027, 1, 2)).unwrap();
    rt.roll(&mut acc, &pending).unwrap();
    assert_eq!(rt.take_postings(&mut acc).unwrap().len(), 2);
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(110));
    assert_eq!(
        rt.position(&advanced, "balance").unwrap(),
        rt.position(&acc, "balance").unwrap()
    );
}

#[test]
fn r2_6a_replaced_environment_survives_reserved_account_rate_check() {
    let mut p = AccountType::new("replaced_env");
    p.add_position_type("balance");

    AccountTypeRuntime::builder(p.clone())
        .environment(|env| *env = safe_expr::Environment::new())
        .build()
        .unwrap();

    let same_cb = AccountTypeRuntime::builder(p.clone())
        .environment(|env| {
            *env = safe_expr::Environment::new();
            env.variable("accountRate", |_| Ok(safe_expr::Value::Num(dec!(1))));
        })
        .build()
        .unwrap_err();
    assert!(matches!(same_cb, Error::InvalidProduct(_)));

    let later_cb = AccountTypeRuntime::builder(p.clone())
        .environment(|env| *env = safe_expr::Environment::new())
        .variable("accountRate", |_| Ok(safe_expr::Value::Num(dec!(1))))
        .build()
        .unwrap_err();
    assert!(matches!(later_cb, Error::InvalidProduct(_)));

    // An `accountRate` Namespace without bare identifier support must still be rejected,
    // both directly and after replacing `*env`.
    struct DummyRateNs;
    impl Namespace<AccountCore> for DummyRateNs {
        fn root(&self) -> &str {
            "accountRate"
        }
        fn field(&self, rest: &[&str]) -> Option<safe_expr::Reader<AccountCore>> {
            (rest == ["x"]).then(|| {
                std::sync::Arc::new(|_: &AccountCore| Ok(safe_expr::Value::Num(dec!(1))))
                    as safe_expr::Reader<AccountCore>
            })
        }
    }

    assert!(matches!(
        AccountTypeRuntime::builder(p.clone())
            .namespace(DummyRateNs)
            .build(),
        Err(Error::InvalidProduct(_))
    ));

    let ns_err = AccountTypeRuntime::builder(p.clone())
        .environment(|env| {
            env.namespace(DummyRateNs);
        })
        .build()
        .unwrap_err();
    assert!(matches!(ns_err, Error::InvalidProduct(_)));

    let env_then_ns_err = AccountTypeRuntime::builder(p)
        .environment(|env| *env = safe_expr::Environment::new())
        .environment(|env| {
            env.namespace(DummyRateNs);
        })
        .build()
        .unwrap_err();
    assert!(matches!(env_then_ns_err, Error::InvalidProduct(_)));
}

#[test]
fn r2_4a_forecast_horizon_parity_with_and_without_rules_and_schedule_mutations() {
    let mut p = AccountType::new("horizon_parity");
    p.add_position_type("count");
    p.add_date_type("sched_start");
    p.add_transaction_type("tick", false).credit("count");
    p.add_schedule_type(ScheduleType::new(
        "annual",
        Frequency::Monthly,
        EndType::NoEnd,
        "12",
        "account.sched_start",
    ));
    p.add_scheduled_transaction("t", "annual", Timing::StartOfDay, "tick", "1");

    let rt = AccountTypeRuntime::new(p).unwrap();
    let sched_start = d(2020, 1, 15);
    let open_start = d(2025, 1, 15);
    let mut plain = rt
        .open(OpenParams::new(open_start).with_date("sched_start", sched_start))
        .unwrap();
    let mut ruled = rt
        .open(
            OpenParams::new(open_start)
                .with_date("sched_start", sched_start)
                .with_rule(rule(
                    "unused_rate",
                    open_start,
                    None,
                    RuleAction::Add(rate("bonus", &[(dec!(0), dec!(1000000), dec!(0.01))])),
                )),
        )
        .unwrap();

    let dates_plain = rt.schedule_dates(&plain, "annual").unwrap();
    let dates_ruled = rt.schedule_dates(&ruled, "annual").unwrap();
    assert_eq!(dates_plain, dates_ruled);
    assert_eq!(dates_plain.last().copied(), Some(d(2070, 1, 15)));

    let end = d(2074, 1, 15);
    rt.forecast(&mut plain, end).unwrap();
    rt.forecast(&mut ruled, end).unwrap();
    assert_eq!(plain.transactions(), ruled.transactions());
    assert_eq!(
        plain.transactions().last().map(|t| t.value_date),
        Some(d(2070, 1, 15))
    );

    // Live accounts stop at the schedule's 50-year horizon too: one `is_due` for both.
    let mut live = rt
        .open_live(OpenParams::new(open_start).with_date("sched_start", sched_start))
        .unwrap();
    rt.advance(&mut live, d(2071, 1, 16)).unwrap();
    let live_tx = rt.take_postings(&mut live).unwrap();
    assert_eq!(live_tx.last().map(|t| t.value_date), Some(d(2070, 1, 15)));

    // Schedule::is_due reflects field mutations immediately without stale cache.
    let mut s = Schedule::new(d(2025, 1, 1), EndType::NoEnd, Frequency::Monthly, 1);
    assert!(s.is_due(d(2025, 2, 1), None).unwrap());
    let extra = d(2025, 1, 10);
    assert!(!s.is_due(extra, None).unwrap());
    s.include_dates.push(extra);
    assert!(s.is_due(extra, None).unwrap());
    s.interval = 2;
    assert!(!s.is_due(d(2025, 2, 1), None).unwrap());

    // Every NoEnd schedule stops at the 50-year horizon, while EndRepeats runs to its own end.
    let daily_no_end = Schedule::new(d(2025, 1, 1), EndType::NoEnd, Frequency::Daily, 1);
    assert!(daily_no_end.is_due(d(2075, 1, 1), None).unwrap());
    assert!(!daily_no_end.is_due(d(2075, 1, 2), None).unwrap());
    let mut daily_repeats = Schedule::new(d(2025, 1, 1), EndType::EndRepeats, Frequency::Daily, 1);
    daily_repeats.number_of_repeats = 1_000_000;
    assert!(daily_repeats.is_due(d(2075, 1, 2), None).unwrap());

    // Loading state with [null] dated_properties / dated_dates collapses to None so terms_hash matches open.
    let mut p_nulls = AccountType::new("collapse_nulls");
    p_nulls.add_position_type("balance");
    p_nulls.add_property_type("margin");
    p_nulls.add_date_type("maturity");
    let null_rt = AccountTypeRuntime::new(p_nulls).unwrap();
    let fresh = null_rt
        .open_live(OpenParams::new(d(2027, 1, 1)).with_property("margin", dec!(0.05)))
        .unwrap();
    let pend = null_rt.pending(&fresh).unwrap();
    let mut state = null_rt.save_state(&fresh).unwrap();
    state.dated_properties = vec![None];
    state.dated_dates = vec![None];
    let mut loaded = null_rt.load_state(state).unwrap();
    null_rt.roll(&mut loaded, &pend).unwrap();
}

#[test]
fn partial_eq_and_eq_on_public_types() {
    let d1 = d(2025, 1, 1);
    let params = OpenParams::new(d1).with_property("x", dec!(1));
    assert_eq!(params, params.clone());

    let ext = ExternalTransaction {
        transaction_type: "deposit".into(),
        amount: dec!(10),
        value_date: d1,
        detail: None,
    };
    assert_eq!(ext, ext.clone());

    let mut cal = Calendar::new("uk", true);
    assert_eq!(cal, cal.clone());
    assert_ne!(cal, Calendar::new("us", true));
    assert_ne!(cal, Calendar::new("uk", false));
    let mut cal_hol = cal.clone();
    cal.add("New Year", d1);
    assert_ne!(cal, cal_hol);
    cal_hol.add("New Year", d1);
    assert_eq!(cal, cal_hol);

    let sched = Schedule::new(d1, EndType::NoEnd, Frequency::Daily, 1);
    assert_eq!(sched, sched.clone());

    let rt = AccountTypeRuntime::new(mortgage_test_product()).unwrap();
    let mut acc = rt
        .open(
            OpenParams::new(d(2025, 1, 15))
                .with_property("advance", dec!(10000))
                .with_property("payment", dec!(0))
                .with_property("margin", dec!(0))
                .with_date("end_date", d(2026, 1, 15)),
        )
        .unwrap();
    let solved = rt.calculate_payment(&mut acc, true).unwrap();
    assert_eq!(solved, solved);
    let applied = rt
        .apply_changes(
            &mut acc,
            &[AccountChange::Property {
                name: "margin".into(),
                from: d(2025, 2, 1),
                value: dec!(0.01),
            }],
            &[],
        )
        .unwrap();
    assert_eq!(applied, applied);

    let diff = valuation_difference(&AccountType::new("p"), &[], &[]).unwrap();
    assert!(diff.is_empty());

    // Replacing the whole environment in RuntimeBuilder::environment must still reject accountRate.
    let err = AccountTypeRuntime::builder(AccountType::new("p"))
        .environment(|env| {
            *env = safe_expr::Environment::new();
            env.variable("accountRate", |_| Ok(safe_expr::Value::Num(dec!(1))));
        })
        .build()
        .unwrap_err();
    assert!(matches!(err, Error::InvalidProduct(_)));
}
