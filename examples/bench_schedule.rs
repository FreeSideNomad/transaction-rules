//! Schedule date generation: 30-year monthly schedules, unadjusted and adjusted, with and
//! without an end after a number of repeats and excluded dates.
use std::hint::black_box;
use std::time::Instant;
use transaction_rules::*;

fn d(y: i16, m: i8, day: i8) -> jiff::civil::Date {
    jiff::civil::Date::new(y, m, day).unwrap()
}

fn median(mut f: impl FnMut()) -> f64 {
    let mut runs = Vec::new();
    for _ in 0..15 {
        let t = Instant::now();
        for _ in 0..1000 {
            f();
        }
        runs.push(t.elapsed().as_secs_f64() * 1e6 / 1000.0);
    }
    runs.sort_by(f64::total_cmp);
    runs[7]
}

fn main() {
    let mut cal = Calendar::new("GB", false);
    for y in 2024..2060 {
        cal.add("new year", d(y, 1, 1));
        cal.add("christmas", d(y, 12, 25));
        cal.add("boxing day", d(y, 12, 26));
    }
    let idx = cal.to_index();
    let to = d(2054, 12, 31);
    let mut plain = Schedule::new(d(2025, 1, 31), EndType::NoEnd, Frequency::Monthly, 1);
    let mut repeats = plain.clone();
    repeats.end_type = EndType::EndRepeats;
    repeats.number_of_repeats = 240;
    plain.exclude_dates = vec![d(2030, 6, 30), d(2040, 6, 30)];
    let next = plain
        .clone()
        .with_adjustment(BusinessDayCalculation::NextBusinessDay);
    let closest = plain
        .clone()
        .with_adjustment(BusinessDayCalculation::ClosestBusinessDayOrNext);
    let daily = Schedule::new(d(2025, 1, 1), EndType::NoEnd, Frequency::Daily, 1);
    for (name, s) in [
        ("monthly, 2 excluded", &plain),
        ("monthly, 240 repeats", &repeats),
        ("monthly, next working day", &next),
        ("monthly, closest working day", &closest),
        ("daily", &daily),
    ] {
        let us = median(|| {
            black_box(s.get_all_dates(to, Some(&idx)).unwrap());
        });
        println!("| get_all_dates to 2054, {name} | {us:.2} µs |");
    }
}
