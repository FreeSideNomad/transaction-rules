//! 0.3 R7: instalments re-solve from an effective date (examples 9, 11–13, 18).
mod common;
use common::rules::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use std::collections::BTreeMap;
use transaction_rules::*;

fn rt() -> AccountTypeRuntime {
    AccountTypeRuntime::new(mortgage_test_product()).unwrap()
}

fn open(rt: &AccountTypeRuntime) -> ForecastAccount {
    let mut acc = rt
        .open(OpenParams {
            start_date: Some(d(2025, 1, 15)),
            properties: vec![
                ("advance".into(), dec!(500000).into()),
                ("payment".into(), dec!(0).into()),
                (
                    "margin".into(),
                    PropertyValue::dated([(d(2025, 1, 15), dec!(0))]),
                ),
            ],
            dates: vec![("end_date".into(), d(2055, 1, 15).into())],
            ..Default::default()
        })
        .unwrap();
    rt.calculate_payment(&mut acc, false).unwrap();
    acc
}

fn month(n: i32) -> Date {
    d(2025, 1, 15)
        .checked_add(jiff::Span::new().months(n))
        .unwrap()
}

fn payments(rt: &AccountTypeRuntime, acc: &ForecastAccount) -> BTreeMap<Date, Decimal> {
    rt.instalments(acc).into_iter().collect()
}

fn paid_off(rt: &AccountTypeRuntime, acc: &mut ForecastAccount, end: Date) {
    rt.forecast(acc, end).unwrap();
    assert!(rt.position(acc, "principal").unwrap() <= dec!(0));
}

/// The principal just before the instalment on `end` is still owed (the loan is not repaid early).
fn owed_before(rt: &AccountTypeRuntime, acc: &mut ForecastAccount, end: Date) {
    rt.forecast(acc, end.yesterday().unwrap()).unwrap();
    assert!(rt.position(acc, "principal").unwrap() > dec!(0));
}

#[test]
fn instalments_list_every_slot_at_the_solved_payment() {
    // R7.7
    let rt = rt();
    let acc = open(&rt);
    let p = payments(&rt, &acc);
    assert_eq!(p.len(), 360);
    assert_eq!(p.keys().next(), Some(&month(1)));
    assert_eq!(p.keys().next_back(), Some(&d(2055, 1, 15)));
    let level = p[&month(1)];
    assert!(level > dec!(0));
    assert!(p.values().all(|a| *a == level));
}

#[test]
fn calculate_payment_from_keeps_earlier_slots() {
    // R7.2
    let rt = rt();
    let mut acc = open(&rt);
    let level = payments(&rt, &acc)[&month(1)];
    rt.apply_calculated_instalment(&mut acc, dec!(1000))
        .unwrap();
    let solved = rt
        .calculate_payment_from(&mut acc, month(13), false)
        .unwrap();
    let p = payments(&rt, &acc);
    for m in 1..=12 {
        assert_eq!(p[&month(m)], dec!(1000));
    }
    // 1,000 a month below the level payment for a year leaves more to repay afterwards
    assert!(solved.payment > level);
    for m in 13..=360 {
        assert_eq!(p[&month(m)], solved.payment);
    }
    paid_off(&rt, &mut acc, d(2055, 1, 15));
}

#[test]
fn calculate_payment_from_failure_leaves_the_account_unchanged() {
    // R7.2: works on a clone
    let rt = rt();
    let mut acc = open(&rt);
    let before = serde_json::to_string(&acc).unwrap();
    assert!(matches!(
        rt.calculate_payment_from(&mut acc, d(2055, 2, 1), true),
        Err(Error::UnsolvablePayment(_))
    ));
    assert_eq!(serde_json::to_string(&acc).unwrap(), before);
}

