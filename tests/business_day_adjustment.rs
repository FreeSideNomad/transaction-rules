//! Comprehensive RED integration tests for business-day adjustments,
//! `business-calendar` re-exports, runtime calendar registration, schedules,
//! account rules, payment solving, live processing, replay, and persistence.
//!
//! Covers the full Codex review regression matrix (`C1–C11`, `M1–M17`).

use rust_decimal_macros::dec;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use transaction_rules::*;

fn d(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).unwrap()
}

fn cal_us() -> Calendar {
    let mut c = Calendar::new("US", false);
    c.add("New Year's Day", d(2027, 1, 1));
    c.add("Independence Day (Observed)", d(2027, 7, 5));
    c.add("Presidents' Day", d(2028, 2, 21));
    c
}

fn cal_ca() -> Calendar {
    let mut c = Calendar::new("CA", false);
    c.add("New Year's Day", d(2027, 1, 1));
    c.add("Canada Day", d(2027, 7, 1));
    c.add("Family Day", d(2028, 2, 21));
    c
}

fn cal_il() -> Calendar {
    let mut c = Calendar::new("IL", false).with_weekends(WeekendMask::FRIDAY_SATURDAY);
    c.add("Passover Eve", d(2027, 4, 21));
    c
}

fn cal_gb() -> Calendar {
    let mut c = Calendar::new("GB", false);
    c.add("Early May Bank Holiday", d(2027, 5, 3));
    c
}

fn rule(id: &str, from: Date, to: Option<Date>, action: RuleAction) -> AccountRule {
    AccountRule {
        id: id.into(),
        effective_from: from,
        effective_to: to,
        recorded_on: from,
        action,
    }
}

fn suppress(kind: RuleKind, name: &str) -> RuleAction {
    RuleAction::Suppress {
        kind,
        name: name.into(),
    }
}

fn scheduled_body(name: &str, schedule: &str, timing: Timing, tt: &str, amount: &str) -> RuleBody {
    RuleBody::ScheduledTransaction(ScheduledTransaction {
        name: name.into(),
        schedule: schedule.into(),
        timing,
        transaction_type: tt.into(),
        amount_expression: amount.into(),
    })
}

fn once(name: &str, date_expr: &str) -> ScheduleType {
    ScheduleType::new(name, Frequency::Daily, EndType::EndDate, "1", date_expr)
        .with_end_date(date_expr)
}

fn adjusted_fee_product(adjustment: BusinessDayAdjustment, cal_names: &[&str]) -> AccountType {
    let mut p = AccountType::new("adj-fee-product");
    p.max_back_value_days = 40;
    p.add_position_type("balance");
    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("fee", false).debit("balance");
    let mut sched = ScheduleType::new(
        "monthly",
        Frequency::Monthly,
        EndType::NoEnd,
        "1",
        "account.start_date",
    )
    .with_adjustment(adjustment);
    if !cal_names.is_empty() {
        sched = sched.with_calendars(cal_names.iter().copied());
    }
    p.add_schedule_type(sched);
    p.add_scheduled_transaction("fee", "monthly", Timing::EndOfDay, "fee", "5");
    p
}

/// Deterministic zero-interest loan with configurable repayment schedule and timing.
fn adjusted_loan_product(
    timing: Timing,
    first_payment_expr: &str,
    freq: Frequency,
    interval_expr: &str,
    end_type: EndType,
    adj: BusinessDayAdjustment,
) -> AccountType {
    let mut p = AccountType::new("adj-loan");
    p.add_position_type("principal");
    p.add_position_type("accrued");
    p.add_date_type("maturity");
    p.add_property_type("advance");
    p.add_property_type("daily_rate");
    p.add_transaction_type("advance", false).credit("principal");
    p.add_transaction_type("accrual", true).credit("accrued");
    p.add_transaction_type("payment", false).debit("principal");

    p.add_schedule_type(once("opening", "account.start_date"));
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    let mut repay = ScheduleType::new(
        "repayment",
        freq,
        end_type,
        interval_expr,
        first_payment_expr,
    )
    .with_adjustment(adj);
    if end_type == EndType::EndDate {
        repay = repay.with_end_date("account.maturity");
    }
    p.add_schedule_type(repay);

    p.add_scheduled_transaction(
        "advance",
        "opening",
        Timing::StartOfDay,
        "advance",
        "account.advance",
    );
    p.add_scheduled_transaction(
        "accrual",
        "daily",
        Timing::EndOfDay,
        "accrual",
        "account.principal * account.daily_rate",
    );
    p.add_instalment_type(InstalmentType {
        timing,
        schedule: "repayment".into(),
        transaction_type: "payment".into(),
        solve_for_zero_position: "principal".into(),
        solve_for_date: "maturity".into(),
    });
    p
}

struct CountingCalculator {
    calls: Arc<AtomicUsize>,
    closed_weekday: jiff::civil::Weekday,
}

impl BusinessDayCalculator for CountingCalculator {
    fn is_business_day(&self, date: Date) -> bool {
        self.calls.fetch_add(1, Ordering::Relaxed);
        date.weekday() != self.closed_weekday
            && date.weekday() != jiff::civil::Weekday::Saturday
            && date.weekday() != jiff::civil::Weekday::Sunday
    }
}

// =========================================================================
// 0. Re-exports & Standalone Calendar Crate Invariants (C2, M11–M14)
// =========================================================================

#[test]
fn business_calendar_reexports_weekends_aggregates_and_errors() {
    use jiff::civil::Weekday;

    // WeekendMask validation
    assert!(matches!(
        WeekendMask::from_bits(0b1000_0000),
        Err(CalendarError::InvalidWeekendMask(_))
    ));
    assert!(matches!(
        WeekendMask::from_bits(0b0111_1111),
        Err(CalendarError::InvalidWeekendMask(_))
    ));
    assert!(matches!(
        WeekendMask::new([
            Weekday::Monday,
            Weekday::Tuesday,
            Weekday::Wednesday,
            Weekday::Thursday,
            Weekday::Friday,
            Weekday::Saturday,
            Weekday::Sunday,
        ]),
        Err(CalendarError::InvalidWeekendMask(_))
    ));
    assert!(matches!(
        WeekendMask::FRIDAY_SATURDAY.union(
            WeekendMask::new([
                Weekday::Sunday,
                Weekday::Monday,
                Weekday::Tuesday,
                Weekday::Wednesday,
                Weekday::Thursday,
            ])
            .unwrap()
        ),
        Err(CalendarError::InvalidWeekendMask(_))
    ));
    assert_eq!(WeekendMask::NONE.bits(), 0);
    assert!(WeekendMask::FRIDAY_SATURDAY.contains(Weekday::Friday));
    assert!(!WeekendMask::FRIDAY_SATURDAY.contains(Weekday::Sunday));

    // HolidayDate + Calendar::combine merges heterogeneous weekend masks (M13)
    let us = cal_us();
    let il = cal_il();
    let combined = Calendar::combine("US_IL", false, &[&us, &il]).unwrap();
    assert!(combined.weekends().contains(Weekday::Friday));
    assert!(combined.weekends().contains(Weekday::Saturday));
    assert!(combined.weekends().contains(Weekday::Sunday));
    assert!(!combined.is_business_day(d(2027, 4, 21))); // IL holiday
    assert!(!combined.is_business_day(d(2027, 7, 5))); // US holiday
    assert!(!combined.is_business_day(d(2027, 7, 2))); // Friday (IL weekend)

    // AggregateCalendar error cases & intersection (non-sequential) semantics (C2, M13)
    assert!(matches!(
        AggregateCalendar::new(vec![]),
        Err(CalendarError::EmptyAggregate)
    ));
    let only_weekends = Calendar::new("WEEKEND_ONLY", false).with_weekends(
        WeekendMask::new([
            Weekday::Monday,
            Weekday::Tuesday,
            Weekday::Wednesday,
            Weekday::Thursday,
            Weekday::Friday,
        ])
        .unwrap(),
    );
    let only_weekdays = Calendar::new("WEEKDAY_ONLY", false);
    assert!(matches!(
        CalendarIndex::intersection(&[
            only_weekends.to_index().unwrap(),
            only_weekdays.to_index().unwrap(),
        ]),
        Err(CalendarError::NoBusinessDay)
    ));
    let agg_disjoint =
        AggregateCalendar::new(vec![Arc::new(only_weekends), Arc::new(only_weekdays)]).unwrap();
    assert!(matches!(
        agg_disjoint.try_get_calculated_business_day(
            d(2027, 2, 1),
            BusinessDayCalculation::ClosestBusinessDayOrNext,
        ),
        Err(CalendarError::NoBusinessDay)
    ));

    // A closes Mon & Wed; B closes Tue -> joint NextBusinessDay from Mon is Thu, not Wed!
    let mut cal_a = Calendar::new("A", false).with_weekends(WeekendMask::NONE);
    cal_a.add("Mon", d(2027, 2, 1));
    cal_a.add("Wed", d(2027, 2, 3));
    let mut cal_b = Calendar::new("B", false).with_weekends(WeekendMask::NONE);
    cal_b.add("Tue", d(2027, 2, 2));
    let agg = AggregateCalendar::new(vec![Arc::new(cal_a), Arc::new(cal_b)]).unwrap();
    let idx = agg.to_index().unwrap();
    assert_eq!(
        idx.try_get_calculated_business_day(d(2027, 2, 1), BusinessDayCalculation::NextBusinessDay)
            .unwrap(),
        d(2027, 2, 4)
    );

    // Closest tie-break selects the later date (Tuesday <- Wednesday -> Thursday => Thursday)
    let mut wed_holiday = Calendar::new("WED", false);
    wed_holiday.add("Midweek", d(2027, 2, 3));
    assert_eq!(
        wed_holiday
            .try_get_calculated_business_day(
                d(2027, 2, 3),
                BusinessDayCalculation::ClosestBusinessDayOrNext
            )
            .unwrap(),
        d(2027, 2, 4)
    );

    // Entirely closed month under Modified Following returns NoBusinessDayInMonth (M12)
    let mut closed_feb = Calendar::new("CLOSED_FEB", false);
    let mut day = d(2027, 2, 1);
    while day <= d(2027, 2, 28) {
        closed_feb.add("Closed", day);
        day = day.tomorrow().unwrap();
    }
    assert!(matches!(
        closed_feb.try_get_calculated_business_day(
            d(2027, 2, 15),
            BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious
        ),
        Err(CalendarError::NoBusinessDayInMonth {
            year: 2027,
            month: 2
        })
    ));

    // Fingerprint determinism (M11): holiday descriptions & insertion order do not matter; effective dates do.
    let mut c1 = Calendar::new("X", false);
    c1.add("Desc A", d(2027, 1, 1));
    c1.add("Desc B", d(2027, 7, 5));
    let mut c2 = Calendar::new("X", false);
    c2.add("Different B", d(2027, 7, 5));
    c2.add("Different A", d(2027, 1, 1));
    c2.add("Duplicate A", d(2027, 1, 1));
    assert_eq!(
        c1.to_index().unwrap().fingerprint(),
        c2.to_index().unwrap().fingerprint()
    );
    let mut c3 = c2.clone();
    c3.add("Extra", d(2027, 12, 24));
    assert_ne!(
        c1.to_index().unwrap().fingerprint(),
        c3.to_index().unwrap().fingerprint()
    );

    // Date::MIN / Date::MAX closed boundaries fail cleanly with checked errors (M12)
    let mut min_closed = Calendar::new("MIN_MAX_CLOSED", false).with_weekends(WeekendMask::NONE);
    let min_date = Date::MIN;
    let max_date = Date::MAX;
    min_closed.add("Min", min_date);
    min_closed.add("Max", max_date);
    let min_max_idx = min_closed.to_index().unwrap();
    assert!(matches!(
        min_max_idx.try_get_previous_business_day(min_date),
        Err(CalendarError::NoPreviousBusinessDay(_))
    ));
    assert!(matches!(
        min_max_idx.try_get_next_business_day(max_date),
        Err(CalendarError::NoNextBusinessDay(_))
    ));
    let _holiday_struct = HolidayDate {
        description: "Check".into(),
        value: d(2027, 1, 1),
    };
}

// =========================================================================
// 1. Schedule Arithmetic & Equivalence (C1, C2, C3, M1–M4)
// =========================================================================

#[test]
fn c1_backward_cutoff_includes_adjusted_previous_closest_and_modified_following() {
    let base_idx = Calendar::new("STD", false).to_index().unwrap();

    // Sat 2025-03-29 -> Fri 2025-03-28 under Previous and Closest
    for adj in [
        BusinessDayAdjustment::PreviousWorkingDay,
        BusinessDayAdjustment::ClosestWorkingDay,
    ] {
        let mut s = Schedule::new(d(2025, 3, 29), EndType::EndRepeats, Frequency::Daily, 1)
            .with_adjustment(adj);
        s.number_of_repeats = 1;

        assert_eq!(
            s.get_all_dates_with(d(2025, 3, 28), Some(&base_idx))
                .unwrap(),
            vec![d(2025, 3, 28)],
            "get_all_dates_with missed Fri 2025-03-28 for {adj:?}"
        );
        assert!(
            s.is_due_on_with(d(2025, 3, 28), Some(&base_idx)).unwrap(),
            "is_due_on_with missed Fri 2025-03-28 for {adj:?}"
        );
        assert!(!s.is_due_on_with(d(2025, 3, 29), Some(&base_idx)).unwrap());
    }

    // Modified Following on Sat 2025-05-31 (next business day is Mon 2025-06-02 in June) -> Fri 2025-05-30
    let mut mod_fol_month = Schedule::new(d(2025, 5, 31), EndType::EndRepeats, Frequency::Daily, 1)
        .with_adjustment(BusinessDayAdjustment::NextWorkingDayThisMonthOrPrevious);
    mod_fol_month.number_of_repeats = 1;
    assert_eq!(
        mod_fol_month
            .get_all_dates_with(d(2025, 5, 30), Some(&base_idx))
            .unwrap(),
        vec![d(2025, 5, 30)]
    );
    assert!(
        mod_fol_month
            .is_due_on_with(d(2025, 5, 30), Some(&base_idx))
            .unwrap()
    );

    // Modified Following on Sat 2025-03-29 when Mon 2025-03-31 is a holiday -> Fri 2025-03-28
    let mut mar_hol = Calendar::new("MAR_HOL", false);
    mar_hol.add("Month-end holiday", d(2025, 3, 31));
    let mar_idx = mar_hol.to_index().unwrap();
    let mut mod_fol_hol = Schedule::new(d(2025, 3, 29), EndType::EndRepeats, Frequency::Daily, 1)
        .with_adjustment(BusinessDayAdjustment::NextWorkingDayThisMonthOrPrevious);
    mod_fol_hol.number_of_repeats = 1;
    assert_eq!(
        mod_fol_hol
            .get_all_dates_with(d(2025, 3, 28), Some(&mar_idx))
            .unwrap(),
        vec![d(2025, 3, 28)]
    );
    assert!(
        mod_fol_hol
            .is_due_on_with(d(2025, 3, 28), Some(&mar_idx))
            .unwrap()
    );
}

