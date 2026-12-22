//! The day of month of a monthly schedule.
mod common;
use common::rules::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

/// An interest-free loan paid monthly from a month after its start, on the day `day` gives.
fn loan(day: &str) -> AccountType {
    let mut p = AccountType::new("loan");
    p.add_position_type("principal");
    p.add_property_type("pay_day");
    p.add_date_type("maturity");
    p.add_date_type("pay_from");
    p.add_transaction_type("advance", false).credit("principal");
    p.add_transaction_type("repay", false).debit("principal");
    p.add_schedule_type(
        ScheduleType::new(
            "opening",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.start_date",
        )
        .with_end_date("account.start_date"),
    );
    p.add_schedule_type(
        ScheduleType::new(
            "repay",
            Frequency::Monthly,
            EndType::EndDate,
            "1",
            "account.start_date + months(1)",
        )
        .with_day_of_month(day)
        .with_end_date("account.maturity"),
    );
    p.add_scheduled_transaction("advance", "opening", Timing::StartOfDay, "advance", "1300");
    p.add_instalment_type(InstalmentType {
        timing: Timing::StartOfDay,
        schedule: "repay".into(),
        transaction_type: "repay".into(),
        solve_for_zero: "principal".into(),
        solve_for_date: "maturity".into(),
    });
    p
}

fn params(start: Date, pay_day: Decimal) -> OpenParams {
    OpenParams::new(start)
        .with_property("pay_day", pay_day)
        .with_date("maturity", d(2025, 2, 28))
        .with_date("pay_from", start)
}

fn repayments(rt: &AccountTypeRuntime, posted: &[Transaction]) -> Vec<Date> {
    let name = |t: &Transaction| rt.product().transaction_type_name(t.transaction_type);
    posted
        .iter()
        .filter(|t| name(t) == Some("repay"))
        .map(|t| t.value_date)
        .collect()
}

#[test]
fn a_loan_started_late_in_january_keeps_its_day() {
    let rt = AccountTypeRuntime::new(loan("day(account.start_date)")).unwrap();
    // the days from February 2024, a leap year, to February 2025
    for (start_day, days) in [
        (28, [28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28]),
        (29, [29, 29, 29, 29, 29, 29, 29, 29, 29, 29, 29, 29, 28]),
        (30, [29, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 28]),
        (31, [29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31, 31, 28]),
    ] {
        let expected: Vec<Date> = (0i8..)
            .zip(days)
            .map(|(i, day)| match i {
                0..=10 => d(2024, i + 2, day),
                _ => d(2025, i - 10, day),
            })
            .collect();
        let params = params(d(2024, 1, start_day), dec!(0));
        let mut forecast = rt.open(params.clone()).unwrap();
        assert_eq!(
            rt.calculate_payment(&mut forecast, true).unwrap().payment,
            dec!(100)
        );
        rt.forecast(&mut forecast, d(2025, 3, 31)).unwrap();
        assert_eq!(repayments(&rt, forecast.transactions()), expected);

        let mut live = rt.open_live(params).unwrap();
        rt.calculate_payment(&mut live, true).unwrap();
        rt.advance(&mut live, d(2025, 3, 31)).unwrap();
        assert_eq!(repayments(&rt, live.transactions()), expected);
        assert_eq!(live.positions(), [dec!(0)]);
    }
}

#[test]
fn the_day_must_be_a_whole_number_from_1_to_31() {
    let rt = AccountTypeRuntime::new(loan("account.pay_day")).unwrap();
    let start = d(2024, 1, 15);
    for day in [dec!(1), dec!(31), dec!(5.0)] {
        rt.open(params(start, day)).unwrap();
    }
    let refused = |e: Error, day: Decimal| {
        assert!(matches!(e, Error::InvalidParams(_)), "{e:?}");
        assert_eq!(
            e.message(),
            format!("schedule 'repay' day of month must be a whole number from 1 to 31, got {day}")
        );
    };
    for day in [dec!(0), dec!(32), dec!(-1), dec!(2.5), dec!(1000)] {
        refused(rt.open(params(start, day)).unwrap_err(), day);
        refused(rt.open_live(params(start, day)).unwrap_err(), day);

        // a change from the start date evaluates the schedules again
        let mut acc = rt.open(params(start, dec!(5))).unwrap();
        let before = serde_json::to_string(&acc).unwrap();
        let change = AccountChange::Property {
            name: "pay_day".into(),
            from: start,
            value: day,
        };
        refused(rt.apply_changes(&mut acc, &[change], &[]).unwrap_err(), day);
        assert_eq!(serde_json::to_string(&acc).unwrap(), before);
    }
}

