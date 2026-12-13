mod common;
use common::deposit::*;
use rust_decimal::Decimal;
use std::collections::BTreeMap;
use transaction_rules::*;

/// xorshift64*: deterministic, no dependency.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

type Key = (Date, u16, Decimal, bool);

fn key(t: &Transaction) -> Key {
    (
        t.value_date,
        t.transaction_type,
        t.amount,
        t.system_generated,
    )
}

/// `max_cents`: largest amount in cents. `low`: withdrawals up to 1.5 × the balance, so some are
/// rejected (and left out of the forecast) and the minimum-balance fee is charged.
fn run(seed: u64, max_cents: u64, low: bool) -> (usize, usize) {
    let rt = runtime();
    let mut rng = Rng(seed);
    let start = d(2026, 12, 31);
    let days = 60;
    let mut acc = opened(&rt, start);
    let mut live: Vec<Transaction> = rt.take_postings(&mut acc).unwrap();
    let mut external: BTreeMap<Date, Vec<ExternalTransaction>> = BTreeMap::new();
    let mut day = start;
    let mut rejected = 0;
    for i in 0..=days {
        for _ in 0..rng.below(4) {
            let cents = Decimal::new((rng.below(max_cents) + 1) as i64, 2);
            let balance = rt.position(&acc, "balance").unwrap();
            let tx = if low && rng.below(2) == 0 && balance > Decimal::ZERO {
                let w = (balance * Decimal::new(15, 1) * Decimal::from(rng.below(100) + 1)
                    / Decimal::from(100))
                .round_dp(2);
                withdrawal(w.max(Decimal::new(1, 2)), day)
            } else if !low && rng.below(3) == 0 && balance > Decimal::ONE {
                let w = (balance / Decimal::from(2)).round_dp(2).min(cents);
                withdrawal(w.max(Decimal::new(1, 2)), day)
            } else {
                deposit(cents, day)
            };
            match rt.post(&mut acc, &tx).unwrap() {
                PostOutcome::Posted => external.entry(day).or_default().push(tx),
                PostOutcome::Rejected { .. } if low => rejected += 1,
                other => panic!("seed {seed}: {other:?}"),
            }
        }
        live.extend(rt.take_postings(&mut acc).unwrap());
        if i < days {
            day = day.tomorrow().unwrap();
            rt.advance(&mut acc, day).unwrap();
            live.extend(rt.take_postings(&mut acc).unwrap());
        }
    }
    let mut f = rt
        .open(OpenParams {
            start_date: Some(start),
            ..Default::default()
        })
        .unwrap();
    rt.forecast_with_external(&mut f, day, &external).unwrap();
    let internal =
        |t: &Transaction| rt.product().transaction_types[usize::from(t.transaction_type)].internal;
    let forecast: Vec<Key> = f
        .transactions()
        .iter()
        .filter(|t| !internal(t))
        .map(key)
        .collect();
    let live_keys: Vec<Key> = live.iter().map(key).collect();
    assert!(
        live_keys.len() > 2 * days,
        "seed {seed}: too few postings to compare"
    );
    assert_eq!(live_keys, forecast, "seed {seed}");
    assert_eq!(acc.positions(), f.positions(), "seed {seed}");
    let fee = rt
        .product()
        .transaction_types
        .iter()
        .position(|t| t.name == "fee")
        .unwrap();
    let fees = live
        .iter()
        .filter(|t| usize::from(t.transaction_type) == fee)
        .count();
    (rejected, fees)
}

#[test]
fn live_processing_equals_a_forecast_with_the_same_external_transactions() {
    for seed in 1..=25u64 {
        run(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15), 5_000_000, false);
    }
}

/// Small balances: rejected withdrawals and minimum-balance fees are exercised too (review m2).
#[test]
fn live_equals_forecast_with_small_balances_rejections_and_fees() {
    let (mut rejected, mut fees) = (0, 0);
    for seed in 1..=25u64 {
        let (r, f) = run(seed.wrapping_mul(0x2545_F491_4F6C_DD1D), 100_000, true);
        rejected += r;
        fees += f;
    }
    assert!(rejected > 0 && fees > 0, "rejected {rejected}, fees {fees}");
}