#[test]
fn schedule_equivalence_across_all_adjustments_calendars_and_frequencies() {
    let us_idx = cal_us().to_index().unwrap();
    let ca_idx = cal_ca().to_index().unwrap();
    let il_idx = cal_il().to_index().unwrap();
    let us_ca_idx = CalendarIndex::intersection(&[us_idx.clone(), ca_idx.clone()]).unwrap();
    let us_il_idx = CalendarIndex::intersection(&[us_idx.clone(), il_idx.clone()]).unwrap();

    let calendars = [
        ("US", &us_idx),
        ("CA", &ca_idx),
        ("IL", &il_idx),
        ("US+CA", &us_ca_idx),
        ("US+IL", &us_il_idx),
    ];
    let adjustments = [
        BusinessDayAdjustment::NoAdjustment,
        BusinessDayAdjustment::NextWorkingDay,
        BusinessDayAdjustment::PreviousWorkingDay,
        BusinessDayAdjustment::ClosestWorkingDay,
        BusinessDayAdjustment::NextWorkingDayThisMonthOrPrevious,
    ];

    // Daily (interval 3), Monthly (31st across non-leap Feb 2027 & leap Feb 2028), MonthEnd (mid-month start!)
    let configs = [
        (
            "daily_3",
            d(2027, 1, 29),
            Frequency::Daily,
            3,
            d(2027, 7, 10),
        ),
        (
            "monthly_31",
            d(2027, 1, 31),
            Frequency::Monthly,
            1,
            d(2028, 4, 5),
        ),
        (
            "monthend_mid",
            d(2027, 1, 15),
            Frequency::MonthEnd,
            1,
            d(2028, 4, 5),
        ),
    ];

    for (cal_name, idx) in &calendars {
        for adj in adjustments {
            for (cfg_name, start, freq, interval, to) in &configs {
                let mut s =
                    Schedule::new(*start, EndType::EndDate, *freq, *interval).with_adjustment(adj);
                s.end_date = Some(*to);

                let all = s.get_all_dates_with(*to, Some(idx)).unwrap();
                let set: BTreeSet<Date> = all.iter().copied().collect();
                assert_eq!(
                    all.len(),
                    set.len(),
                    "duplicate emitted dates for {cal_name}/{adj:?}/{cfg_name}"
                );

                // Verify anchor retention for Monthly 31st and mid-month MonthEnd start (M4)
                if *cfg_name == "monthly_31" && adj == BusinessDayAdjustment::NoAdjustment {
                    assert!(set.contains(&d(2027, 2, 28)));
                    assert!(set.contains(&d(2027, 3, 31)));
                    assert!(set.contains(&d(2028, 2, 29)));
                    assert!(set.contains(&d(2028, 3, 31)));
                }
                if *cfg_name == "monthend_mid" {
                    assert!(!set.contains(&d(2027, 1, 15)));
                }

                // Day-by-day parity between get_all_dates_with and is_due_on_with
                let mut cur = start.checked_sub(jiff::Span::new().days(5)).unwrap();
                while cur <= *to {
                    let due = s.is_due_on_with(cur, Some(idx)).unwrap();
                    assert_eq!(
                        due,
                        set.contains(&cur),
                        "parity mismatch on {cur} for {cal_name}/{adj:?}/{cfg_name}"
                    );
                    cur = cur.tomorrow().unwrap();
                }
            }
        }
    }

    // M4 explicit anchor fixture check for Monthly 31st in 2026
    let std_idx = Calendar::new("STD", false).to_index().unwrap();
    for (adj, feb, mar) in [
        (
            BusinessDayAdjustment::NextWorkingDay,
            d(2026, 3, 2),
            d(2026, 3, 31),
        ),
        (
            BusinessDayAdjustment::PreviousWorkingDay,
            d(2026, 2, 27),
            d(2026, 3, 31),
        ),
        (
            BusinessDayAdjustment::NextWorkingDayThisMonthOrPrevious,
            d(2026, 2, 27),
            d(2026, 3, 31),
        ),
    ] {
        let mut s = Schedule::new(d(2026, 1, 31), EndType::EndDate, Frequency::Monthly, 1)
            .with_adjustment(adj);
        s.end_date = Some(d(2026, 3, 31));
        let dates = s.get_all_dates_with(d(2026, 4, 5), Some(&std_idx)).unwrap();
        assert!(dates.contains(&feb));
        assert!(dates.contains(&mar));
    }

    // Standalone adjusted schedule without calendar returns Error (no silent nominal fallback)
    let adjusted_standalone = Schedule::new(d(2027, 1, 30), EndType::NoEnd, Frequency::Daily, 1)
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay);
    assert!(adjusted_standalone.is_due_on(d(2027, 2, 1)).is_err());
    assert!(adjusted_standalone.is_due(d(2027, 2, 1)).is_err());
    assert!(adjusted_standalone.get_all_dates(d(2027, 2, 5)).is_err());

    // Zero and negative standalone intervals produce at most one eligible occurrence
    for bad_interval in [0, -3] {
        let s = Schedule::new(
            d(2027, 1, 30),
            EndType::NoEnd,
            Frequency::Daily,
            bad_interval,
        )
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay);
        assert_eq!(
            s.get_all_dates_with(d(2027, 2, 10), Some(&std_idx))
                .unwrap(),
            vec![d(2027, 2, 1)]
        );
    }

    // Non-business Date::MIN / Date::MAX terminates with checked Error::Arithmetic
    let mut min_closed = Calendar::new("MIN_CLOSED", false).with_weekends(WeekendMask::NONE);
    min_closed.add("Min", Date::MIN);
    min_closed.add("Max", Date::MAX);
    let min_closed_idx = min_closed.to_index().unwrap();
    let s_min = Schedule::new(Date::MIN, EndType::NoEnd, Frequency::Daily, 1)
        .with_adjustment(BusinessDayAdjustment::PreviousWorkingDay);
    assert!(matches!(
        s_min.is_due_on_with(Date::MIN, Some(&min_closed_idx)),
        Err(Error::Arithmetic(_))
    ));
    let s_max = Schedule::new(Date::MAX, EndType::NoEnd, Frequency::Daily, 1)
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay);
    assert!(matches!(
        s_max.is_due_on_with(Date::MAX, Some(&min_closed_idx)),
        Err(Error::Arithmetic(_))
    ));
}

#[test]
fn end_date_on_weekend_and_raw_after_end_date() {
    let std_idx = Calendar::new("STD", false).to_index().unwrap();

    // EndDate on Sunday 2027-01-31
    let make = |adj| {
        let mut s = Schedule::new(d(2027, 1, 31), EndType::EndDate, Frequency::Daily, 1)
            .with_adjustment(adj);
        s.end_date = Some(d(2027, 1, 31));
        s
    };

    // NextWorkingDay fires Monday AFTER contractual EndDate
    let next_s = make(BusinessDayAdjustment::NextWorkingDay);
    assert_eq!(
        next_s
            .get_all_dates_with(d(2027, 2, 5), Some(&std_idx))
            .unwrap(),
        vec![d(2027, 2, 1)]
    );
    assert!(
        next_s
            .is_due_on_with(d(2027, 2, 1), Some(&std_idx))
            .unwrap()
    );

    // Modified Following fires Friday inside the same month
    let mod_s = make(BusinessDayAdjustment::NextWorkingDayThisMonthOrPrevious);
    assert_eq!(
        mod_s
            .get_all_dates_with(d(2027, 2, 5), Some(&std_idx))
            .unwrap(),
        vec![d(2027, 1, 29)]
    );
    assert!(
        mod_s
            .is_due_on_with(d(2027, 1, 29), Some(&std_idx))
            .unwrap()
    );
    assert!(!mod_s.is_due_on_with(d(2027, 2, 1), Some(&std_idx)).unwrap());

    // Raw date AFTER EndDate under PreviousWorkingDay is rejected (must NOT pull back!)
    // Start Thu 2027-01-28, interval 2 -> nominal dates: Thu 2027-01-28, Sat 2027-01-30.
    // EndDate = Fri 2027-01-29 -> Sat 2027-01-30 > end_date, so Fri 2027-01-29 must NOT be due!
    let mut bounded = Schedule::new(d(2027, 1, 28), EndType::EndDate, Frequency::Daily, 2)
        .with_adjustment(BusinessDayAdjustment::PreviousWorkingDay);
    bounded.end_date = Some(d(2027, 1, 29));
    assert_eq!(
        bounded
            .get_all_dates_with(d(2027, 2, 5), Some(&std_idx))
            .unwrap(),
        vec![d(2027, 1, 28)]
    );
    assert!(
        !bounded
            .is_due_on_with(d(2027, 1, 29), Some(&std_idx))
            .unwrap()
    );
}

#[test]
fn m1_collapsed_repeats_consume_raw_count_and_ignore_end_date() {
    let std_idx = Calendar::new("STD", false).to_index().unwrap();

    // 3 daily repeats starting Sat 2026-01-31 (Sat 31, Sun 1, Mon 2) -> collapse into 1 Monday posting
    let mut s = Schedule::new(d(2026, 1, 31), EndType::EndRepeats, Frequency::Daily, 1)
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay);
    s.number_of_repeats = 3;
    // Populate an irrelevant end_date: EndRepeats must ignore it (M1)
    s.end_date = Some(d(2026, 1, 31));

    assert_eq!(
        s.get_all_dates_with(d(2026, 2, 10), Some(&std_idx))
            .unwrap(),
        vec![d(2026, 2, 2)]
    );
    assert!(s.is_due_on_with(d(2026, 2, 2), Some(&std_idx)).unwrap());
    assert!(!s.is_due_on_with(d(2026, 2, 3), Some(&std_idx)).unwrap());

    // Excluding Monday drops the collapsed posting without replenishing Tuesday
    s.exclude_dates.push(d(2026, 2, 2));
    assert!(
        s.get_all_dates_with(d(2026, 2, 10), Some(&std_idx))
            .unwrap()
            .is_empty()
    );
    assert!(!s.is_due_on_with(d(2026, 2, 3), Some(&std_idx)).unwrap());

    // 3 daily repeats starting Fri 2027-01-29 (Fri 29, Sat 30, Sun 31) -> Fri + Mon only
    let mut s2 = Schedule::new(d(2027, 1, 29), EndType::EndRepeats, Frequency::Daily, 1)
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay);
    s2.number_of_repeats = 3;
    assert_eq!(
        s2.get_all_dates_with(d(2027, 2, 10), Some(&std_idx))
            .unwrap(),
        vec![d(2027, 1, 29), d(2027, 2, 1)]
    );
}

#[test]
fn m2_include_and_exclude_dates_operate_on_value_dates() {
    let std_idx = Calendar::new("STD", false).to_index().unwrap();

    // Nominal Sat 2027-01-30 adjusts to Mon 2027-02-01.
    // 1. Explicit include on Sun 2027-01-31 stays Sunday (not adjusted).
    // 2. Explicit exclude on Sat 2027-01-30 does NOT cancel adjusted Mon 2027-02-01.
    // 3. Explicit exclude on Mon 2027-02-01 wins over explicit include on Mon 2027-02-01.
    let mut s = Schedule::new(d(2027, 1, 30), EndType::EndRepeats, Frequency::Daily, 1)
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay);
    s.number_of_repeats = 1;
    s.include_dates.push(d(2027, 1, 31));
    s.exclude_dates.push(d(2027, 1, 30));

    assert_eq!(
        s.get_all_dates_with(d(2027, 2, 5), Some(&std_idx)).unwrap(),
        vec![d(2027, 2, 1), d(2027, 1, 31)]
    );
    assert!(s.is_due_on_with(d(2027, 1, 31), Some(&std_idx)).unwrap());
    assert!(s.is_due_on_with(d(2027, 2, 1), Some(&std_idx)).unwrap());

    // Now both include and exclude Mon 2027-02-01 -> exclusion wins
    s.include_dates.push(d(2027, 2, 1));
    s.exclude_dates.push(d(2027, 2, 1));
    assert_eq!(
        s.get_all_dates_with(d(2027, 2, 5), Some(&std_idx)).unwrap(),
        vec![d(2027, 1, 31)]
    );
    assert!(!s.is_due_on_with(d(2027, 2, 1), Some(&std_idx)).unwrap());

    // get_all_dates_with clips inclusions beyond `to`
    s.include_dates.push(d(2027, 2, 20));
    assert_eq!(
        s.get_all_dates_with(d(2027, 2, 5), Some(&std_idx)).unwrap(),
        vec![d(2027, 1, 31)]
    );
}

