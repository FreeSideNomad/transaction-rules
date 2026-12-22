//! Formulas are type-checked when the runtime is built, and when an account rule is checked.
use rust_decimal_macros::dec;
use std::sync::Arc;
use transaction_rules::*;

fn d(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).unwrap()
}

fn base() -> AccountType {
    let mut p = AccountType::new("typed");
    p.add_position_type("balance");
    p.add_property_type("fee");
    p.add_date_type("review");
    p.add_rate_type("interest")
        .add_tier(d(2027, 1, 1), dec!(1000000), dec!(0.1));
    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("tax", false).debit("balance");
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p
}

fn scheduled(amount: &str) -> Result<AccountTypeRuntime, Error> {
    let mut p = base();
    p.add_scheduled_transaction("interest", "daily", Timing::EndOfDay, "deposit", amount);
    AccountTypeRuntime::new(p)
}

fn message(built: Result<AccountTypeRuntime, Error>) -> String {
    match built {
        Err(Error::Formula(e)) => e.message().to_string(),
        other => panic!("expected a formula error, got {other:?}"),
    }
}

#[test]
fn a_misused_built_in_name_is_refused_and_the_formula_named() {
    for bad in [
        "account.start_date + 1",
        "value_date + account.balance",
        "value_date + account.fee",
        "value_date + account.fee[value_date]",
        "account.review * 2",
        "account.review[value_date] * 2",
        "value_date * 2",
        "account.balance && true",
        "value_date + accountType.interest.get_rate(value_date, 1)",
        "value_date + accountType.interest.get_fee(value_date, 0, 1)",
        "value_date + accountType.interest.get_daily_fee(1, value_date)",
        // these would pass if the method's type were not declared
        "days_between(accountType.interest.get_rate(value_date, 1), value_date)",
        "days_between(accountType.interest.get_fee(value_date, 0, 1), value_date)",
        "days_between(accountType.interest.get_daily_fee(1, value_date), value_date)",
    ] {
        let m = message(scheduled(bad));
        let start = format!("in expression `{bad}` of scheduled transaction 'interest': ");
        assert!(m.starts_with(&start), "{m}");
    }
}

#[test]
fn the_triggering_amount_is_a_number() {
    let mut p = base();
    p.add_trigger_transaction("levy", "deposit", "tax", "value_date + transaction.amount");
    let m = message(AccountTypeRuntime::new(p));
    assert!(m.starts_with(
        "in expression `value_date + transaction.amount` of triggered transaction 'levy': "
    ));
}

#[test]
fn a_formula_must_give_what_its_place_needs() {
    let result = |built, place: &str, needs: &str, gives: &str| {
        let m = message(built);
        assert!(m.contains(place), "{m}");
        let end = format!(": the result must be a {needs}, not a {gives}");
        assert!(m.ends_with(&end), "{m}");
    };
    result(
        scheduled("account.review"),
        "scheduled transaction 'interest'",
        "number",
        "date",
    );

    let mut p = base();
    p.add_trigger_transaction("levy", "deposit", "tax", "transaction.amount > 1");
    result(
        AccountTypeRuntime::new(p),
        "triggered transaction 'levy'",
        "number",
        "bool",
    );

    let mut p = base();
    p.transaction_types[0].validate("transaction.amount", "no");
    result(
        AccountTypeRuntime::new(p),
        "a validation of transaction type 'deposit'",
        "bool",
        "number",
    );

    let mut p = base();
    p.add_constraint("limit", "account.balance", "no");
    result(
        AccountTypeRuntime::new(p),
        "constraint 'limit'",
        "bool",
        "number",
    );

    let schedule = |edit: fn(&mut ScheduleType)| {
        let mut p = base();
        edit(&mut p.schedule_types[0]);
        AccountTypeRuntime::new(p)
    };
    let place = "schedule 'daily'";
    let interval = schedule(|s| s.interval_expression = "account.review".into());
    result(interval, place, "number", "date");
    let start = schedule(|s| s.start_date_expression = "account.balance".into());
    result(start, place, "date", "number");
    let end = schedule(|s| s.end_date_expression = Some("months(1)".into()));
    result(end, place, "date", "period");
    let repeats = schedule(|s| s.number_of_repeats_expression = Some("account.review".into()));
    result(repeats, place, "number", "date");
}

#[test]
fn one_source_is_checked_in_every_place_that_uses_it() {
    let mut p = base();
    p.schedule_types[0].end_date_expression = Some("account.review".into());
    p.add_scheduled_transaction(
        "interest",
        "daily",
        Timing::EndOfDay,
        "deposit",
        "account.review",
    );
    assert!(message(AccountTypeRuntime::new(p)).contains("scheduled transaction 'interest'"));
}

/// An application's names have no declared type, so their use is checked when a formula runs. That
/// holds for a rate method that replaces a built-in one too.
#[test]
fn undeclared_types_are_left_to_evaluation() {
    let mut p = base();
    p.add_scheduled_transaction("a", "daily", Timing::EndOfDay, "deposit", "today");
    p.add_scheduled_transaction(
        "b",
        "daily",
        Timing::EndOfDay,
        "deposit",
        "days_between(accountType.interest.get_rate(value_date, 1), value_date)",
    );
    let rt = AccountTypeRuntime::builder(p)
        .variable("today", |a| Ok(Value::Date(a.value_date())))
        .rate_method("get_rate", Arity::Exact(2), |_, a| Ok(a[0].clone()))
        .build()
        .unwrap();
    let mut acc = rt
        .open(OpenParams::new(d(2027, 1, 1)).with_property("fee", dec!(1)))
        .unwrap();
    let e = rt.forecast(&mut acc, d(2027, 1, 2)).unwrap_err();
    assert!(e.message().contains("expected number, got date"), "{e}");
}

#[test]
fn a_calendar_namespace_declares_its_types() {
    let mut p = base();
    p.add_scheduled_transaction(
        "a",
        "daily",
        Timing::EndOfDay,
        "deposit",
        "cal.next_business_day(value_date) * 2",
    );
    let built = AccountTypeRuntime::builder(p)
        .namespace(calendar_namespace(
            "cal",
            Arc::new(Calendar::new("TARGET", true)),
        ))
        .build();
    assert!(message(built).contains("cal.next_business_day"));
}

#[test]
fn account_rules_are_type_checked() {
    let rt = AccountTypeRuntime::new(base()).unwrap();
    let check = |amount: &str| {
        let rule = AccountRule {
            id: "r".into(),
            effective_from: d(2027, 2, 1),
            effective_to: None,
            recorded_on: d(2027, 1, 1),
            action: RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
                name: "extra".into(),
                schedule: "daily".into(),
                timing: Timing::EndOfDay,
                transaction_type: "deposit".into(),
                amount_expression: amount.into(),
            })),
        };
        rt.check_rules(&[rule], &[])
    };
    check("account.balance * accountRate.bonus.get_rate(value_date, 1)").unwrap();
    check("12.50").unwrap();
    for (bad, reason) in [
        ("account.start_date + 1", ""),
        ("account.review", "the result must be a number, not a date"),
        ("value_date + accountRate.bonus.get_rate(value_date, 1)", ""),
        (
            "days_between(accountRate.bonus.get_rate(value_date, 1), value_date)",
            "",
        ),
    ] {
        let e = check(bad).unwrap_err();
        assert!(matches!(e, Error::InvalidRule(_)));
        let start = format!("rule r: in expression `{bad}`: ");
        assert!(e.message().starts_with(&start), "{e}");
        assert!(e.message().ends_with(reason), "{e}");
    }
}
