//! Checks `calculate_payment(.., adjust_last_payment = true)` on varied mortgages (seeded,
//! reproducible): the payment is the smallest cent that repays in full, and the adjusted last
//! instalment brings principal to exactly zero.
//!
//!     cargo run --release --example cent_check_study [cases] [seed]
#[path = "../tests/common/mortgage.rs"]
mod mortgage;
#[path = "../tests/common/study.rs"]
mod study;

use rust_decimal_macros::dec;
use study::{Lcg, case, check};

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
        let checked = check(&c);
        let (s, full, ok) = (checked.solved, checked.full, checked.ok());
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
