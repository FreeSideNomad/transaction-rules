mod common;
use common::rules::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

const TOP: Decimal = dec!(1000000000000);

fn rt() -> AccountTypeRuntime {
    AccountTypeRuntime::new(fee_test_product(false)).unwrap()
}

fn open(rt: &AccountTypeRuntime) -> LiveAccount {
    let start = d(2027, 2, 1);
    let mut acc = rt
        .open_live(OpenParams {
            start_date: Some(start),
            rules: vec![rule(
                "nofee",
                start,
                None,
                suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
            )],
            ..Default::default()
        })
        .unwrap();
    rt.post(
        &mut acc,
        &ExternalTransaction {
            transaction_type: "deposit".into(),
            amount: dec!(1000),
            value_date: start,
            detail: None,
        },
    )
    .unwrap();
    rt.take_postings(&mut acc).unwrap();
    acc
}

fn accruals(rt: &AccountTypeRuntime, ts: &[Transaction]) -> Vec<(Date, Decimal, bool)> {
    ts.iter()
        .filter(|t| rt.product().transaction_type_name(t.transaction_type) == Some("accrual"))
        .map(|t| (t.value_date, t.amount, t.adjustment))
        .collect()
}

fn negotiated(recorded_on: Date) -> AccountRule {
    AccountRule {
        recorded_on,
        ..rule(
            "r",
            d(2027, 3, 1),
            None,
            RuleAction::Replace(rate("interest", &[(dec!(0), TOP, dec!(0.073))])),
        )
    }
}

fn bonus_rule(recorded_on: Date) -> AccountRule {
    AccountRule {
        recorded_on,
        ..rule(
            "t",
            d(2027, 3, 1),
            Some(d(2027, 6, 1)),
            RuleAction::Add(rate("bonus", &[(dec!(0), TOP, dec!(0.01825))])),
        )
    }
}

fn bonus_reader(id: &str, end: Date, recorded_on: Date) -> AccountRule {
    AccountRule {
        recorded_on,
        ..rule(
            id,
            d(2027, 3, 1),
            Some(end),
            RuleAction::Add(scheduled(
                "bonus-accrual",
                "daily",
                Timing::EndOfDay,
                "accrual",
                "account.balance * accountRate.bonus.get_rate(value_date, account.balance) / 365",
            )),
        )
    }
}

#[test]
fn negotiated_rate() {
    // Example 16.
    let rt = rt();
    let mut acc = open(&rt);
    let feb25 = d(2027, 2, 25);
    rt.advance(&mut acc, feb25).unwrap();
    rt.take_postings(&mut acc).unwrap();
    rt.apply_changes(&mut acc, &[AccountChange::Attach(negotiated(feb25))], &[])
        .unwrap();
    rt.advance(&mut acc, d(2027, 3, 3)).unwrap();
    assert_eq!(
        accruals(&rt, &rt.take_postings(&mut acc).unwrap()),
        vec![
            (feb25, dec!(0.1), false),
            (d(2027, 2, 26), dec!(0.1), false),
            (d(2027, 2, 27), dec!(0.1), false),
            (d(2027, 2, 28), dec!(0.1), false),
            (d(2027, 3, 1), dec!(0.2), false),
            (d(2027, 3, 2), dec!(0.2), false),
        ]
    );
    assert_eq!(
        rt.resolved_on(&acc, d(2027, 3, 1)).unwrap().rates,
        vec![("interest".into(), Source::Replaced { id: "r".into() })]
    );

    let apr1 = d(2027, 4, 1);
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Close {
            id: "r".into(),
            effective_to: apr1,
        }],
        &[],
    )
    .unwrap();
    rt.advance(&mut acc, d(2027, 4, 2)).unwrap();
    let accruals = accruals(&rt, &rt.take_postings(&mut acc).unwrap());
    assert!(accruals.ends_with(&[(d(2027, 3, 31), dec!(0.2), false), (apr1, dec!(0.1), false),]));
}

#[test]
fn back_dated_negotiated_rate() {
    // Example 17.
    let rt = rt();
    let mut acc = open(&rt);
    let mar5 = d(2027, 3, 5);
    rt.advance(&mut acc, mar5).unwrap();
    let history: Vec<_> = rt
        .take_postings(&mut acc)
        .unwrap()
        .into_iter()
        .filter(|t| t.value_date >= d(2027, 3, 1))
        .collect();
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Attach(negotiated(mar5))],
        &history,
    )
    .unwrap();
    assert_eq!(
        accruals(&rt, &rt.take_postings(&mut acc).unwrap()),
        (1..=4)
            .map(|day| (d(2027, 3, day), dec!(0.1), true))
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_product_pricing_on_the_start_date_sees_the_replacement() {
    // Example 17, fixed lookup date.
    let mut p = fee_test_product(false);
    p.scheduled_transactions[0].amount_expression =
        "account.balance * accountType.interest.get_rate(account.start_date, account.balance) / 365"
            .into();
    let rt = AccountTypeRuntime::new(p).unwrap();
    let mut acc = open(&rt);
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Attach(negotiated(d(2027, 2, 1)))],
        &[],
    )
    .unwrap();
    rt.advance(&mut acc, d(2027, 3, 2)).unwrap();
    let accruals = accruals(&rt, &rt.take_postings(&mut acc).unwrap());
    assert!(accruals.ends_with(&[
        (d(2027, 2, 28), dec!(0.1), false),
        (d(2027, 3, 1), dec!(0.2), false),
    ]));
}

