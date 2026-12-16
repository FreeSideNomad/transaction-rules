//! Rate tables, fee bands, calendars and schedules on their own, at their boundaries.
mod common;

use common::d;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn tiered() -> RateType {
    let mut r = RateType::new("interest");
    r.add_tier(d(2025, 1, 1), dec!(1000), dec!(0.01)).add_tier(
        d(2025, 1, 1),
        dec!(5000),
        dec!(0.02),
    );
    r.add_tier(d(2025, 7, 1), dec!(1000000), dec!(0.03));
    r
}

// ---- rates ---------------------------------------------------------------------------------

#[test]
fn tiers_start_where_the_previous_one_ended() {
    let r = tiered();
    let tiers = &r.tiers[&d(2025, 1, 1)];
    assert_eq!((tiers[0].from, tiers[0].to), (dec!(0), dec!(1000)));
    assert_eq!((tiers[1].from, tiers[1].to), (dec!(1000), dec!(5000)));
    assert_eq!(r.get_max_to_amount(d(2025, 1, 1)), dec!(5000));
    assert_eq!(
        r.get_max_to_amount(d(2025, 1, 2)),
        dec!(0),
        "exact date only"
    );
}

#[test]
fn a_rate_bound_belongs_to_the_first_tier_that_contains_it() {
    let r = tiered();
    let day = d(2025, 3, 1);
    assert_eq!(r.get_rate(day, dec!(0)).unwrap(), dec!(0.01));
    assert_eq!(r.get_rate(day, dec!(1000)).unwrap(), dec!(0.01));
    assert_eq!(r.get_rate(day, dec!(1000.01)).unwrap(), dec!(0.02));
    assert_eq!(r.get_rate(day, dec!(5000)).unwrap(), dec!(0.02));
}

#[test]
fn rates_outside_the_tiers() {
    let r = tiered();
    let day = d(2025, 3, 1);
    assert_eq!(
        r.get_rate(day, dec!(-0.01)).unwrap(),
        dec!(0),
        "negative balances earn nothing"
    );
    let err = r.get_rate(day, dec!(5000.01)).unwrap_err();
    assert!(matches!(err, Error::InvalidParams(_)));
    assert_eq!(
        err.message(),
        "no rate tier for amount 5000.01 on 2025-03-01 in interest"
    );
    let err = r.get_rate(d(2024, 12, 31), dec!(1)).unwrap_err();
    assert!(matches!(err, Error::InvalidParams(_)));
    assert_eq!(
        err.message(),
        "no rate tiers for 2024-12-31 in rate table interest"
    );
}

#[test]
fn the_latest_tier_set_on_or_before_the_date_applies() {
    let r = tiered();
    assert_eq!(r.get_rate(d(2025, 6, 30), dec!(100)).unwrap(), dec!(0.01));
    assert_eq!(r.get_rate(d(2025, 7, 1), dec!(100)).unwrap(), dec!(0.03));
    assert_eq!(r.get_rate(d(2030, 1, 1), dec!(100)).unwrap(), dec!(0.03));
}

// ---- fees ----------------------------------------------------------------------------------

fn fee_table() -> RateType {
    let mut f = RateType::new("fees");
    f.add_tier(d(2025, 1, 1), dec!(10), dec!(5))
        .add_tier(d(2025, 1, 1), dec!(100), dec!(3))
        .add_tier(d(2025, 1, 1), dec!(1000), dec!(1));
    f
}

#[test]
fn a_fee_band_is_charged_tier_by_tier() {
    let f = fee_table();
    let day = d(2025, 1, 15);
    assert_eq!(f.get_fee(day, dec!(0), dec!(0)).unwrap(), dec!(0));
    assert_eq!(f.get_fee(day, dec!(0), dec!(10)).unwrap(), dec!(50));
    assert_eq!(f.get_fee(day, dec!(0), dec!(11)).unwrap(), dec!(53));
    assert_eq!(f.get_fee(day, dec!(10), dec!(100)).unwrap(), dec!(270));
    assert_eq!(
        f.get_fee(day, dec!(5), dec!(150)).unwrap(),
        dec!(25) + dec!(270) + dec!(50)
    );
    assert_eq!(
        f.get_fee(day, dec!(0), dec!(5000)).unwrap(),
        dec!(50) + dec!(270) + dec!(900),
        "nothing is charged above the last tier"
    );
}

