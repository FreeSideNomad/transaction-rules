#![allow(dead_code)]
pub use super::d;
use rust_decimal_macros::dec;
use transaction_rules::*;

/// The spec's `fee-test` product (examples 1–20). `frozen_fee` makes `monthly_fee` frozen.
pub fn fee_test_product(frozen_fee: bool) -> AccountType {
    let mut p = AccountType::new("fee-test");
    p.max_back_value_days = 40;
    p.add_position_type("balance");
    p.add_position_type("accrued");
    p.add_rate_type("interest")
        .add_tier(d(2000, 1, 1), dec!(1000000000000), dec!(0.0365));
    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("withdrawal", false).debit("balance");
    p.add_transaction_type("accrual", true).credit("accrued");
    let fee = p.add_transaction_type("monthly_fee", false);
    fee.debit("balance");
    if frozen_fee {
        fee.frozen();
    }
    p.add_transaction_type("standing_order_out", false)
        .debit("balance");
    p.add_transaction_type("sweep_out", false).debit("balance");
    p.add_constraint("covered", "account.balance >= 0", "insufficient_funds");
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "month_end",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "account.start_date",
        )
        .with_day_of_month("31"),
    );
    p.add_scheduled_transaction(
        "accrual",
        "daily",
        Timing::EndOfDay,
        "accrual",
        "account.balance * accountType.interest.get_rate(value_date, account.balance) / 365",
    );
    p.add_scheduled_transaction(
        "monthly_fee",
        "month_end",
        Timing::EndOfDay,
        "monthly_fee",
        "5",
    );
    p
}

pub fn rule(id: &str, from: Date, to: Option<Date>, action: RuleAction) -> AccountRule {
    AccountRule {
        id: id.into(),
        effective_from: from,
        effective_to: to,
        recorded_on: from,
        action,
    }
}

pub fn suppress(kind: RuleKind, name: &str) -> RuleAction {
    RuleAction::Suppress {
        kind,
        name: name.into(),
    }
}

pub fn scheduled(name: &str, schedule: &str, timing: Timing, tt: &str, amount: &str) -> RuleBody {
    RuleBody::ScheduledTransaction(ScheduledTransaction {
        name: name.into(),
        schedule: schedule.into(),
        timing,
        transaction_type: tt.into(),
        amount_expression: amount.into(),
    })
}

pub fn trigger(name: &str, on: &str, generated: &str, amount: &str) -> RuleBody {
    RuleBody::Trigger(TriggeredTransaction {
        name: name.into(),
        trigger: on.into(),
        generated: generated.into(),
        amount_expression: amount.into(),
    })
}

pub fn rate(
    name: &str,
    tiers: &[(
        rust_decimal::Decimal,
        rust_decimal::Decimal,
        rust_decimal::Decimal,
    )],
) -> RuleBody {
    RuleBody::Rate {
        name: name.into(),
        tiers: tiers
            .iter()
            .map(|&(from, to, rate)| RateTier { from, to, rate })
            .collect(),
    }
}

/// `mortgage.json` with a dated property `margin` added to the accrual rate (examples 11–13, 18).
pub fn mortgage_test_product() -> AccountType {
    let json = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/products/mortgage.json"
    ))
    .unwrap();
    let mut p: AccountType = serde_json::from_str(&json).unwrap();
    p.name = "mortgage-test".into();
    p.add_property_type("margin");
    let accrual = p
        .scheduled_transactions
        .iter_mut()
        .find(|s| s.name == "interestAccrued")
        .unwrap();
    accrual.amount_expression =
        "account.principal * (accountType.interest.get_rate(value_date, account.principal) + account.margin) / 365".into();
    p
}
