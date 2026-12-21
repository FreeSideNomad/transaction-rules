use rust_decimal_macros::dec;
use transaction_rules::*;

fn d(m: i8, day: i8) -> Date {
    Date::new(2027, m, day).unwrap()
}

fn rule(id: &str, from: Date, to: Option<Date>, action: RuleAction) -> AccountRule {
    AccountRule {
        id: id.into(),
        effective_from: from,
        effective_to: to,
        recorded_on: d(6, 1),
        action,
    }
}

fn close(id: &str, to: Date) -> AccountChange {
    AccountChange::Close {
        id: id.into(),
        effective_to: to,
    }
}

#[test]
fn the_date_and_rate_batch_splits_postings_at_exact_boundaries() {
    let mut product = AccountType::new("interest-payment");
    product.add_position_type("balance");
    product.add_date_type("end_date");
    product
        .add_transaction_type("credit", false)
        .credit("balance");
    product
        .add_rate_type("interest")
        .add_tier(d(1, 1), dec!(100), dec!(0.1))
        .add_tier(d(3, 1), dec!(200), dec!(0.2));
    product.add_schedule_type(
        ScheduleType::new(
            "month-end",
            Frequency::MonthEnd,
            EndType::EndDate,
            "1",
            "account.start_date",
        )
        .with_end_date("account.end_date"),
    );
    product.add_scheduled_transaction(
        "interest",
        "month-end",
        Timing::EndOfDay,
        "credit",
        "100 * accountType.interest.get_rate(account.start_date, 50)",
    );
    let replacement = |id, from, to, rate| {
        rule(
            id,
            from,
            to,
            RuleAction::Replace(RuleBody::Rate {
                name: "interest".into(),
                tiers: vec![RateTier {
                    from: dec!(0),
                    to: dec!(200),
                    rate,
                }],
            }),
        )
    };
    let rt = AccountTypeRuntime::new(product).unwrap();
    let original = replacement("original", d(1, 1), None, dec!(0.3));
    let mut acc = rt
        .open_live(OpenParams {
            start_date: Some(d(1, 1)),
            dates: vec![("end_date".into(), d(2, 28).into())],
            rules: vec![original],
            ..Default::default()
        })
        .unwrap();

    rt.advance(&mut acc, d(2, 1)).unwrap();
    let january = rt.take_postings(&mut acc);
    assert_eq!(
        january
            .iter()
            .map(|t| (t.value_date, t.amount))
            .collect::<Vec<_>>(),
        [(d(1, 31), dec!(30))]
    );

    let second = replacement("second", d(2, 28), Some(d(4, 30)), dec!(0.4));
    rt.apply_changes(
        &mut acc,
        &[
            AccountChange::Attach(second),
            AccountChange::Date {
                name: "end_date".into(),
                from: d(2, 15),
                value: d(4, 30),
            },
            close("original", d(2, 28)),
        ],
        &[],
    )
    .unwrap();

    assert_eq!(
        rt.resolved_on(&acc, d(2, 27)).unwrap().rates[0].1,
        Source::Replaced {
            id: "original".into()
        }
    );
    assert_eq!(
        rt.resolved_on(&acc, d(2, 28)).unwrap().rates[0].1,
        Source::Replaced {
            id: "second".into()
        }
    );
    assert_eq!(
        rt.resolved_on(&acc, d(4, 30)).unwrap().rates[0].1,
        Source::Product
    );

    rt.advance(&mut acc, d(5, 1)).unwrap();
    assert_eq!(
        rt.take_postings(&mut acc)
            .iter()
            .map(|t| (t.value_date, t.amount))
            .collect::<Vec<_>>(),
        [
            (d(2, 28), dec!(40)),
            (d(3, 31), dec!(40)),
            (d(4, 30), dec!(10))
        ],
    );
}

#[test]
fn invalid_batch_rolls_back_dated_terms_and_rule_closures() {
    let mut product = AccountType::new("atomic");
    product.add_property_type("amount");
    product.add_date_type("end_date");
    product
        .add_rate_type("interest")
        .add_tier(d(1, 1), dec!(100), dec!(0.1));
    let rt = AccountTypeRuntime::new(product).unwrap();
    let mut acc = rt
        .open_live(
            OpenParams::new(d(1, 1))
                .with_property("amount", dec!(1))
                .with_date("end_date", d(3, 1)),
        )
        .unwrap();
    let sub = |id, from| {
        rule(
            id,
            from,
            None,
            RuleAction::Replace(RuleBody::Rate {
                name: "interest".into(),
                tiers: vec![RateTier {
                    from: dec!(0),
                    to: dec!(100),
                    rate: dec!(0.2),
                }],
            }),
        )
    };
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Attach(sub("first", d(1, 1)))],
        &[],
    )
    .unwrap();
    let before = serde_json::to_string(&rt.save_state(&acc).unwrap()).unwrap();
    let pending = rt.pending(&acc).unwrap();

    assert!(matches!(
        rt.apply_changes(
            &mut acc,
            &[
                close("first", d(2, 2)),
                AccountChange::Attach(sub("overlap", d(2, 1))),
                AccountChange::Date {
                    name: "end_date".into(),
                    from: d(2, 1),
                    value: d(4, 1)
                },
                AccountChange::Property {
                    name: "amount".into(),
                    from: d(2, 1),
                    value: dec!(2)
                },
            ],
            &[]
        ),
        Err(Error::InvalidRule(_))
    ));
    assert_eq!(
        serde_json::to_string(&rt.save_state(&acc).unwrap()).unwrap(),
        before
    );
    rt.roll(&mut acc, &pending).unwrap();
}