#[test]
fn payment_holiday_raises_later_payments() {
    // example 11
    let rt = rt();
    let mut acc = open(&rt);
    let level = payments(&rt, &acc)[&month(1)];
    let h = rule(
        "h",
        month(13),
        Some(month(16)),
        suppress(RuleKind::Schedule, "redemption"),
    );
    let applied = rt
        .apply_changes(&mut acc, &[AccountChange::Attach(h)], &[])
        .unwrap();
    let solved = applied.solved.expect("re-solved");
    let p = payments(&rt, &acc);
    for m in 1..=12 {
        assert_eq!(p[&month(m)], level);
    }
    for m in 13..=15 {
        assert!(!p.contains_key(&month(m)));
    }
    assert_eq!(p.len(), 357);
    assert!(p[&month(16)] > level);
    assert_eq!(p[&month(16)], solved.payment);
    assert_eq!(p[&month(16)], p[&month(200)]);
    assert_eq!(p[&month(16)], p[&d(2055, 1, 15)]);
    owed_before(&rt, &mut acc, d(2055, 1, 15));
    paid_off(&rt, &mut acc, d(2055, 1, 15));
}

#[test]
fn maturity_extension_lowers_payments_from_its_date() {
    // example 12
    let rt = rt();
    let mut acc = open(&rt);
    let level = payments(&rt, &acc)[&month(1)];
    let applied = rt
        .apply_changes(
            &mut acc,
            &[AccountChange::Date {
                name: "end_date".into(),
                from: month(25),
                value: d(2060, 1, 15),
            }],
            &[],
        )
        .unwrap();
    assert!(applied.solved.is_some());
    let p = payments(&rt, &acc);
    assert_eq!(p[&month(24)], level);
    assert!(p[&month(25)] < level);
    assert!(p.contains_key(&d(2060, 1, 15)));
    assert_eq!(p.keys().next_back(), Some(&d(2060, 1, 15)));
    assert_eq!(p[&d(2060, 1, 15)], p[&month(25)]);
    owed_before(&rt, &mut acc, d(2060, 1, 15));
    paid_off(&rt, &mut acc, d(2060, 1, 15));
}

#[test]
fn rate_change_through_a_dated_property() {
    // example 13
    let rt = rt();
    let mut acc = open(&rt);
    let level = payments(&rt, &acc)[&month(1)];
    let applied = rt
        .apply_changes(
            &mut acc,
            &[AccountChange::Property {
                name: "margin".into(),
                from: month(37),
                value: dec!(0.01),
            }],
            &[],
        )
        .unwrap();
    assert!(applied.solved.is_some());
    let p = payments(&rt, &acc);
    assert_eq!(p[&month(36)], level);
    assert!(p[&month(37)] > level);
    assert_eq!(p[&month(37)], p[&d(2055, 1, 15)]);
    owed_before(&rt, &mut acc, d(2055, 1, 15));
    paid_off(&rt, &mut acc, d(2055, 1, 15));
}

#[test]
fn negotiated_loan_rate() {
    // example 18: the product's rate is 5.25 %, the negotiated one 1 %
    let rt = rt();
    let mut acc = open(&rt);
    let level = payments(&rt, &acc)[&month(1)];
    let r = rule(
        "r",
        month(37),
        None,
        RuleAction::Replace(rate(
            "interest",
            &[(dec!(0), dec!(1000000000000), dec!(0.01))],
        )),
    );
    let applied = rt
        .apply_changes(&mut acc, &[AccountChange::Attach(r)], &[])
        .unwrap();
    assert!(applied.solved.is_some());
    let p = payments(&rt, &acc);
    assert_eq!(p[&month(36)], level);
    assert!(p[&month(37)] < level);
    owed_before(&rt, &mut acc, d(2055, 1, 15));
    paid_off(&rt, &mut acc, d(2055, 1, 15));
}

