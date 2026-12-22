//! Client fixture: the 30-year mortgage product used by the golden tests and the benchmark.
//! It matches the product the Python baseline was measured with (see spikes/FINDINGS.md).
#![allow(dead_code)]
use rust_decimal_macros::dec;
use transaction_rules::Date;
use transaction_rules::*;

pub const START: Date = ymd(2025, 1, 15);
pub const END: Date = ymd(2055, 1, 15);

const fn ymd(y: i16, m: i8, d: i8) -> Date {
    transaction_rules::jiff::civil::date(y, m, d)
}

fn schedule(
    name: &str,
    frequency: Frequency,
    end_type: EndType,
    start: &str,
    end: Option<&str>,
) -> ScheduleType {
    let mut s = ScheduleType::new(name, frequency, end_type, "1", start);
    if frequency == Frequency::Monthly {
        s = s.with_day_of_month("day(account.start_date)");
    }
    match end {
        Some(e) => s.with_end_date(e),
        None => s,
    }
}

fn tx(name: &str, rules: &[(Op, &str)], maximum_precision: bool) -> TransactionType {
    TransactionType {
        name: name.into(),
        rules: rules.iter().map(|(o, p)| (*o, p.to_string())).collect(),
        maximum_precision,
        ..Default::default()
    }
}

fn scheduled(
    schedule: &str,
    timing: Timing,
    transaction_type: &str,
    amount: &str,
) -> ScheduledTransaction {
    ScheduledTransaction {
        name: transaction_type.into(),
        schedule: schedule.into(),
        timing,
        transaction_type: transaction_type.into(),
        amount_expression: amount.into(),
    }
}

pub fn product() -> AccountType {
    let mut interest = RateType::new("interest");
    interest
        .add_tier(ymd(2000, 1, 1), dec!(1000000), dec!(0.0525))
        .add_tier(ymd(2000, 1, 1), dec!(1000000000000), dec!(0.05));
    AccountType {
        name: "mortgage".into(),
        positions: vec![
            "principal".into(),
            "accrued".into(),
            "interest_capitalized".into(),
        ],
        properties: vec!["advance".into(), "payment".into()],
        dates: vec!["end_date".into()],
        rates: vec![interest],
        transaction_types: vec![
            tx("interestAccrued", &[(Op::Credit, "accrued")], true),
            tx(
                "interestCapitalized",
                &[
                    (Op::Credit, "interest_capitalized"),
                    (Op::Debit, "accrued"),
                    (Op::Credit, "principal"),
                ],
                false,
            ),
            tx("redemption", &[(Op::Debit, "principal")], false),
            tx("advance", &[(Op::Credit, "principal")], false),
        ],
        schedule_types: vec![
            schedule(
                "accrual",
                Frequency::Daily,
                EndType::NoEnd,
                "account.start_date",
                None,
            ),
            schedule(
                "interest",
                Frequency::Monthly,
                EndType::EndDate,
                "account.start_date + months(1)",
                Some("account.end_date"),
            ),
            schedule(
                "redemption",
                Frequency::Monthly,
                EndType::EndDate,
                "account.start_date + months(1)",
                Some("account.end_date"),
            ),
            schedule(
                "advance",
                Frequency::Daily,
                EndType::EndDate,
                "account.start_date",
                Some("account.start_date"),
            ),
        ],
        scheduled_transactions: vec![
            scheduled(
                "accrual",
                Timing::EndOfDay,
                "interestAccrued",
                "account.principal * accountType.interest.get_rate(value_date, account.principal) / 365",
            ),
            scheduled(
                "interest",
                Timing::EndOfDay,
                "interestCapitalized",
                "account.accrued",
            ),
            scheduled("advance", Timing::StartOfDay, "advance", "account.advance"),
        ],
        triggered_transactions: vec![],
        instalment: Some(InstalmentType {
            timing: Timing::StartOfDay,
            schedule: "redemption".into(),
            transaction_type: "redemption".into(),
            solve_for_zero: "principal".into(),
            solve_for_date: "end_date".into(),
        }),
        ..Default::default()
    }
}

pub fn params() -> OpenParams {
    OpenParams {
        start_date: Some(START),
        properties: vec![
            ("advance".into(), dec!(500000).into()),
            ("payment".into(), dec!(0).into()),
        ],
        dates: vec![("end_date".into(), END.into())],
        ..Default::default()
    }
}
