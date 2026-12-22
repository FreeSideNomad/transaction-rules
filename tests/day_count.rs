//! Day counts against hand-derived fractions, and the additivity that daily accrual relies on.
use proptest::prelude::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::jiff::{ToSpan, civil::date};
use transaction_rules::{Date, DayCount, Error, YearFraction, instalment_fraction};

/// `days` over `year`, in the units of `f`; the division must be exact.
fn part(f: YearFraction, days: i64, year: i64) -> i64 {
    assert_eq!(days * f.denominator % year, 0);
    days * f.denominator / year
}

/// Checks a fraction against a sum of `(days, year length)` parts.
fn assert_fraction(d: DayCount, from: Date, to: Date, parts: &[(i64, i64)]) {
    let f = d.year_fraction(from, to);
    let expected: i64 = parts.iter().map(|&(days, year)| part(f, days, year)).sum();
    assert_eq!(f.numerator, expected, "{d} from {from} to {to}");
}

/// The days of a 30/360 convention.
fn days(d: DayCount, from: Date, to: Date) -> i64 {
    let f = d.year_fraction(from, to);
    assert_eq!(f.denominator, 360);
    f.numerator
}

#[test]
fn actual_days_over_a_fixed_year() {
    let (from, to) = (date(2024, 1, 1), date(2025, 1, 1));
    let fraction = |d: DayCount| d.year_fraction(from, to);
    assert_eq!(
        fraction(DayCount::Actual360),
        YearFraction {
            numerator: 366,
            denominator: 360
        }
    );
    assert_eq!(
        fraction(DayCount::Actual365Fixed),
        YearFraction {
            numerator: 366,
            denominator: 365
        }
    );
}

#[test]
fn act_act_splits_at_the_year_end() {
    // 12 December to 12 January: 31 nights, from a common year into a leap year.
    let (from, to) = (date(2023, 12, 12), date(2024, 1, 12));
    assert_fraction(
        DayCount::ActualActualIsda,
        from,
        to,
        &[(20, 365), (11, 366)],
    );
    assert_fraction(
        DayCount::ActualActualDayEnd,
        from,
        to,
        &[(19, 365), (12, 366)],
    );
}

#[test]
fn act_act_counts_whole_years_as_one() {
    let (isda, day_end) = (DayCount::ActualActualIsda, DayCount::ActualActualDayEnd);
    for d in [isda, day_end] {
        assert_fraction(d, date(2023, 1, 1), date(2023, 12, 31), &[(364, 365)]);
    }
    assert_fraction(isda, date(2023, 1, 1), date(2026, 1, 1), &[(3, 1)]);
    assert_fraction(day_end, date(2022, 12, 31), date(2025, 12, 31), &[(3, 1)]);
}

#[test]
fn thirty_e_360_counts_day_31_as_day_30() {
    let days = |from, to| days(DayCount::ThirtyE360, from, to);
    assert_eq!(days(date(2024, 1, 15), date(2024, 2, 15)), 30);
    assert_eq!(days(date(2024, 1, 31), date(2024, 2, 29)), 29);
    assert_eq!(days(date(2023, 2, 28), date(2023, 3, 31)), 32);
    assert_eq!(days(date(2024, 1, 30), date(2024, 1, 31)), 0);
    assert_eq!(days(date(2024, 3, 31), date(2025, 3, 31)), 360);
}

#[test]
fn calendar_month_makes_each_month_up_to_30_on_its_last_day() {
    let days = |from, to| days(DayCount::Thirty360CalendarMonth, from, to);
    assert_eq!(days(date(2024, 1, 31), date(2024, 2, 29)), 28);
    assert_eq!(days(date(2023, 1, 31), date(2023, 2, 28)), 27);
    assert_eq!(days(date(2024, 1, 15), date(2024, 2, 15)), 30);
    assert_eq!(days(date(2024, 3, 31), date(2025, 3, 31)), 360);
    // The last night of a month of each length, and the 28th in a leap year.
    assert_eq!(days(date(2023, 2, 28), date(2023, 3, 1)), 3);
    assert_eq!(days(date(2024, 2, 28), date(2024, 2, 29)), 1);
    assert_eq!(days(date(2024, 2, 29), date(2024, 3, 1)), 2);
    assert_eq!(days(date(2024, 4, 30), date(2024, 5, 1)), 1);
    assert_eq!(days(date(2024, 1, 30), date(2024, 1, 31)), 1);
    assert_eq!(days(date(2024, 12, 31), date(2025, 1, 1)), 0);
}

