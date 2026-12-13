mod common;
use common::rules::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn day(n: i8) -> Date {
    Date::new(2027, 1, n).unwrap()
}

fn once(name: &str, date: &str) -> ScheduleType {
    ScheduleType::new(name, Frequency::Daily, EndType::EndDate, "1", date).with_end_date(date)
}

fn eod_or_sod_loan(
    timing: Timing,
    first_payment: &str,
    maturity: i8,
    advance: Decimal,
) -> (AccountTypeRuntime, ForecastAccount) {
    let mut product = AccountType::new("audit-loan");
    product.add_position_type("principal");
    product.add_date_type("maturity");
    product.add_property_type("advance");
    product
        .add_transaction_type("advance", false)
        .credit("principal");
    product
        .add_transaction_type("payment", false)
        .debit("principal");
    product.add_schedule_type(once("advance", "account.start_date"));
    product.add_schedule_type(
        ScheduleType::new(
            "payments",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            first_payment,
        )
        .with_end_date("account.maturity"),
    );
    product.add_scheduled_transaction(
        "advance",
        "advance",
        Timing::StartOfDay,
        "advance",
        "account.advance",
    );
    product.add_instalment_type(InstalmentType {
        timing,
        schedule: "payments".into(),
        transaction_type: "payment".into(),
        solve_for_zero_position: "principal".into(),
        solve_for_date: "maturity".into(),
    });
    let rt = AccountTypeRuntime::new(product).unwrap();
    let acc = rt
        .open(
            OpenParams::new(day(1))
                .with_date("maturity", day(maturity))
                .with_property("advance", advance),
        )
        .unwrap();
    (rt, acc)
}

#[test]
fn b1_end_of_day_maturity_instalments_are_included_in_solver_cutoff() {
    let (rt, mut acc) = eod_or_sod_loan(Timing::EndOfDay, "account.start_date", 2, dec!(100));
    let solved = rt.calculate_payment(&mut acc, true).unwrap();
    assert_eq!(
        (solved.payment, solved.last_payment, solved.balance),
        (dec!(50), dec!(50), dec!(0))
    );
    rt.forecast(&mut acc, day(2)).unwrap();
    assert_eq!(rt.position(&acc, "principal").unwrap(), dec!(50));
    rt.forecast(&mut acc, day(3)).unwrap();
    assert_eq!(rt.position(&acc, "principal").unwrap(), dec!(0));

    // Fixing slot 1 at $40 solves only the maturity EOD slot ($60).
    rt.fix_instalment(&mut acc, day(1), dec!(40)).unwrap();
    let solved2 = rt.calculate_payment_from(&mut acc, day(2), true).unwrap();
    assert_eq!(
        (solved2.payment, solved2.last_payment),
        (dec!(60), dec!(60))
    );
    rt.forecast(&mut acc, day(3)).unwrap();
    assert_eq!(rt.position(&acc, "principal").unwrap(), dec!(0));

    // 3-slot $100.01 EOD loan adjusts final payment cleanly to 0 closing balance.
    let (rt3, mut acc3) = eod_or_sod_loan(Timing::EndOfDay, "account.start_date", 3, dec!(100.01));
    let solved3 = rt3.calculate_payment(&mut acc3, true).unwrap();
    assert_eq!(
        (solved3.payment, solved3.last_payment, solved3.balance),
        (dec!(33.34), dec!(33.33), dec!(0))
    );
    rt3.forecast(&mut acc3, day(4)).unwrap();
    assert_eq!(rt3.position(&acc3, "principal").unwrap(), dec!(0));
}

#[test]
fn b2_adjusted_solve_refuses_atomically_when_residual_is_nonzero() {
    let (base, _) = eod_or_sod_loan(
        Timing::StartOfDay,
        "account.start_date + days(1)",
        2,
        dec!(100.01),
    );
    let mut p = base.product().clone();
    p.add_transaction_type("match_payment", false)
        .debit("principal");
    p.add_trigger_transaction(
        "employer_match",
        "payment",
        "match_payment",
        "transaction.amount",
    );
    let rt = AccountTypeRuntime::new(p).unwrap();
    let mut acc = rt
        .open(
            OpenParams::new(day(1))
                .with_date("maturity", day(2))
                .with_property("advance", dec!(100.01)),
        )
        .unwrap();
    let before = serde_json::to_string(&acc).unwrap();
    let err = rt.calculate_payment(&mut acc, true).unwrap_err();
    assert!(matches!(err, Error::UnsolvablePayment(_)), "got {err:?}");
    assert_eq!(serde_json::to_string(&acc).unwrap(), before);
}