#[test]
fn c3_raw_forecast_horizon_crossing_weekend() {
    let std_idx = Calendar::new("STD", false).to_index().unwrap();

    // Counterexample A: monthly/annual anchored on 2020-01-25.
    // Raw horizon last_date = Sat 2070-01-25 -> NextWorkingDay moves to Mon 2070-01-27.
    let s_fwd = Schedule::new(d(2020, 1, 25), EndType::NoEnd, Frequency::Monthly, 12)
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay);
    assert!(s_fwd.is_due_with(d(2070, 1, 27), Some(&std_idx)).unwrap());

    // Also verify inside forecast account opened in 2025
    let mut p = AccountType::new("c3-horizon");
    p.add_position_type("count");
    p.add_date_type("sched_start");
    p.add_transaction_type("tick", false).credit("count");
    p.add_schedule_type(
        ScheduleType::new(
            "annual",
            Frequency::Monthly,
            EndType::NoEnd,
            "12",
            "account.sched_start",
        )
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
        .with_calendar("STD"),
    );
    p.add_scheduled_transaction("t", "annual", Timing::StartOfDay, "tick", "1");
    let rt = AccountTypeRuntime::builder(p)
        .calendar(Calendar::new("STD", false))
        .build()
        .unwrap();
    let acc = rt
        .open(OpenParams::new(d(2025, 1, 15)).with_date("sched_start", d(2020, 1, 25)))
        .unwrap();
    let dates = rt.schedule_dates(&acc, "annual").unwrap();
    assert_eq!(dates.last().copied(), Some(d(2070, 1, 27)));

    // Counterexample B: Daily interval 2 starting 2020-01-24.
    // Horizon is Fri 2070-01-24 (odd offset 18263 -> NOT a raw occurrence).
    // Sat 2070-01-25 (even offset 18264) is > horizon, so PreviousWorkingDay MUST NOT pull it back to Fri 2070-01-24 in forecast!
    let mut s_back = Schedule::new(d(2020, 1, 24), EndType::EndRepeats, Frequency::Daily, 2)
        .with_adjustment(BusinessDayAdjustment::PreviousWorkingDay);
    s_back.number_of_repeats = 1_000_000;
    assert!(
        s_back
            .is_due_on_with(d(2070, 1, 24), Some(&std_idx))
            .unwrap()
    );
    assert!(!s_back.is_due_with(d(2070, 1, 24), Some(&std_idx)).unwrap());
}

// =========================================================================
// 2. Validation Lifecycle & Precedence (2 A, C4, M6, M7, M15)
// =========================================================================

#[test]
fn calendar_selection_precedence_and_joint_intersection() {
    // Product has:
    //  - "inherited": NextWorkingDay, empty calendar_names
    //  - "pinned_us": NextWorkingDay, calendar_names = ["US"]
    // Runtime registers US (2027-07-05), CA (2027-07-01), GB (2027-05-03), default = GB.
    let mut p = AccountType::new("precedence");
    p.add_position_type("a");
    p.add_position_type("b");
    p.add_transaction_type("ta", false).credit("a");
    p.add_transaction_type("tb", false).credit("b");
    p.add_schedule_type(
        ScheduleType::new(
            "inherited",
            Frequency::Daily,
            EndType::NoEnd,
            "1",
            "account.start_date",
        )
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay),
    );
    p.add_schedule_type(
        ScheduleType::new(
            "pinned_us",
            Frequency::Daily,
            EndType::NoEnd,
            "1",
            "account.start_date",
        )
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
        .with_calendar("US"),
    );
    p.add_scheduled_transaction("ta", "inherited", Timing::StartOfDay, "ta", "1");
    p.add_scheduled_transaction("tb", "pinned_us", Timing::StartOfDay, "tb", "1");

    let rt = AccountTypeRuntime::builder(p)
        .calendar(cal_us())
        .calendar(cal_ca())
        .calendar(cal_gb())
        .default_calendar("GB")
        .build()
        .unwrap();

    // Account 1: no account selection -> inherited uses GB, pinned_us uses US
    let acc1 = rt.open(OpenParams::new(d(2027, 5, 1))).unwrap();
    assert!(acc1.calendar_names().is_empty());
    assert!(
        !rt.is_schedule_due(&acc1, "inherited", d(2027, 5, 3))
            .unwrap()
    ); // GB holiday
    assert!(
        rt.is_schedule_due(&acc1, "inherited", d(2027, 7, 1))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc1, "pinned_us", d(2027, 5, 3))
            .unwrap()
    );
    assert!(
        !rt.is_schedule_due(&acc1, "pinned_us", d(2027, 7, 5))
            .unwrap()
    ); // US holiday

    // Account 2: OpenParams::with_calendars(["US", "CA"]) -> inherited uses CA ∩ US, pinned_us STILL uses US
    let acc2 = rt
        .open(OpenParams::new(d(2027, 5, 1)).with_calendars(["US", "CA"]))
        .unwrap();
    assert_eq!(acc2.calendar_names(), &["CA".to_string(), "US".to_string()]);
    assert!(
        rt.is_schedule_due(&acc2, "inherited", d(2027, 5, 3))
            .unwrap()
    ); // GB ignored
    assert!(
        !rt.is_schedule_due(&acc2, "inherited", d(2027, 7, 1))
            .unwrap()
    ); // CA holiday
    assert!(
        !rt.is_schedule_due(&acc2, "inherited", d(2027, 7, 5))
            .unwrap()
    ); // US holiday
    assert!(
        rt.is_schedule_due(&acc2, "pinned_us", d(2027, 7, 1))
            .unwrap()
    ); // product overrides account!
    assert!(
        !rt.is_schedule_due(&acc2, "pinned_us", d(2027, 7, 5))
            .unwrap()
    );

    // Supplied schedule with empty selector inherits account ["US", "CA"] (does NOT recover pinned_us's ["US"])
    let supplied = Schedule::new(d(2027, 5, 1), EndType::NoEnd, Frequency::Daily, 1)
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay);
    let acc3 = rt
        .open(
            OpenParams::new(d(2027, 5, 1))
                .with_calendars(["US", "CA"])
                .with_schedule("pinned_us", supplied),
        )
        .unwrap();
    assert!(
        !rt.is_schedule_due(&acc3, "pinned_us", d(2027, 7, 1))
            .unwrap()
    );
}

#[test]
fn validation_lifecycle_stages_build_open_rules_and_tampered_evaluated() {
    let base_prod = adjusted_fee_product(BusinessDayAdjustment::NextWorkingDay, &[]);

    // 1. Build: duplicate calendar names -> InvalidProduct
    assert!(matches!(
        AccountTypeRuntime::builder(base_prod.clone())
            .calendar(cal_us())
            .calendar(cal_us())
            .build(),
        Err(Error::InvalidProduct(_))
    ));

    // 2. Build: multiple defaults or conflicting default_calendar + is_default -> InvalidProduct
    let us_def = Calendar::new("US", true);
    let ca_def = Calendar::new("CA", true);
    assert!(matches!(
        AccountTypeRuntime::builder(base_prod.clone())
            .calendar(us_def.clone())
            .calendar(ca_def)
            .build(),
        Err(Error::InvalidProduct(_))
    ));
    assert!(matches!(
        AccountTypeRuntime::builder(base_prod.clone())
            .calendar(us_def)
            .calendar(cal_ca())
            .default_calendar("CA")
            .build(),
        Err(Error::InvalidProduct(_))
    ));

    // 3. Build: unknown explicit product calendar -> InvalidProduct
    let bad_prod = adjusted_fee_product(BusinessDayAdjustment::NextWorkingDay, &["NOPE"]);
    assert!(matches!(
        AccountTypeRuntime::builder(bad_prod)
            .calendar(cal_us())
            .default_calendar("US")
            .build(),
        Err(Error::InvalidProduct(_))
    ));

    // 4. Build: adjusted product with 0 registered calendars -> InvalidProduct
    assert!(matches!(
        AccountTypeRuntime::builder(base_prod.clone()).build(),
        Err(Error::InvalidProduct(_))
    ));

    // 5. Build SUCCEEDS when calendars are registered with NO default and product schedule has empty selector (M6)
    let rt_no_default = AccountTypeRuntime::builder(base_prod.clone())
        .calendar(cal_us())
        .calendar(cal_ca())
        .build()
        .unwrap();

    // 6. Open / OpenLive without account selection when no runtime default -> InvalidParams
    assert!(matches!(
        rt_no_default.open(OpenParams::new(d(2027, 1, 1))),
        Err(Error::InvalidParams(_))
    ));
    assert!(matches!(
        rt_no_default.open_live(OpenParams::new(d(2027, 1, 1))),
        Err(Error::InvalidParams(_))
    ));

    // 7. Unknown account calendar or joint member -> InvalidParams (even when a default exists)
    let rt_with_default = AccountTypeRuntime::builder(base_prod)
        .calendar(cal_us())
        .calendar(cal_ca())
        .default_calendar("US")
        .build()
        .unwrap();
    assert!(matches!(
        rt_with_default.open(OpenParams::new(d(2027, 1, 1)).with_calendar("UNKNOWN")),
        Err(Error::InvalidParams(_))
    ));
    assert!(matches!(
        rt_with_default.open_live(OpenParams::new(d(2027, 1, 1)).with_calendars(["US", "UNKNOWN"])),
        Err(Error::InvalidParams(_))
    ));

    // 8. Unknown supplied schedule calendar -> InvalidParams
    let bad_supplied = Schedule::new(d(2027, 1, 1), EndType::NoEnd, Frequency::Monthly, 1)
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
        .with_calendar("UNKNOWN");
    assert!(matches!(
        rt_with_default
            .open(OpenParams::new(d(2027, 1, 1)).with_schedule("monthly", bad_supplied.clone())),
        Err(Error::InvalidParams(_))
    ));
    assert!(matches!(
        rt_with_default
            .open_live(OpenParams::new(d(2027, 1, 1)).with_schedule("monthly", bad_supplied)),
        Err(Error::InvalidParams(_))
    ));

    // 9. apply_changes / check_rules_with_calendars: unknown calendar on unused future Add or Replace -> InvalidRule with rule ID
    let mut live_acc = rt_with_default
        .open_live(OpenParams::new(d(2027, 1, 1)))
        .unwrap();
    let unused_add = rule(
        "unused-add-bad-cal",
        d(2030, 1, 1),
        None,
        RuleAction::Add(RuleBody::Schedule {
            definition: ScheduleType::new(
                "extra_sched",
                Frequency::Monthly,
                EndType::NoEnd,
                "1",
                "account.start_date",
            )
            .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
            .with_calendar("GHOST"),
            evaluated: None,
        }),
    );
    let err_add = rt_with_default
        .apply_changes(
            &mut live_acc,
            &[AccountChange::Attach(unused_add.clone())],
            &[],
        )
        .unwrap_err();
    assert!(matches!(err_add, Error::InvalidRule(_)));
    assert!(err_add.message().contains("unused-add-bad-cal"));
    assert!(matches!(
        rt_with_default.check_rules_with_calendars(&[unused_add], &["US".to_string()]),
        Err(Error::InvalidRule(_))
    ));

    let unused_replace = rule(
        "unused-replace-bad-cal",
        d(2030, 1, 1),
        None,
        RuleAction::Replace(RuleBody::Schedule {
            definition: ScheduleType::new(
                "monthly",
                Frequency::Monthly,
                EndType::NoEnd,
                "1",
                "account.start_date",
            )
            .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
            .with_calendar("GHOST"),
            evaluated: None,
        }),
    );
    let err_rep = rt_with_default
        .apply_changes(
            &mut live_acc,
            &[AccountChange::Attach(unused_replace.clone())],
            &[],
        )
        .unwrap_err();
    assert!(matches!(err_rep, Error::InvalidRule(_)));
    assert!(err_rep.message().contains("unused-replace-bad-cal"));
    assert!(matches!(
        rt_with_default.check_rules(&[unused_replace]),
        Err(Error::InvalidRule(_))
    ));

    // 10. check_rules vs check_rules_with_calendars when runtime has no default
    let inherited_rule = rule(
        "inherited-rule",
        d(2027, 2, 1),
        None,
        RuleAction::Replace(RuleBody::Schedule {
            definition: ScheduleType::new(
                "monthly",
                Frequency::Monthly,
                EndType::NoEnd,
                "1",
                "account.start_date",
            )
            .with_adjustment(BusinessDayAdjustment::NextWorkingDay),
            evaluated: Some(
                Schedule::new(d(2027, 1, 1), EndType::NoEnd, Frequency::Monthly, 1)
                    .with_adjustment(BusinessDayAdjustment::NextWorkingDay),
            ),
        }),
    );
    assert!(matches!(
        rt_no_default.check_rules(std::slice::from_ref(&inherited_rule)),
        Err(Error::InvalidRule(_))
    ));
    assert!(
        rt_no_default
            .check_rules_with_calendars(&[inherited_rule], &["US".to_string()])
            .is_ok()
    );

    // 11. Tampered RuleBody::Schedule.evaluated.calendar_names -> error on check_rules and load_state (M7)
    let mut bad_eval = Schedule::new(d(2027, 2, 1), EndType::NoEnd, Frequency::Monthly, 1)
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
        .with_calendar("GHOST");
    bad_eval.calendar_names = vec!["GHOST".into()];
    let tampered_rule = rule(
        "tampered-eval-cal",
        d(2027, 2, 1),
        None,
        RuleAction::Replace(RuleBody::Schedule {
            definition: ScheduleType::new(
                "monthly",
                Frequency::Monthly,
                EndType::NoEnd,
                "1",
                "account.start_date",
            )
            .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
            .with_calendar("US"),
            evaluated: Some(bad_eval),
        }),
    );
    assert!(matches!(
        rt_with_default
            .check_rules_with_calendars(std::slice::from_ref(&tampered_rule), &["US".to_string()]),
        Err(Error::InvalidRule(_))
    ));
    let mut tampered_state = rt_with_default.save_state(&live_acc).unwrap();
    tampered_state.rules.push(tampered_rule);
    assert!(matches!(
        rt_with_default.load_state(tampered_state),
        Err(Error::InvalidRule(_))
    ));
}

