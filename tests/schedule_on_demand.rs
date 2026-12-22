use transaction_rules::*;

fn d(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).unwrap()
}

fn schedules() -> Vec<Schedule> {
    let mut v = Vec::new();
    for (start, freq, day, interval) in [
        (d(2025, 1, 1), Frequency::Daily, None, 1),
        (d(2025, 1, 3), Frequency::Daily, None, 3),
        (d(2025, 1, 31), Frequency::Monthly, None, 1),
        (d(2024, 1, 31), Frequency::Monthly, None, 1),
        (d(2024, 1, 29), Frequency::Monthly, None, 1),
        (d(2025, 1, 15), Frequency::Monthly, None, 2),
        (d(2025, 2, 10), Frequency::Monthly, Some(31), 1),
        (d(2025, 11, 30), Frequency::Monthly, Some(31), 1),
        (d(2025, 1, 1), Frequency::Monthly, Some(31), 3),
    ] {
        let new = |end| {
            let mut s = Schedule::new(start, end, freq, interval);
            s.day_of_month = day;
            s
        };
        v.push(new(EndType::NoEnd));
        let mut e = new(EndType::EndDate);
        e.end_date = Some(d(2026, 6, 30));
        v.push(e);
        let mut r = new(EndType::EndRepeats);
        r.number_of_repeats = 5;
        v.push(r);
        let mut x = new(EndType::NoEnd);
        x.include_dates = vec![d(2025, 3, 7)];
        x.exclude_dates = vec![d(2025, 2, 28), d(2025, 1, 4)];
        v.push(x);
    }
    v
}

#[test]
fn is_due_on_agrees_with_get_all_dates() {
    let to = d(2028, 12, 31);
    for s in schedules() {
        let all: std::collections::HashSet<Date> =
            s.get_all_dates(to, None).unwrap().into_iter().collect();
        let mut day = d(2024, 11, 1);
        while day <= to {
            assert_eq!(
                s.is_due(day, None).unwrap(),
                all.contains(&day),
                "{s:?} on {day}"
            );
            day = day.tomorrow().unwrap();
        }
    }
}

#[test]
fn month_end_is_due_on_the_last_day_of_every_month_from_the_first_month_end() {
    let s =
        Schedule::new(d(2027, 2, 10), EndType::NoEnd, Frequency::Monthly, 1).with_day_of_month(31);
    assert!(!s.is_due(d(2027, 2, 10), None).unwrap());
    assert!(s.is_due(d(2027, 2, 28), None).unwrap());
    assert!(s.is_due(d(2027, 3, 31), None).unwrap());
    assert!(s.is_due(d(2027, 4, 30), None).unwrap());
    assert!(!s.is_due(d(2027, 4, 29), None).unwrap());
    let nov =
        Schedule::new(d(2026, 11, 30), EndType::NoEnd, Frequency::Monthly, 1).with_day_of_month(31);
    assert!(nov.is_due(d(2026, 11, 30), None).unwrap());
    assert!(nov.is_due(d(2027, 1, 31), None).unwrap());
}

#[test]
fn a_month_end_schedule_drives_a_forecast() {
    let mut p = AccountType::new("me");
    p.add_position_type("count");
    p.add_transaction_type("tick", true).credit("count");
    p.add_schedule_type(
        ScheduleType::new(
            "me",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "end_of_month(account.start_date) + days(1)",
        )
        .with_day_of_month("31"),
    );
    p.add_scheduled_transaction("tick", "me", Timing::EndOfDay, "tick", "1");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let acc = rt
        .open(OpenParams {
            start_date: Some(d(2027, 2, 10)),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        &rt.schedule_dates(&acc, "me").unwrap()[..3],
        &[d(2027, 3, 31), d(2027, 4, 30), d(2027, 5, 31)]
    );
}

#[test]
fn zero_interval_schedules_are_due_only_on_their_first_date() {
    let cases = [
        (
            Frequency::Daily,
            None,
            d(2027, 2, 10),
            d(2027, 2, 10),
            d(2027, 2, 11),
        ),
        (
            Frequency::Monthly,
            None,
            d(2027, 2, 10),
            d(2027, 2, 10),
            d(2027, 3, 10),
        ),
        (
            Frequency::Monthly,
            Some(31),
            d(2027, 2, 10),
            d(2027, 2, 28),
            d(2027, 3, 31),
        ),
    ];
    for (freq, day, start, first, later) in cases {
        let mut s = Schedule::new(start, EndType::NoEnd, freq, 0);
        s.day_of_month = day;
        assert_eq!(s.get_all_dates(d(2027, 12, 31), None).unwrap(), vec![first]);
        assert!(
            s.is_due(first, None).unwrap(),
            "{freq:?} should be due on {first}"
        );
        assert!(
            !s.is_due(later, None).unwrap(),
            "{freq:?} should not be due on {later}"
        );
    }
}