#[test]
fn b3_retired_frozen_schedule_fails_replay_atomically_across_compatible_upgrade() {
    let mut p = AccountType::new("replay-upgrade");
    p.version = 1;
    p.max_back_value_days = 10;
    p.add_position_type("balance");
    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("frozen_fee", false)
        .debit("balance")
        .frozen();
    p.add_schedule_type(once("fee_day", "date(2027, 1, 3)"));
    p.add_scheduled_transaction("frozen_fee", "fee_day", Timing::EndOfDay, "frozen_fee", "5");

    let rt1 = AccountTypeRuntime::new(p.clone()).unwrap();
    let mut acc = rt1.open_live(OpenParams::new(day(1))).unwrap();
    rt1.post(
        &mut acc,
        &ExternalTransaction {
            transaction_type: "deposit".into(),
            amount: dec!(1000),
            value_date: day(1),
        },
    )
    .unwrap();
    rt1.advance(&mut acc, day(5)).unwrap();
    let history: Vec<_> = rt1
        .take_postings(&mut acc)
        .unwrap()
        .into_iter()
        .filter(|t| t.value_date >= day(2))
        .collect();
    assert_eq!(rt1.position(&acc, "balance").unwrap(), dec!(995));

    let mut p2 = p;
    p2.version = 2;
    p2.compatible_versions = vec![1];
    p2.scheduled_transactions
        .retain(|tx| tx.name != "frozen_fee");
    let rt2 = AccountTypeRuntime::new(p2).unwrap();
    let mut upgraded = rt2.load_state(rt1.save_state(&acc).unwrap()).unwrap();
    let before = serde_json::to_string(&upgraded).unwrap();

    for amount in [dec!(10), dec!(0)] {
        let err = rt2
            .post_back_valued(
                &mut upgraded,
                &ExternalTransaction {
                    transaction_type: "deposit".into(),
                    amount,
                    value_date: day(2),
                },
                &history,
            )
            .unwrap_err();
        assert!(matches!(err, Error::AccountMismatch(_)), "got {err:?}");
        assert!(err.message().contains("frozen_fee"), "{}", err.message());
        assert_eq!(serde_json::to_string(&upgraded).unwrap(), before);
        assert_eq!(rt2.position(&upgraded, "balance").unwrap(), dec!(995));
    }
}