#[test]
fn c4_opening_occurrence_shifting_before_start_date_is_rejected() {
    // Account opens Sat 2026-01-31; opening schedule starts account.start_date with PreviousWorkingDay -> Fri 2026-01-30 < start_date
    let mut p_open = AccountType::new("c4-open");
    p_open.add_position_type("balance");
    p_open
        .add_transaction_type("bonus", false)
        .credit("balance");
    p_open.add_schedule_type(
        ScheduleType::new(
            "opening",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.start_date",
        )
        .with_end_date("account.start_date")
        .with_adjustment(BusinessDayAdjustment::PreviousWorkingDay)
        .with_calendar("US"),
    );
    p_open.add_scheduled_transaction("bonus", "opening", Timing::StartOfDay, "bonus", "100");
    let rt_open = AccountTypeRuntime::builder(p_open)
        .calendar(cal_us())
        .build()
        .unwrap();

    assert!(matches!(
        rt_open.open(OpenParams::new(d(2026, 1, 31))),
        Err(Error::InvalidParams(_))
    ));
    assert!(matches!(
        rt_open.open_live(OpenParams::new(d(2026, 1, 31))),
        Err(Error::InvalidParams(_))
    ));

    // Instalment originating on start_date Sat 2026-01-31 shifting < start_date is also rejected
    let p_loan = adjusted_loan_product(
        Timing::StartOfDay,
        "account.start_date",
        Frequency::Monthly,
        "1",
        EndType::EndDate,
        BusinessDayAdjustment::PreviousWorkingDay,
    );
    let rt_loan = AccountTypeRuntime::builder(p_loan)
        .calendar(cal_us())
        .default_calendar("US")
        .build()
        .unwrap();
    assert!(matches!(
        rt_loan.open(
            OpenParams::new(d(2026, 1, 31))
                .with_property("advance", dec!(100))
                .with_property("daily_rate", dec!(0))
                .with_date("maturity", d(2026, 3, 31))
        ),
        Err(Error::InvalidParams(_))
    ));

    // Positive check: occurrence starting Sun 2026-01-25 (before Mon 2026-01-26 opening) with NextWorkingDay
    // shifts forward onto Mon 2026-01-26 and posts cleanly on opening!
    let mut p_before = AccountType::new("c4-forward-into-open");
    p_before.add_position_type("balance");
    p_before.add_date_type("sched_start");
    p_before
        .add_transaction_type("bonus", false)
        .credit("balance");
    p_before.add_schedule_type(
        ScheduleType::new(
            "opening",
            Frequency::Daily,
            EndType::EndRepeats,
            "1",
            "account.sched_start",
        )
        .with_repeats("1")
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
        .with_calendar("US"),
    );
    p_before.add_scheduled_transaction("bonus", "opening", Timing::StartOfDay, "bonus", "100");
    let rt_before = AccountTypeRuntime::builder(p_before)
        .calendar(cal_us())
        .build()
        .unwrap();
    let mut fc = rt_before
        .open(OpenParams::new(d(2026, 1, 26)).with_date("sched_start", d(2026, 1, 25)))
        .unwrap();
    rt_before.forecast(&mut fc, d(2026, 1, 27)).unwrap();
    assert_eq!(rt_before.position(&fc, "balance").unwrap(), dec!(100));
}

#[test]
fn m15_is_schedule_due_matches_segments_replacements_suppressions_adds_and_joint_calendars() {
    let mut p = AccountType::new("m15");
    p.add_position_type("balance");
    p.add_date_type("anchor");
    p.add_transaction_type("fee", false).debit("balance");
    p.add_transaction_type("so", false).debit("balance");
    p.add_schedule_type(
        ScheduleType::new(
            "base",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "account.anchor",
        )
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay),
    );
    p.add_scheduled_transaction("fee", "base", Timing::EndOfDay, "fee", "5");

    let rt = AccountTypeRuntime::builder(p)
        .calendar(cal_us())
        .calendar(cal_ca())
        .build()
        .unwrap();

    // Derived segment on anchor changing on 2027-06-01 to 2027-07-01 (Canada Day -> Fri Jul 2 under US+CA)
    let mut dated_anchor = std::collections::BTreeMap::new();
    dated_anchor.insert(d(2027, 1, 1), d(2027, 1, 30)); // Sat Jan 30 -> Mon Feb 1
    dated_anchor.insert(d(2027, 6, 1), d(2027, 7, 1)); // Thu Jul 1 (CA holiday) -> Fri Jul 2

    // Replace "base" effective 2027-08-01..2027-09-01 with PreviousWorkingDay on 29th (Sun Aug 29 -> Fri Aug 27)
    let rep = rule(
        "rep-prev",
        d(2027, 8, 1),
        Some(d(2027, 9, 1)),
        RuleAction::Replace(RuleBody::Schedule {
            definition: ScheduleType::new(
                "base",
                Frequency::Monthly,
                EndType::NoEnd,
                "1",
                "date(2027, 8, 29)",
            )
            .with_adjustment(BusinessDayAdjustment::PreviousWorkingDay),
            evaluated: None,
        }),
    );
    // Suppress "base" on Mon Nov 1 (suppressing segment 2's Nov 1 occurrence)
    let sup = rule(
        "sup-nov",
        d(2027, 11, 1),
        Some(d(2027, 11, 2)),
        suppress(RuleKind::Schedule, "base"),
    );
    // Account-added adjusted schedule "standing_order" on 4th of month using US only (Jul 4 Sun -> Mon Jul 5 holiday -> Tue Jul 6)
    let add_sched = rule(
        "add-so-sched",
        d(2027, 6, 1),
        None,
        RuleAction::Add(RuleBody::Schedule {
            definition: ScheduleType::new(
                "standing_order",
                Frequency::Monthly,
                EndType::NoEnd,
                "1",
                "date(2027, 6, 4)",
            )
            .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
            .with_calendar("US"),
            evaluated: None,
        }),
    );
    let add_tx = rule(
        "add-so-tx",
        d(2027, 6, 1),
        None,
        RuleAction::Add(scheduled_body(
            "so_tx",
            "account:standing_order",
            Timing::EndOfDay,
            "so",
            "10",
        )),
    );

    let params = || {
        OpenParams::new(d(2027, 1, 1))
            .with_calendars(["US", "CA"])
            .with_date("anchor", DateValue::Dated(dated_anchor.clone()))
            .with_rule(rep.clone())
            .with_rule(sup.clone())
            .with_rule(add_sched.clone())
            .with_rule(add_tx.clone())
    };

    let fc = rt.open(params()).unwrap();
    let mut live = rt.open_live(params()).unwrap();
    rt.advance(&mut live, d(2027, 11, 5)).unwrap();
    let postings = rt.take_postings(&mut live).unwrap();

    // Base schedule checks:
    // - Segment 1: Jan 30 Sat -> Mon Feb 1
    assert!(rt.is_schedule_due(&fc, "base", d(2027, 2, 1)).unwrap());
    assert!(!rt.is_schedule_due(&fc, "base", d(2027, 1, 30)).unwrap());
    // - Segment 2: Jul 1 (CA holiday) -> Fri Jul 2 under joint US+CA
    assert!(!rt.is_schedule_due(&fc, "base", d(2027, 7, 1)).unwrap());
    assert!(rt.is_schedule_due(&fc, "base", d(2027, 7, 2)).unwrap());
    // - Replacement active in Aug: Sun Aug 29 adjusts backward to Fri Aug 27; Aug 2 is not due under rep
    assert!(!rt.is_schedule_due(&fc, "base", d(2027, 8, 2)).unwrap());
    assert!(rt.is_schedule_due(&fc, "base", d(2027, 8, 27)).unwrap());
    assert!(!rt.is_schedule_due(&fc, "base", d(2027, 8, 29)).unwrap());
    // - Suppression on Mon Nov 1 suppresses segment 2's Nov 1 occurrence
    assert!(!rt.is_schedule_due(&fc, "base", d(2027, 11, 1)).unwrap());
    // - Account-added schedule "standing_order": Jul 4 Sun -> Mon Jul 5 (US holiday) -> Tue Jul 6
    assert!(
        !rt.is_schedule_due(&fc, "standing_order", d(2027, 7, 5))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&fc, "standing_order", d(2027, 7, 6))
            .unwrap()
    );

    // Unknown schedule returns InvalidParams
    assert!(matches!(
        rt.is_schedule_due(&fc, "nonexistent", d(2027, 2, 1)),
        Err(Error::InvalidParams(_))
    ));

    // Verify ForecastAccount schedule_dates & LiveAccount postings agree with is_schedule_due
    let fc_base_dates: BTreeSet<Date> = rt
        .schedule_dates(&fc, "base")
        .unwrap()
        .into_iter()
        .filter(|&dt| dt <= d(2027, 11, 4))
        .collect();
    let live_fee_dates: BTreeSet<Date> = postings
        .iter()
        .filter(|t| rt.product().transaction_type_name(t.transaction_type) == Some("fee"))
        .map(|t| t.value_date)
        .collect();
    assert_eq!(fc_base_dates, live_fee_dates);
    for dt in [d(2027, 2, 1), d(2027, 7, 1), d(2027, 7, 2), d(2027, 11, 1)] {
        assert_eq!(
            rt.is_schedule_due(&live, "base", dt).unwrap(),
            live_fee_dates.contains(&dt),
            "live is_schedule_due mismatch on {dt}"
        );
    }
}

// =========================================================================
// 3. Solver, Instalments & Horizon Limits (C5–C8, C11)
// =========================================================================

#[test]
fn c5_c6_collapsed_weekend_maturity_loan_solves_for_sod_and_eod() {
    for timing in [Timing::StartOfDay, Timing::EndOfDay] {
        let p = adjusted_loan_product(
            timing,
            "date(2027, 1, 30)",
            Frequency::Daily,
            "1",
            EndType::EndDate,
            BusinessDayAdjustment::NextWorkingDay,
        );
        let rt = AccountTypeRuntime::builder(p)
            .calendar(cal_us())
            .default_calendar("US")
            .build()
            .unwrap();

        let mut acc = rt
            .open(
                OpenParams::new(d(2027, 1, 29))
                    .with_property("advance", dec!(100.00))
                    .with_property("daily_rate", dec!(0))
                    .with_date("maturity", d(2027, 1, 31)),
            )
            .unwrap();

        // Both nominal payments (Sat 2027-01-30 and Sun 2027-01-31) collapse onto Mon 2027-02-01
        assert_eq!(acc.maturity(), Some(d(2027, 1, 31)));
        assert_eq!(rt.payment_cutoff(&acc).unwrap(), Some(d(2027, 2, 1)));
        assert_eq!(rt.instalments(&acc).len(), 1);
        assert_eq!(rt.instalments(&acc)[0].0, d(2027, 2, 1));

        let solved = rt.calculate_payment(&mut acc, true).unwrap();
        assert_eq!(solved.payment, dec!(100.00));
        assert_eq!(solved.last_payment, dec!(100.00));
        assert_eq!(solved.balance, dec!(0));

        rt.forecast(&mut acc, d(2027, 2, 2)).unwrap();
        assert_eq!(rt.position(&acc, "principal").unwrap(), dec!(0.00));
    }

    // EOD timing with non-zero daily accrual includes Monday's EOD accrual in closing balance
    let p_eod = adjusted_loan_product(
        Timing::EndOfDay,
        "date(2027, 1, 30)",
        Frequency::Daily,
        "1",
        EndType::EndDate,
        BusinessDayAdjustment::NextWorkingDay,
    );
    let rt_eod = AccountTypeRuntime::builder(p_eod)
        .calendar(cal_us())
        .default_calendar("US")
        .build()
        .unwrap();
    let mut acc_eod = rt_eod
        .open(
            OpenParams::new(d(2027, 1, 29))
                .with_property("advance", dec!(100.00))
                .with_property("daily_rate", dec!(0.01))
                .with_date("maturity", d(2027, 1, 31)),
        )
        .unwrap();
    let solved_eod = rt_eod.calculate_payment(&mut acc_eod, true).unwrap();
    assert_eq!(solved_eod.payment, dec!(100.00));
    rt_eod.forecast(&mut acc_eod, d(2027, 2, 2)).unwrap();
    assert_eq!(rt_eod.position(&acc_eod, "principal").unwrap(), dec!(0));
    // 4 days of EOD accrual (Jan 29, Jan 30, Jan 31, Feb 1): principal 100 * 0.01 * 4 = 4.00
    assert_eq!(rt_eod.position(&acc_eod, "accrued").unwrap(), dec!(4.00));
}

