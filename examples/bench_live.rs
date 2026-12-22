//! Times live-account operations against the engine 0.2 targets and the 0.3 account-rule targets
//! (R10.5): `cargo run --release --example bench_live`
//!
//! The rows marked "0.2 comparison" have the same label in the 0.2.0 bench used for the
//! comparison in `CHANGELOG.md`, so the two can be run back to back and their medians compared.
#[path = "../tests/common/deposit.rs"]
mod deposit;
use deposit::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use std::time::Instant;
use transaction_rules::*;

/// Mean µs per call of `f` over `n` calls, after `n / 10` warm-up calls.
fn mean_us(n: u32, mut f: impl FnMut()) -> f64 {
    for _ in 0..n / 10 {
        f(); // warm up
    }
    let t = Instant::now();
    for _ in 0..n {
        f();
    }
    t.elapsed().as_secs_f64() * 1e6 / f64::from(n)
}

fn time(label: &str, target: &str, n: u32, f: impl FnMut()) -> f64 {
    let us = mean_us(n, f);
    println!("| {label} | {us:.3} µs | {target} |");
    us
}

fn rule(id: &str, action: RuleAction) -> AccountRule {
    AccountRule {
        id: id.into(),
        effective_from: d(2026, 12, 1),
        effective_to: None,
        recorded_on: d(2026, 12, 1),
        action,
    }
}

/// The benchmark's account rules: `k` of a fee waiver, a standing order (its schedule and its
/// scheduled transaction), a negotiated interest table and a sweep, all from the start date.
fn rules(k: usize) -> Vec<AccountRule> {
    let tiers = [
        (dec!(0), dec!(10000), dec!(0.016)),
        (dec!(10000), dec!(50000), dec!(0.021)),
        (dec!(50000), dec!(1000000000000), dec!(0.026)),
    ];
    let all = vec![
        rule(
            "fee-override",
            RuleAction::Replace(RuleBody::ScheduledTransaction(ScheduledTransaction {
                name: "fee".into(),
                schedule: "fee_month_end".into(),
                timing: Timing::EndOfDay,
                transaction_type: "fee".into(),
                amount_expression: "account.month_breach == 1 ? min(5, account.balance) : 0".into(),
            })),
        ),
        rule(
            "so-schedule",
            RuleAction::Add(RuleBody::Schedule {
                definition: ScheduleType::new(
                    "so",
                    Frequency::Monthly,
                    EndType::NoEnd,
                    "1",
                    "account.start_date + days(14)",
                ),
                evaluated: None,
            }),
        ),
        rule(
            "so",
            RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
                name: "so".into(),
                schedule: "account:so".into(),
                timing: Timing::StartOfDay,
                transaction_type: "withdrawal".into(),
                amount_expression: "min(25, max(0, account.balance))".into(),
            })),
        ),
        rule(
            "negotiated",
            RuleAction::Replace(RuleBody::Rate {
                name: "interest".into(),
                tiers: tiers
                    .iter()
                    .map(|&(from, to, rate)| RateTier { from, to, rate })
                    .collect(),
            }),
        ),
        rule(
            "sweep",
            RuleAction::Add(RuleBody::Trigger(TriggeredTransaction {
                name: "sweep".into(),
                trigger: "deposit".into(),
                generated: "withdrawal".into(),
                amount_expression: "max(account.balance - 100000, 0)".into(),
            })),
        ),
    ];
    all.into_iter().take(k).collect()
}

/// As `january`, with account rules attached at open: opened 1 December 2026, business date
/// 1 January 2027, `balance` and nothing else.
fn january_with(rt: &AccountTypeRuntime, rules: Vec<AccountRule>, balance: Decimal) -> LiveAccount {
    let acc = rt
        .open_live(OpenParams {
            start_date: Some(d(2026, 12, 1)),
            rules,
            ..Default::default()
        })
        .unwrap();
    let mut s = rt.save_state(&acc).unwrap();
    s.business_date = d(2027, 1, 1);
    s.positions = vec![Decimal::ZERO; s.positions.len()];
    s.positions[0] = balance;
    s.snapshots = vec![(d(2027, 1, 1), s.positions.clone())];
    rt.load_state(s).unwrap()
}

/// Mean µs per day-end over `days` consecutive day-ends, after `days / 10` warm-up day-ends,
/// taking the postings after each.
fn day_ends(rt: &AccountTypeRuntime, base: &LiveAccount, days: i32) -> f64 {
    let mut warm = base.clone();
    let mut day = d(2027, 1, 1);
    for _ in 0..days / 10 {
        day = day.tomorrow().unwrap();
        rt.advance(&mut warm, day).unwrap();
        std::hint::black_box(rt.take_postings(&mut warm).unwrap());
    }
    let mut acc = base.clone();
    let mut day = d(2027, 1, 1);
    let t = Instant::now();
    for _ in 0..days {
        day = day.tomorrow().unwrap();
        rt.advance(&mut acc, day).unwrap();
        std::hint::black_box(rt.take_postings(&mut acc).unwrap());
    }
    t.elapsed().as_secs_f64() * 1e6 / f64::from(days)
}