#[test]
fn b4_legacy_v02_adjusted_last_and_supplied_schedule_migrate_cleanly() {
    let adjusted_02_json = r#"{
      "product": "loan",
      "start_date": "2027-01-01",
      "positions": ["0"],
      "properties": ["100.01"],
      "dated_properties": [null],
      "dates": ["2027-01-04"],
      "schedules": [
        {
          "start_date": "2027-01-01",
          "end_type": "EndDate",
          "frequency": "Daily",
          "interval": 1,
          "adjustment": "NoAdjustment",
          "end_date": "2027-01-01",
          "number_of_repeats": 0,
          "include_dates": [],
          "exclude_dates": []
        },
        {
          "start_date": "2027-01-02",
          "end_type": "EndDate",
          "frequency": "Daily",
          "interval": 1,
          "adjustment": "NoAdjustment",
          "end_date": "2027-01-04",
          "number_of_repeats": 0,
          "include_dates": [],
          "exclude_dates": []
        }
      ],
      "transactions": [],
      "instalments": [[1, "33.34", false], [2, "33.34", false], [3, "33.33", true]],
      "adjusted_last": 3,
      "open_day": null,
      "next_sequence": 0,
      "snapshots": []
    }"#;

    let mut p = AccountType::new("loan");
    p.add_position_type("principal");
    p.add_date_type("maturity");
    p.add_property_type("draw");
    p.add_transaction_type("advance", false).credit("principal");
    p.add_transaction_type("payment", false).debit("principal");
    p.add_schedule_type(once("init", "account.start_date"));
    p.add_schedule_type(
        ScheduleType::new(
            "slots",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.start_date + days(1)",
        )
        .with_end_date("account.maturity"),
    );
    p.add_scheduled_transaction(
        "draw",
        "init",
        Timing::StartOfDay,
        "advance",
        "account.draw",
    );
    p.add_instalment_type(InstalmentType {
        timing: Timing::StartOfDay,
        schedule: "slots".into(),
        transaction_type: "payment".into(),
        solve_for_zero_position: "principal".into(),
        solve_for_date: "maturity".into(),
    });
    let rt = AccountTypeRuntime::new(p).unwrap();

    let mut legacy = rt
        .reopen(serde_json::from_str(adjusted_02_json).unwrap())
        .unwrap();
    let batch = [AccountChange::Property {
        name: "draw".into(),
        from: day(1),
        value: dec!(120),
    }];
    let solved = rt
        .apply_changes(&mut legacy, &batch, &[])
        .unwrap()
        .solved
        .unwrap();
    assert_eq!(solved.payment, dec!(40));
    assert_eq!(
        rt.instalments(&legacy),
        vec![(day(2), dec!(40)), (day(3), dec!(40)), (day(4), dec!(40))]
    );

    // A native 0.3 explicit user-fixed final slot IS preserved across reopen and re-solve.
    let mut native = rt
        .open(
            OpenParams::new(day(1))
                .with_date("maturity", day(4))
                .with_property("draw", dec!(100.01)),
        )
        .unwrap();
    rt.fix_instalment(&mut native, day(4), dec!(20)).unwrap();
    let mut native = rt
        .reopen(serde_json::from_str(&serde_json::to_string(&native).unwrap()).unwrap())
        .unwrap();
    rt.apply_changes(&mut native, &batch, &[]).unwrap();
    assert_eq!(
        rt.instalments(&native),
        vec![(day(2), dec!(50)), (day(3), dec!(50)), (day(4), dec!(20))]
    );

    // B4b: v0.2.0 AccountState without `supplied_schedules` preserves custom schedule across later Date change.
    let supplied_02_json = r#"{
      "product": "supplied",
      "version": 0,
      "shape": 3228061108409771688,
      "start_date": "2027-01-01",
      "open_day": "2027-01-01",
      "next_sequence": 0,
      "positions": ["0"],
      "properties": [],
      "dated_properties": [],
      "dates": ["2027-01-07"],
      "schedules": [
        {
          "start_date": "2027-01-01",
          "end_type": "NoEnd",
          "frequency": "Daily",
          "interval": 2,
          "adjustment": "NoAdjustment",
          "end_date": null,
          "number_of_repeats": 0,
          "include_dates": [],
          "exclude_dates": []
        }
      ],
      "snapshots": [["2027-01-01", ["0"]]]
    }"#;
    let mut sp = AccountType::new("supplied");
    sp.add_position_type("balance");
    sp.add_date_type("review");
    sp.add_transaction_type("bonus", false).credit("balance");
    sp.add_schedule_type(ScheduleType::new(
        "cadence",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    sp.add_scheduled_transaction("award", "cadence", Timing::EndOfDay, "bonus", "10");
    let srt = AccountTypeRuntime::new(sp).unwrap();
    let mut s_legacy = srt
        .load_state(serde_json::from_str(supplied_02_json).unwrap())
        .unwrap();
    let mut s_start = s_legacy.clone();
    srt.apply_changes(
        &mut s_start,
        &[AccountChange::Attach(rule(
            "add-rate-at-start",
            day(1),
            None,
            RuleAction::Add(RuleBody::Rate {
                name: "promo".into(),
                tiers: vec![RateTier {
                    from: Decimal::ZERO,
                    to: Decimal::MAX,
                    rate: dec!(0),
                }],
            }),
        ))],
        &[],
    )
    .unwrap();
    assert_eq!(srt.schedule(&s_start, "cadence").unwrap().interval, 2);
    srt.apply_changes(
        &mut s_legacy,
        &[AccountChange::Date {
            name: "review".into(),
            from: day(2),
            value: day(8),
        }],
        &[],
    )
    .unwrap();
    srt.advance(&mut s_legacy, day(5)).unwrap();
    assert_eq!(srt.position(&s_legacy, "balance").unwrap(), dec!(20));
}

#[test]
fn b5_b6_and_secondary_guards() {
    // B5a + S1: draining untaken postings invalidates Pending; foreign runtime cannot take_postings.
    struct Count;
    impl Namespace<AccountCore> for Count {
        fn root(&self) -> &str {
            "ext"
        }
        fn field(&self, path: &[&str]) -> Option<safe_expr::Reader<AccountCore>> {
            (path == ["count"]).then(|| {
                std::sync::Arc::new(|acc: &AccountCore| {
                    Ok(safe_expr::Value::Num(Decimal::from(
                        acc.transactions().len(),
                    )))
                }) as safe_expr::Reader<AccountCore>
            })
        }
    }

    let mut p = AccountType::new("bonus");
    p.add_position_type("balance");
    p.add_date_type("due");
    p.add_transaction_type("deposit", true).credit("balance");
    p.add_transaction_type("bonus", false).credit("balance");
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.due",
    ));
    p.add_scheduled_transaction(
        "add_bonus",
        "daily",
        Timing::EndOfDay,
        "bonus",
        "ext.count * 10",
    );
    let rt = AccountTypeRuntime::builder(p)
        .namespace(Count)
        .build()
        .unwrap();

    let mut a = rt
        .open_live(OpenParams::new(day(1)).with_date("due", day(1)))
        .unwrap();
    rt.post(
        &mut a,
        &ExternalTransaction {
            transaction_type: "deposit".into(),
            amount: dec!(100),
            value_date: day(1),
        },
    )
    .unwrap();
    let pend = rt.pending(&a).unwrap();
    let other_rt = AccountTypeRuntime::new(AccountType::new("other")).unwrap();
    assert!(matches!(
        other_rt.take_postings(&mut a),
        Err(Error::AccountMismatch(_))
    ));
    assert_eq!(rt.take_postings(&mut a).unwrap().len(), 1);
    let err = rt.roll(&mut a, &pend).unwrap_err();
    assert!(matches!(
        err,
        Error::StalePending {
            reason: PendingStaleReason::AccountChanged,
            ..
        }
    ));

    // B5b: different plain `due` dates produce distinct `terms_hash` and refuse cross-roll.
    let a1 = rt
        .open_live(OpenParams::new(day(1)).with_date("due", day(1)))
        .unwrap();
    let mut b1 = rt
        .open_live(OpenParams::new(day(1)).with_date("due", day(2)))
        .unwrap();
    let pend_a = rt.pending(&a1).unwrap();
    assert_ne!(pend_a.terms_hash, rt.pending(&b1).unwrap().terms_hash);
    assert!(matches!(
        rt.roll(&mut b1, &pend_a),
        Err(Error::StalePending {
            reason: PendingStaleReason::TermsChanged,
            ..
        })
    ));

    // B6: swapped positions in same-name product fail both `reopen` and `reopen_live`.
    let make_swap = |rev: bool| {
        let mut p = AccountType::new("savings");
        let names = if rev {
            ["fees", "balance"]
        } else {
            ["balance", "fees"]
        };
        for n in names {
            p.add_position_type(n);
        }
        p.add_transaction_type("deposit", true).credit("balance");
        AccountTypeRuntime::new(p).unwrap()
    };
    let rt_fwd = make_swap(false);
    let rt_rev = make_swap(true);
    let live = rt_fwd.open_live(OpenParams::new(day(1))).unwrap();
    let live_raw: LiveAccount =
        serde_json::from_str(&serde_json::to_string(&live).unwrap()).unwrap();
    assert!(matches!(
        rt_rev.reopen_live(live_raw),
        Err(Error::AccountMismatch(_))
    ));
    let fc = rt_fwd.open(OpenParams::new(day(1))).unwrap();
    let fc_raw: ForecastAccount =
        serde_json::from_str(&serde_json::to_string(&fc).unwrap()).unwrap();
    assert!(matches!(
        rt_rev.reopen(fc_raw),
        Err(Error::AccountMismatch(_))
    ));

    // S2: Solved.last_payment reports the actual final slot even when user-fixed.
    let (lrt, mut lacc) = eod_or_sod_loan(
        Timing::StartOfDay,
        "account.start_date + days(1)",
        4,
        dec!(100.01),
    );
    lrt.fix_instalment(&mut lacc, day(4), dec!(20)).unwrap();
    let solved = lrt.calculate_payment(&mut lacc, true).unwrap();
    assert_eq!(solved.last_payment, dec!(20));
    assert_eq!(
        lrt.instalments(&lacc),
        vec![
            (day(2), dec!(40.01)),
            (day(3), dec!(40)),
            (day(4), dec!(20))
        ]
    );

    // S3: `start_date` is reserved across positions, properties, and dates.
    for mut p_res in [
        AccountType::new("r1"),
        AccountType::new("r2"),
        AccountType::new("r3"),
    ] {
        match p_res.name.as_str() {
            "r1" => p_res.add_position_type("start_date"),
            "r2" => p_res.add_property_type("start_date"),
            _ => p_res.add_date_type("start_date"),
        }
        assert!(matches!(
            AccountTypeRuntime::new(p_res),
            Err(Error::InvalidProduct(_))
        ));
    }

    // S4: valuation_difference returns Arithmetic error instead of panicking on overflow.
    let mut ov_p = AccountType::new("ov");
    ov_p.add_transaction_type("d", true);
    let orig = vec![Transaction {
        value_date: day(1),
        transaction_type: 0,
        amount: Decimal::MAX,
        ..Default::default()
    }];
    let new = vec![Transaction {
        value_date: day(1),
        transaction_type: 0,
        amount: dec!(-1),
        ..Default::default()
    }];
    assert!(matches!(
        valuation_difference(&ov_p, &orig, &new),
        Err(Error::Arithmetic(_))
    ));

    // S6: get_fee crossing tier start boundary / negative `from`.
    let mut fee_rate = RateType::new("tier");
    fee_rate.add_tier(day(1), dec!(100), dec!(0.1));
    assert_eq!(
        fee_rate.get_fee(day(1), dec!(-10), dec!(10)).unwrap(),
        dec!(1.0)
    );
    assert_eq!(
        fee_rate.get_fee(day(1), dec!(-10), dec!(0)).unwrap()
            + fee_rate.get_fee(day(1), dec!(0), dec!(10)).unwrap(),
        dec!(1.0)
    );
    assert_eq!(
        fee_rate.get_fee(day(1), dec!(-10), dec!(-5)).unwrap(),
        dec!(0)
    );
}