#[test]
fn c5_payment_cutoff_counterexamples_do_not_overextend() {
    // 1. Maturity Sat 2026-01-31 when final instalment is Fri 2026-01-30 -> cutoff stays Sat 2026-01-31
    let p_early = adjusted_loan_product(
        Timing::StartOfDay,
        "date(2026, 1, 30)",
        Frequency::Monthly,
        "1",
        EndType::EndDate,
        BusinessDayAdjustment::NextWorkingDay,
    );
    let rt_early = AccountTypeRuntime::builder(p_early)
        .calendar(cal_us())
        .default_calendar("US")
        .build()
        .unwrap();
    let acc_early = rt_early
        .open(
            OpenParams::new(d(2026, 1, 15))
                .with_property("advance", dec!(100))
                .with_property("daily_rate", dec!(0))
                .with_date("maturity", d(2026, 1, 31)),
        )
        .unwrap();
    assert_eq!(
        rt_early.payment_cutoff(&acc_early).unwrap(),
        Some(d(2026, 1, 31))
    );

    // 2. Excluded shifted final Monday instalment -> cutoff stays maturity (2026-01-31)
    let mut supplied = Schedule::new(d(2026, 1, 15), EndType::EndDate, Frequency::Daily, 16)
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay);
    supplied.end_date = Some(d(2026, 1, 31));
    supplied.exclude_dates.push(d(2026, 2, 2)); // exclude shifted Mon Feb 2
    // Also add an unrelated include months later -> must NOT independently extend cutoff
    supplied.include_dates.push(d(2026, 5, 1));
    let acc_excl = rt_early
        .open(
            OpenParams::new(d(2026, 1, 15))
                .with_property("advance", dec!(100))
                .with_property("daily_rate", dec!(0))
                .with_date("maturity", d(2026, 1, 31))
                .with_schedule("repayment", supplied),
        )
        .unwrap();
    assert_eq!(
        rt_early.payment_cutoff(&acc_excl).unwrap(),
        Some(d(2026, 1, 31))
    );

    // 3. Modified Following at weekend month-end (Sun 2027-01-31 -> Fri 2027-01-29): cutoff stays 2027-01-31
    let p_mod = adjusted_loan_product(
        Timing::StartOfDay,
        "date(2027, 1, 31)",
        Frequency::Daily,
        "1",
        EndType::EndDate,
        BusinessDayAdjustment::NextWorkingDayThisMonthOrPrevious,
    );
    let rt_mod = AccountTypeRuntime::builder(p_mod)
        .calendar(cal_us())
        .default_calendar("US")
        .build()
        .unwrap();
    let acc_mod = rt_mod
        .open(
            OpenParams::new(d(2027, 1, 15))
                .with_property("advance", dec!(100))
                .with_property("daily_rate", dec!(0))
                .with_date("maturity", d(2027, 1, 31)),
        )
        .unwrap();
    assert_eq!(
        rt_mod.payment_cutoff(&acc_mod).unwrap(),
        Some(d(2027, 1, 31))
    );
    assert_eq!(rt_mod.instalments(&acc_mod)[0].0, d(2027, 1, 29));

    // 4. Calendar replacement active on Monday moves settlement to Tuesday -> cutoff extends to Tuesday (C5 Counterexample C)
    let mut cal_mon_hol = Calendar::new("MON_HOL", false);
    cal_mon_hol.add("Mon Holiday", d(2027, 2, 1));
    let p_rep = adjusted_loan_product(
        Timing::StartOfDay,
        "date(2027, 1, 30)",
        Frequency::Daily,
        "1",
        EndType::EndDate,
        BusinessDayAdjustment::NextWorkingDay,
    );
    let rt_rep = AccountTypeRuntime::builder(p_rep)
        .calendar(cal_us())
        .calendar(cal_mon_hol)
        .default_calendar("US")
        .build()
        .unwrap();
    let rep_mon = rule(
        "rep-mon",
        d(2027, 2, 1),
        None,
        RuleAction::Replace(RuleBody::Schedule {
            definition: ScheduleType::new(
                "repayment",
                Frequency::Daily,
                EndType::EndDate,
                "1",
                "date(2027, 1, 30)",
            )
            .with_end_date("account.maturity")
            .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
            .with_calendar("MON_HOL"),
            evaluated: None,
        }),
    );
    let mut acc_rep = rt_rep
        .open(
            OpenParams::new(d(2027, 1, 29))
                .with_property("advance", dec!(100))
                .with_property("daily_rate", dec!(0))
                .with_date("maturity", d(2027, 1, 31))
                .with_rule(rep_mon),
        )
        .unwrap();
    assert_eq!(
        rt_rep.payment_cutoff(&acc_rep).unwrap(),
        Some(d(2027, 2, 2))
    );
    let solved = rt_rep.calculate_payment(&mut acc_rep, true).unwrap();
    assert_eq!(solved.payment, dec!(100.00));
    assert_eq!(
        rt_rep.instalments(&acc_rep),
        vec![(d(2027, 2, 2), dec!(100.00))]
    );
}

#[test]
fn c6_calculate_payment_from_boundaries_fix_unfix_bounded_trial_and_all_fixed_tolerance() {
    // Loan: open 2027-01-01, maturity Sat 2027-01-30, repayment Daily interval 15 starting 2027-01-15
    // Nominal slots: Fri 2027-01-15, Sat 2027-01-30 -> shifted to Mon 2027-02-01.
    let p = adjusted_loan_product(
        Timing::StartOfDay,
        "date(2027, 1, 15)",
        Frequency::Daily,
        "15",
        EndType::EndDate,
        BusinessDayAdjustment::NextWorkingDay,
    );
    let rt = AccountTypeRuntime::builder(p)
        .calendar(cal_us())
        .default_calendar("US")
        .build()
        .unwrap();

    let open_fixed_first = || {
        let mut acc = rt
            .open(
                OpenParams::new(d(2027, 1, 1))
                    .with_property("advance", dec!(100.00))
                    .with_property("daily_rate", dec!(0))
                    .with_date("maturity", d(2027, 1, 30)),
            )
            .unwrap();
        rt.fix_instalment(&mut acc, d(2027, 1, 15), dec!(40.00))
            .unwrap();
        acc
    };

    // from = Friday, Saturday (M), Sunday, Monday (S) all solve Monday payment cleanly
    for from in [
        d(2027, 1, 29),
        d(2027, 1, 30),
        d(2027, 1, 31),
        d(2027, 2, 1),
    ] {
        let mut acc = open_fixed_first();
        let solved = rt.calculate_payment_from(&mut acc, from, false).unwrap();
        assert_eq!(solved.payment, dec!(60.00), "failed for from={from}");
        assert_eq!(solved.last_payment, dec!(60.00));
        assert_eq!(rt.instalments(&acc)[1], (d(2027, 2, 1), dec!(60.00)));
    }

    // from = Tuesday (after S) fails atomically with UnsolvablePayment
    let mut acc_tue = open_fixed_first();
    let before = serde_json::to_string(&acc_tue).unwrap();
    assert!(matches!(
        rt.calculate_payment_from(&mut acc_tue, d(2027, 2, 2), false),
        Err(Error::UnsolvablePayment(_))
    ));
    assert_eq!(serde_json::to_string(&acc_tue).unwrap(), before);

    // fix_instalment & unfix_instalment on shifted Monday slot
    let mut acc_fix = rt
        .open(
            OpenParams::new(d(2027, 1, 1))
                .with_property("advance", dec!(100.00))
                .with_property("daily_rate", dec!(0))
                .with_date("maturity", d(2027, 1, 30)),
        )
        .unwrap();
    rt.fix_instalment(&mut acc_fix, d(2027, 2, 1), dec!(30.00))
        .unwrap();
    let solved_fixed = rt.calculate_payment(&mut acc_fix, true).unwrap();
    assert_eq!(solved_fixed.payment, dec!(70.00));
    assert_eq!(solved_fixed.last_payment, dec!(30.00));
    rt.unfix_instalment(&mut acc_fix, d(2027, 2, 1)).unwrap();
    let solved_unfixed = rt.calculate_payment(&mut acc_fix, false).unwrap();
    assert_eq!(solved_unfixed.payment, dec!(50.00));
    assert_eq!(solved_unfixed.last_payment, dec!(50.00));

    // All-fixed 1-cent tolerance at S (Mon 2027-02-01)
    let mut acc_tol = open_fixed_first();
    rt.fix_instalment(&mut acc_tol, d(2027, 2, 1), dec!(59.995))
        .unwrap();
    let tol_ok = rt.calculate_payment(&mut acc_tol, false).unwrap();
    assert!(tol_ok.balance.abs() < dec!(0.01));

    let mut acc_tol_fail = open_fixed_first();
    rt.fix_instalment(&mut acc_tol_fail, d(2027, 2, 1), dec!(59.99))
        .unwrap();
    assert!(matches!(
        rt.calculate_payment(&mut acc_tol_fail, false),
        Err(Error::UnsolvablePayment(_))
    ));

    // Bounded trial assignment: NoEnd repayment schedule has slots after S; solver must not touch them!
    let p_no_end = adjusted_loan_product(
        Timing::StartOfDay,
        "date(2027, 1, 15)",
        Frequency::Daily,
        "15",
        EndType::NoEnd,
        BusinessDayAdjustment::NextWorkingDay,
    );
    let rt_no_end = AccountTypeRuntime::builder(p_no_end)
        .calendar(cal_us())
        .default_calendar("US")
        .build()
        .unwrap();
    let mut acc_no_end = rt_no_end
        .open(
            OpenParams::new(d(2027, 1, 1))
                .with_property("advance", dec!(100.00))
                .with_property("daily_rate", dec!(0))
                .with_date("maturity", d(2027, 1, 30)),
        )
        .unwrap();
    rt_no_end
        .apply_calculated_instalment(&mut acc_no_end, dec!(777.00))
        .unwrap();
    let solved_bounded = rt_no_end.calculate_payment(&mut acc_no_end, false).unwrap();
    assert_eq!(solved_bounded.payment, dec!(50.00));
    let inst = rt_no_end.instalments(&acc_no_end);
    assert_eq!(inst[0], (d(2027, 1, 15), dec!(50.00)));
    assert_eq!(inst[1], (d(2027, 2, 1), dec!(50.00)));
    assert_eq!(inst[2].1, dec!(777.00)); // later post-cutoff slot untouched!
}

#[test]
fn c7_apply_changes_forecast_suppressing_shifted_monday_checks_unpaid_vs_paid_off() {
    let p = adjusted_loan_product(
        Timing::StartOfDay,
        "date(2027, 1, 15)",
        Frequency::Daily,
        "16",
        EndType::EndDate,
        BusinessDayAdjustment::NextWorkingDay,
    );
    let rt = AccountTypeRuntime::builder(p)
        .calendar(cal_us())
        .default_calendar("US")
        .build()
        .unwrap();

    // Nominal payments: Fri 2027-01-15 and Sun 2027-01-31 (-> Mon 2027-02-01).
    // Contractual maturity: Sun 2027-01-31.
    // Suppression effective Mon 2027-02-01 (AFTER contractual Sunday maturity!).
    let suppress_mon = rule(
        "suppress-mon",
        d(2027, 2, 1),
        None,
        suppress(RuleKind::Schedule, "repayment"),
    );

    // 1. Unpaid loan (only 50 paid on Jan 15, 50 still owed on Feb 1): MUST fail atomically with UnsolvablePayment
    let mut unpaid = rt
        .open(
            OpenParams::new(d(2027, 1, 1))
                .with_property("advance", dec!(100.00))
                .with_property("daily_rate", dec!(0))
                .with_date("maturity", d(2027, 1, 31)),
        )
        .unwrap();
    rt.fix_instalment(&mut unpaid, d(2027, 1, 15), dec!(50.00))
        .unwrap();
    let before_unpaid = serde_json::to_string(&unpaid).unwrap();
    let err = rt
        .apply_changes(
            &mut unpaid,
            &[AccountChange::Attach(suppress_mon.clone())],
            &[],
        )
        .unwrap_err();
    assert!(matches!(err, Error::UnsolvablePayment(_)), "got {err:?}");
    assert_eq!(serde_json::to_string(&unpaid).unwrap(), before_unpaid);

    // 2. Paid-off loan (100 paid on Jan 15, |balance| < 0.01 at Mon cutoff): MUST succeed with solved: None
    let mut paid_off = rt
        .open(
            OpenParams::new(d(2027, 1, 1))
                .with_property("advance", dec!(100.00))
                .with_property("daily_rate", dec!(0))
                .with_date("maturity", d(2027, 1, 31)),
        )
        .unwrap();
    rt.fix_instalment(&mut paid_off, d(2027, 1, 15), dec!(100.00))
        .unwrap();
    let applied = rt
        .apply_changes(&mut paid_off, &[AccountChange::Attach(suppress_mon)], &[])
        .unwrap();
    assert!(applied.solved.is_none());
    assert_eq!(
        rt.instalments(&paid_off),
        vec![(d(2027, 1, 15), dec!(100.00))]
    );
}

#[test]
fn c8_adjusted_maturity_past_50_year_horizon_returns_error_without_panicking() {
    let p = adjusted_loan_product(
        Timing::StartOfDay,
        "account.maturity",
        Frequency::Daily,
        "1",
        EndType::EndDate,
        BusinessDayAdjustment::NextWorkingDay,
    );
    let rt = AccountTypeRuntime::builder(p)
        .calendar(cal_us())
        .default_calendar("US")
        .build()
        .unwrap();

    // Start Sun 2025-01-19 -> 50-year horizon is Sat 2075-01-19.
    // Contractual maturity Sat 2075-01-19 shifts under NextWorkingDay to Mon 2075-01-21 (> horizon).
    let err = rt
        .open(
            OpenParams::new(d(2025, 1, 19))
                .with_property("advance", dec!(100.00))
                .with_property("daily_rate", dec!(0))
                .with_date("maturity", d(2075, 1, 19)),
        )
        .unwrap_err();
    assert!(matches!(err, Error::InvalidParams(_)), "got {err:?}");

    // Extending maturity to Sat 2075-01-19 via apply_changes also fails atomically without panicking
    let mut ok_acc = rt
        .open(
            OpenParams::new(d(2025, 1, 19))
                .with_property("advance", dec!(100.00))
                .with_property("daily_rate", dec!(0))
                .with_date("maturity", d(2075, 1, 17)),
        )
        .unwrap();
    let before = serde_json::to_string(&ok_acc).unwrap();
    let change_err = rt
        .apply_changes(
            &mut ok_acc,
            &[AccountChange::Date {
                name: "maturity".into(),
                from: d(2025, 1, 19),
                value: d(2075, 1, 19),
            }],
            &[],
        )
        .unwrap_err();
    assert!(
        matches!(change_err, Error::InvalidParams(_)),
        "got {change_err:?}"
    );
    assert_eq!(serde_json::to_string(&ok_acc).unwrap(), before);
}