#[test]
fn a_day_is_refused_at_load_unless_it_is_a_number_on_a_monthly_schedule() {
    let e = AccountTypeRuntime::new(loan("account.start_date")).unwrap_err();
    assert_eq!(
        e.message(),
        "in expression `account.start_date` of schedule 'repay': \
         the result must be a number, not a date"
    );
    let mut p = loan("1");
    p.schedule_types[1].frequency = Frequency::Daily;
    let e = AccountTypeRuntime::new(p).unwrap_err();
    assert!(matches!(e, Error::InvalidProduct(_)));
    let reason = "schedule 'repay' has a day of month, which only a monthly schedule can have";
    assert_eq!(e.message(), reason);

    // and in an account rule
    let rt = AccountTypeRuntime::new(loan("1")).unwrap();
    let daily = ScheduleType::new("x", Frequency::Daily, EndType::NoEnd, "1", "value_date");
    let r = AccountRule {
        id: "r".into(),
        effective_from: d(2024, 2, 1),
        effective_to: None,
        recorded_on: d(2024, 2, 1),
        action: RuleAction::Add(RuleBody::Schedule {
            definition: daily.with_day_of_month("1"),
            evaluated: None,
        }),
    };
    let e = rt.check_rules(&[r], &[]).unwrap_err();
    assert_eq!(
        e.message(),
        format!("rule r: {}", reason.replace("repay", "x"))
    );
}

#[test]
fn a_dated_change_moves_the_day() {
    let rt = AccountTypeRuntime::new(loan("day(account.pay_from)")).unwrap();
    let mut acc = rt.open_live(params(d(2024, 1, 10), dec!(0))).unwrap();
    rt.advance(&mut acc, d(2024, 3, 11)).unwrap();
    let dates = |acc: &LiveAccount| -> Vec<Date> {
        rt.instalments(acc)
            .into_iter()
            .map(|(date, _)| date)
            .collect()
    };
    assert_eq!(
        dates(&acc)[..4],
        [
            d(2024, 2, 10),
            d(2024, 3, 10),
            d(2024, 4, 10),
            d(2024, 5, 10)
        ]
    );
    rt.take_postings(&mut acc).unwrap();
    let change = AccountChange::Date {
        name: "pay_from".into(),
        from: d(2024, 3, 11),
        value: d(2024, 3, 31),
    };
    rt.apply_changes(&mut acc, &[change], &[]).unwrap();
    let moved = [
        d(2024, 2, 10),
        d(2024, 3, 10),
        d(2024, 3, 31),
        d(2024, 4, 30),
        d(2024, 5, 31),
    ];
    assert_eq!(dates(&acc)[..5], moved);
    // and is saved with the account
    let loaded = rt.load_state(rt.save_state(&acc).unwrap()).unwrap();
    assert_eq!(dates(&loaded)[..5], moved);
}

#[test]
fn an_account_rule_can_set_the_day() {
    let rt = AccountTypeRuntime::new(loan("day(account.start_date)")).unwrap();
    let mut acc = rt.open_live(params(d(2024, 1, 10), dec!(0))).unwrap();
    rt.advance(&mut acc, d(2024, 2, 15)).unwrap();
    rt.take_postings(&mut acc).unwrap();
    let with_day = |day: &str| {
        let mut definition = rt.product().schedule_types[1].clone();
        definition.start_date_expression = "value_date".into();
        definition.day_of_month_expression = Some(day.into());
        AccountChange::Attach(AccountRule {
            id: "month_end".into(),
            effective_from: d(2024, 2, 15),
            effective_to: None,
            recorded_on: d(2024, 2, 15),
            action: RuleAction::Replace(RuleBody::Schedule {
                definition,
                evaluated: None,
            }),
        })
    };
    let e = rt
        .apply_changes(&mut acc, &[with_day("30 + 2")], &[])
        .unwrap_err();
    assert!(
        e.message()
            .ends_with("must be a whole number from 1 to 31, got 32"),
        "{e}"
    );
    rt.apply_changes(&mut acc, &[with_day("30 + 1")], &[])
        .unwrap();
    let due = |acc: &LiveAccount, date| rt.is_schedule_due(acc, "repay", date).unwrap();
    let state = rt.save_state(&acc).unwrap();
    for acc in [acc, rt.load_state(state.clone()).unwrap()] {
        for date in [
            d(2024, 2, 10),
            d(2024, 2, 29),
            d(2024, 3, 31),
            d(2024, 4, 30),
        ] {
            assert!(due(&acc, date), "{date}");
        }
        for date in [d(2024, 2, 15), d(2024, 3, 10), d(2024, 3, 29)] {
            assert!(!due(&acc, date), "{date}");
        }
    }

    // a stored day that no month can have is refused
    let mut json = serde_json::to_value(&state).unwrap();
    assert_eq!(json["schedules"][1]["day_of_month"], 10);
    json["schedules"][1]["day_of_month"] = 40.into();
    let bad: AccountState = serde_json::from_value(json).unwrap();
    assert!(matches!(rt.load_state(bad), Err(Error::InvalidParams(_))));
}

