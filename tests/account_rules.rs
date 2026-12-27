mod common;
use common::rules::*;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn rt() -> AccountTypeRuntime {
    AccountTypeRuntime::new(fee_test_product(false)).unwrap()
}
fn msg(r: Result<(), Error>) -> String {
    let err = r.unwrap_err();
    assert!(matches!(err, Error::InvalidRule(_)), "unexpected {err:?}");
    err.message().to_string()
}

#[test]
fn overlapping_suppresses_are_refused() {
    // example 7
    let a = rule(
        "a",
        d(2027, 2, 1),
        Some(d(2027, 5, 1)),
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    let b = rule(
        "b",
        d(2027, 4, 1),
        None,
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    assert_eq!(
        msg(rt().check_rules(&[a.clone(), b], &[])),
        "rule b overlaps rule a for scheduled transaction monthly_fee"
    );
    let c = rule(
        "c",
        d(2027, 5, 1),
        None,
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    rt().check_rules(&[a, c], &[]).unwrap(); // touching periods are fine
}

#[test]
fn a_replace_and_a_suppress_may_not_overlap() {
    // example 7
    let r = rule(
        "r",
        d(2027, 2, 1),
        None,
        RuleAction::Replace(scheduled(
            "monthly_fee",
            "month_end",
            Timing::EndOfDay,
            "monthly_fee",
            "2",
        )),
    );
    let s = rule(
        "s",
        d(2027, 3, 1),
        Some(d(2027, 4, 1)),
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    assert_eq!(
        msg(rt().check_rules(&[r, s], &[])),
        "rule s overlaps rule r for scheduled transaction monthly_fee"
    );
}

#[test]
fn names_must_resolve() {
    let x = rule(
        "x",
        d(2027, 2, 1),
        None,
        suppress(RuleKind::ScheduledTransaction, "nope"),
    );
    assert_eq!(
        msg(rt().check_rules(&[x], &[])),
        "rule x: the product has no scheduled transaction 'nope'"
    );
    let y = rule(
        "y",
        d(2027, 2, 1),
        None,
        RuleAction::Add(scheduled(
            "so",
            "account:nope",
            Timing::StartOfDay,
            "standing_order_out",
            "1",
        )),
    );
    assert_eq!(
        msg(rt().check_rules(&[y], &[])),
        "rule y: no account schedule 'nope'"
    );
    let z = rule(
        "z",
        d(2027, 2, 1),
        None,
        RuleAction::Add(scheduled(
            "so",
            "daily",
            Timing::StartOfDay,
            "transfer",
            "1",
        )),
    );
    assert_eq!(
        msg(rt().check_rules(&[z], &[])),
        "rule z: unknown transaction type 'transfer'"
    );
}

#[test]
fn a_replace_keeps_its_type_and_timing() {
    // R3.4
    let r = rule(
        "r",
        d(2027, 2, 1),
        None,
        RuleAction::Replace(scheduled(
            "monthly_fee",
            "month_end",
            Timing::StartOfDay,
            "monthly_fee",
            "2",
        )),
    );
    assert_eq!(
        msg(rt().check_rules(&[r], &[])),
        "rule r: a replacement keeps the timing of scheduled transaction monthly_fee"
    );
}

#[test]
fn trigger_cycles_through_product_triggers_are_refused() {
    // example 8
    let mut p = fee_test_product(false);
    p.add_trigger_transaction("a_b", "deposit", "sweep_out", "0");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let r = rule(
        "r",
        d(2027, 2, 1),
        None,
        RuleAction::Add(trigger("b_a", "sweep_out", "deposit", "0")),
    );
    assert_eq!(
        msg(rt.check_rules(&[r], &[])),
        "rule r: triggered transactions form a cycle: deposit -> sweep_out -> deposit"
    );
}

#[test]
fn expressions_must_compile() {
    let r = rule(
        "r",
        d(2027, 2, 1),
        None,
        RuleAction::Add(scheduled(
            "so",
            "daily",
            Timing::StartOfDay,
            "standing_order_out",
            "account.nope",
        )),
    );
    assert!(msg(rt().check_rules(&[r], &[])).starts_with("rule r: in expression `account.nope`"));
}

#[test]
fn rate_checks() {
    // example 19, R3.12
    let short = rule(
        "s",
        d(2027, 3, 1),
        None,
        RuleAction::Replace(rate("interest", &[(dec!(0), dec!(50000), dec!(0.07))])),
    );
    rt().check_rules(&[short], &[]).unwrap(); // reach is an attach-only check
    let gap = rule(
        "g",
        d(2027, 3, 1),
        None,
        RuleAction::Replace(rate(
            "interest",
            &[
                (dec!(0), dec!(10), dec!(0.01)),
                (dec!(20), dec!(1000000000000), dec!(0.02)),
            ],
        )),
    );
    assert_eq!(
        msg(rt().check_rules(&[gap], &[])),
        "rule g: rate tiers must start at 0 and be contiguous"
    );
    let inverted = rule(
        "i",
        d(2027, 3, 1),
        None,
        RuleAction::Replace(rate("interest", &[(dec!(0), dec!(0), dec!(0.01))])),
    );
    assert_eq!(
        msg(rt().check_rules(&[inverted], &[])),
        "rule i: a rate tier must have from < to"
    );
    let sup = rule(
        "u",
        d(2027, 3, 1),
        None,
        suppress(RuleKind::Rate, "interest"),
    );
    assert_eq!(
        msg(rt().check_rules(&[sup], &[])),
        "rule u: a rate table cannot be suppressed; replace it with a zero rate"
    );
}

#[test]
fn an_add_may_reuse_a_product_name() {
    // account namespace (R9.2)
    let r = rule(
        "r",
        d(2027, 2, 1),
        None,
        RuleAction::Add(scheduled(
            "monthly_fee",
            "daily",
            Timing::StartOfDay,
            "standing_order_out",
            "1",
        )),
    );
    rt().check_rules(&[r], &[]).unwrap();
}

#[test]
fn product_expressions_cannot_read_account_rates() {
    // example 19, R2.6
    let mut p = fee_test_product(false);
    p.scheduled_transactions[0].amount_expression =
        "accountRate.bonus.get_rate(value_date, 1)".into();
    let err = AccountTypeRuntime::new(p).unwrap_err();
    assert!(matches!(err, Error::Formula(_)));
    assert!(err.message().contains("accountRate"));
}

#[test]
fn the_account_rate_root_is_reserved() {
    let e = AccountTypeRuntime::builder(fee_test_product(false))
        .namespace(per_account::<u8>("accountRate"))
        .build()
        .unwrap_err();
    assert!(matches!(e, Error::InvalidProduct(_)));
    assert_eq!(
        e.message(),
        "the namespace root 'accountRate' is reserved for account rate tables"
    );
}

#[test]
fn a_cancelled_version_does_not_hide_an_overlap() {
    let from = d(2027, 2, 1);
    let end = d(2027, 5, 1);
    let action = suppress(RuleKind::ScheduledTransaction, "monthly_fee");
    let a = rule("a", from, Some(end), action.clone());
    let b = rule("b", d(2027, 3, 1), Some(d(2027, 3, 1)), action.clone());
    let c = rule(
        "c",
        d(2027, 4, 1),
        None,
        RuleAction::Replace(scheduled(
            "monthly_fee",
            "month_end",
            Timing::EndOfDay,
            "monthly_fee",
            "1",
        )),
    );
    rt().check_rules(&[a.clone(), b.clone()], &[]).unwrap();
    assert_eq!(
        msg(rt().check_rules(&[a, b, c], &[])),
        "rule c overlaps rule a for scheduled transaction monthly_fee"
    );
}

#[test]
fn kind_conflicts_identify_the_offending_rule() {
    let from = d(2027, 2, 1);
    let conflict = rule(
        "conflict",
        from,
        None,
        RuleAction::Add(trigger("fee", "deposit", "monthly_fee", "0")),
    );
    let valid = rule(
        "valid",
        from,
        None,
        RuleAction::Add(trigger("other", "deposit", "sweep_out", "0")),
    );
    let runtime = AccountTypeRuntime::new(fee_test_product(true)).unwrap();
    let error = msg(runtime.check_rules(&[conflict, valid], &[]));
    assert!(error.starts_with("rule conflict: frozen type"));
    assert!(error.contains("may be triggered only by frozen types"));
}

#[test]
fn custom_environment_cannot_supply_the_reserved_root() {
    let error = AccountTypeRuntime::builder(fee_test_product(false))
        .environment(|env| {
            assert!(env.compile("accountRate").is_err());
            env.variable("accountRate", |_| Ok(Value::Num(dec!(1))));
        })
        .build()
        .unwrap_err();
    assert!(matches!(error, Error::InvalidProduct(_)));
    assert_eq!(
        error.message(),
        "the namespace root 'accountRate' is reserved for account rate tables"
    );
}

fn open_fee(rt: &AccountTypeRuntime, start: Date, rules: Vec<AccountRule>) -> LiveAccount {
    let mut acc = rt
        .open_live(OpenParams {
            start_date: Some(start),
            rules,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        rt.post(
            &mut acc,
            &ExternalTransaction {
                transaction_type: "deposit".into(),
                amount: dec!(1000),
                value_date: start,
                detail: None
            },
        )
        .unwrap(),
        PostOutcome::Posted
    );
    acc
}

fn fees(rt: &AccountTypeRuntime, ts: &[Transaction]) -> Vec<(Date, rust_decimal::Decimal)> {
    ts.iter()
        .filter(|t| rt.product().transaction_type_name(t.transaction_type) == Some("monthly_fee"))
        .map(|t| (t.value_date, t.amount))
        .collect()
}

#[test]
fn fee_waiver_suppresses_the_fee_for_the_period() {
    let rt = AccountTypeRuntime::new(fee_test_product(true)).unwrap();
    let waiver = rule(
        "w",
        d(2027, 2, 1),
        Some(d(2027, 5, 1)),
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    let mut acc = open_fee(&rt, d(2027, 1, 1), vec![waiver]);
    rt.advance(&mut acc, d(2027, 6, 1)).unwrap();
    assert_eq!(
        fees(&rt, &rt.take_postings(&mut acc).unwrap()),
        vec![(d(2027, 1, 31), dec!(5)), (d(2027, 5, 31), dec!(5))]
    );
}

#[test]
fn a_replacement_runs_in_the_product_rules_slot() {
    let mut p = fee_test_product(false);
    p.add_transaction_type("observation", false)
        .credit("accrued");
    p.add_scheduled_transaction(
        "observe_fee",
        "month_end",
        Timing::EndOfDay,
        "observation",
        "account.balance",
    );
    let rt = AccountTypeRuntime::new(p).unwrap();
    let cheaper = rule(
        "c",
        d(2027, 2, 1),
        None,
        RuleAction::Replace(scheduled(
            "monthly_fee",
            "month_end",
            Timing::EndOfDay,
            "monthly_fee",
            "2",
        )),
    );
    let after_fee = rule(
        "after",
        d(2027, 2, 1),
        None,
        RuleAction::Add(scheduled(
            "after_fee",
            "month_end",
            Timing::EndOfDay,
            "standing_order_out",
            "account.balance",
        )),
    );
    let mut acc = open_fee(&rt, d(2027, 1, 1), vec![after_fee, cheaper]);
    rt.advance(&mut acc, d(2027, 3, 1)).unwrap();
    let postings = rt.take_postings(&mut acc).unwrap();
    assert_eq!(
        fees(&rt, &postings),
        vec![(d(2027, 1, 31), dec!(5)), (d(2027, 2, 28), dec!(2))]
    );
    let tail = &postings[postings.len() - 2..];
    assert_eq!(
        tail.iter()
            .map(|t| (
                rt.product().transaction_type_name(t.transaction_type),
                t.amount
            ))
            .collect::<Vec<_>>(),
        vec![
            (Some("observation"), dec!(993)),
            (Some("standing_order_out"), dec!(993))
        ]
    );
}

#[test]
fn resolved_on_reports_sources() {
    let rt = rt();
    let w = rule(
        "w",
        d(2027, 2, 1),
        Some(d(2027, 5, 1)),
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    let acc = open_fee(&rt, d(2027, 1, 1), vec![w]);
    let r = rt.resolved_on(&acc, d(2027, 3, 1)).unwrap();
    assert_eq!(
        r.scheduled_transactions,
        vec![("accrual".into(), Source::Product)]
    );
    let r = rt.resolved_on(&acc, d(2027, 5, 1)).unwrap();
    assert_eq!(
        r.scheduled_transactions,
        vec![
            ("accrual".into(), Source::Product),
            ("monthly_fee".into(), Source::Product)
        ]
    );
}

#[test]
fn an_account_with_no_rules_shares_the_product_plan() {
    let rt = rt();
    let a = open_fee(&rt, d(2027, 1, 1), vec![]);
    let b = open_fee(&rt, d(2027, 1, 1), vec![]);
    assert!(AccountCore::shares_plan_with(&a, &b));
}

#[test]
fn trigger_adds_keep_their_first_names_slot_across_versions() {
    let mut p = fee_test_product(false);
    p.add_trigger_transaction("first", "deposit", "sweep_out", "1");
    p.add_trigger_transaction("second", "deposit", "sweep_out", "2");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let start = d(2027, 2, 1);
    let earlier = d(2027, 1, 1);
    let action = |name, amount| RuleAction::Add(trigger(name, "deposit", "sweep_out", amount));
    let rules = vec![
        rule("a1", earlier, Some(start), action("a", "3")),
        rule("b", start, None, action("b", "4")),
        rule("a2", start, None, action("a", "5")),
        rule(
            "replace",
            start,
            None,
            RuleAction::Replace(trigger("first", "deposit", "sweep_out", "6")),
        ),
    ];
    let mut acc = rt
        .open_live(OpenParams {
            start_date: Some(earlier),
            rules,
            ..Default::default()
        })
        .unwrap();
    rt.advance(&mut acc, start).unwrap();
    rt.take_postings(&mut acc).unwrap();
    rt.post(
        &mut acc,
        &ExternalTransaction {
            value_date: start,
            transaction_type: "deposit".into(),
            amount: dec!(1000),
            detail: None,
        },
    )
    .unwrap();
    let postings = rt.take_postings(&mut acc).unwrap();
    assert_eq!(
        postings.iter().map(|tx| tx.amount).collect::<Vec<_>>(),
        vec![dec!(1000), dec!(6), dec!(2), dec!(5), dec!(4)]
    );
    assert_eq!(
        rt.resolved_on(&acc, start).unwrap().triggers,
        vec![
            (
                "first".into(),
                Source::Replaced {
                    id: "replace".into()
                }
            ),
            ("second".into(), Source::Product),
            ("a".into(), Source::Added { id: "a2".into() }),
            ("b".into(), Source::Added { id: "b".into() }),
        ]
    );
}

#[test]
fn open_evaluates_schedules_with_final_rates_and_overwrites_supplied_bodies() {
    let mut p = fee_test_product(false);
    p.add_date_type("payday");
    p.schedule_types[0].interval_expression =
        "10000 * accountType.interest.get_rate(account.start_date, 1)".into();
    let rt = AccountTypeRuntime::new(p).unwrap();
    let start = d(2027, 1, 1);
    let from = d(2027, 1, 2);
    let payday = d(2027, 1, 3);
    let rules = vec![
        rule(
            "payment",
            from,
            None,
            RuleAction::Add(scheduled(
                "payment",
                "account:pay",
                Timing::EndOfDay,
                "standing_order_out",
                "25",
            )),
        ),
        rule(
            "schedule",
            from,
            None,
            RuleAction::Add(RuleBody::Schedule {
                definition: ScheduleType::new(
                    "pay",
                    Frequency::Daily,
                    EndType::NoEnd,
                    "100 * accountRate.bonus.get_rate(account.start_date, 1) + account.balance",
                    "account.payday",
                ),
                evaluated: Some(Schedule::new(from, EndType::NoEnd, Frequency::Daily, 1)),
            }),
        ),
        rule(
            "negotiated",
            start,
            None,
            RuleAction::Replace(rate(
                "interest",
                &[(dec!(0), dec!(1000000000000), dec!(0.0002))],
            )),
        ),
        rule(
            "bonus",
            from,
            None,
            RuleAction::Add(rate("bonus", &[(dec!(0), dec!(1000000000000), dec!(0.02))])),
        ),
        rule(
            "pause",
            payday,
            Some(d(2027, 1, 4)),
            suppress(RuleKind::Schedule, "daily"),
        ),
    ];
    let acc = rt
        .open(OpenParams {
            start_date: Some(start),
            dates: vec![(
                "payday".into(),
                DateValue::Dated([(start, start), (from, payday)].into()),
            )],
            rules,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(acc.schedules()[0].interval, 2);
    assert_eq!(
        rt.schedule_dates(&acc, "daily").unwrap()[..2],
        [start, d(2027, 1, 5)]
    );
    let RuleAction::Add(RuleBody::Schedule {
        evaluated: Some(schedule),
        ..
    }) = &rt.rules(&acc)[1].action
    else {
        panic!("missing evaluated schedule")
    };
    assert_eq!(schedule.interval, 2);
    let resolved = rt.resolved_on(&acc, payday).unwrap();
    assert_eq!(
        resolved.schedules,
        vec![
            ("month_end".into(), Source::Product),
            (
                "pay".into(),
                Source::Added {
                    id: "schedule".into()
                }
            ),
        ]
    );
    assert_eq!(
        resolved.rates,
        vec![
            (
                "interest".into(),
                Source::Replaced {
                    id: "negotiated".into()
                }
            ),
            ("bonus".into(), Source::Added { id: "bonus".into() }),
        ]
    );

    // Reopen rebuilds the forecast plan using the stored schedule evaluation.
    let mut acc = rt
        .reopen(serde_json::from_str(&serde_json::to_string(&acc).unwrap()).unwrap())
        .unwrap();
    let external = group_by_date(vec![ExternalTransaction {
        transaction_type: "deposit".into(),
        amount: dec!(1000),
        value_date: start,
        detail: None,
    }]);
    rt.forecast_with_external(&mut acc, d(2027, 1, 6), &external)
        .unwrap();
    let payments = acc
        .transactions()
        .iter()
        .filter(|t| {
            rt.product().transaction_type_name(t.transaction_type) == Some("standing_order_out")
        })
        .map(|t| (t.value_date, t.amount))
        .collect::<Vec<_>>();
    assert_eq!(
        payments,
        vec![(payday, dec!(25)), (d(2027, 1, 5), dec!(25))]
    );
}

#[test]
fn opening_with_rules_checks_the_account_start_and_rate_reach() {
    let rt = rt();
    let start = d(2027, 2, 1);
    let open = |rule| {
        rt.open_live(OpenParams {
            start_date: Some(start),
            rules: vec![rule],
            ..Default::default()
        })
    };
    let before_start = rule(
        "early",
        d(2027, 1, 31),
        None,
        suppress(RuleKind::Schedule, "daily"),
    );
    let err = open(before_start).unwrap_err();
    assert!(matches!(err, Error::InvalidRule(_)));
    assert!(err.message().starts_with("rule early:"));
    let short = rule(
        "short",
        start,
        None,
        RuleAction::Replace(rate("interest", &[(dec!(0), dec!(50000), dec!(0.07))])),
    );
    let err = open(short).unwrap_err();
    assert!(matches!(err, Error::InvalidRule(_)));
    assert!(err.message().starts_with("rule short:"));
}

#[test]
fn resolved_scheduled_transactions_follow_the_days_posting_order() {
    let rt = rt();
    let day = d(2027, 1, 1);
    let addition = rule(
        "early",
        day,
        None,
        RuleAction::Add(scheduled(
            "early_payment",
            "daily",
            Timing::StartOfDay,
            "standing_order_out",
            "1",
        )),
    );
    let acc = rt
        .open(OpenParams {
            start_date: Some(day),
            rules: vec![addition],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        rt.resolved_on(&acc, day).unwrap().scheduled_transactions,
        vec![
            ("early_payment".into(), Source::Added { id: "early".into() }),
            ("accrual".into(), Source::Product),
            ("monthly_fee".into(), Source::Product),
        ]
    );
}

#[test]
fn instalments_follow_a_suppressed_and_replaced_schedule() {
    let rt = AccountTypeRuntime::new(common::mortgage::product()).unwrap();
    let mut params = common::mortgage::params();
    let march = d(2025, 3, 15);
    let april = d(2025, 4, 15);
    params.rules = vec![
        rule(
            "holiday",
            d(2025, 2, 1),
            Some(march),
            suppress(RuleKind::Schedule, "redemption"),
        ),
        rule(
            "shift",
            march,
            Some(april),
            RuleAction::Replace(RuleBody::Schedule {
                definition: ScheduleType::new(
                    "redemption",
                    Frequency::Monthly,
                    EndType::NoEnd,
                    "1",
                    "value_date + days(5)",
                ),
                evaluated: None,
            }),
        ),
    ];
    let mut acc = rt.open(params).unwrap();
    assert_eq!(
        &rt.schedule_dates(&acc, "redemption").unwrap()[..2],
        &[d(2025, 3, 20), april]
    );
    rt.apply_calculated_instalment(&mut acc, dec!(2500))
        .unwrap();
    rt.forecast(&mut acc, april).unwrap();
    let payments = acc
        .transactions()
        .iter()
        .filter(|t| rt.product().transaction_type_name(t.transaction_type) == Some("redemption"))
        .map(|t| (t.value_date, t.amount))
        .collect::<Vec<_>>();
    assert_eq!(
        payments,
        vec![(d(2025, 3, 20), dec!(2500)), (april, dec!(2500))]
    );
}

#[test]
fn an_account_with_rules_does_not_share_the_product_plan() {
    let rt = rt();
    let plain = open_fee(&rt, d(2027, 1, 1), vec![]);
    let with_rule = open_fee(
        &rt,
        d(2027, 1, 1),
        vec![rule(
            "w",
            d(2027, 2, 1),
            None,
            suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
        )],
    );
    assert!(!AccountCore::shares_plan_with(&plain, &with_rule));
}

#[test]
fn multiple_suppressions_on_one_rule_apply_only_within_their_periods() {
    let rt = rt();
    let mut acc = open_fee(
        &rt,
        d(2027, 1, 1),
        vec![
            rule(
                "w1",
                d(2027, 2, 1),
                Some(d(2027, 3, 1)),
                suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
            ),
            rule(
                "w2",
                d(2027, 4, 1),
                Some(d(2027, 5, 1)),
                suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
            ),
        ],
    );
    assert_eq!(
        rt.resolved_on(&acc, d(2027, 1, 31))
            .unwrap()
            .scheduled_transactions,
        vec![
            ("accrual".into(), Source::Product),
            ("monthly_fee".into(), Source::Product),
        ]
    );
    assert_eq!(
        rt.resolved_on(&acc, d(2027, 2, 28))
            .unwrap()
            .scheduled_transactions,
        vec![("accrual".into(), Source::Product)]
    );
    assert_eq!(
        rt.resolved_on(&acc, d(2027, 3, 31))
            .unwrap()
            .scheduled_transactions,
        vec![
            ("accrual".into(), Source::Product),
            ("monthly_fee".into(), Source::Product),
        ]
    );
    assert_eq!(
        rt.resolved_on(&acc, d(2027, 4, 30))
            .unwrap()
            .scheduled_transactions,
        vec![("accrual".into(), Source::Product)]
    );
    rt.advance(&mut acc, d(2027, 6, 1)).unwrap();
    let fees: Vec<Date> = rt
        .take_postings(&mut acc)
        .unwrap()
        .into_iter()
        .filter(|t| rt.product().transaction_type_name(t.transaction_type) == Some("monthly_fee"))
        .map(|t| t.value_date)
        .collect();
    assert_eq!(fees, vec![d(2027, 1, 31), d(2027, 3, 31), d(2027, 5, 31)]);
}

#[test]
fn resolved_on_reports_replaced_and_omits_suppressed_product_schedules() {
    let rt = rt();
    let acc = open_fee(
        &rt,
        d(2027, 1, 1),
        vec![
            rule(
                "s",
                d(2027, 2, 1),
                Some(d(2027, 3, 1)),
                suppress(RuleKind::Schedule, "month_end"),
            ),
            rule(
                "r",
                d(2027, 3, 1),
                Some(d(2027, 4, 1)),
                RuleAction::Replace(RuleBody::Schedule {
                    definition: ScheduleType::new(
                        "month_end",
                        Frequency::Monthly,
                        EndType::NoEnd,
                        "1",
                        "date(2027, 3, 15)",
                    ),
                    evaluated: None,
                }),
            ),
        ],
    );
    assert_eq!(
        rt.resolved_on(&acc, d(2027, 1, 15)).unwrap().schedules,
        vec![
            ("daily".into(), Source::Product),
            ("month_end".into(), Source::Product),
        ]
    );
    assert_eq!(
        rt.resolved_on(&acc, d(2027, 2, 15)).unwrap().schedules,
        vec![("daily".into(), Source::Product)]
    );
    assert_eq!(
        rt.resolved_on(&acc, d(2027, 3, 15)).unwrap().schedules,
        vec![
            ("daily".into(), Source::Product),
            ("month_end".into(), Source::Replaced { id: "r".into() }),
        ]
    );
}

#[test]
fn added_trigger_versions_must_share_trigger_and_generated_types() {
    let rt = rt();
    let v1 = rule(
        "t1",
        d(2027, 1, 1),
        Some(d(2027, 2, 1)),
        RuleAction::Add(trigger("sweep", "deposit", "sweep_out", "1")),
    );
    let diff_trigger = rule(
        "t2",
        d(2027, 2, 1),
        None,
        RuleAction::Add(trigger("sweep", "withdrawal", "sweep_out", "1")),
    );
    let err = rt
        .check_rules(&[v1.clone(), diff_trigger], &[])
        .unwrap_err();
    assert!(matches!(err, Error::InvalidRule(_)));
    assert!(
        err.message().contains("versions of an added rule share"),
        "{}",
        err.message()
    );

    let diff_generated = rule(
        "t3",
        d(2027, 2, 1),
        None,
        RuleAction::Add(trigger("sweep", "deposit", "standing_order_out", "1")),
    );
    let err = rt.check_rules(&[v1, diff_generated], &[]).unwrap_err();
    assert!(matches!(err, Error::InvalidRule(_)));
    assert!(
        err.message().contains("versions of an added rule share"),
        "{}",
        err.message()
    );
}
