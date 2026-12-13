//! The worked examples of docs/business/deposit-account.md and the extra tests of
//! docs/design/deposit-product.md, on the product as data.
mod common;
use common::deposit::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn pos(rt: &AccountTypeRuntime, acc: &AccountCore, name: &str) -> Decimal {
    rt.position(acc, name).unwrap()
}

#[test]
fn example_1_daily_accrual_across_all_bands() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(60000));
    rt.advance(&mut acc, d(2027, 1, 2)).unwrap();
    assert_eq!(
        amounts(&rt, &rt.take_postings(&mut acc).unwrap(), "accrual"),
        vec![dec!(3.2876712329)]
    );
}

#[test]
fn example_2_a_month_at_a_steady_balance() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(25000));
    rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
    let ts = rt.take_postings(&mut acc).unwrap();
    assert_eq!(amounts(&rt, &ts, "accrual"), vec![dec!(1.2328767123); 31]);
    assert_eq!(amounts(&rt, &ts, "capitalise"), vec![dec!(38.22)]);
    assert_eq!(amounts(&rt, &ts, "withholding_tax"), vec![dec!(7.64)]);
    assert_eq!(amounts(&rt, &ts, "fee_waived"), vec![dec!(5.00)]);
    assert!(amounts(&rt, &ts, "fee").is_empty());
    assert_eq!(pos(&rt, &acc, "balance"), dec!(25030.58));
    // advance(.., 1 February) runs end-of-day through 31 January only (E2): the carried rounding
    assert_eq!(pos(&rt, &acc, "accrued"), dec!(-0.0008219187));
    let cap = ts
        .iter()
        .find(|t| rt.product().transaction_type_name(t.transaction_type) == Some("capitalise"))
        .unwrap();
    assert!(cap.positions_after.contains(&(1, dec!(-0.0008219187)))); // rounding carried
}

#[test]
fn example_3_a_small_balance_pays_the_fee() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(800));
    rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
    let ts = rt.take_postings(&mut acc).unwrap();
    assert_eq!(amounts(&rt, &ts, "capitalise"), vec![dec!(1.02)]);
    assert_eq!(amounts(&rt, &ts, "withholding_tax"), vec![dec!(0.20)]);
    assert_eq!(amounts(&rt, &ts, "fee"), vec![dec!(5.00)]);
    assert!(amounts(&rt, &ts, "fee_waived").is_empty());
    assert_eq!(pos(&rt, &acc, "balance"), dec!(795.82));
}

#[test]
fn example_4_a_back_dated_deposit_and_then_another() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(9000));
    let mut stored = Vec::new();
    rt.advance(&mut acc, d(2027, 1, 10)).unwrap();
    stored.extend(rt.take_postings(&mut acc).unwrap());
    let history: Vec<_> = stored
        .iter()
        .filter(|t| t.value_date >= d(2027, 1, 7))
        .cloned()
        .collect();
    rt.post_back_valued(&mut acc, &deposit(dec!(2000), d(2027, 1, 7)), &history)
        .unwrap();
    let out = rt.take_postings(&mut acc).unwrap();
    let adj: Vec<_> = out
        .iter()
        .filter(|t| t.adjustment)
        .map(|t| (t.value_date, t.amount))
        .collect();
    assert_eq!(
        adj,
        vec![
            (d(2027, 1, 7), dec!(0.0958904110)),
            (d(2027, 1, 8), dec!(0.0958904110)),
            (d(2027, 1, 9), dec!(0.0958904110))
        ]
    );
    assert_eq!(
        adj.iter().map(|(_, a)| *a).sum::<Decimal>(),
        dec!(0.2876712330)
    );
    stored.extend(out);

    // review 1, C4: a second deposit of 1,000.00 value-dated 8 January, booked on 11 January
    rt.advance(&mut acc, d(2027, 1, 11)).unwrap();
    let ts = rt.take_postings(&mut acc).unwrap();
    assert_eq!(amounts(&rt, &ts, "accrual"), vec![dec!(0.4657534247)]); // 10 January on 11,000.00
    stored.extend(ts);
    let history: Vec<_> = stored
        .iter()
        .filter(|t| t.value_date >= d(2027, 1, 8))
        .cloned()
        .collect();
    rt.post_back_valued(&mut acc, &deposit(dec!(1000), d(2027, 1, 8)), &history)
        .unwrap();
    let adj: Vec<_> = rt
        .take_postings(&mut acc)
        .unwrap()
        .into_iter()
        .filter(|t| t.adjustment)
        .map(|t| (t.value_date, t.amount))
        .collect();
    assert_eq!(
        adj,
        vec![
            (d(2027, 1, 8), dec!(0.0547945205)),
            (d(2027, 1, 9), dec!(0.0547945205)),
            (d(2027, 1, 10), dec!(0.0547945205))
        ]
    );
}

