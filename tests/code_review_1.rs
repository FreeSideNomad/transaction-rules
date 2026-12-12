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
    let history = rt.take_postings(&mut live);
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
    let adjustments = rt.take_postings(&mut live);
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

    let mut too_many = AccountType::new("p");
    too_many.positions = (0..=usize::from(u16::MAX))
        .map(|i| format!("p{i}"))
        .collect();
    assert!(matches!(
        AccountTypeRuntime::new(too_many).unwrap_err(),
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
        solve_for_zero_position: "b".into(),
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
    json["instalments"] = serde_json::json!([[10_000_000_000u64, "1", false]]);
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

    // load_state snapshot validation and open_day < start_date => AccountMismatch.
    let fee_rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let start = d(2027, 1, 1);
    let mut live = fee_rt.open_live(OpenParams::new(start)).unwrap();
    fee_rt.advance(&mut live, d(2027, 1, 3)).unwrap();
    let history = fee_rt.take_postings(&mut live);
    let base_state = fee_rt.save_state(&live).unwrap();

    let mut bad_open = base_state.clone();
    bad_open.open_day = d(2026, 12, 31);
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
    let err = fee_rt.check_rules(&[active_missing_eval]).unwrap_err();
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
        },
    )
    .unwrap();
    let mut stored = rt.take_postings(&mut acc);
    rt.advance(&mut acc, day2).unwrap();
    stored.extend(rt.take_postings(&mut acc));
    rt.post(
        &mut acc,
        &ExternalTransaction {
            transaction_type: "withdrawal".into(),
            amount: dec!(80),
            value_date: day2,
        },
    )
    .unwrap();
    stored.extend(rt.take_postings(&mut acc));
    rt.advance(&mut acc, day3).unwrap();
    stored.extend(rt.take_postings(&mut acc));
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
            },
            &history,
        )
        .unwrap(),
        PostOutcome::Posted
    );
    rt.take_postings(&mut acc);
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(-30));

    // Conversely, on day2 after the 50+80 withdrawals (balance -30), a back-valued 40 fails validation on day2!
    let mut acc2 = rt.open_live(OpenParams::new(day1)).unwrap();
    rt.advance(&mut acc2, day2).unwrap();
    let h2 = rt.take_postings(&mut acc2);
    // Day2 has balance 0; day3 gets deposit 100.
    rt.advance(&mut acc2, day3).unwrap();
    let mut stored2 = h2;
    stored2.extend(rt.take_postings(&mut acc2));
    rt.post(
        &mut acc2,
        &ExternalTransaction {
            transaction_type: "deposit".into(),
            amount: dec!(100),
            value_date: day3,
        },
    )
    .unwrap();
    stored2.extend(rt.take_postings(&mut acc2));
    // Now open_day (day3) balance is 100, but day2 balance was 0 -> withdrawal on day2 rejects!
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
