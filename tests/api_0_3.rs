//! Tests for 0.3 API encapsulation, constructors/Default, non_exhaustive structs, and
//! BusinessDayCalculation rejection.
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn d(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).unwrap()
}

fn simple_product() -> AccountType {
    let mut p = AccountType::new("api_test");
    p.add_position_type("balance");
    p.add_property_type("fee");
    p.add_date_type("maturity");
    let mut dep = TransactionType::new("deposit", false);
    dep.credit("balance");
    p.transaction_types.push(dep);
    p.add_transaction_type("fee", false).debit("balance");
    p.add_schedule_type(ScheduleType {
        name: "monthly".into(),
        frequency: Frequency::Monthly,
        end_type: EndType::NoEnd,
        interval_expression: "1".into(),
        start_date_expression: "account.start_date".into(),
        ..Default::default()
    });
    p.add_scheduled_transaction("fee", "monthly", Timing::EndOfDay, "fee", "account.fee");
    p
}

#[test]
fn account_getters_and_open_params_constructors() {
    let rt = AccountTypeRuntime::new(simple_product()).unwrap();
    let start = d(2027, 1, 1);
    let maturity = d(2028, 1, 1);
    let custom_sched = Schedule::new(start, EndType::NoEnd, Frequency::Monthly, 2);
    let waiver = AccountRule {
        id: "w1".into(),
        effective_from: d(2027, 3, 1),
        effective_to: Some(d(2027, 4, 1)),
        recorded_on: start,
        action: RuleAction::Suppress {
            kind: RuleKind::ScheduledTransaction,
            name: "fee".into(),
        },
    };
    let mut acc = rt
        .open(
            OpenParams::new(start)
                .with_property("fee", PropertyValue::dated([(start, dec!(5))]))
                .with_date("maturity", DateValue::Dated([(start, maturity)].into()))
                .with_schedule("monthly", custom_sched.clone())
                .with_rule(waiver),
        )
        .unwrap();

    assert_eq!(acc.product(), "api_test");
    assert_eq!(acc.start_date(), start);
    assert_eq!(acc.positions(), &[Decimal::ZERO]);
    assert_eq!(acc.properties(), &[Decimal::ZERO]);
    assert_eq!(acc.dated_properties().len(), 1);
    assert_eq!(
        acc.dated_properties()[0].as_ref().unwrap().get(&start),
        Some(&dec!(5))
    );
    assert_eq!(acc.dates(), &[maturity]);
    assert_eq!(acc.dated_dates().len(), 1);
    assert_eq!(
        acc.dated_dates()[0].as_ref().unwrap().get(&start),
        Some(&maturity)
    );
    assert_eq!(acc.schedules(), &[custom_sched]);
    assert!(acc.transactions().is_empty());

    rt.forecast(&mut acc, d(2027, 1, 2)).unwrap();
    assert_eq!(acc.transactions().len(), 1);
    assert_eq!(acc.transactions()[0].amount, dec!(5.00));
    assert_eq!(acc.positions(), &[dec!(-5.00)]);
}

#[test]
fn account_properties_returns_scalar_values() {
    let rt = AccountTypeRuntime::new(simple_product()).unwrap();
    let start = d(2027, 1, 1);
    let acc = rt
        .open(
            OpenParams::new(start)
                .with_property("fee", dec!(7.50))
                .with_date("maturity", d(2028, 1, 1)),
        )
        .unwrap();
    assert_eq!(acc.properties(), &[dec!(7.50)]);
}

