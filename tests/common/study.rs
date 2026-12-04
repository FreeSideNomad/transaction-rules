//! Seeded, varied mortgages for checking `calculate_payment`: shared by the payment study test
//! and the `cent_check_study` example.
#![allow(dead_code)]
use super::mortgage;

use chrono::{Months, NaiveDate};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

pub struct Lcg(pub u64);
impl Lcg {
    pub fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    pub fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo + 1)
    }
}

pub struct Case {
    pub advance: Decimal,
    pub rate: Decimal,
    pub years: u32,
    pub start: NaiveDate,
}

pub fn case(r: &mut Lcg) -> Case {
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

pub fn product(rate: Decimal) -> AccountType {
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

pub fn params(c: &Case) -> OpenParams {
    let mut p = mortgage::params();
    p.start_date = Some(c.start);
    p.properties = vec![
        ("advance".into(), c.advance.into()),
        ("payment".into(), dec!(0).into()),
    ];
    p.dates = vec![("end_date".into(), c.start + Months::new(12 * c.years))];
    p
}

pub fn balance(rt: &AccountTypeRuntime, c: &Case, payment: Decimal) -> Decimal {
    let mut acc = rt.open(params(c)).unwrap();
    acc.apply_calculated_instalment(payment);
    rt.forecast(&mut acc, c.start + Months::new(12 * c.years))
        .unwrap();
    rt.position(&acc, "principal").unwrap()
}

impl Case {
    /// The solve date: the end of the term.
    pub fn end(&self) -> NaiveDate {
        self.start + Months::new(12 * self.years)
    }
}

/// The outcome of solving one case with `adjust_last_payment = true`, checked independently.
pub struct Checked {
    pub solved: Solved,
    /// Principal at maturity paying `solved.payment` throughout (`<= 0` when it repays).
    pub full: Decimal,
    /// Principal at maturity paying one cent less.
    pub less: Decimal,
    /// Principal at maturity on the account as `calculate_payment` left it.
    pub end: Decimal,
}

impl Checked {
    /// The payment is the smallest cent that repays, and the adjusted last instalment absorbs
    /// exactly the overpayment.
    pub fn ok(&self) -> bool {
        self.full <= Decimal::ZERO
            && self.less > Decimal::ZERO
            && self.end.is_zero()
            && self.solved.payment - self.solved.last_payment == -self.full
    }
}

pub fn check(c: &Case) -> Checked {
    let rt = AccountTypeRuntime::new(product(c.rate)).unwrap();
    let mut acc = rt.open(params(c)).unwrap();
    let solved = rt.calculate_payment(&mut acc, true).unwrap();
    let full = balance(&rt, c, solved.payment);
    let less = balance(&rt, c, solved.payment - dec!(0.01));
    rt.forecast(&mut acc, c.end()).unwrap();
    let end = rt.position(&acc, "principal").unwrap();
    Checked {
        solved,
        full,
        less,
        end,
    }
}
