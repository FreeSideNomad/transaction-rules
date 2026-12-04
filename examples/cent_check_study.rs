//! Checks `calculate_payment(.., adjust_last_payment = true)` on varied mortgages (seeded,
//! reproducible): the payment is the smallest cent that repays in full, and the adjusted last
//! instalment brings principal to exactly zero.
//!
//!     cargo run --release -p accounts --example cent_check_study [cases] [seed]
#[path = "../tests/common/mortgage.rs"]
mod mortgage;

use chrono::{Months, NaiveDate};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo + 1)
    }
}

struct Case {
    advance: Decimal,
    rate: Decimal,
    years: u32,
    start: NaiveDate,
}

fn case(r: &mut Lcg) -> Case {
    let advance = Decimal::from(r.range(10, 400) * 5_000); // 50k .. 2M in 5k steps
    let rate = Decimal::new(r.range(50, 1200) as i64, 4); // 0.50% .. 12.00% in 0.01% steps
    let years = r.range(5, 35) as u32;
    let (y, m) = (r.range(2020, 2030) as i32, r.range(1, 12) as u32);
    let day = r.range(1, 31) as u32;
    let start = (1..=day)
        .rev()
        .find_map(|d| NaiveDate::from_ymd_opt(y, m, d))
        .unwrap(); // clamp to month end
    Case {
        advance,
        rate,
        years,
        start,
    }
}

fn product(rate: Decimal) -> AccountType {
    let mut p = mortgage::product();
    let mut interest = RateType::new("interest");
    interest.add_tier(
        NaiveDate::from_ymd_opt(2000, 1, 1).unwrap(),
        Decimal::MAX,
        rate,
    );
    p.rates = vec![interest];
    p
}

fn params(c: &Case) -> OpenParams {
    let mut p = mortgage::params();
    p.start_date = Some(c.start);
    p.properties = vec![
        ("advance".into(), c.advance.into()),
        ("payment".into(), dec!(0).into()),
    ];
    p.dates = vec![("end_date".into(), c.start + Months::new(12 * c.years))];
    p
}

fn balance(rt: &AccountTypeRuntime, c: &Case, payment: Decimal) -> Decimal {
    let mut acc = rt.open(params(c)).unwrap();
    acc.apply_calculated_instalment(payment);
    rt.forecast(&mut acc, c.start + Months::new(12 * c.years))
        .unwrap();
    rt.position(&acc, "principal").unwrap()
}

fn main() {
    let n: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(100);
    let seed: u64 = std::env::args()
        .nth(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(42);
    let mut r = Lcg(seed);
    let (mut changed, mut failures, mut forecasts) = (0, 0, 0);
    println!(
        "{:>3} {:>9} {:>6} {:>3} {:>10} | {:>10} {:>10} {:>9} {:>10} {:>3}",
        "#", "advance", "rate%", "yrs", "start", "rounded", "payment", "overpaid", "last pmt", "fc"
    );
    for i in 0..n {
        let c = case(&mut r);
        let rt = AccountTypeRuntime::new(product(c.rate)).unwrap();
        let mut acc = rt.open(params(&c)).unwrap();
        let s = rt.calculate_payment(&mut acc, true).unwrap();

        // independent checks: the payment repays in full, one cent less does not, and the
        // account as left by calculate_payment (adjusted last instalment) ends at exactly zero
        let full = balance(&rt, &c, s.payment);
        let less = balance(&rt, &c, s.payment - dec!(0.01));
        rt.forecast(&mut acc, c.start + Months::new(12 * c.years))
            .unwrap();
        let end = rt.position(&acc, "principal").unwrap();
        let ok = full <= Decimal::ZERO
            && less > Decimal::ZERO
            && end.is_zero()
            && s.payment - s.last_payment == -full;
        if !ok {
            failures += 1;
        }
        if s.payment != s.rounded {
            changed += 1;
        }
        forecasts += s.forecasts;
        println!(
            "{:>3} {:>9} {:>6} {:>3} {:>10} | {:>10} {:>10} {:>9} {:>10} {:>3}{}{}",
            i + 1,
            c.advance,
            c.rate * dec!(100),
            c.years,
            c.start.format("%Y-%m-%d"),
            s.rounded,
            s.payment,
            -full,
            s.last_payment,
            s.forecasts,
            if s.payment != s.rounded {
                " <- cent search moved it"
            } else {
                ""
            },
            if ok { "" } else { "  FAILED" }
        );
    }
    println!();
    println!("cases {n}: failures {failures}; cent search moved the rounded payment in {changed}");
    println!(
        "average forecasts per solve: {:.1}",
        forecasts as f64 / n as f64
    );
}