#[test]
fn s5_paid_off_loan_can_suppress_remaining_instalment_slots() {
    let mut product = AccountType::new("loan-paid-off");
    product.add_position_type("principal");
    product.add_date_type("maturity");
    product
        .add_transaction_type("advance", false)
        .credit("principal");
    product
        .add_transaction_type("instalment", false)
        .debit("principal");
    product.add_schedule_type(once("opening", "account.start_date"));
    product.add_schedule_type(
        ScheduleType::new(
            "repayment",
            Frequency::Monthly,
            EndType::EndDate,
            "1",
            "date(2027, 2, 1)",
        )
        .with_end_date("account.maturity"),
    );
    product.add_scheduled_transaction("advance", "opening", Timing::StartOfDay, "advance", "100");
    product.add_instalment_type(InstalmentType {
        timing: Timing::StartOfDay,
        schedule: "repayment".into(),
        transaction_type: "instalment".into(),
        solve_for_zero_position: "principal".into(),
        solve_for_date: "maturity".into(),
    });

    let rt = AccountTypeRuntime::new(product).unwrap();
    let d1 = Date::new(2027, 1, 1).unwrap();
    let d2 = Date::new(2027, 2, 1).unwrap();
    let d3 = Date::new(2027, 3, 1).unwrap();
    let mut acc = rt
        .open(OpenParams::new(d1).with_date("maturity", d3))
        .unwrap();
    rt.fix_instalment(&mut acc, d2, dec!(100)).unwrap();

    let suppress_last = rule(
        "skip-final",
        Date::new(2027, 2, 2).unwrap(),
        None,
        RuleAction::Suppress {
            kind: RuleKind::Schedule,
            name: "repayment".into(),
        },
    );
    let applied = rt
        .apply_changes(
            &mut acc,
            &[AccountChange::Attach(suppress_last.clone())],
            &[],
        )
        .unwrap();
    assert!(applied.solved.is_none());
    assert_eq!(rt.instalments(&acc), [(d2, dec!(100))]);

    // Unpaid loan still rejects suppressing remaining slots atomically.
    let mut unpaid = rt
        .open(OpenParams::new(d1).with_date("maturity", d3))
        .unwrap();
    rt.fix_instalment(&mut unpaid, d2, dec!(50)).unwrap();
    let err = rt
        .apply_changes(&mut unpaid, &[AccountChange::Attach(suppress_last)], &[])
        .unwrap_err();
    assert!(matches!(err, Error::UnsolvablePayment(_)), "got {err:?}");
}