/// The daily rule of the calendar-month convention, as it is defined.
fn calendar_month_day(value_date: Date) -> i64 {
    if value_date != value_date.last_of_month() {
        return 1;
    }
    match value_date.day() {
        28 => 3,
        29 => 2,
        30 => 1,
        31 => 0,
        day => unreachable!("no month ends on day {day}"),
    }
}

#[test]
fn calendar_month_is_the_sum_of_its_days() {
    // Every date over 405 years, so every kind of leap year, 1900 and 2100 included.
    let from = date(1799, 12, 31);
    let (mut day, mut sum) = (from, 0);
    while day < date(2205, 1, 1) {
        assert_eq!(
            days(DayCount::Thirty360CalendarMonth, from, day),
            sum,
            "{day}"
        );
        sum += calendar_month_day(day);
        day = day.tomorrow().unwrap();
    }
}

#[test]
fn the_whole_range_of_dates_is_exact() {
    // 1 January -9999 to 31 December 9999 is 19,999 years less the last night. Leap years by the
    // Gregorian rule, year 0 included: 4999 - 199 + 49 = 4849.
    let actual = 19_999 * 365 + 4849 - 1;
    for d in DayCount::ALL {
        let parts = match d {
            DayCount::Actual360 => vec![(actual, 360)],
            DayCount::Actual365Fixed => vec![(actual, 365)],
            // The night left out is in 9999, a common year.
            DayCount::ActualActualIsda => vec![(19_999, 1), (-1, 365)],
            // The night left out is the one before 1 January -9999, a common year.
            DayCount::ActualActualDayEnd => vec![(19_999, 1), (-1, 365)],
            DayCount::ThirtyE360 => vec![(19_999, 1), (-1, 360)],
            // The night of 31 December counts nothing.
            DayCount::Thirty360CalendarMonth => vec![(19_999, 1)],
            other => panic!("no expected value for {other}"),
        };
        assert_fraction(d, Date::MIN, Date::MAX, &parts);
        let back: Vec<_> = parts.iter().map(|&(days, year)| (-days, year)).collect();
        assert_fraction(d, Date::MAX, Date::MIN, &back);
    }
}

#[test]
fn codes_read_back() {
    for d in DayCount::ALL {
        assert_eq!(d.code().parse(), Ok(d));
        assert_eq!(d.to_string(), d.code());
        let json = serde_json::json!(d.code());
        assert_eq!(serde_json::to_value(d).unwrap(), json);
        assert_eq!(serde_json::from_value::<DayCount>(json).unwrap(), d);
    }
    assert!(serde_json::from_str::<DayCount>("\"30/360\"").is_err());
    let unknown = "30/360".parse::<DayCount>().unwrap_err();
    assert!(matches!(unknown, Error::InvalidParams(_)));
    assert_eq!(
        unknown.to_string(),
        "unknown day count '30/360'; use one of 'ACT/360', 'ACT/365F', 'ACT/ACT ISDA', \
         'ACT/ACT DAY-END', '30E/360', '30/360 CALENDAR-MONTH'"
    );
}