#[test]
fn an_unsolvable_batch_leaves_the_account_unchanged() {
    // example 9, R7.5: the maturity moves before A
    let rt = rt();
    let mut acc = open(&rt);
    let before = serde_json::to_string(&acc).unwrap();
    let r = rt.apply_changes(
        &mut acc,
        &[AccountChange::Date {
            name: "end_date".into(),
            from: month(25),
            value: month(24),
        }],
        &[],
    );
    let err = r.unwrap_err();
    assert!(matches!(err, Error::UnsolvablePayment(_)));
    let e = err.to_string();
    assert!(
        e.contains("cannot be repaid by its maturity 2027-01-15"),
        "{e}"
    );
    assert!(e.contains("no instalment on or after 2027-02-15"), "{e}");
    assert_eq!(serde_json::to_string(&acc).unwrap(), before);
}

#[test]
fn no_instalment_left_before_the_maturity_is_refused() {
    // R7.5: no slot on or after A while the maturity is on or after A
    let rt = rt();
    let mut acc = open(&rt);
    let before = serde_json::to_string(&acc).unwrap();
    let w = rule(
        "w",
        month(300),
        None,
        suppress(RuleKind::Schedule, "redemption"),
    );
    let err = rt
        .apply_changes(&mut acc, &[AccountChange::Attach(w)], &[])
        .unwrap_err();
    assert!(matches!(err, Error::UnsolvablePayment(_)));
    let e = err.to_string();
    assert!(e.contains("no instalment on or after"), "{e}");
    assert_eq!(serde_json::to_string(&acc).unwrap(), before);
}

#[test]
fn a_change_after_the_last_instalment_does_not_resolve() {
    // R7.3
    let rt = rt();
    let mut acc = open(&rt);
    let before = payments(&rt, &acc);
    let w = rule(
        "w",
        d(2055, 2, 1),
        None,
        suppress(RuleKind::Schedule, "redemption"),
    );
    let applied = rt
        .apply_changes(&mut acc, &[AccountChange::Attach(w)], &[])
        .unwrap();
    assert!(applied.solved.is_none());
    assert_eq!(rt.rules(&acc).len(), 1);
    assert_eq!(payments(&rt, &acc), before);
}

#[test]
fn a_forecast_account_without_an_instalment_records_the_batch() {
    // R7.6
    let rt = AccountTypeRuntime::new(fee_test_product(false)).unwrap();
    let mut acc = rt
        .open(OpenParams {
            start_date: Some(d(2025, 1, 1)),
            ..Default::default()
        })
        .unwrap();
    let waiver = rule(
        "waiver",
        d(2025, 2, 1),
        Some(d(2025, 5, 1)),
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    let applied = rt
        .apply_changes(&mut acc, &[AccountChange::Attach(waiver)], &[])
        .unwrap();
    assert!(applied.solved.is_none());
    assert!(rt.instalments(&acc).is_empty());
    rt.forecast(&mut acc, d(2025, 6, 1)).unwrap();
    // fees on 31 Jan and 31 May only
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(-10));
}

#[test]
fn a_change_on_the_maturity_date_itself_resolves_the_final_instalment() {
    let rt = rt();
    let mut acc = open(&rt);
    let maturity = d(2055, 1, 15);
    let applied = rt
        .apply_changes(
            &mut acc,
            &[AccountChange::Property {
                name: "margin".into(),
                from: maturity,
                value: dec!(0.01),
            }],
            &[],
        )
        .unwrap();
    assert!(applied.solved.is_some());
    paid_off(&rt, &mut acc, maturity);
}

#[test]
fn calculate_payment_from_after_maturity_names_range_and_maturity() {
    let rt = rt();
    let mut acc = open(&rt);
    let before = serde_json::to_string(&acc).unwrap();
    let err = rt
        .calculate_payment_from(&mut acc, d(2055, 2, 1), false)
        .unwrap_err();
    assert!(matches!(err, Error::UnsolvablePayment(_)));
    assert!(
        err.message().contains(
            "no instalment to solve on or after 2055-02-01 and on or before the maturity 2055-01-15"
        ),
        "{}",
        err.message()
    );
    assert_eq!(serde_json::to_string(&acc).unwrap(), before);
}