#[test]
fn example_5_back_dated_across_a_month_end_leaves_january_closed() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(5000));
    rt.advance(&mut acc, d(2027, 2, 2)).unwrap();
    let stored = rt.take_postings(&mut acc).unwrap();
    assert_eq!(amounts(&rt, &stored, "capitalise"), vec![dec!(6.37)]);
    let history: Vec<_> = stored
        .iter()
        .filter(|t| t.value_date >= d(2027, 1, 30))
        .cloned()
        .collect();
    rt.post_back_valued(&mut acc, &deposit(dec!(1000), d(2027, 1, 30)), &history)
        .unwrap();
    let out = rt.take_postings(&mut acc).unwrap();
    let adj: Vec<_> = out
        .iter()
        .filter(|t| t.adjustment)
        .map(|t| {
            (
                t.value_date,
                rt.product()
                    .transaction_type_name(t.transaction_type)
                    .unwrap(),
                t.amount,
            )
        })
        .collect();
    assert_eq!(
        adj,
        vec![
            (d(2027, 1, 30), "accrual", dec!(0.0410958904)),
            (d(2027, 1, 31), "accrual", dec!(0.0410958904)),
            (d(2027, 2, 1), "accrual", dec!(0.0410958904)),
        ]
    );
    assert_eq!(pos(&rt, &acc, "interest_paid"), dec!(6.37));
    assert_eq!(pos(&rt, &acc, "tax_withheld"), dec!(1.27));
    assert_eq!(pos(&rt, &acc, "fees_waived"), dec!(5.00));
    assert_eq!(pos(&rt, &acc, "balance"), dec!(6005.10));
}

#[test]
fn example_6_a_rejected_withdrawal() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(300));
    let r = rt
        .post(&mut acc, &withdrawal(dec!(500), d(2027, 1, 1)))
        .unwrap();
    assert_eq!(
        r,
        PostOutcome::Rejected {
            reason: "insufficient_funds".into(),
            rule: "non_negative_balance".into()
        }
    );
    assert_eq!(pos(&rt, &acc, "balance"), dec!(300));
    assert!(rt.take_postings(&mut acc).unwrap().is_empty());
}

#[test]
fn example_7_the_fee_is_capped_by_the_balance() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(3));
    rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
    let ts = rt.take_postings(&mut acc).unwrap();
    assert_eq!(amounts(&rt, &ts, "accrual")[0], dec!(0.0001232877));
    assert!(amounts(&rt, &ts, "capitalise").is_empty());
    assert_eq!(amounts(&rt, &ts, "fee"), vec![dec!(3.00)]);
    assert_eq!(amounts(&rt, &ts, "fee_waived"), vec![dec!(2.00)]);
    assert_eq!(pos(&rt, &acc, "balance"), dec!(0));
}

#[test]
fn example_8_month_end_interest_lifts_the_balance_over_the_minimum() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(1500));
    rt.advance(&mut acc, d(2027, 1, 31)).unwrap();
    rt.post(&mut acc, &withdrawal(dec!(500.50), d(2027, 1, 31)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
    let ts = rt.take_postings(&mut acc).unwrap();
    assert_eq!(
        amounts(&rt, &ts, "accrual").iter().sum::<Decimal>(),
        dec!(1.8903904105)
    );
    assert_eq!(amounts(&rt, &ts, "capitalise"), vec![dec!(1.89)]);
    assert_eq!(amounts(&rt, &ts, "withholding_tax"), vec![dec!(0.38)]);
    assert_eq!(amounts(&rt, &ts, "fee_waived"), vec![dec!(5.00)]);
    assert!(amounts(&rt, &ts, "fee").is_empty());
    assert_eq!(pos(&rt, &acc, "balance"), dec!(1001.01));
}

#[test]
fn two_months_fee_then_waiver() {
    let rt = runtime();
    let mut acc = january(&rt, dec!(800));
    rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
    assert_eq!(
        amounts(&rt, &rt.take_postings(&mut acc).unwrap(), "fee"),
        vec![dec!(5.00)]
    );
    assert_eq!(pos(&rt, &acc, "month_breach"), dec!(0)); // reset at the January month end
    rt.post(&mut acc, &deposit(dec!(24204.18), d(2027, 2, 1)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 3, 1)).unwrap();
    let ts = rt.take_postings(&mut acc).unwrap();
    assert!(amounts(&rt, &ts, "fee").is_empty());
    assert_eq!(dates(&rt, &ts, "fee_waived"), vec![d(2027, 2, 28)]);
}

#[test]
fn opening_dates_capitalise_on_month_ends_and_skip_the_opening_months_fee() {
    let rt = runtime();
    for (start, to, caps, fees) in [
        (
            d(2027, 2, 10),
            d(2027, 5, 1),
            vec![d(2027, 2, 28), d(2027, 3, 31), d(2027, 4, 30)],
            vec![d(2027, 3, 31), d(2027, 4, 30)],
        ),
        (
            d(2027, 4, 30),
            d(2027, 7, 1),
            vec![d(2027, 4, 30), d(2027, 5, 31), d(2027, 6, 30)],
            vec![d(2027, 5, 31), d(2027, 6, 30)],
        ),
        (
            d(2026, 11, 30),
            d(2027, 2, 1),
            vec![d(2026, 11, 30), d(2026, 12, 31), d(2027, 1, 31)],
            vec![d(2026, 12, 31), d(2027, 1, 31)],
        ),
    ] {
        let mut acc = opened(&rt, start);
        rt.post(&mut acc, &deposit(dec!(2000), start)).unwrap();
        rt.advance(&mut acc, to).unwrap();
        let ts = rt.take_postings(&mut acc).unwrap();
        assert_eq!(dates(&rt, &ts, "capitalise"), caps, "opened {start}");
        let mut decisions = dates(&rt, &ts, "fee_waived");
        decisions.extend(dates(&rt, &ts, "fee"));
        decisions.sort();
        decisions.dedup();
        assert_eq!(decisions, fees, "opened {start}");
    }
}