#[test]
fn c11_reopening_forecast_under_changed_calendar_rejects_with_account_mismatch() {
    let p = adjusted_loan_product(
        Timing::StartOfDay,
        "date(2027, 1, 30)",
        Frequency::Daily,
        "1",
        EndType::EndDate,
        BusinessDayAdjustment::NextWorkingDay,
    );
    let rt1 = AccountTypeRuntime::builder(p.clone())
        .calendar(cal_us())
        .default_calendar("US")
        .build()
        .unwrap();
    let mut acc = rt1
        .open(
            OpenParams::new(d(2027, 1, 29))
                .with_property("advance", dec!(100.00))
                .with_property("daily_rate", dec!(0))
                .with_date("maturity", d(2027, 1, 31)),
        )
        .unwrap();
    rt1.fix_instalment(&mut acc, d(2027, 2, 1), dec!(100.00))
        .unwrap();
    let raw: ForecastAccount = serde_json::from_str(&serde_json::to_string(&acc).unwrap()).unwrap();

    // rt2 redefines "US" so Mon 2027-02-01 is a holiday (would shift the fixed slot to Tue 2027-02-02)
    let mut us_v2 = cal_us();
    us_v2.add("Special Closure", d(2027, 2, 1));
    let rt2 = AccountTypeRuntime::builder(p)
        .calendar(us_v2)
        .default_calendar("US")
        .build()
        .unwrap();

    let err = rt2.reopen(raw).unwrap_err();
    assert!(matches!(err, Error::AccountMismatch(_)), "got {err:?}");
}

// =========================================================================
// 4. Live Accounts, Plan Sharing, Persistence, Pending, Replay & Compatibility
//    (C9, C10, M5, M8–M10)
// =========================================================================

#[test]
fn c9_no_rule_accounts_share_plan_but_settle_independently_on_canada_day() {
    let mut p = AccountType::new("c9-sharing");
    p.add_position_type("balance");
    p.add_transaction_type("fee", false).debit("balance");
    p.add_schedule_type(
        ScheduleType::new(
            "monthly",
            Frequency::Daily,
            EndType::EndRepeats,
            "1",
            "date(2027, 7, 1)",
        )
        .with_repeats("1")
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay),
    );
    p.add_scheduled_transaction("fee", "monthly", Timing::EndOfDay, "fee", "5");

    let rt = AccountTypeRuntime::builder(p)
        .calendar(cal_us())
        .calendar(cal_ca())
        .build()
        .unwrap();

    // Forecast accounts: US vs US+CA
    let mut fc_us = rt
        .open(OpenParams::new(d(2027, 6, 30)).with_calendar("US"))
        .unwrap();
    let mut fc_us_ca = rt
        .open(OpenParams::new(d(2027, 6, 30)).with_calendars(["US", "CA"]))
        .unwrap();
    assert!(AccountCore::shares_plan_with(&fc_us, &fc_us_ca));

    rt.forecast(&mut fc_us, d(2027, 7, 3)).unwrap();
    rt.forecast(&mut fc_us_ca, d(2027, 7, 3)).unwrap();
    assert_eq!(fc_us.transactions()[0].value_date, d(2027, 7, 1));
    assert_eq!(fc_us_ca.transactions()[0].value_date, d(2027, 7, 2));

    // Live accounts: US vs US+CA
    let mut live_us = rt
        .open_live(OpenParams::new(d(2027, 6, 30)).with_calendar("US"))
        .unwrap();
    let mut live_us_ca = rt
        .open_live(OpenParams::new(d(2027, 6, 30)).with_calendars(["US", "CA"]))
        .unwrap();
    assert!(AccountCore::shares_plan_with(&live_us, &live_us_ca));

    rt.advance(&mut live_us, d(2027, 7, 3)).unwrap();
    rt.advance(&mut live_us_ca, d(2027, 7, 3)).unwrap();
    assert_eq!(
        rt.take_postings(&mut live_us).unwrap()[0].value_date,
        d(2027, 7, 1)
    );
    assert_eq!(
        rt.take_postings(&mut live_us_ca).unwrap()[0].value_date,
        d(2027, 7, 2)
    );
}

#[test]
fn m5_suppression_boundaries_apply_on_adjusted_posting_date() {
    let mut p = AccountType::new("m5-suppress");
    p.add_position_type("balance");
    p.add_transaction_type("fee", false).debit("balance");
    p.add_schedule_type(
        ScheduleType::new(
            "weekend_fee",
            Frequency::Daily,
            EndType::EndRepeats,
            "1",
            "date(2027, 1, 30)",
        )
        .with_repeats("1")
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
        .with_calendar("US"),
    );
    p.add_scheduled_transaction("fee", "weekend_fee", Timing::EndOfDay, "fee", "5");

    let rt = AccountTypeRuntime::builder(p)
        .calendar(cal_us())
        .build()
        .unwrap();

    // Case 1: Suppression overlaps only raw weekend Sat Jan 30..Mon Feb 1 (exclusive) -> Monday Feb 1 still posts!
    let sup_weekend_only = rule(
        "sup-weekend",
        d(2027, 1, 30),
        Some(d(2027, 2, 1)),
        suppress(RuleKind::Schedule, "weekend_fee"),
    );
    let mut acc_kept = rt
        .open(OpenParams::new(d(2027, 1, 29)).with_rule(sup_weekend_only))
        .unwrap();
    rt.forecast(&mut acc_kept, d(2027, 2, 3)).unwrap();
    assert_eq!(acc_kept.transactions().len(), 1);
    assert_eq!(acc_kept.transactions()[0].value_date, d(2027, 2, 1));

    // Case 2: Suppression covers Monday (Mon Feb 1..Tue Feb 2) -> Monday Feb 1 is suppressed!
    let sup_monday = rule(
        "sup-monday",
        d(2027, 2, 1),
        Some(d(2027, 2, 2)),
        suppress(RuleKind::Schedule, "weekend_fee"),
    );
    let mut acc_suppressed = rt
        .open(OpenParams::new(d(2027, 1, 29)).with_rule(sup_monday))
        .unwrap();
    rt.forecast(&mut acc_suppressed, d(2027, 2, 3)).unwrap();
    assert!(acc_suppressed.transactions().is_empty());
}

#[test]
fn m8_shape_hash_unchanged_and_0_2_fixtures_and_unadjusted_state_bloat_free() {
    // 1. Pre-change golden shape_hash
    let mut p_min = AccountType::new("x");
    p_min.add_position_type("a");
    assert_eq!(p_min.shape_hash(), 14947931702031599576);

    // 2. Adding business-day adjustment and calendar_names must not alter shape_hash
    let mut p_dated = AccountType::new("dated");
    p_dated.add_position_type("balance");
    p_dated.add_date_type("maturity");
    p_dated.add_transaction_type("tick", true).credit("balance");
    p_dated.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p_dated.add_scheduled_transaction(
        "tick",
        "daily",
        Timing::EndOfDay,
        "tick",
        "days_between(value_date, account.maturity)",
    );
    assert_eq!(p_dated.shape_hash(), 4725469249443605251);

    let mut p_dated_adj = p_dated.clone();
    p_dated_adj.schedule_types[0].business_day_adjustment = BusinessDayAdjustment::NextWorkingDay;
    p_dated_adj.schedule_types[0].calendar_names = vec!["US".into(), "CA".into()];
    assert_eq!(p_dated_adj.shape_hash(), 4725469249443605251);

    // 3. Existing 0.2 fixtures load cleanly
    let rt_dated = AccountTypeRuntime::new(p_dated).unwrap();
    let state_02: AccountState =
        serde_json::from_str(include_str!("fixtures/0.2/dated_product_state.json")).unwrap();
    assert!(state_02.calendar_names.is_empty());
    assert_eq!(state_02.calendar_hash, None);
    let loaded_02 = rt_dated.load_state(state_02).unwrap();
    assert!(loaded_02.calendar_names().is_empty());

    // 4. Unadjusted NoAdjustment AccountState JSON contains neither "calendar_names" nor "calendar_hash"
    let acc_unadj = rt_dated
        .open_live(OpenParams::new(d(2027, 1, 1)).with_date("maturity", d(2027, 1, 10)))
        .unwrap();
    let state_unadj = rt_dated.save_state(&acc_unadj).unwrap();
    assert!(state_unadj.calendar_names.is_empty());
    assert_eq!(state_unadj.calendar_hash, None);
    let json_unadj = serde_json::to_value(&state_unadj).unwrap();
    let obj = json_unadj.as_object().unwrap();
    assert!(!obj.contains_key("calendar_names"));
    assert!(!obj.contains_key("calendar_hash"));
}

