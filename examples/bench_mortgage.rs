//! calculate_payment benchmark: 30-year mortgage, solve for the monthly payment.
//! Python transaction-accounts 0.2.1 took 1442 ms median for the same job (historical baseline,
//! see spikes/FINDINGS.md).
//!
//!     cargo run --release -p accounts --example bench_mortgage [runs]
#[path = "../tests/common/mortgage.rs"]
mod mortgage;

use rust_decimal_macros::dec;
use std::hint::black_box;
use std::time::{Duration, Instant};
use transaction_rules::*;

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn main() {
    let runs: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(20);

    let t = Instant::now();
    let rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    let prepare = t.elapsed();

    // headline: calculate_payment (account opening not timed, as in the Python baseline)
    let mut times = Vec::new();
    let mut solved = None;
    for _ in 0..runs {
        let mut acc = rt.open(mortgage::params()).unwrap();
        let t = Instant::now();
        solved = Some(rt.calculate_payment(black_box(&mut acc), false).unwrap());
        times.push(t.elapsed());
    }
    let solved = solved.unwrap();
    let min = *times.iter().min().unwrap();
    let med = median(times);

    // secondary: one 30-year forecast at a fixed payment
    let mut ftimes = Vec::new();
    for _ in 0..runs {
        let mut acc = rt.open(mortgage::params()).unwrap();
        rt.apply_calculated_instalment(&mut acc, dec!(2761.02))
            .unwrap();
        let t = Instant::now();
        rt.forecast(&mut acc, mortgage::END).unwrap();
        ftimes.push(t.elapsed());
    }

    // micro: the daily accrual expression alone
    let mut acc = rt.open(mortgage::params()).unwrap();
    rt.forecast(&mut acc, mortgage::START).unwrap();
    assert_eq!(acc.positions()[0], dec!(500000));
    acc.set_frame(mortgage::START, None);
    let ex = rt.expressions();
    let id = ex
        .expr_id(&rt.product().scheduled_transactions[0].amount_expression)
        .unwrap();
    let n = 200_000;
    let t = Instant::now();
    for _ in 0..n {
        black_box(ex.eval(id, black_box(&acc)).unwrap());
    }
    let per_eval = t.elapsed().as_nanos() as f64 / n as f64;

    println!("rust (release)  runs={runs}");
    println!(
        "calculate_payment median {:.2} ms  min {:.2} ms | forecast {:.2} ms | accrual eval {:.0} ns | prepare {:.2} ms | payment={} forecasts={}",
        ms(med),
        ms(min),
        ms(median(ftimes)),
        per_eval,
        ms(prepare),
        solved.payment,
        solved.forecasts
    );
}
