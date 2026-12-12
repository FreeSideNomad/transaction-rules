mod common;

use common::d;
use rust_decimal_macros::dec;
use std::collections::BTreeMap;
use transaction_rules::*;

fn mortgage_rt() -> AccountTypeRuntime {
    let json = include_str!("../examples/products/mortgage.json");
    AccountTypeRuntime::new(serde_json::from_str(json).unwrap()).unwrap()
}

fn mortgage_params(end: DateValue) -> OpenParams {
    OpenParams {
        start_date: Some(d(2025, 1, 15)),
        properties: vec![
            ("advance".into(), dec!(500000).into()),
            ("payment".into(), dec!(0).into()),
        ],
        dates: vec![("end_date".into(), end)],
        ..Default::default()
    }
}

fn mortgage_maturities() -> DateValue {
    DateValue::Dated(BTreeMap::from([
        (d(2025, 1, 15), d(2055, 1, 15)),
        (d(2030, 1, 15), d(2060, 1, 15)),
    ]))
}

#[test]
fn a_dated_date_reads_the_value_in_effect_on_value_date() {
    let rt = mortgage_rt();
    let acc = rt.open(mortgage_params(mortgage_maturities())).unwrap();
    assert_eq!(
        rt.evaluate(&acc, "account.end_date", d(2029, 12, 31))
            .unwrap(),
        Value::Date(d(2055, 1, 15))
    );
    assert_eq!(
        rt.evaluate(&acc, "account.end_date", d(2030, 1, 15))
            .unwrap(),
        Value::Date(d(2060, 1, 15))
    );
    assert_eq!(
        rt.evaluate(&acc, "account.end_date[date(2029, 1, 1)]", d(2040, 1, 1))
            .unwrap(),
        Value::Date(d(2055, 1, 15))
    );
}

#[test]
fn a_dated_series_must_cover_the_start_date() {
    let rt = mortgage_rt();
    let mut params = mortgage_params(DateValue::Dated(BTreeMap::from([(
        d(2026, 1, 1),
        d(2055, 1, 15),
    )])));
    params.properties[0].1 = dec!(1).into();
    let err = rt.open(params).unwrap_err();
    assert!(matches!(err, Error::InvalidParams(_)));
    assert_eq!(
        err.message(),
        "date end_date has no value on the start date 2025-01-15"
    );
}

#[test]
fn product_schedules_follow_a_dated_maturity_given_at_open() {
    let rt = mortgage_rt();
    let acc = rt.open(mortgage_params(mortgage_maturities())).unwrap();
    let dates = rt.schedule_dates(&acc, "redemption").unwrap();
    assert_eq!(dates.last(), Some(&d(2060, 1, 15)));
    assert!(dates.contains(&d(2057, 6, 15)));
}