#[test]
fn a_daily_fee_spreads_the_monthly_fee_over_the_month() {
    let f = fee_table();
    assert_eq!(
        f.get_daily_fee(dec!(10), d(2025, 2, 1)).unwrap(),
        dec!(50) / dec!(28)
    );
    assert_eq!(
        f.get_daily_fee(dec!(10), d(2028, 2, 1)).unwrap(),
        dec!(50) / dec!(29)
    );
    assert_eq!(
        f.get_daily_fee(dec!(10), d(2025, 1, 1)).unwrap(),
        dec!(50) / dec!(31)
    );
}

// ---- calendars -----------------------------------------------------------------------------

fn calendar() -> Calendar {
    let mut c = Calendar::new("test", true);
    c.add("New Year", d(2025, 1, 1))
        .add("Founders", d(2025, 1, 31));
    c
}

#[test]
fn weekends_and_holidays_are_not_business_days() {
    let c = calendar();
    assert!(c.is_business_day(d(2025, 1, 2)));
    assert!(!c.is_business_day(d(2025, 1, 1)), "holiday");
    assert!(!c.is_business_day(d(2025, 1, 4)), "Saturday");
    assert!(!c.is_business_day(d(2025, 1, 5)), "Sunday");
    assert_eq!(c.holidays().len(), 2);
}

#[test]
fn business_day_adjustments() {
    use BusinessDayCalculation::*;
    let c = calendar();
    let sat = d(2025, 1, 4);
    assert_eq!(c.try_get_calculated_business_day(sat, AnyDay).unwrap(), sat);
    assert_eq!(
        c.try_get_calculated_business_day(sat, PreviousBusinessDay)
            .unwrap(),
        d(2025, 1, 3)
    );
    assert_eq!(
        c.try_get_calculated_business_day(sat, NextBusinessDay)
            .unwrap(),
        d(2025, 1, 6)
    );
    assert_eq!(
        c.try_get_calculated_business_day(sat, ClosestBusinessDayOrNext)
            .unwrap(),
        d(2025, 1, 3),
        "Friday is one day away, Monday two"
    );
    assert_eq!(
        c.try_get_calculated_business_day(d(2025, 1, 5), ClosestBusinessDayOrNext)
            .unwrap(),
        d(2025, 1, 6)
    );
    let business = d(2025, 1, 2);
    for adj in [
        PreviousBusinessDay,
        NextBusinessDay,
        ClosestBusinessDayOrNext,
    ] {
        assert_eq!(
            c.try_get_calculated_business_day(business, adj).unwrap(),
            business
        );
    }
}

#[test]
fn closest_business_day_ties_go_to_the_next_one() {
    use BusinessDayCalculation::*;
    let mut c = Calendar::new("tie", false);
    c.add("holiday", d(2025, 1, 8)); // Wednesday, between business days 7th and 9th
    assert_eq!(
        c.try_get_calculated_business_day(d(2025, 1, 8), ClosestBusinessDayOrNext)
            .unwrap(),
        d(2025, 1, 9)
    );
}

#[test]
fn next_business_day_this_month_or_previous() {
    use BusinessDayCalculation::*;
    let c = calendar();
    // Friday 31 January is a holiday and the next business day is in February
    assert_eq!(
        c.try_get_calculated_business_day(d(2025, 1, 31), NextBusinessDayThisMonthOrPrevious)
            .unwrap(),
        d(2025, 1, 30)
    );
    assert_eq!(
        c.try_get_calculated_business_day(d(2025, 1, 4), NextBusinessDayThisMonthOrPrevious)
            .unwrap(),
        d(2025, 1, 6)
    );
}