#[test]
fn c10_m9_m10_pending_equivalence_cross_runtime_mismatch_frozen_replay_and_revisions() {
    // --- Part A: Pending vs advance equivalence under US+CA joint calendar + back-valuation ---
    let mut p_joint = adjusted_fee_product(BusinessDayAdjustment::NextWorkingDay, &[]);
    // Add daily accrual and monthly schedule anchored on Jan 30 (-> Feb 1), Jul 1 (CA hol -> Jul 2), Jul 4 (US Jul 5 -> Jul 6)
    p_joint.add_position_type("accrued");
    p_joint
        .add_transaction_type("accrual", true)
        .credit("accrued");
    p_joint.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p_joint.add_scheduled_transaction(
        "accrual",
        "daily",
        Timing::EndOfDay,
        "accrual",
        "account.balance * 0.0001",
    );

    let rt_joint = AccountTypeRuntime::builder(p_joint.clone())
        .calendar(cal_us())
        .calendar(cal_ca())
        .build()
        .unwrap();

    let open_params = OpenParams::new(d(2027, 6, 29)).with_calendars(["US", "CA"]);
    let mut acc_adv = rt_joint.open_live(open_params.clone()).unwrap();
    let mut acc_pend = rt_joint.open_live(open_params).unwrap();

    let dep = |amt, dt| ExternalTransaction {
        transaction_type: "deposit".into(),
        amount: amt,
        value_date: dt,
    };
    rt_joint
        .post(&mut acc_adv, &dep(dec!(1000), d(2027, 6, 29)))
        .unwrap();
    rt_joint
        .post(&mut acc_pend, &dep(dec!(1000), d(2027, 6, 29)))
        .unwrap();
    let mut hist_adv = rt_joint.take_postings(&mut acc_adv).unwrap();
    let mut hist_pend = rt_joint.take_postings(&mut acc_pend).unwrap();

    let mut day = d(2027, 6, 29);
    while day < d(2027, 8, 5) {
        let pend = rt_joint.pending(&acc_pend).unwrap();
        let next_day = day.tomorrow().unwrap();
        rt_joint.advance(&mut acc_adv, next_day).unwrap();
        rt_joint.roll(&mut acc_pend, &pend).unwrap();
        hist_adv.extend(rt_joint.take_postings(&mut acc_adv).unwrap());
        hist_pend.extend(rt_joint.take_postings(&mut acc_pend).unwrap());
        day = next_day;

        // Post a back-valued deposit across the holiday weekend on Jul 6 (back-dated to Jul 2)
        if day == d(2027, 7, 6) {
            let bv = dep(dec!(500), d(2027, 7, 2));
            let h_a: Vec<_> = hist_adv
                .iter()
                .filter(|t| t.value_date >= d(2027, 7, 2))
                .cloned()
                .collect();
            let h_p: Vec<_> = hist_pend
                .iter()
                .filter(|t| t.value_date >= d(2027, 7, 2))
                .cloned()
                .collect();
            rt_joint.post_back_valued(&mut acc_adv, &bv, &h_a).unwrap();
            rt_joint.post_back_valued(&mut acc_pend, &bv, &h_p).unwrap();
            hist_adv.extend(rt_joint.take_postings(&mut acc_adv).unwrap());
            hist_pend.extend(rt_joint.take_postings(&mut acc_pend).unwrap());
        }
    }
    assert_eq!(hist_adv, hist_pend);
    assert_eq!(
        rt_joint.save_state(&acc_adv).unwrap(),
        rt_joint.save_state(&acc_pend).unwrap()
    );

    // --- Part B: Cross-runtime holiday change under same name "US" -> AccountMismatch ---
    let saved_state = rt_joint.save_state(&acc_adv).unwrap();
    assert!(saved_state.calendar_hash.is_some());
    let live_raw: LiveAccount =
        serde_json::from_str(&serde_json::to_string(&acc_adv).unwrap()).unwrap();
    let fc_orig = rt_joint
        .open(OpenParams::new(d(2027, 6, 29)).with_calendars(["US", "CA"]))
        .unwrap();
    let fc_raw: ForecastAccount =
        serde_json::from_str(&serde_json::to_string(&fc_orig).unwrap()).unwrap();

    // B1: Equivalent runtime with reordered US holidays, different descriptions, and an extra unused calendar SUCCEEDS
    let mut us_reordered = Calendar::new("US", false);
    us_reordered.add("Renamed 3", d(2028, 2, 21));
    us_reordered.add("Renamed 2", d(2027, 7, 5));
    us_reordered.add("Renamed 1", d(2027, 1, 1));
    let rt_equiv = AccountTypeRuntime::builder(p_joint.clone())
        .calendar(us_reordered)
        .calendar(cal_ca())
        .calendar(cal_gb()) // unused calendar must not break restore
        .build()
        .unwrap();
    assert!(rt_equiv.load_state(saved_state.clone()).is_ok());

    // B2: Runtime changing "US" holiday date (even with compatible_versions!) REJECTS load_state, reopen, reopen_live with AccountMismatch
    let mut us_changed = cal_us();
    us_changed.add("New Holiday", d(2027, 7, 6));
    let mut p_v2 = p_joint.clone();
    p_v2.version = 2;
    p_v2.compatible_versions = vec![1];
    let rt_changed = AccountTypeRuntime::builder(p_v2)
        .calendar(us_changed)
        .calendar(cal_ca())
        .build()
        .unwrap();

    assert!(matches!(
        rt_changed.load_state(saved_state.clone()),
        Err(Error::AccountMismatch(_))
    ));
    assert!(matches!(
        rt_changed.reopen(fc_raw),
        Err(Error::AccountMismatch(_))
    ));
    assert!(matches!(
        rt_changed.reopen_live(live_raw),
        Err(Error::AccountMismatch(_))
    ));

    // Missing calendar_hash on an adjusted state fails with AccountMismatch
    let mut missing_hash = saved_state;
    missing_hash.calendar_hash = None;
    assert!(matches!(
        rt_joint.load_state(missing_hash),
        Err(Error::AccountMismatch(_))
    ));

    // --- Part C: Immutable calendar revisions + roll PendingStaleReason::TermsChanged + frozen replay ---
    let mut p_rev = AccountType::new("cal-revisions");
    p_rev.max_back_value_days = 40;
    p_rev.add_position_type("balance");
    p_rev
        .add_transaction_type("deposit", false)
        .credit("balance");
    p_rev
        .add_transaction_type("fee", false)
        .debit("balance")
        .frozen();
    p_rev.add_transaction_type("bonus", false).credit("balance");
    p_rev.add_schedule_type(
        ScheduleType::new(
            "biweekly",
            Frequency::Daily,
            EndType::NoEnd,
            "14",
            "date(2027, 1, 16)",
        )
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
        .with_calendar("US_2027_V1"),
    );
    p_rev.add_scheduled_transaction("fee", "biweekly", Timing::StartOfDay, "fee", "5");
    p_rev.add_scheduled_transaction("bonus", "biweekly", Timing::EndOfDay, "bonus", "2");

    let us_v1 = Calendar::new("US_2027_V1", false);
    let mut us_v2 = Calendar::new("US_2027_V2", false);
    us_v2.add("Presidents' Day", d(2027, 2, 15)); // Sat 2027-02-13 -> Tue 2027-02-16
    let mut us_v3 = Calendar::new("US_2027_V3", false);
    us_v3.add("Feb 1 Closure", d(2027, 2, 1)); // Historical Sat 2027-01-30 -> Tue 2027-02-02

    let rt_rev = AccountTypeRuntime::builder(p_rev)
        .calendar(us_v1)
        .calendar(us_v2)
        .calendar(us_v3)
        .build()
        .unwrap();

    let mut acc_rev = rt_rev.open_live(OpenParams::new(d(2027, 1, 15))).unwrap();
    rt_rev
        .post(&mut acc_rev, &dep(dec!(100), d(2027, 1, 15)))
        .unwrap();
    rt_rev.advance(&mut acc_rev, d(2027, 2, 5)).unwrap();
    let hist_rev = rt_rev.take_postings(&mut acc_rev).unwrap();
    // Frozen fee & bonus posted on Mon 2027-01-18 and Mon 2027-02-01
    assert!(hist_rev.iter().any(|t| t.value_date == d(2027, 2, 1)
        && rt_rev.product().transaction_type_name(t.transaction_type) == Some("fee")));

    // Stale Pending on compatible calendar selection change via Replace -> PendingStaleReason::TermsChanged
    let old_pend = rt_rev.pending(&acc_rev).unwrap();
    let switch_future = rule(
        "switch-v2",
        d(2027, 2, 10),
        None,
        RuleAction::Replace(RuleBody::Schedule {
            definition: ScheduleType::new(
                "biweekly",
                Frequency::Daily,
                EndType::NoEnd,
                "14",
                "date(2027, 1, 16)",
            )
            .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
            .with_calendar("US_2027_V2"),
            evaluated: None,
        }),
    );
    rt_rev
        .apply_changes(&mut acc_rev, &[AccountChange::Attach(switch_future)], &[])
        .unwrap();
    assert_eq!(
        rt_rev.roll(&mut acc_rev, &old_pend).unwrap_err(),
        Error::StalePending {
            day: d(2027, 2, 5),
            reason: PendingStaleReason::TermsChanged,
        }
    );

    // Advance across Feb 15 holiday -> Sat Feb 13 posts Tue Feb 16 under US_2027_V2
    rt_rev.advance(&mut acc_rev, d(2027, 2, 17)).unwrap();
    let post_v2 = rt_rev.take_postings(&mut acc_rev).unwrap();
    assert!(post_v2.iter().all(|t| t.value_date != d(2027, 2, 15)));
    assert!(post_v2.iter().any(|t| t.value_date == d(2027, 2, 16)
        && rt_rev.product().transaction_type_name(t.transaction_type) == Some("fee")));

    // Frozen replay across historical boundary (C10):
    // Back-valued replacement effective 2027-01-29 switching to US_2027_V3 (where 2027-02-01 is a holiday):
    // Historical frozen fee on 2027-02-01 MUST stay on 2027-02-01 (no duplicate on Feb 2, no missing collection),
    // while non-frozen bonus moves from Feb 1 to Feb 2!
    let mut acc_replay = rt_rev.open_live(OpenParams::new(d(2027, 1, 15))).unwrap();
    rt_rev
        .post(&mut acc_replay, &dep(dec!(100), d(2027, 1, 15)))
        .unwrap();
    rt_rev.advance(&mut acc_replay, d(2027, 2, 3)).unwrap();
    let h_replay = rt_rev.take_postings(&mut acc_replay).unwrap();
    let replay_slice: Vec<_> = h_replay
        .iter()
        .filter(|t| t.value_date >= d(2027, 1, 29))
        .cloned()
        .collect();
    let switch_hist = rule(
        "switch-v3-hist",
        d(2027, 1, 29),
        None,
        RuleAction::Replace(RuleBody::Schedule {
            definition: ScheduleType::new(
                "biweekly",
                Frequency::Daily,
                EndType::NoEnd,
                "14",
                "date(2027, 1, 16)",
            )
            .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
            .with_calendar("US_2027_V3"),
            evaluated: None,
        }),
    );
    rt_rev
        .apply_changes(
            &mut acc_replay,
            &[AccountChange::Attach(switch_hist)],
            &replay_slice,
        )
        .unwrap();
    let adj_postings = rt_rev.take_postings(&mut acc_replay).unwrap();
    // Frozen fee must NOT be duplicated on Feb 2 or reversed on Feb 1
    assert!(
        !adj_postings
            .iter()
            .any(|t| rt_rev.product().transaction_type_name(t.transaction_type) == Some("fee"))
    );
    // Non-frozen bonus must be reversed on Feb 1 and posted on Feb 2
    assert!(adj_postings.iter().any(|t| {
        rt_rev.product().transaction_type_name(t.transaction_type) == Some("bonus")
            && t.value_date == d(2027, 2, 1)
            && t.amount == dec!(-2)
    }));
    assert!(adj_postings.iter().any(|t| {
        rt_rev.product().transaction_type_name(t.transaction_type) == Some("bonus")
            && t.value_date == d(2027, 2, 2)
            && t.amount == dec!(2)
    }));
}

#[test]
fn custom_calendar_calculator_evaluates_directly_without_full_domain_scan() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calc = Arc::new(CountingCalculator {
        calls: calls.clone(),
        closed_weekday: jiff::civil::Weekday::Wednesday,
    });
    let p = adjusted_fee_product(BusinessDayAdjustment::NextWorkingDay, &["CUSTOM"]);
    let rt = AccountTypeRuntime::builder(p)
        .calendar_calculator("CUSTOM", calc)
        .build()
        .unwrap();

    // Direct reference wrapping must not scan Date::MIN..=Date::MAX at build time.
    assert_eq!(calls.load(Ordering::Relaxed), 0);

    let mut fc = rt.open(OpenParams::new(d(2027, 1, 1))).unwrap();
    rt.forecast(&mut fc, d(2027, 6, 1)).unwrap();
    let calls_after_forecast = calls.load(Ordering::Relaxed);
    assert!(calls_after_forecast > 0);
    assert!(calls_after_forecast < 10_000);

    let mut live = rt.open_live(OpenParams::new(d(2027, 1, 1))).unwrap();
    let pend = rt.pending(&live).unwrap();
    rt.roll(&mut live, &pend).unwrap();
    rt.advance(&mut live, d(2027, 3, 1)).unwrap();
    assert!(calls.load(Ordering::Relaxed) >= calls_after_forecast);
}

#[test]
fn pre_start_anchored_instalment_exclude_dates_and_start_date_rule_recheck() {
    // 1. Pre-start-anchored instalment whose first occurrence >= start_date (Sat 2026-01-31)
    // shifts backward with PreviousWorkingDay to Fri 2026-01-30 < start_date:
    // - without exclude_dates: Err(InvalidParams)
    // - with exclude_dates containing Fri 2026-01-30: Ok (kills account.rs:536)
    let p_inst = adjusted_loan_product(
        Timing::StartOfDay,
        "account.first_due",
        Frequency::Monthly,
        "1",
        EndType::EndDate,
        BusinessDayAdjustment::PreviousWorkingDay,
    );
    let mut p_inst = p_inst;
    p_inst.add_date_type("first_due");
    let rt_inst = AccountTypeRuntime::builder(p_inst)
        .calendar(cal_us())
        .default_calendar("US")
        .build()
        .unwrap();

    // Opening Mon 2026-02-02? No: open Sat 2026-01-31, schedule anchored 2025-12-31 (monthly):
    // first nominal >= 2026-01-31 is 2026-01-31 (Sat) -> PreviousWorkingDay = 2026-01-30 < 2026-01-31!
    assert!(matches!(
        rt_inst.open(
            OpenParams::new(d(2026, 1, 31))
                .with_date("first_due", d(2025, 12, 31))
                .with_date("maturity", d(2026, 6, 30))
                .with_property("advance", dec!(1000))
                .with_property("daily_rate", dec!(0.0001))
        ),
        Err(Error::InvalidParams(_))
    ));

    let mut overridden = Schedule::new(d(2025, 12, 31), EndType::EndDate, Frequency::Monthly, 1)
        .with_adjustment(BusinessDayAdjustment::PreviousWorkingDay);
    overridden.end_date = Some(d(2026, 6, 30));
    overridden.exclude_dates.push(d(2026, 1, 30));
    let ok_acc = rt_inst
        .open(
            OpenParams::new(d(2026, 1, 31))
                .with_date("first_due", d(2025, 12, 31))
                .with_date("maturity", d(2026, 6, 30))
                .with_property("advance", dec!(1000))
                .with_property("daily_rate", dec!(0.0001))
                .with_schedule("repayment", overridden),
        )
        .unwrap();
    assert!(rt_inst.position(&ok_acc, "principal").is_ok());

    // 2. Date rule effective from start_date re-runs check_start_adjustments (kills rules.rs:314).
    let mut p_rule = AccountType::new("rule-start-recheck");
    p_rule.add_position_type("bal");
    p_rule.add_date_type("fee_start");
    p_rule.add_transaction_type("fee", false).debit("bal");
    p_rule.add_schedule_type(
        ScheduleType::new(
            "fees",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "account.fee_start",
        )
        .with_adjustment(BusinessDayAdjustment::PreviousWorkingDay)
        .with_calendar("US"),
    );
    p_rule.add_scheduled_transaction("fee", "fees", Timing::StartOfDay, "fee", "10");
    let rt_rule = AccountTypeRuntime::builder(p_rule)
        .calendar(cal_us())
        .build()
        .unwrap();

    // Open on Sat 2026-01-31 with fee_start initially Tue 2026-02-03 (ok).
    let mut fc = rt_rule
        .open(OpenParams::new(d(2026, 1, 31)).with_date("fee_start", d(2026, 2, 3)))
        .unwrap();
    // Moving fee_start onto Sat 2026-01-31 effective from start_date shifts to Fri 2026-01-30 < start_date.
    let err = rt_rule
        .apply_changes(
            &mut fc,
            &[AccountChange::Date {
                name: "fee_start".into(),
                from: d(2026, 1, 31),
                value: d(2026, 1, 31),
            }],
            &[],
        )
        .unwrap_err();
    assert!(matches!(err, Error::InvalidParams(_)));
}