#[test]
fn non_exhaustive_return_types_and_config_defaults() {
    // Config structs support Default and clean constructors.
    let _ = AccountType::default();
    let _ = TransactionType::default();
    let _ = OpenParams::default();
    let _ = ScheduleType::default();
    assert_eq!(
        ScheduleType::default().business_day_adjustment,
        BusinessDayCalculation::AnyDay
    );

    let rt = AccountTypeRuntime::new(simple_product()).unwrap();
    let mut acc = rt
        .open_live(
            OpenParams::new(d(2027, 1, 1))
                .with_property("fee", dec!(5))
                .with_date("maturity", d(2028, 1, 1)),
        )
        .unwrap();

    let Applied { solved, .. } = rt.apply_changes(&mut acc, &[], &[]).unwrap();
    assert!(solved.is_none());

    let Pending {
        business_date,
        terms_hash,
        ..
    } = rt.pending(&acc).unwrap();
    assert_eq!(business_date, d(2027, 1, 1));
    assert_ne!(terms_hash, 0);

    let Resolved {
        schedules,
        scheduled_transactions,
        ..
    } = rt.resolved_on(&acc, d(2027, 1, 1)).unwrap();
    assert_eq!(schedules.len(), 1);
    assert!(matches!(schedules[0].1, Source::Product));
    assert_eq!(scheduled_transactions.len(), 1);

    let mut f1 = rt
        .open(
            OpenParams::new(d(2027, 1, 1))
                .with_property("fee", dec!(5))
                .with_date("maturity", d(2028, 1, 1)),
        )
        .unwrap();
    let mut f2 = rt
        .open(
            OpenParams::new(d(2027, 1, 1))
                .with_property("fee", dec!(7))
                .with_date("maturity", d(2028, 1, 1)),
        )
        .unwrap();
    rt.forecast(&mut f1, d(2027, 1, 2)).unwrap();
    rt.forecast(&mut f2, d(2027, 1, 2)).unwrap();
    let diff = valuation_difference(rt.product(), f1.transactions(), f2.transactions()).unwrap();
    let TransactionDifference {
        transaction_type,
        amount,
        ..
    } = &diff[&d(2027, 1, 1)][0];
    assert_eq!(transaction_type, "fee");
    assert_eq!(*amount, dec!(2.00));
}

fn std_calendar() -> Calendar {
    let mut cal = Calendar::new("US", true);
    cal.add("New Year's Day", d(2027, 1, 1));
    cal
}

#[test]
fn unresolved_business_day_adjustment_rejected_and_resolved_accepted_at_build() {
    for adj in [
        BusinessDayCalculation::NextBusinessDay,
        BusinessDayCalculation::PreviousBusinessDay,
        BusinessDayCalculation::ClosestBusinessDayOrNext,
        BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
    ] {
        let mut p = simple_product();
        p.schedule_types[0].business_day_adjustment = adj;
        let err = AccountTypeRuntime::new(p.clone()).unwrap_err();
        assert!(matches!(err, Error::InvalidProduct(_)));
        assert!(
            err.message().contains("monthly"),
            "unexpected error for {adj:?}: {}",
            err.message()
        );

        let rt = AccountTypeRuntime::builder(p)
            .calendar(std_calendar())
            .build()
            .unwrap();
        assert_eq!(rt.default_calendar_names(), &["US".to_string()]);
    }
}