#[test]
fn a_paid_off_loan_can_remove_its_remaining_instalment_slots() {
    let mut product = AccountType::new("loan");
    product.add_position_type("principal");
    product.add_date_type("maturity");
    product
        .add_transaction_type("advance", false)
        .credit("principal");
    product
        .add_transaction_type("instalment", false)
        .debit("principal");
    product.add_schedule_type(
        ScheduleType::new(
            "opening",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.start_date",
        )
        .with_end_date("account.start_date"),
    );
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
    let mut acc = rt
        .open(OpenParams::new(d(1, 1)).with_date("maturity", d(3, 1)))
        .unwrap();
    rt.fix_instalment(&mut acc, d(2, 1), dec!(100)).unwrap();
    rt.forecast(&mut acc, d(2, 1)).unwrap();
    assert_eq!(rt.position(&acc, "principal").unwrap(), dec!(0));
    let holiday = rule(
        "skip-final",
        d(2, 2),
        None,
        RuleAction::Suppress {
            kind: RuleKind::Schedule,
            name: "repayment".into(),
        },
    );
    let applied = rt
        .apply_changes(&mut acc, &[AccountChange::Attach(holiday)], &[])
        .unwrap();
    assert!(applied.solved.is_none());
    assert_eq!(rt.instalments(&acc), [(d(2, 1), dec!(100))]);
}

#[test]
fn disjoint_trigger_rules_can_be_superseded_in_one_batch() {
    let mut product = AccountType::new("trigger-phases");
    product.add_position_type("balance");
    product
        .add_transaction_type("first", false)
        .credit("balance");
    product
        .add_transaction_type("second", false)
        .credit("balance");
    let rt = AccountTypeRuntime::new(product).unwrap();
    let trigger = |name: &str, from: &str, to: &str| {
        RuleAction::Add(RuleBody::Trigger(TriggeredTransaction {
            name: name.into(),
            trigger: from.into(),
            generated: to.into(),
            amount_expression: "1".into(),
        }))
    };
    let old = rule(
        "old",
        d(1, 1),
        None,
        trigger("old-direction", "first", "second"),
    );
    let new = rule(
        "new",
        d(2, 1),
        None,
        trigger("new-direction", "second", "first"),
    );
    let mut acc = rt
        .open_live(OpenParams::new(d(1, 1)).with_rule(old))
        .unwrap();

    rt.apply_changes(
        &mut acc,
        &[close("old", d(2, 1)), AccountChange::Attach(new)],
        &[],
    )
    .unwrap();
    for (date, external, generated) in [(d(1, 31), "first", "second"), (d(2, 1), "second", "first")]
    {
        rt.advance(&mut acc, date).unwrap();
        rt.post(
            &mut acc,
            &ExternalTransaction {
                transaction_type: external.into(),
                amount: dec!(1),
                value_date: date,
            },
        )
        .unwrap();
        let names: Vec<_> = rt
            .take_postings(&mut acc)
            .into_iter()
            .map(|t| {
                rt.product()
                    .transaction_type_name(t.transaction_type)
                    .unwrap()
            })
            .collect();
        assert_eq!(names, [external, generated]);
    }
}

#[test]
fn a_future_property_change_does_not_modify_an_earlier_schedule_segment() {
    let mut product = AccountType::new("future-terms");
    product.add_position_type("balance");
    product.add_property_type("interval");
    product.add_date_type("end_date");
    product
        .add_transaction_type("deposit", false)
        .credit("balance");
    product.add_schedule_type(
        ScheduleType::new(
            "daily",
            Frequency::Daily,
            EndType::EndDate,
            "account.interval[date(2027, 1, 5)]",
            "account.start_date",
        )
        .with_end_date("account.end_date"),
    );
    product.add_scheduled_transaction("daily", "daily", Timing::StartOfDay, "deposit", "1");
    let rt = AccountTypeRuntime::new(product).unwrap();
    let mut acc = rt
        .open_live(
            OpenParams::new(d(1, 1))
                .with_property("interval", dec!(1))
                .with_date(
                    "end_date",
                    DateValue::Dated([(d(1, 1), d(1, 3)), (d(1, 2), d(1, 7))].into()),
                ),
        )
        .unwrap();
    rt.take_postings(&mut acc);
    rt.advance(&mut acc, d(1, 3)).unwrap();
    rt.take_postings(&mut acc);
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Property {
            name: "interval".into(),
            from: d(1, 5),
            value: dec!(2),
        }],
        &[],
    )
    .unwrap();
    rt.advance(&mut acc, d(1, 4)).unwrap();
    let dates: Vec<_> = rt
        .take_postings(&mut acc)
        .iter()
        .map(|t| t.value_date)
        .collect();
    assert_eq!(dates, [d(1, 4)]);
}

#[test]
fn an_account_date_does_not_reanchor_account_start_date() {
    let mut product = AccountType::new("start-date-shadow");
    product.add_date_type("start_date");
    product.add_schedule_type(ScheduleType::new(
        "monthly",
        Frequency::Monthly,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    let rt = AccountTypeRuntime::new(product).unwrap();
    let mut acc = rt.open(OpenParams::new(d(1, 1))).unwrap();
    assert_eq!(
        rt.schedule_dates(&acc, "monthly").unwrap()[..3],
        [d(1, 1), d(2, 1), d(3, 1)]
    );
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Date {
            name: "start_date".into(),
            from: d(2, 1),
            value: d(2, 15),
        }],
        &[],
    )
    .unwrap();
    assert_eq!(
        rt.evaluate(&acc, "account.start_date", d(2, 1)).unwrap(),
        Value::Date(d(1, 1))
    );
    assert_eq!(
        rt.schedule_dates(&acc, "monthly").unwrap()[..3],
        [d(1, 1), d(2, 1), d(3, 1)]
    );
}