#[test]
fn runtime_calendar_lookup_effective_names_and_is_schedule_due_boundaries() {
    let mut p = AccountType::new("rt-cal-helpers");
    p.add_position_type("bal");
    p.add_transaction_type("fee", false).debit("bal");
    p.add_schedule_type(ScheduleType::new(
        "plain",
        Frequency::Monthly,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "joint",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "account.start_date",
        )
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
        .with_calendars(["US", "CA"]),
    );
    p.add_schedule_type(
        ScheduleType::new(
            "inherit",
            Frequency::Daily,
            EndType::NoEnd,
            "1",
            "account.start_date",
        )
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay),
    );
    p.add_scheduled_transaction("f1", "plain", Timing::StartOfDay, "fee", "1");

    let mut cal_target = Calendar::new("TARGET", false);
    cal_target.add("Labour Day", d(2027, 5, 1));
    let rt = AccountTypeRuntime::builder(p)
        .calendar(cal_us())
        .calendar(cal_ca())
        .calendar(cal_target)
        .default_calendar("TARGET")
        .build()
        .unwrap();

    let us_idx = rt.calendar("US").expect("US registered");
    assert!(!us_idx.is_business_day(d(2027, 7, 5)));
    assert!(rt.calendar("MISSING").is_none());

    let acc_default = rt.open(OpenParams::new(d(2027, 7, 2))).unwrap();
    let acc_us = rt
        .open(OpenParams::new(d(2027, 7, 2)).with_calendar("US"))
        .unwrap();

    assert_eq!(
        rt.effective_calendar_names(&acc_default, "plain", d(2027, 7, 2))
            .unwrap(),
        None
    );
    assert_eq!(
        rt.effective_calendar_names(&acc_default, "joint", d(2027, 7, 2))
            .unwrap(),
        Some(&["CA".to_string(), "US".to_string()][..])
    );
    assert_eq!(
        rt.effective_calendar_names(&acc_us, "inherit", d(2027, 7, 2))
            .unwrap(),
        Some(&["US".to_string()][..])
    );
    assert_eq!(
        rt.effective_calendar_names(&acc_default, "inherit", d(2027, 7, 2))
            .unwrap(),
        Some(&["TARGET".to_string()][..])
    );

    // is_schedule_due boundaries: true on start_date (kills `< -> <=`), false before start_date
    // at both start_date - 1d and start_date - 2d (kills `< -> ==`).
    assert!(
        rt.is_schedule_due(&acc_default, "plain", d(2027, 7, 2))
            .unwrap()
    );
    assert!(
        !rt.is_schedule_due(&acc_default, "plain", d(2027, 7, 1))
            .unwrap()
    );
    assert!(
        !rt.is_schedule_due(&acc_default, "plain", d(2027, 6, 30))
            .unwrap()
    );
}

#[test]
fn find_rule_binding_and_name_validation_detect_mismatch_across_versions() {
    // Reject empty OpenParams calendar and whitespace custom calendar name.
    let p_min = adjusted_fee_product(BusinessDayAdjustment::NextWorkingDay, &["US"]);
    let calls = Arc::new(AtomicUsize::new(0));
    assert!(matches!(
        AccountTypeRuntime::builder(p_min.clone())
            .calendar_calculator(
                " US ",
                Arc::new(CountingCalculator {
                    calls,
                    closed_weekday: jiff::civil::Weekday::Wednesday,
                }),
            )
            .build(),
        Err(Error::InvalidProduct(_))
    ));
    let rt_check = AccountTypeRuntime::builder(p_min)
        .calendar(cal_us())
        .build()
        .unwrap();
    assert!(matches!(
        rt_check.open(OpenParams::new(d(2027, 1, 4)).with_calendar("")),
        Err(Error::InvalidParams(_))
    ));
    // Tampering serialized schedule.calendar_names on load/reopen must fail restore_plan validation,
    // even when the schedule uses NoAdjustment so bind_base_schedules does not bind a calendar.
    let mut tampered_sched: serde_json::Value =
        serde_json::to_value(rt_check.open(OpenParams::new(d(2027, 1, 4))).unwrap()).unwrap();
    tampered_sched["schedules"][0]["calendar_names"] = serde_json::json!(["UNREGISTERED"]);
    assert!(matches!(
        rt_check.reopen(serde_json::from_value(tampered_sched).unwrap()),
        Err(Error::InvalidParams(_))
    ));
    let rt_plain = AccountTypeRuntime::builder(adjusted_fee_product(
        BusinessDayAdjustment::NoAdjustment,
        &[],
    ))
    .calendar(cal_us())
    .build()
    .unwrap();
    let mut tampered_plain: serde_json::Value =
        serde_json::to_value(rt_plain.open(OpenParams::new(d(2027, 1, 4))).unwrap()).unwrap();
    tampered_plain["schedules"][0]["calendar_names"] = serde_json::json!(["UNREGISTERED"]);
    assert!(matches!(
        rt_plain.reopen(serde_json::from_value(tampered_plain).unwrap()),
        Err(Error::InvalidParams(_))
    ));

    // Account with two Add schedule rules ("fee_a", "fee_b"), two versions of "fee_b",
    // plus two Replace schedule rules with distinct IDs.
    let mut p = AccountType::new("rule-binding-versions");
    p.add_position_type("bal");
    p.add_transaction_type("fee", false).debit("bal");
    p.add_schedule_type(
        ScheduleType::new(
            "base_s",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "account.start_date",
        )
        .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
        .with_calendar("US"),
    );
    p.add_scheduled_transaction("f_base", "base_s", Timing::StartOfDay, "fee", "1");

    let mut cal_jp_base = Calendar::new("JP", false);
    cal_jp_base.add("Mountain Day", d(2027, 8, 11));
    let mut cal_de_base = Calendar::new("DE", false);
    cal_de_base.add("German Unity Day", d(2027, 10, 3));

    let build_rt =
        |mut ca_v: Calendar, mut gb_v: Calendar, mut jp_v: Calendar, mut de_v: Calendar| {
            ca_v.name = "CA".into();
            gb_v.name = "GB".into();
            jp_v.name = "JP".into();
            de_v.name = "DE".into();
            AccountTypeRuntime::builder(p.clone())
                .calendar(cal_us())
                .calendar(ca_v)
                .calendar(gb_v)
                .calendar(jp_v)
                .calendar(de_v)
                .calendar(cal_il())
                .build()
                .unwrap()
        };

    let rt = build_rt(cal_ca(), cal_gb(), cal_jp_base.clone(), cal_de_base.clone());
    let mut fc = rt.open(OpenParams::new(d(2027, 1, 4))).unwrap();
    let r_add_a = rule(
        "add-a",
        d(2027, 2, 1),
        None,
        RuleAction::Add(RuleBody::Schedule {
            definition: ScheduleType::new(
                "fee_a",
                Frequency::Monthly,
                EndType::NoEnd,
                "1",
                "date(2027, 2, 1)",
            )
            .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
            .with_calendar("IL"),
            evaluated: None,
        }),
    );
    let r_add_b1 = rule(
        "add-b-1",
        d(2027, 2, 1),
        Some(d(2027, 4, 1)),
        RuleAction::Add(RuleBody::Schedule {
            definition: ScheduleType::new(
                "fee_b",
                Frequency::Monthly,
                EndType::NoEnd,
                "1",
                "date(2027, 2, 1)",
            )
            .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
            .with_calendar("US"),
            evaluated: None,
        }),
    );
    let r_add_b2 = rule(
        "add-b-2",
        d(2027, 4, 1),
        Some(d(2027, 6, 1)),
        RuleAction::Add(RuleBody::Schedule {
            definition: ScheduleType::new(
                "fee_b",
                Frequency::Monthly,
                EndType::NoEnd,
                "1",
                "date(2027, 4, 1)",
            )
            .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
            .with_calendar("CA"),
            evaluated: None,
        }),
    );
    let r_add_b3 = rule(
        "add-b-3",
        d(2027, 6, 1),
        None,
        RuleAction::Add(RuleBody::Schedule {
            definition: ScheduleType::new(
                "fee_b",
                Frequency::Monthly,
                EndType::NoEnd,
                "1",
                "date(2027, 6, 1)",
            )
            .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
            .with_calendar("JP"),
            evaluated: None,
        }),
    );
    let r_rep_1 = rule(
        "rep-1",
        d(2027, 2, 1),
        Some(d(2027, 5, 1)),
        RuleAction::Replace(RuleBody::Schedule {
            definition: ScheduleType::new(
                "base_s",
                Frequency::Monthly,
                EndType::NoEnd,
                "1",
                "account.start_date",
            )
            .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
            .with_calendar("US"),
            evaluated: None,
        }),
    );
    let r_rep_2 = rule(
        "rep-2",
        d(2027, 5, 1),
        Some(d(2027, 8, 1)),
        RuleAction::Replace(RuleBody::Schedule {
            definition: ScheduleType::new(
                "base_s",
                Frequency::Monthly,
                EndType::NoEnd,
                "1",
                "account.start_date",
            )
            .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
            .with_calendar("GB"),
            evaluated: None,
        }),
    );
    let r_rep_3 = rule(
        "rep-3",
        d(2027, 8, 1),
        None,
        RuleAction::Replace(RuleBody::Schedule {
            definition: ScheduleType::new(
                "base_s",
                Frequency::Monthly,
                EndType::NoEnd,
                "1",
                "account.start_date",
            )
            .with_adjustment(BusinessDayAdjustment::NextWorkingDay)
            .with_calendar("DE"),
            evaluated: None,
        }),
    );
    rt.apply_changes(
        &mut fc,
        &[
            AccountChange::Attach(r_add_a),
            AccountChange::Attach(r_add_b1),
            AccountChange::Attach(r_add_b2),
            AccountChange::Attach(r_add_b3),
            AccountChange::Attach(r_rep_1),
            AccountChange::Attach(r_rep_2),
            AccountChange::Attach(r_rep_3),
        ],
        &[],
    )
    .unwrap();
    let json = serde_json::to_string(&fc).unwrap();

    // 1. Mutate only CA (2nd Add version) and only JP (3rd Add version): both must reject!
    let mut ca_mod = cal_ca();
    ca_mod.add("Extra CA", d(2027, 8, 2));
    let rt_ca_mod = build_rt(ca_mod, cal_gb(), cal_jp_base.clone(), cal_de_base.clone());
    assert!(matches!(
        rt_ca_mod.reopen(serde_json::from_str(&json).unwrap()),
        Err(Error::AccountMismatch(_))
    ));
    let mut jp_mod = cal_jp_base.clone();
    jp_mod.add("Extra JP", d(2027, 8, 12));
    let rt_jp_mod = build_rt(cal_ca(), cal_gb(), jp_mod, cal_de_base.clone());
    assert!(matches!(
        rt_jp_mod.reopen(serde_json::from_str(&json).unwrap()),
        Err(Error::AccountMismatch(_))
    ));

    // 2. Mutate only GB (2nd Replace rule) and only DE (3rd Replace rule): both must reject!
    let mut gb_mod = cal_gb();
    gb_mod.add("Extra GB", d(2027, 8, 30));
    let rt_gb_mod = build_rt(cal_ca(), gb_mod, cal_jp_base.clone(), cal_de_base.clone());
    assert!(matches!(
        rt_gb_mod.reopen(serde_json::from_str(&json).unwrap()),
        Err(Error::AccountMismatch(_))
    ));
    let mut de_mod = cal_de_base;
    de_mod.add("Extra DE", d(2027, 10, 4));
    let rt_de_mod = build_rt(cal_ca(), cal_gb(), cal_jp_base, de_mod);
    assert!(matches!(
        rt_de_mod.reopen(serde_json::from_str(&json).unwrap()),
        Err(Error::AccountMismatch(_))
    ));
}

#[test]
fn solver_adjusted_last_payment_clearing_boundaries() {
    let p = adjusted_loan_product(
        Timing::EndOfDay,
        "date(2026, 2, 1)",
        Frequency::Monthly,
        "1",
        EndType::EndDate,
        BusinessDayAdjustment::NextWorkingDay,
    );
    let rt = AccountTypeRuntime::builder(p)
        .calendar(cal_us())
        .default_calendar("US")
        .build()
        .unwrap();

    // 1. Solve with adjust_last_payment=true, then re-solve from start_date with false,
    // then apply_calculated_instalment -> last slot MUST NOT be skipped!
    let mut fc = rt
        .open(
            OpenParams::new(d(2026, 1, 2))
                .with_date("maturity", d(2027, 1, 1))
                .with_property("advance", dec!(1000))
                .with_property("daily_rate", dec!(0.0002)),
        )
        .unwrap();
    let s1 = rt.calculate_payment(&mut fc, true).unwrap();
    assert_ne!(s1.payment, s1.last_payment);

    rt.calculate_payment(&mut fc, false).unwrap();
    rt.apply_calculated_instalment(&mut fc, dec!(123.45))
        .unwrap();
    let insts = rt.instalments(&fc);
    assert_eq!(insts.last().unwrap().1, dec!(123.45));

    // 2. Solve 12m loan with adjust_last_payment=true, extend maturity to 24m via date change,
    // then solve_from month 15 (from_off > month-12 adjusted_last <= month-24 to_off) with false:
    // month-12 adjusted_last MUST remain preserved (kills `&& -> ||` at solver.rs:84).
    let mut fc2 = rt
        .open(
            OpenParams::new(d(2026, 1, 2))
                .with_date("maturity", d(2027, 1, 1))
                .with_property("advance", dec!(1000))
                .with_property("daily_rate", dec!(0.0002)),
        )
        .unwrap();
    let s2 = rt.calculate_payment(&mut fc2, true).unwrap();
    assert_ne!(s2.payment, s2.last_payment);
    let insts_before = rt.instalments(&fc2);
    let m12_idx = insts_before.len() - 1;
    let m12_amt = insts_before[m12_idx].1;
    assert_eq!(m12_amt, s2.last_payment);

    rt.apply_changes(
        &mut fc2,
        &[AccountChange::Date {
            name: "maturity".into(),
            from: d(2027, 2, 1),
            value: d(2028, 1, 1),
        }],
        &[],
    )
    .unwrap();
    rt.calculate_payment_from(&mut fc2, d(2027, 4, 1), false)
        .unwrap();
    rt.apply_calculated_instalment(&mut fc2, dec!(777.00))
        .unwrap();
    let insts2 = rt.instalments(&fc2);
    assert_eq!(insts2[m12_idx].1, m12_amt);
    assert_eq!(insts2.last().unwrap().1, dec!(777.00));
}