/// `numerator / denominator` in lowest terms.
fn lowest(numerator: i128, denominator: i128) -> (i128, i128) {
    let (mut a, mut b) = (denominator, numerator.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    (numerator / a, denominator / a)
}

fn add(a: (i128, i128), b: (i128, i128)) -> (i128, i128) {
    lowest(a.0 * b.1 + b.0 * a.1, a.1 * b.1)
}

/// The fraction, checked to be in lowest terms.
fn instalment(from: Date, to: Date, start: Date, months: i16) -> (i128, i128) {
    let f = instalment_fraction(from, to, start, months).unwrap();
    let pair = (i128::from(f.numerator), i128::from(f.denominator));
    assert!(pair.1 > 0);
    assert_eq!(pair, lowest(pair.0, pair.1));
    pair
}

#[test]
fn instalment_nights_share_30_days_a_month() {
    // Parts of a year: a night of a 31-night month is 1/31 of 1/12.
    let start = date(2024, 1, 1);
    let january = |to| instalment(start, to, start, 1);
    assert_eq!(january(date(2024, 1, 8)), (7, 31 * 12));
    assert_eq!(january(date(2024, 2, 1)), (1, 12));
    assert_eq!(january(start), (0, 1));

    let start = date(2024, 1, 31);
    let night = |from: Date| instalment(from, from.tomorrow().unwrap(), start, 1);
    assert_eq!(night(date(2024, 1, 31)), (1, 29 * 12));
    assert_eq!(night(date(2024, 2, 28)), (1, 29 * 12));
    assert_eq!(night(date(2024, 2, 29)), (1, 31 * 12));
    // 31 March to 30 April is a period of 30 nights.
    assert_eq!(night(date(2024, 4, 29)), (1, 30 * 12));
    assert_eq!(instalment(start, date(2024, 2, 29), start, 1), (1, 12));

    // A quarter from 1 January 2024 has 31 + 29 + 31 = 91 nights and is worth 1/4.
    let start = date(2024, 1, 1);
    assert_eq!(instalment(start, date(2024, 2, 1), start, 3), (31, 91 * 4));
    assert_eq!(instalment(start, date(2024, 4, 1), start, 3), (1, 4));
}

#[test]
fn instalment_periods_also_run_back_from_the_start() {
    // From 31 March 2024: 29 February to 31 March (31 nights), 31 January to 29 February (29).
    let start = date(2024, 3, 31);
    assert_eq!(instalment(date(2024, 1, 31), start, start, 1), (1, 6));
    assert_eq!(
        instalment(date(2024, 2, 28), date(2024, 3, 1), start, 1),
        add((1, 29 * 12), (1, 31 * 12))
    );
}

#[test]
fn fineract_interest_with_a_payout_inside_the_month() {
    let (start, payout, end) = (date(2024, 1, 1), date(2024, 1, 8), date(2024, 2, 1));
    let interest = |balance: Decimal, f: YearFraction| {
        balance * dec!(0.094822) * Decimal::from(f.numerator) / Decimal::from(f.denominator)
    };
    let january = |fraction: &dyn Fn(Date, Date) -> YearFraction| {
        (interest(dec!(100), fraction(start, payout)) + interest(dec!(300), fraction(payout, end)))
            .round_dp(2)
    };
    let instalment = january(&|from, to| instalment_fraction(from, to, start, 1).unwrap());
    assert_eq!(instalment, dec!(2.01));
    let thirty_e = january(&|from, to| DayCount::ThirtyE360.year_fraction(from, to));
    assert_eq!(thirty_e, dec!(2.00));
}

#[test]
fn an_instalment_period_is_at_least_a_month() {
    let d = date(2024, 1, 1);
    for months in [0, -1, i16::MIN] {
        let error = instalment_fraction(d, d, d, months).unwrap_err();
        assert!(matches!(error, Error::InvalidParams(_)), "{error}");
    }
}

#[test]
fn instalment_fractions_hold_over_the_whole_range_of_dates() {
    // From the 1st: 19,999 whole years less the last night of December. From the 31st: the range
    // ends on a boundary, and begins one night into the period from 31 December.
    let expected = add((19_999, 1), (-1, 31 * 12));
    for start in [
        date(2024, 1, 1),
        date(2024, 1, 31),
        date(-9999, 1, 1),
        Date::MAX,
    ] {
        assert_eq!(instalment(Date::MIN, Date::MAX, start, 1), expected);
        let back = instalment(Date::MAX, Date::MIN, start, 1);
        assert_eq!(back, (-expected.0, expected.1));
    }
    // The longest period. 32,767 months from January -9999 is 2,730 years and 7 months.
    let end = date(-9999 + 2730, 8, 1);
    assert_eq!(
        instalment(Date::MIN, end, Date::MIN, i16::MAX),
        lowest(32_767, 12)
    );
    // Neither end of these periods needs to be a date.
    for months in [1, 2, 7, 12, 32_749, i16::MAX] {
        for start in [Date::MIN, date(1, 5, 31), Date::MAX] {
            let split = date(2024, 2, 29);
            let whole = instalment(Date::MIN, Date::MAX, start, months);
            let first = instalment(Date::MIN, split, start, months);
            assert_eq!(
                whole,
                add(first, instalment(split, Date::MAX, start, months))
            );
        }
    }
}

fn any_date() -> impl Strategy<Value = Date> {
    (-9999..=9999i16, 1..=12i8, 1..=31i8)
        .prop_filter_map("a real date", |(y, m, d)| Date::new(y, m, d).ok())
}

proptest! {
    #[test]
    fn additive_and_antisymmetric(a in any_date(), b in any_date(), c in any_date()) {
        for d in DayCount::ALL {
            let n = |from, to| d.year_fraction(from, to).numerator;
            prop_assert_eq!(n(a, c), n(a, b) + n(b, c));
            prop_assert_eq!(n(a, b), -n(b, a));
            prop_assert_eq!(n(a, a), 0);
            prop_assert!(a > b || n(a, b) >= 0);
        }
    }

    /// The Act/Act and calendar-month fractions, counted a day at a time from their definitions.
    #[test]
    fn fractions_are_the_sum_of_their_days(from in any_date(), nights in 0..800i32) {
        let mut day = from;
        let (mut isda, mut day_end, mut calendar_month) = (0, 0, 0);
        for _ in 0..nights {
            let Ok(next) = day.tomorrow() else { break };
            isda += 365 * 366 / i64::from(day.days_in_year());
            day_end += 365 * 366 / i64::from(next.days_in_year());
            calendar_month += calendar_month_day(day);
            day = next;
        }
        let n = |d: DayCount| d.year_fraction(from, day).numerator;
        prop_assert_eq!(n(DayCount::ActualActualIsda), isda);
        prop_assert_eq!(n(DayCount::ActualActualDayEnd), day_end);
        prop_assert_eq!(n(DayCount::Thirty360CalendarMonth), calendar_month);
    }

    #[test]
    fn instalment_fractions_are_additive_and_antisymmetric(
        (a, b, c) in (any_date(), any_date(), any_date()),
        start in any_date(),
        months in prop_oneof![1..=12i16, 1..=i16::MAX],
    ) {
        let f = |from, to| instalment(from, to, start, months);
        prop_assert_eq!(f(a, c), add(f(a, b), f(b, c)));
        prop_assert_eq!(f(a, b), (-f(b, a).0, f(b, a).1));
        prop_assert!(a >= b || f(a, b).0 > 0);
    }

    /// Counted a night at a time, with the boundaries from the definition: `start` plus a multiple
    /// of `months`, added in one step.
    #[test]
    fn instalment_fractions_are_the_sum_of_their_nights(
        start in (1900..=2100i16, 1..=12i8, 1..=31i8)
            .prop_filter_map("a real date", |(y, m, d)| Date::new(y, m, d).ok()),
        offset in -800..800i32,
        nights in 0..400i32,
        months in 1..=12i16,
    ) {
        let boundary = |k: i32| start.checked_add((k * i32::from(months)).months()).unwrap();
        let from = start.checked_add(offset.days()).unwrap();
        let mut period = -30;
        let (mut day, mut sum) = (from, (0, 1));
        for _ in 0..nights {
            while boundary(period + 1) <= day {
                period += 1;
            }
            let length = (boundary(period + 1) - boundary(period)).get_days();
            sum = add(sum, (i128::from(months), 12 * i128::from(length)));
            day = day.tomorrow().unwrap();
        }
        prop_assert_eq!(instalment(from, day, start, months), sum);
    }
}
