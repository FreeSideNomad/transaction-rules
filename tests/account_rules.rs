mod common;
use common::rules::*;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn rt() -> AccountTypeRuntime {
    AccountTypeRuntime::new(fee_test_product(false)).unwrap()
}
fn msg(r: Result<(), Error>) -> String {
    r.unwrap_err().message().to_string()
}

#[test]
fn overlapping_suppresses_are_refused() {
    // example 7
    let a = rule(
        "a",
        d(2027, 2, 1),
        Some(d(2027, 5, 1)),
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    let b = rule(
        "b",
        d(2027, 4, 1),
        None,
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    assert_eq!(
        msg(rt().check_rules(&[a.clone(), b])),
        "rule b overlaps rule a for scheduled transaction monthly_fee"
    );
    let c = rule(
        "c",
        d(2027, 5, 1),
        None,
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    rt().check_rules(&[a, c]).unwrap(); // touching periods are fine
}

#[test]
fn a_replace_and_a_suppress_may_not_overlap() {
    // example 7
    let r = rule(
        "r",
        d(2027, 2, 1),
        None,
        RuleAction::Replace(scheduled(
            "monthly_fee",
            "month_end",
            Timing::EndOfDay,
            "monthly_fee",
            "2",
        )),
    );
    let s = rule(
        "s",
        d(2027, 3, 1),
        Some(d(2027, 4, 1)),
        suppress(RuleKind::ScheduledTransaction, "monthly_fee"),
    );
    assert_eq!(
        msg(rt().check_rules(&[r, s])),
        "rule s overlaps rule r for scheduled transaction monthly_fee"
    );
}

#[test]
fn names_must_resolve() {
    let x = rule(
        "x",
        d(2027, 2, 1),
        None,
        suppress(RuleKind::ScheduledTransaction, "nope"),
    );
    assert_eq!(
        msg(rt().check_rules(&[x])),
        "rule x: the product has no scheduled transaction 'nope'"
    );
    let y = rule(
        "y",
        d(2027, 2, 1),
        None,
        RuleAction::Add(scheduled(
            "so",
            "account:nope",
            Timing::StartOfDay,
            "standing_order_out",
            "1",
        )),
    );
    assert_eq!(
        msg(rt().check_rules(&[y])),
        "rule y: no account schedule 'nope'"
    );
    let z = rule(
        "z",
        d(2027, 2, 1),
        None,
        RuleAction::Add(scheduled(
            "so",
            "daily",
            Timing::StartOfDay,
            "transfer",
            "1",
        )),
    );
    assert_eq!(
        msg(rt().check_rules(&[z])),
        "rule z: unknown transaction type 'transfer'"
    );
}

#[test]
fn a_replace_keeps_its_type_and_timing() {
    // R3.4
    let r = rule(
        "r",
        d(2027, 2, 1),
        None,
        RuleAction::Replace(scheduled(
            "monthly_fee",
            "month_end",
            Timing::StartOfDay,
            "monthly_fee",
            "2",
        )),
    );
    assert_eq!(
        msg(rt().check_rules(&[r])),
        "rule r: a replacement keeps the timing of scheduled transaction monthly_fee"
    );
}

#[test]
fn trigger_cycles_through_product_triggers_are_refused() {
    // example 8
    let mut p = fee_test_product(false);
    p.add_trigger_transaction("a_b", "deposit", "sweep_out", "0");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let r = rule(
        "r",
        d(2027, 2, 1),
        None,
        RuleAction::Add(trigger("b_a", "sweep_out", "deposit", "0")),
    );
    assert_eq!(
        msg(rt.check_rules(&[r])),
        "rule r: triggered transactions form a cycle: deposit -> sweep_out -> deposit"
    );
}

#[test]
fn expressions_must_compile() {
    let r = rule(
        "r",
        d(2027, 2, 1),
        None,
        RuleAction::Add(scheduled(
            "so",
            "daily",
            Timing::StartOfDay,
            "standing_order_out",
            "account.nope",
        )),
    );
    assert!(msg(rt().check_rules(&[r])).starts_with("rule r: in expression `account.nope`"));
}

#[test]
fn rate_checks() {
    // example 19, R3.12
    let short = rule(
        "s",
        d(2027, 3, 1),
        None,
        RuleAction::Replace(rate("interest", &[(dec!(0), dec!(50000), dec!(0.07))])),
    );
    rt().check_rules(&[short]).unwrap(); // reach is an attach-only check
    let gap = rule(
        "g",
        d(2027, 3, 1),
        None,
        RuleAction::Replace(rate(
            "interest",
            &[
                (dec!(0), dec!(10), dec!(0.01)),
                (dec!(20), dec!(1000000000000), dec!(0.02)),
            ],
        )),
    );
    assert_eq!(
        msg(rt().check_rules(&[gap])),
        "rule g: rate tiers must start at 0 and be contiguous"
    );
    let inverted = rule(
        "i",
        d(2027, 3, 1),
        None,
        RuleAction::Replace(rate("interest", &[(dec!(0), dec!(0), dec!(0.01))])),
    );
    assert_eq!(
        msg(rt().check_rules(&[inverted])),
        "rule i: a rate tier must have from < to"
    );
    let sup = rule(
        "u",
        d(2027, 3, 1),
        None,
        suppress(RuleKind::Rate, "interest"),
    );
    assert_eq!(
        msg(rt().check_rules(&[sup])),
        "rule u: a rate table cannot be suppressed; replace it with a zero rate"
    );
}

#[test]
fn an_add_may_reuse_a_product_name() {
    // account namespace (R9.2)
    let r = rule(
        "r",
        d(2027, 2, 1),
        None,
        RuleAction::Add(scheduled(
            "monthly_fee",
            "daily",
            Timing::StartOfDay,
            "standing_order_out",
            "1",
        )),
    );
    rt().check_rules(&[r]).unwrap();
}

#[test]
fn product_expressions_cannot_read_account_rates() {
    // example 19, R2.6
    let mut p = fee_test_product(false);
    p.scheduled_transactions[0].amount_expression =
        "accountRate.bonus.get_rate(value_date, 1)".into();
    assert!(
        AccountTypeRuntime::new(p)
            .unwrap_err()
            .message()
            .contains("accountRate")
    );
}

#[test]
fn the_account_rate_root_is_reserved() {
    let e = AccountTypeRuntime::builder(fee_test_product(false))
        .namespace(per_account::<u8>("accountRate"))
        .build()
        .unwrap_err();
    assert_eq!(
        e.message(),
        "the namespace root 'accountRate' is reserved for account rate tables"
    );
}

#[test]
fn a_cancelled_version_does_not_hide_an_overlap() {
    let from = d(2027, 2, 1);
    let end = d(2027, 5, 1);
    let action = suppress(RuleKind::ScheduledTransaction, "monthly_fee");
    let a = rule("a", from, Some(end), action.clone());
    let b = rule("b", d(2027, 3, 1), Some(d(2027, 3, 1)), action.clone());
    let c = rule("c", d(2027, 4, 1), None, action);
    rt().check_rules(&[a.clone(), b.clone()]).unwrap();
    assert_eq!(
        msg(rt().check_rules(&[a, b, c])),
        "rule c overlaps rule a for scheduled transaction monthly_fee"
    );
}

#[test]
fn kind_conflicts_identify_the_offending_rule() {
    let from = d(2027, 2, 1);
    let conflict = rule(
        "conflict",
        from,
        None,
        RuleAction::Add(trigger("fee", "deposit", "monthly_fee", "0")),
    );
    let valid = rule(
        "valid",
        from,
        None,
        RuleAction::Add(trigger("other", "deposit", "sweep_out", "0")),
    );
    let runtime = AccountTypeRuntime::new(fee_test_product(true)).unwrap();
    assert!(msg(runtime.check_rules(&[conflict, valid])).starts_with("rule conflict: frozen type"));
}

#[test]
fn custom_environment_cannot_supply_the_reserved_root() {
    let error = AccountTypeRuntime::builder(fee_test_product(false))
        .environment(|env| {
            assert!(env.compile("accountRate").is_err());
            env.variable("accountRate", |_| Ok(Value::Num(dec!(1))));
        })
        .build()
        .unwrap_err();
    assert_eq!(
        error.message(),
        "the namespace root 'accountRate' is reserved for account rate tables"
    );
}