#[test]
fn unresolved_business_day_adjustment_rejected_and_resolved_accepted_at_open_and_open_live() {
    let rt_no_cal = AccountTypeRuntime::new(simple_product()).unwrap();
    let rt_with_cal = AccountTypeRuntime::builder(simple_product())
        .calendar(std_calendar())
        .build()
        .unwrap();
    let start = d(2027, 1, 4);

    for adj in [
        BusinessDayCalculation::NextBusinessDay,
        BusinessDayCalculation::PreviousBusinessDay,
        BusinessDayCalculation::ClosestBusinessDayOrNext,
        BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
    ] {
        let bad_sched =
            Schedule::new(start, EndType::NoEnd, Frequency::Monthly, 1).with_adjustment(adj);
        let params = OpenParams::new(start)
            .with_property("fee", dec!(5))
            .with_schedule("monthly", bad_sched);

        let err_open = rt_no_cal.open(params.clone()).unwrap_err();
        assert!(matches!(err_open, Error::InvalidParams(_)));
        assert!(err_open.message().contains("monthly"));
        let err_live = rt_no_cal.open_live(params).unwrap_err();
        assert!(matches!(err_live, Error::InvalidParams(_)));
        assert!(err_live.message().contains("monthly"));

        // Resolves cleanly when the runtime provides the default calendar.
        let ok_sched =
            Schedule::new(start, EndType::NoEnd, Frequency::Monthly, 1).with_adjustment(adj);
        let ok_params = OpenParams::new(start)
            .with_property("fee", dec!(5))
            .with_schedule("monthly", ok_sched);
        assert!(rt_with_cal.open(ok_params.clone()).is_ok());
        assert!(rt_with_cal.open_live(ok_params).is_ok());

        // Unknown rule calendar rejected via OpenParams::rules.
        let bad_def = ScheduleType::new(
            "extra",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "account.start_date",
        )
        .with_adjustment(adj)
        .with_calendars(["MISSING"]);
        let rule = AccountRule {
            id: "r1".into(),
            effective_from: start,
            effective_to: None,
            recorded_on: start,
            action: RuleAction::Add(RuleBody::Schedule {
                definition: bad_def,
                evaluated: None,
            }),
        };
        let rule_params = OpenParams::new(start)
            .with_property("fee", dec!(5))
            .with_rule(rule);
        assert!(matches!(
            rt_with_cal.open(rule_params.clone()),
            Err(Error::InvalidRule(_))
        ));
        assert!(matches!(
            rt_with_cal.open_live(rule_params),
            Err(Error::InvalidRule(_))
        ));
    }
}

#[test]
fn unresolved_business_day_adjustment_rejected_at_load_state_reopen_and_rules() {
    let rt = AccountTypeRuntime::new(simple_product()).unwrap();
    let start = d(2027, 1, 4);
    let mut acc = rt
        .open_live(OpenParams::new(start).with_property("fee", dec!(5)))
        .unwrap();

    // Reject on load_state when a stored schedule requires a calendar that is absent.
    let base_state = rt.save_state(&acc).unwrap();
    for adj in [
        BusinessDayCalculation::NextBusinessDay,
        BusinessDayCalculation::PreviousBusinessDay,
        BusinessDayCalculation::ClosestBusinessDayOrNext,
        BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
    ] {
        let mut bad_state = base_state.clone();
        bad_state.schedules[0].adjustment = adj;
        let err = rt.load_state(bad_state).unwrap_err();
        assert!(matches!(err, Error::InvalidParams(_)));
        assert!(err.message().contains("monthly"));
    }

    // Reject on reopen when a deserialised ForecastAccount carries an unresolvable adjustment.
    let forecast_acc = rt
        .open(OpenParams::new(start).with_property("fee", dec!(5)))
        .unwrap();
    let mut acc_json = serde_json::to_value(&forecast_acc).unwrap();
    acc_json["schedules"][0]["adjustment"] = serde_json::json!("NextBusinessDay");
    let bad_acc: ForecastAccount = serde_json::from_value(acc_json).unwrap();
    let err = rt.reopen(bad_acc).unwrap_err();
    assert!(matches!(err, Error::InvalidParams(_)));
    assert!(err.message().contains("monthly"));

    // Reject on reopen_live when a deserialised LiveAccount carries an unresolvable adjustment.
    let mut live_json = serde_json::to_value(&acc).unwrap();
    live_json["schedules"][0]["adjustment"] = serde_json::json!("NextBusinessDay");
    let bad_live: LiveAccount = serde_json::from_value(live_json).unwrap();
    let err = rt.reopen_live(bad_live).unwrap_err();
    assert!(matches!(err, Error::InvalidParams(_)));
    assert!(err.message().contains("monthly"));

    // Reject on apply_changes and check_rules for an account schedule rule with no calendar.
    let bad_def = ScheduleType::new(
        "monthly",
        Frequency::Monthly,
        EndType::NoEnd,
        "1",
        "account.start_date",
    )
    .with_adjustment(BusinessDayCalculation::PreviousBusinessDay);
    let bad_rule = AccountRule {
        id: "sched-replace".into(),
        effective_from: d(2027, 2, 1),
        effective_to: None,
        recorded_on: start,
        action: RuleAction::Replace(RuleBody::Schedule {
            definition: bad_def,
            evaluated: None,
        }),
    };
    let err = rt
        .apply_changes(&mut acc, &[AccountChange::Attach(bad_rule.clone())], &[])
        .unwrap_err();
    assert!(matches!(err, Error::InvalidRule(_)));
    assert!(err.message().contains("sched-replace"));
    assert!(matches!(
        rt.check_rules(&[bad_rule], &[]),
        Err(Error::InvalidRule(_))
    ));

    // Reject on load_state and check_rules when a stored rule's evaluated schedule has
    // a mismatched adjustment even if definition has NoAdjustment.
    let mut bad_eval = Schedule::new(d(2027, 2, 1), EndType::NoEnd, Frequency::Monthly, 1);
    bad_eval.adjustment = BusinessDayCalculation::ClosestBusinessDayOrNext;
    let tampered_rule = AccountRule {
        id: "sched-eval".into(),
        effective_from: d(2027, 2, 1),
        effective_to: None,
        recorded_on: start,
        action: RuleAction::Replace(RuleBody::Schedule {
            definition: ScheduleType::new(
                "monthly",
                Frequency::Monthly,
                EndType::NoEnd,
                "1",
                "account.start_date",
            ),
            evaluated: Some(bad_eval),
        }),
    };
    assert!(matches!(
        rt.check_rules(std::slice::from_ref(&tampered_rule), &[]),
        Err(Error::InvalidRule(_))
    ));
    let mut tampered_state = base_state;
    tampered_state.rules.push(tampered_rule);
    let err = rt.load_state(tampered_state).unwrap_err();
    assert!(matches!(err, Error::InvalidRule(_)));
    assert!(err.message().contains("sched-eval"));
}