// ---- schedules -----------------------------------------------------------------------------

fn monthly(start: Date) -> Schedule {
    Schedule::new(start, EndType::NoEnd, Frequency::Monthly, 1)
}

#[test]
fn monthly_schedules_clamp_to_month_end_without_drifting() {
    let s = monthly(d(2025, 1, 31));
    assert_eq!(
        s.get_all_dates(d(2025, 5, 31), None).unwrap(),
        vec![
            d(2025, 1, 31),
            d(2025, 2, 28),
            d(2025, 3, 31),
            d(2025, 4, 30),
            d(2025, 5, 31)
        ]
    );
}

#[test]
fn an_end_date_is_inclusive() {
    let mut s = monthly(d(2025, 1, 15));
    s.end_type = EndType::EndDate;
    s.end_date = Some(d(2025, 3, 15));
    assert_eq!(s.get_all_dates(d(2030, 1, 1), None).unwrap().len(), 3);
    assert!(s.is_due(d(2025, 3, 15), None).unwrap());
    assert!(!s.is_due(d(2025, 4, 15), None).unwrap());
}

#[test]
fn repeats_count_due_dates() {
    let mut s = Schedule::new(d(2025, 1, 1), EndType::EndRepeats, Frequency::Daily, 7);
    s.number_of_repeats = 3;
    assert_eq!(
        s.get_all_dates(d(2030, 1, 1), None).unwrap(),
        vec![d(2025, 1, 1), d(2025, 1, 8), d(2025, 1, 15)]
    );
    assert!(s.is_due(d(2025, 1, 15), None).unwrap());
    assert!(!s.is_due(d(2025, 1, 22), None).unwrap());
}

#[test]
fn include_and_exclude_dates() {
    let mut s = monthly(d(2025, 1, 10));
    s.include_dates = vec![d(2025, 1, 20), d(2025, 2, 10)];
    s.exclude_dates = vec![d(2025, 3, 10)];
    assert_eq!(
        s.get_all_dates(d(2025, 4, 10), None).unwrap(),
        vec![
            d(2025, 1, 10),
            d(2025, 2, 10),
            d(2025, 4, 10),
            d(2025, 1, 20)
        ]
    );
    assert!(s.is_due(d(2025, 1, 20), None).unwrap());
    assert!(!s.is_due(d(2025, 3, 10), None).unwrap());
}

#[test]
fn simple_daily_schedules_honour_include_and_exclude_dates() {
    let mut s = Schedule::new(d(2025, 1, 10), EndType::EndDate, Frequency::Daily, 1);
    s.end_date = Some(d(2025, 1, 20));
    s.include_dates = vec![d(2025, 1, 25)];
    s.exclude_dates = vec![d(2025, 1, 15)];
    assert!(s.is_due(d(2025, 1, 14), None).unwrap());
    assert!(!s.is_due(d(2025, 1, 15), None).unwrap(), "excluded");
    assert!(s.is_due(d(2025, 1, 25), None).unwrap(), "included");
    assert!(!s.is_due(d(2025, 1, 21), None).unwrap());
}

#[test]
fn a_simple_daily_schedule_with_an_end_type_but_no_end_date_never_ends() {
    let s = Schedule::new(d(2025, 1, 10), EndType::EndDate, Frequency::Daily, 1);
    let weekly = Schedule::new(d(2025, 1, 10), EndType::EndDate, Frequency::Daily, 7);
    assert!(s.is_due(d(2025, 6, 1), None).unwrap());
    assert!(weekly.is_due(d(2025, 1, 17), None).unwrap());
}

#[test]
fn intervals_below_one_produce_only_the_start_date() {
    for interval in [0, -1] {
        for frequency in [Frequency::Daily, Frequency::Monthly] {
            let s = Schedule::new(d(2025, 1, 10), EndType::NoEnd, frequency, interval);
            assert_eq!(
                s.get_all_dates(d(2026, 1, 1), None).unwrap(),
                vec![d(2025, 1, 10)]
            );
        }
    }
}