#[test]
fn a_supplied_schedule_has_its_own_day_which_is_part_of_the_accounts_terms() {
    let rt = AccountTypeRuntime::new(loan("day(account.start_date)")).unwrap();
    let open = |day: i8| {
        let mut given = Schedule::new(d(2024, 2, 10), EndType::EndDate, Frequency::Monthly, 1)
            .with_day_of_month(day);
        given.end_date = Some(d(2025, 2, 28));
        rt.open_live(params(d(2024, 1, 10), dec!(0)).with_schedule("repay", given))
    };
    let mut twelfth = open(12).unwrap();
    assert!(
        rt.is_schedule_due(&twelfth, "repay", d(2024, 2, 12))
            .unwrap()
    );
    assert!(matches!(open(32), Err(Error::InvalidParams(_))));

    // a day-end computed under another day of month is stale; neither account has anything due yet
    let mut thirteenth = open(13).unwrap();
    rt.take_postings(&mut twelfth).unwrap();
    rt.take_postings(&mut thirteenth).unwrap();
    let pending = rt.pending(&thirteenth).unwrap();
    assert!(matches!(
        rt.roll(&mut twelfth, &pending),
        Err(Error::StalePending {
            reason: PendingStaleReason::TermsChanged,
            ..
        })
    ));
}

/// A schedule without an end stops 50 years after its own start, the account's 50 years after the
/// account's. One with an end runs to it. Forecast and live accounts agree.
#[test]
fn only_a_schedule_without_an_end_stops_at_its_horizon() {
    let mut p = AccountType::new("old_schedules");
    let old = "account.start_date - years(10)";
    let daily = |name, end| ScheduleType::new(name, Frequency::Daily, end, "1", old);
    p.add_schedule_type(daily("endless", EndType::NoEnd));
    p.add_schedule_type(
        daily("dated", EndType::EndDate).with_end_date("account.start_date + years(45)"),
    );
    p.add_schedule_type(daily("counted", EndType::EndRepeats).with_repeats("20000"));
    let rt = AccountTypeRuntime::new(p).unwrap();
    let start = d(2024, 1, 1);
    let forecast = rt.open(OpenParams::new(start)).unwrap();
    let live = rt.open_live(OpenParams::new(start)).unwrap();
    // 20,000 days from 1 January 2014 end on 3 October 2068: 54 years to 1 January 2068 are
    // 19,723 days, and day 277 of a leap year is 3 October
    for (name, last) in [
        ("endless", d(2064, 1, 1)),
        ("dated", d(2069, 1, 1)),
        ("counted", d(2068, 10, 3)),
    ] {
        let dates = rt.schedule_dates(&forecast, name).unwrap();
        assert_eq!((dates[0], *dates.last().unwrap()), (start, last), "{name}");
        assert!(rt.is_schedule_due(&live, name, last).unwrap());
        assert!(
            !rt.is_schedule_due(&live, name, last.tomorrow().unwrap())
                .unwrap()
        );
    }
}

/// A repayment schedule that began before the account keeps its dates more than 50 years after its
/// own start, up to its end date.
#[test]
fn an_old_schedule_with_an_end_date_is_repaid_to_that_date() {
    let mut p = loan("15");
    p.schedule_types[1].start_date_expression = "account.pay_from".into();
    let rt = AccountTypeRuntime::new(p).unwrap();
    let (start, maturity) = (d(2024, 1, 1), d(2070, 1, 15));
    let params = OpenParams::new(start)
        .with_property("pay_day", dec!(0))
        .with_date("maturity", maturity)
        .with_date("pay_from", d(2014, 1, 15));
    let mut acc = rt.open(params.clone()).unwrap();
    // 46 years of months, and one more: 1300 / 553 = 2.3508, so 2.36 is the cent that repays it
    let dates = rt.instalments(&acc);
    assert_eq!((dates.len(), dates.last().unwrap().0), (553, maturity));
    assert_eq!(
        rt.calculate_payment(&mut acc, true).unwrap().payment,
        dec!(2.36)
    );
    let live = rt.open_live(params).unwrap();
    assert!(rt.is_schedule_due(&live, "repay", maturity).unwrap());
    assert_eq!(rt.instalments(&live).len(), 553);
}