#[test]
fn error_enum_traits_and_variants() {
    use std::error::Error as StdError;

    let raw = safe_expr::Error::new("division by zero");
    let formula: Error = raw.clone().into();
    assert_eq!(formula, Error::Formula(raw));
    assert_eq!(formula.message(), "division by zero");
    assert_eq!(formula.to_string(), "division by zero");
    assert!(formula.source().is_some());

    let day = d(2027, 1, 1);
    let cases = [
        (Error::InvalidProduct("bad product".into()), "bad product"),
        (Error::InvalidParams("bad params".into()), "bad params"),
        (Error::InvalidRule("bad rule".into()), "bad rule"),
        (Error::AccountMismatch("mismatch".into()), "mismatch"),
        (
            Error::StalePending {
                business_date: day,
                reason: PendingStaleReason::BusinessDateMismatch(day),
            },
            "the pending day-end is for 2027-01-01, the business date is 2027-01-01",
        ),
        (
            Error::StalePending {
                business_date: day,
                reason: PendingStaleReason::TermsChanged,
            },
            "the pending day-end for 2027-01-01 was computed under other account rules",
        ),
        (
            Error::StalePending {
                business_date: day,
                reason: PendingStaleReason::ProductChanged,
            },
            "the pending day-end for 2027-01-01 was computed under another product version",
        ),
        (
            Error::StalePending {
                business_date: day,
                reason: PendingStaleReason::AccountChanged,
            },
            "the pending day-end for 2027-01-01 is stale: the account changed after it was computed",
        ),
        (
            Error::StalePending {
                business_date: day,
                reason: PendingStaleReason::ShapeMismatch,
            },
            "the pending day-end for 2027-01-01 doesn't match the account's product",
        ),
        (
            Error::UntakenPostings,
            "take the postings of earlier calls first",
        ),
        (
            Error::OutsideBackValueWindow {
                value_date: d(2027, 1, 1),
                earliest: d(2027, 1, 10),
            },
            "value date 2027-01-01 is before the earliest back-valuation date 2027-01-10",
        ),
        (Error::UnsolvablePayment("no root".into()), "no root"),
        (Error::Arithmetic("overflow".into()), "overflow"),
    ];
    for (err, expected) in cases {
        assert_eq!(err.message(), expected);
        assert_eq!(err.to_string(), expected);
        assert!(err.source().is_none());
        assert_eq!(err.clone(), err);
    }
}
