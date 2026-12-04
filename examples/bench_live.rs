//! Times live-account operations against the engine 0.2 targets:
//! `cargo run --release --example bench_live`
#[path = "../tests/common/deposit.rs"]
mod deposit;
use deposit::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use std::time::Instant;
use transaction_rules::*;

fn time(label: &str, target_us: f64, n: u32, mut f: impl FnMut()) {
    for _ in 0..n / 10 {
        f(); // warm up
    }
    let t = Instant::now();
    for _ in 0..n {
        f();
    }
    let us = t.elapsed().as_secs_f64() * 1e6 / f64::from(n);
    println!("| {label} | {us:.2} µs | ≤ {target_us} µs |");
}

fn main() {
    let rt = runtime();
    println!("| Operation | Measured | Target |\n|---|---|---|");

    let state = rt.save_state(&january(&rt, dec!(25000))).unwrap();
    time(
        "load_state + post + take_postings + save_state",
        20.0,
        200_000,
        || {
            let mut acc = rt.load_state(state.clone()).unwrap();
            rt.post(&mut acc, &deposit(dec!(10), d(2027, 1, 1)))
                .unwrap();
            std::hint::black_box(rt.take_postings(&mut acc));
            std::hint::black_box(rt.save_state(&acc).unwrap());
        },
    );

    let base = january(&rt, dec!(25000));
    time("advance by one ordinary day", 10.0, 200_000, || {
        let mut acc = base.clone();
        rt.advance(&mut acc, d(2027, 1, 2)).unwrap();
        std::hint::black_box(rt.take_postings(&mut acc));
    });

    let mut at_month_end = january(&rt, dec!(25000));
    rt.advance(&mut at_month_end, d(2027, 1, 31)).unwrap();
    rt.take_postings(&mut at_month_end);
    time("advance over a month-end", 20.0, 200_000, || {
        let mut acc = at_month_end.clone();
        rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
        std::hint::black_box(rt.take_postings(&mut acc));
    });

    // 100 deposits a day for 11 days, then a deposit back-dated 10 days
    let mut acc = january(&rt, dec!(25000));
    let mut stored = Vec::new();
    for day in 1..=11 {
        let date = d(2027, 1, day);
        rt.advance(&mut acc, date).unwrap();
        for i in 0..100 {
            rt.post(&mut acc, &deposit(Decimal::new(100 + i, 2), date))
                .unwrap();
        }
        stored.extend(rt.take_postings(&mut acc));
    }
    let history: Vec<Transaction> = stored
        .iter()
        .filter(|t| t.value_date >= d(2027, 1, 1))
        .cloned()
        .collect();
    time(
        "post_back_valued, 10 days back, 100 postings a day",
        2000.0,
        2_000,
        || {
            let mut a = acc.clone();
            rt.post_back_valued(&mut a, &deposit(dec!(50), d(2027, 1, 1)), &history)
                .unwrap();
            std::hint::black_box(rt.take_postings(&mut a));
        },
    );
}