#[test]
fn rate_attach_checks() {
    // Example 19. Tier shape, suppression and product expressions are covered by account_rules.
    let rt = rt();
    let mut acc = open(&rt);
    let short = rule(
        "s",
        d(2027, 3, 1),
        None,
        RuleAction::Replace(rate("interest", &[(dec!(0), dec!(50000), dec!(0.07))])),
    );
    let err = rt
        .apply_changes(&mut acc, &[AccountChange::Attach(short)], &[])
        .unwrap_err();
    assert!(matches!(err, Error::InvalidRule(_)));
    assert_eq!(
        err.message(),
        "rule s: rate table 'interest' reaches 50000 but must reach at least 1000000000000"
    );

    let start = d(2027, 2, 1);
    let reader = bonus_reader("b", d(2027, 7, 1), start);
    let unknown = rt
        .apply_changes(&mut acc, &[AccountChange::Attach(reader.clone())], &[])
        .unwrap_err();
    assert!(matches!(unknown, Error::InvalidRule(_)));
    assert!(unknown.message().starts_with("rule b:"));
    assert!(
        unknown
            .message()
            .ends_with("unknown method 'accountRate.bonus.get_rate'")
    );

    let bonus = bonus_rule(start);
    let err = rt
        .apply_changes(
            &mut acc,
            &[
                AccountChange::Attach(bonus.clone()),
                AccountChange::Attach(reader),
            ],
            &[],
        )
        .unwrap_err();
    assert!(matches!(err, Error::InvalidRule(_)));
    assert_eq!(
        err.message(),
        "rule b: account rate table 'bonus' does not cover the rule's effective period"
    );

    let fitted = bonus_reader("b2", d(2027, 6, 1), start);
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Attach(bonus), AccountChange::Attach(fitted)],
        &[],
    )
    .unwrap();
    let err = rt
        .apply_changes(
            &mut acc,
            &[AccountChange::Close {
                id: "t".into(),
                effective_to: d(2027, 5, 1),
            }],
            &[],
        )
        .unwrap_err();
    assert!(matches!(err, Error::InvalidRule(_)));
    assert_eq!(
        err.message(),
        "rule b2: account rate table 'bonus' does not cover the rule's effective period"
    );
}

#[test]
fn bonus_rate() {
    // Example 20.
    let rt = rt();
    let mut acc = open(&rt);
    let feb25 = d(2027, 2, 25);
    rt.advance(&mut acc, feb25).unwrap();
    rt.take_postings(&mut acc).unwrap();
    rt.apply_changes(
        &mut acc,
        &[
            AccountChange::Attach(bonus_rule(feb25)),
            AccountChange::Attach(bonus_reader("b", d(2027, 6, 1), feb25)),
        ],
        &[],
    )
    .unwrap();
    rt.advance(&mut acc, d(2027, 6, 2)).unwrap();
    let accruals = accruals(&rt, &rt.take_postings(&mut acc).unwrap());
    let expected: Vec<_> = (1..=31)
        .flat_map(|day| {
            let date = d(2027, 3, day);
            [(date, dec!(0.1), false), (date, dec!(0.05), false)]
        })
        .collect();
    let march: Vec<_> = accruals
        .iter()
        .copied()
        .filter(|&(date, _, _)| (d(2027, 3, 1)..d(2027, 4, 1)).contains(&date))
        .collect();
    assert_eq!(march, expected);
    assert!(accruals.ends_with(&[
        (d(2027, 5, 31), dec!(0.1), false),
        (d(2027, 5, 31), dec!(0.05), false),
        (d(2027, 6, 1), dec!(0.1), false),
    ]));
}

#[test]
fn added_rate_starting_before_its_reader_covers_the_reader() {
    let rt = rt();
    let mut acc = open(&rt);
    let feb1 = d(2027, 2, 1);
    let earlier_bonus = AccountRule {
        recorded_on: feb1,
        ..rule(
            "t",
            feb1,
            Some(d(2027, 6, 1)),
            RuleAction::Add(rate("bonus", &[(dec!(0), TOP, dec!(0.01825))])),
        )
    };
    // Reader starts on 2027-03-01, strictly after the rate table's 2027-02-01 start.
    let reader = bonus_reader("b", d(2027, 6, 1), feb1);
    rt.apply_changes(
        &mut acc,
        &[
            AccountChange::Attach(earlier_bonus),
            AccountChange::Attach(reader),
        ],
        &[],
    )
    .unwrap();
    rt.advance(&mut acc, d(2027, 3, 2)).unwrap();
    let march1: Vec<_> = accruals(&rt, &rt.take_postings(&mut acc).unwrap())
        .into_iter()
        .filter(|&(date, _, _)| date == d(2027, 3, 1))
        .collect();
    assert_eq!(
        march1,
        vec![
            (d(2027, 3, 1), dec!(0.1), false),
            (d(2027, 3, 1), dec!(0.05), false),
        ]
    );
}