#[test]
fn a_dated_property_reads_plainly_at_value_date() {
    let mut p = AccountType::new("p");
    p.add_position_type("balance");
    p.add_property_type("margin");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let acc = rt
        .open(OpenParams {
            start_date: Some(d(2025, 1, 1)),
            properties: vec![(
                "margin".into(),
                PropertyValue::dated([(d(2025, 1, 1), dec!(0.01)), (d(2026, 1, 1), dec!(0.02))]),
            )],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        rt.evaluate(&acc, "account.margin", d(2025, 6, 1)).unwrap(),
        Value::Num(dec!(0.01))
    );
    assert_eq!(
        rt.evaluate(&acc, "account.margin", d(2026, 6, 1)).unwrap(),
        Value::Num(dec!(0.02))
    );
}

fn monthly_rt() -> AccountTypeRuntime {
    let mut p = AccountType::new("monthly");
    p.add_position_type("balance");
    p.add_date_type("end_date");
    p.add_transaction_type("credit", false).credit("balance");
    p.add_schedule_type(
        ScheduleType::new(
            "monthly",
            Frequency::Monthly,
            EndType::EndDate,
            "1 + account.balance",
            "account.start_date",
        )
        .with_end_date("account.end_date"),
    );
    p.add_scheduled_transaction("credit", "monthly", Timing::StartOfDay, "credit", "2");
    AccountTypeRuntime::new(p).unwrap()
}

fn monthly_params() -> OpenParams {
    OpenParams {
        start_date: Some(d(2025, 1, 1)),
        dates: vec![(
            "end_date".into(),
            DateValue::Dated(BTreeMap::from([
                (d(2024, 12, 1), d(2025, 1, 1)),
                (d(2025, 3, 1), d(2025, 4, 1)),
            ])),
        )],
        ..Default::default()
    }
}

#[test]
fn segment_boundaries_control_postings_in_forecast_and_live() {
    let rt = monthly_rt();
    let end = d(2025, 4, 1);
    let mut forecast = rt.open(monthly_params()).unwrap();
    let mut live = rt.open_live(monthly_params()).unwrap();
    rt.forecast(&mut forecast, end).unwrap();
    rt.advance(&mut live, end).unwrap();
    assert_eq!(rt.position(&forecast, "balance").unwrap(), dec!(6));
    assert_eq!(rt.position(&live, "balance").unwrap(), dec!(6));

    let restored = serde_json::from_str(&serde_json::to_string(&forecast).unwrap()).unwrap();
    let reopened = rt.reopen(restored).unwrap();
    assert_eq!(
        rt.schedule_dates(&reopened, "monthly").unwrap(),
        vec![d(2025, 1, 1), d(2025, 3, 1), d(2025, 4, 1)]
    );
}

#[test]
fn a_supplied_schedule_keeps_its_single_segment_on_reopen() {
    let rt = monthly_rt();
    let mut params = monthly_params();
    let mut supplied = Schedule::new(d(2025, 2, 1), EndType::EndDate, Frequency::Monthly, 1);
    supplied.end_date = Some(d(2025, 2, 1));
    params.schedules.push(("monthly".into(), supplied));
    let acc = rt.open(params).unwrap();
    let expected = vec![d(2025, 2, 1)];
    assert_eq!(rt.schedule_dates(&acc, "monthly").unwrap(), expected);

    let restored = serde_json::from_str(&serde_json::to_string(&acc).unwrap()).unwrap();
    let reopened = rt.reopen(restored).unwrap();
    assert_eq!(rt.schedule_dates(&reopened, "monthly").unwrap(), expected);
}

#[test]
fn date_and_property_changes_enforce_start_date_and_keep_start_date_slot() {
    let mut p = AccountType::new("dated_bounds");
    p.add_position_type("balance");
    p.add_property_type("margin");
    p.add_date_type("end_date");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let start = d(2025, 1, 15);
    let initial_end = d(2055, 1, 15);
    let mut acc = rt
        .open(
            OpenParams::new(start)
                .with_property("margin", dec!(0.01))
                .with_date("end_date", initial_end),
        )
        .unwrap();

    // Changes before start_date are refused (R4.3, R4.5).
    assert!(matches!(
        rt.apply_changes(
            &mut acc,
            &[AccountChange::Date {
                name: "end_date".into(),
                from: d(2025, 1, 14),
                value: d(2060, 1, 15),
            }],
            &[],
        ),
        Err(Error::InvalidParams(_))
    ));
    assert!(matches!(
        rt.apply_changes(
            &mut acc,
            &[AccountChange::Property {
                name: "margin".into(),
                from: d(2025, 1, 14),
                value: dec!(0.02),
            }],
            &[],
        ),
        Err(Error::InvalidParams(_))
    ));

    // A later date change leaves acc.dates()[0] at the start-date value.
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Date {
            name: "end_date".into(),
            from: d(2026, 1, 15),
            value: d(2060, 1, 15),
        }],
        &[],
    )
    .unwrap();
    assert_eq!(acc.dates(), &[initial_end]);

    // Changes effective on start_date itself succeed and update the start-date slot.
    let updated_end = d(2050, 1, 15);
    rt.apply_changes(
        &mut acc,
        &[
            AccountChange::Date {
                name: "end_date".into(),
                from: start,
                value: updated_end,
            },
            AccountChange::Property {
                name: "margin".into(),
                from: start,
                value: dec!(0.03),
            },
        ],
        &[],
    )
    .unwrap();
    assert_eq!(acc.dates(), &[updated_end]);
    assert_eq!(
        rt.evaluate(&acc, "account.end_date", start).unwrap(),
        Value::Date(updated_end)
    );
    assert_eq!(
        rt.evaluate(&acc, "account.margin", start).unwrap(),
        Value::Num(dec!(0.03))
    );
}