fn main() {
    let rt = runtime();
    println!("Engine 0.2 targets\n\n| Operation | Measured | Target |\n|---|---|---|");

    let state = rt.save_state(&january(&rt, dec!(25000))).unwrap();
    time(
        "load_state + post + take_postings + save_state",
        "≤ 20 µs",
        200_000,
        || {
            let mut acc = rt.load_state(state.clone()).unwrap();
            rt.post(&mut acc, &deposit(dec!(10), d(2027, 1, 1)))
                .unwrap();
            std::hint::black_box(rt.take_postings(&mut acc).unwrap());
            std::hint::black_box(rt.save_state(&acc).unwrap());
        },
    );

    let base = january(&rt, dec!(25000));
    time("advance by one ordinary day", "≤ 10 µs", 200_000, || {
        let mut acc = base.clone();
        rt.advance(&mut acc, d(2027, 1, 2)).unwrap();
        std::hint::black_box(rt.take_postings(&mut acc).unwrap());
    });

    let mut at_month_end = january(&rt, dec!(25000));
    rt.advance(&mut at_month_end, d(2027, 1, 31)).unwrap();
    rt.take_postings(&mut at_month_end).unwrap();
    time("advance over a month-end", "≤ 20 µs", 200_000, || {
        let mut acc = at_month_end.clone();
        rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
        std::hint::black_box(rt.take_postings(&mut acc).unwrap());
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
        stored.extend(rt.take_postings(&mut acc).unwrap());
    }
    let history: Vec<Transaction> = stored
        .iter()
        .filter(|t| t.value_date >= d(2027, 1, 1))
        .cloned()
        .collect();
    time(
        "post_back_valued, 10 days back, 100 postings a day",
        "≤ 2000 µs",
        2_000,
        || {
            let mut a = acc.clone();
            rt.post_back_valued(&mut a, &deposit(dec!(50), d(2027, 1, 1)), &history)
                .unwrap();
            std::hint::black_box(rt.take_postings(&mut a).unwrap());
        },
    );

    println!(
        "\nEngine 0.3 account rules (R10.5)\n\n| Operation | Measured | Target |\n|---|---|---|"
    );
    let accounts: Vec<(usize, LiveAccount)> = [0, 3, 5]
        .into_iter()
        .map(|k| (k, january_with(&rt, rules(k), dec!(25000))))
        .collect();

    // load_state, cache warm (the warm-up loads fill the expression cache)
    let mut load = [0.0; 6];
    for (k, acc) in &accounts {
        let state = rt.save_state(acc).unwrap();
        let target = if *k == 0 {
            "unchanged from 0.2 (0.2 comparison)".to_string()
        } else {
            format!("< {} µs", 5 + 2 * k)
        };
        load[*k] = time(&format!("load_state, {k} rules"), &target, 10_000, || {
            std::hint::black_box(rt.load_state(state.clone()).unwrap());
        });
    }

    let mut pd = deposit_product();
    for i in 1..=5 {
        pd.add_property_type(&format!("p{i}"));
    }
    for i in 1..=2 {
        pd.add_date_type(&format!("d{i}"));
    }
    let pd_rt = AccountTypeRuntime::new(pd).unwrap();
    let mut pd_params = OpenParams::new(d(2026, 12, 1));
    for i in 1..=5 {
        pd_params = pd_params.with_property(format!("p{i}"), Decimal::from(i));
    }
    for i in 1..=2 {
        pd_params = pd_params.with_date(format!("d{i}"), d(2027, 6, i as i8));
    }
    let pd_acc = pd_rt.open_live(pd_params).unwrap();
    let pd_state = pd_rt.save_state(&pd_acc).unwrap();
    time(
        "load_state, 0 rules, 5 properties + 2 dates",
        "within 50 ns of 0.2 (0.2 comparison)",
        10_000,
        || {
            std::hint::black_box(pd_rt.load_state(pd_state.clone()).unwrap());
        },
    );

    // a cache miss: a new expression text on every load, less a warm load of the same account.
    // Built by mutating a saved 3-rule state (not via `open_live`) and loaded on a fresh runtime
    // whose schedule expression is warmed once, so each iteration misses on exactly one expression.
    let base3 = rt.save_state(&accounts[1].1).unwrap();
    let cold_rt = runtime();
    cold_rt.load_state(base3.clone()).unwrap();
    let misses: Vec<AccountState> = (0..2_000)
        .map(|i| {
            let mut s = base3.clone();
            if let RuleAction::Add(RuleBody::ScheduledTransaction(tx)) = &mut s.rules[2].action {
                tx.amount_expression = format!("min(25 + {i}, max(0, account.balance))");
            }
            s
        })
        .collect();
    let t = Instant::now();
    for s in &misses {
        std::hint::black_box(cold_rt.load_state(s.clone()).unwrap());
    }
    let miss = t.elapsed().as_secs_f64() * 1e6 / misses.len() as f64;
    println!(
        "| cache miss: load_state, 3 rules, one new expression text, less a warm load | {:.3} µs | 5–30 µs |",
        miss - load[3]
    );

    // one day-end computed in advance, for the same accounts
    let mut pend = [0.0; 6];
    for (k, acc) in &accounts {
        let target = match k {
            0 => "0.2 comparison".to_string(),
            5 => "< 5 % over 0.2's 0-rule pending".to_string(),
            _ => "—".to_string(),
        };
        pend[*k] = time(&format!("pending, {k} rules"), &target, 10_000, || {
            std::hint::black_box(rt.pending(acc).unwrap());
        });
    }

    // 10,000 consecutive day-ends; the deposit's accrual makes one rate call a day-end
    let mut day0 = 0.0;
    for (k, acc) in &accounts {
        let label = format!("day-end (advance one day), {k} rules, 10,000 consecutive");
        let us = day_ends(&rt, acc, 10_000);
        if *k == 0 {
            day0 = us;
        }
        let target = match k {
            0 => "rate call < 5 ns over 0.2 (0.2 comparison)".to_string(),
            5 => {
                let pct = (us - day0) / day0 * 100.0;
                format!("< 5 % over 0.2 / 0.3 0-rule ({pct:+.2}% vs 0.3 0-rule)")
            }
            _ => "—".to_string(),
        };
        println!("| {label} | {us:.3} µs | {target} |");
    }

    // accountRate: an added scheduled transaction on `daily` reading an added table, against
    // the same transaction reading the product's table through `accountType`. Both tables carry
    // the same three tiers so the arithmetic is identical and only the lookup differs.
    let reader = |root: &str| {
        let mut r = vec![
            rule(
                "bonus",
                RuleAction::Add(RuleBody::Rate {
                    name: "bonus".into(),
                    tiers: vec![
                        RateTier {
                            from: dec!(0),
                            to: dec!(10000),
                            rate: dec!(0.015),
                        },
                        RateTier {
                            from: dec!(10000),
                            to: dec!(50000),
                            rate: dec!(0.020),
                        },
                        RateTier {
                            from: dec!(50000),
                            to: dec!(1000000000000),
                            rate: dec!(0.025),
                        },
                    ],
                }),
            ),
            rule(
                "bonus-accrual",
                RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
                    name: "bonus-accrual".into(),
                    schedule: "daily".into(),
                    timing: Timing::EndOfDay,
                    transaction_type: "accrual".into(),
                    amount_expression: format!(
                        "account.balance * {root}.get_rate(value_date, account.balance) / 365"
                    ),
                })),
            ),
        ];
        if root.starts_with("accountType") {
            r.remove(0);
        }
        january_with(&rt, r, dec!(25000))
    };
    let (with_added, with_product) = (reader("accountRate.bonus"), reader("accountType.interest"));
    let mut diffs: Vec<f64> = (0..9)
        .map(|_| {
            let added = day_ends(&rt, &with_added, 10_000);
            let product = day_ends(&rt, &with_product, 10_000);
            (added - product) * 1000.0
        })
        .collect();
    diffs.sort_by(f64::total_cmp);
    println!(
        "| accountRate.<name> call, over an accountType.<name> call (median of 9 × 10,000 day-ends) | {:.1} ns | < 50 ns |",
        diffs[4]
    );

    // the terms hash timed directly on LiveAccount
    let mut hashes = [0.0; 6];
    for (k, acc) in &accounts {
        let target = if *k == 5 { "< 1 µs" } else { "—" };
        hashes[*k] = time(&format!("terms_hash, {k} rules"), target, 100_000, || {
            std::hint::black_box(acc.bench_terms_hash());
        });
    }

    // R10.5's 100k-account day-end: 10 % holding 3 rules each, derived from the rows above
    let extra = 10_000.0 * (load[3] - load[0] + pend[3] - pend[0] + hashes[3] - hashes[0]);
    println!(
        "| 100k accounts, 10 % with 3 rules: load + day-end + hash over 0-rule accounts (derived) | {:.3} s | ≈ 0.2 s |",
        extra / 1e6
    );
}
