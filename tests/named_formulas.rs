//! Named formulas: declared on the product, read by other formulas as `account.<name>`.
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use std::collections::BTreeMap;
use transaction_rules::*;

fn d(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).unwrap()
}

fn monthly(name: &str, end: &str) -> ScheduleType {
    ScheduleType::new(
        name,
        Frequency::Monthly,
        EndType::EndDate,
        "1",
        "account.start_date + months(1)",
    )
    .with_end_date(end)
}

fn open_schedule() -> ScheduleType {
    ScheduleType::new(
        "opening",
        Frequency::Daily,
        EndType::EndDate,
        "1",
        "account.start_date",
    )
    .with_end_date("account.start_date")
}

/// Two dues billed by hand; one definition of their total feeds a daily charge, a trigger, a
/// constraint, a validation and (in tests) an account rule.
fn dues() -> AccountType {
    let mut p = AccountType::new("dues");
    for name in ["principal_due", "interest_due", "charges", "notices"] {
        p.add_position_type(name);
    }
    p.add_named_formula("total_due", "account.principal_due + account.interest_due");
    p.add_transaction_type("bill_principal", false)
        .credit("principal_due");
    p.add_transaction_type("bill_interest", false)
        .credit("interest_due");
    p.add_transaction_type("pay_principal", false)
        .debit("principal_due")
        .validate("transaction.amount <= account.total_due", "nothing due");
    p.add_transaction_type("charge", false).credit("charges");
    p.add_transaction_type("notice", false).credit("notices");
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_scheduled_transaction(
        "late",
        "daily",
        Timing::EndOfDay,
        "charge",
        "account.total_due * 0.01",
    );
    p.add_trigger_transaction(
        "over_100",
        "bill_interest",
        "notice",
        "account.total_due > 100 ? 1 : 0",
    );
    p.add_constraint("limit", "account.total_due <= 500", "over the limit");
    p
}

fn external(kind: &str, amount: Decimal, value_date: Date) -> ExternalTransaction {
    ExternalTransaction {
        transaction_type: kind.into(),
        amount,
        value_date,
        detail: None,
    }
}

fn invalid(p: AccountType) -> String {
    match AccountTypeRuntime::new(p) {
        Err(Error::InvalidProduct(m)) => m,
        other => panic!("expected an invalid product, got {other:?}"),
    }
}

fn bad_formula(p: AccountType) -> String {
    match AccountTypeRuntime::new(p) {
        Err(Error::Formula(e)) => e.message().to_string(),
        other => panic!("expected a formula error, got {other:?}"),
    }
}

#[test]
fn one_definition_serves_every_formula_live_and_in_a_forecast() {
    let rt = AccountTypeRuntime::new(dues()).unwrap();
    let start = d(2027, 1, 1);
    // an account rule charges a further 2 % of the same total from 2 January
    let rule = AccountRule {
        id: "extra".into(),
        effective_from: d(2027, 1, 2),
        effective_to: None,
        recorded_on: start,
        action: RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
            name: "penalty".into(),
            schedule: "daily".into(),
            timing: Timing::EndOfDay,
            transaction_type: "charge".into(),
            amount_expression: "account.total_due * 0.02".into(),
        })),
    };
    let params = OpenParams::new(start).with_rule(rule);
    let bills = [
        external("bill_principal", dec!(90), start),
        external("bill_interest", dec!(10), start), // total 100: no notice
        external("bill_interest", dec!(20), d(2027, 1, 2)), // total 120: a notice
    ];

    let mut live = rt.open_live(params.clone()).unwrap();
    let post = |live: &mut LiveAccount, tx: &ExternalTransaction| rt.post(live, tx).unwrap();
    let posted = |o| matches!(o, PostOutcome::Posted);
    assert!(posted(post(&mut live, &bills[0])));
    assert!(posted(post(&mut live, &bills[1])));
    let refused = |o, why: &str| matches!(o, PostOutcome::Rejected { reason, .. } if reason == why);
    // 100 + 401 is over the limit of 500; 100.01 is more than the total
    let too_much = external("bill_principal", dec!(401), start);
    assert!(refused(post(&mut live, &too_much), "over the limit"));
    let too_far = external("pay_principal", dec!(100.01), start);
    assert!(refused(post(&mut live, &too_far), "nothing due"));
    rt.advance(&mut live, d(2027, 1, 2)).unwrap();
    assert!(posted(post(&mut live, &bills[2])));
    rt.advance(&mut live, d(2027, 1, 4)).unwrap();

    let mut by_day: BTreeMap<Date, Vec<ExternalTransaction>> = BTreeMap::new();
    for b in &bills {
        by_day.entry(b.value_date).or_default().push(b.clone());
    }
    let mut forecast = rt.open(params).unwrap();
    rt.forecast_with_external(&mut forecast, d(2027, 1, 4), &by_day)
        .unwrap();

    // charges: 1 % of 100 on the 1st, then 1 % + 2 % of 120 on the 2nd and the 3rd
    let expected = [dec!(90), dec!(30), dec!(8.20), dec!(1)];
    assert_eq!(live.positions(), expected);
    assert_eq!(forecast.positions(), expected);
    for acc in [&*live, &*forecast] {
        assert_eq!(
            rt.evaluate(acc, "account.total_due * 2", d(2027, 1, 4))
                .unwrap(),
            Value::Num(dec!(240))
        );
    }
}

#[test]
fn a_named_formula_may_use_others_declared_in_any_order() {
    let mut p = dues();
    p.add_named_formula("everything", "account.owed + account.total_due");
    p.add_named_formula("owed", "account.total_due + account.charges");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let start = d(2027, 1, 1);
    let mut acc = rt.open_live(OpenParams::new(start)).unwrap();
    for (kind, amount) in [("bill_principal", dec!(40)), ("bill_interest", dec!(60))] {
        rt.post(&mut acc, &external(kind, amount, start)).unwrap();
    }
    rt.advance(&mut acc, d(2027, 1, 2)).unwrap();
    // 100 due and a charge of 1: owed 101, everything 201
    assert_eq!(
        rt.evaluate(&acc, "account.everything", d(2027, 1, 2))
            .unwrap(),
        Value::Num(dec!(201))
    );
}

#[test]
fn a_named_formula_reads_the_value_date_of_the_formula_using_it() {
    let mut p = AccountType::new("dated");
    p.add_property_type("fee");
    p.add_named_formula("next_day", "value_date + days(1)");
    p.add_named_formula("double_fee", "account.fee * 2");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let fees = PropertyValue::dated([(d(2027, 1, 1), dec!(5)), (d(2027, 2, 1), dec!(7))]);
    let acc = rt
        .open(OpenParams::new(d(2027, 1, 1)).with_property("fee", fees))
        .unwrap();
    for (on, fee, next) in [
        (d(2027, 1, 31), dec!(10), d(2027, 2, 1)),
        (d(2027, 2, 1), dec!(14), d(2027, 2, 2)),
    ] {
        let eval = |src| rt.evaluate(&acc, src, on).unwrap();
        assert_eq!(eval("account.double_fee"), Value::Num(fee));
        assert_eq!(eval("account.next_day"), Value::Date(next));
    }
}

#[test]
fn a_named_formula_cannot_read_transaction() {
    for src in [
        "transaction.amount * 0.5",
        // with another formula, which is not compiled yet when this one is
        "account.total_due + transaction.amount",
    ] {
        let mut p = dues();
        p.named_formulas.insert(
            0,
            NamedFormula {
                name: "share".into(),
                expression: src.into(),
            },
        );
        assert_eq!(
            bad_formula(p),
            format!("in named formula 'share' `{src}`: a named formula cannot read `transaction`")
        );
    }
}

#[test]
fn cycles_are_refused_with_the_names_in_them() {
    let cycle = |formulas: &[(&str, &str)]| {
        let mut p = dues();
        for (name, src) in formulas {
            p.add_named_formula(name, src);
        }
        invalid(p)
    };
    assert_eq!(
        cycle(&[("a", "account.a + 1")]),
        "named formulas form a cycle: a -> a"
    );
    // `start` reads the cycle but is not part of it
    assert_eq!(
        cycle(&[
            ("start", "account.total_due + account.a"),
            ("a", "account.b * 2"),
            ("b", "account.total_due + account.c"),
            ("c", "account.charges > 0 ? account.a : 0"),
        ]),
        "named formulas form a cycle: a -> b -> c -> a"
    );
}

#[test]
fn a_name_already_taken_is_refused() {
    let clash = |name: &str| {
        let mut p = dues();
        p.add_property_type("rate");
        p.add_date_type("maturity");
        p.add_named_formula(name, "1");
        invalid(p)
    };
    assert_eq!(
        clash("charges"),
        "named formula 'charges' has the same name as a position"
    );
    assert_eq!(
        clash("rate"),
        "named formula 'rate' has the same name as a property"
    );
    assert_eq!(
        clash("maturity"),
        "named formula 'maturity' has the same name as a date"
    );
    assert_eq!(
        clash("total_due"),
        "two named formulas are named 'total_due'"
    );
    assert_eq!(
        clash("start_date"),
        "named formula name 'start_date' is reserved for the account's opening date"
    );
}

#[test]
fn errors_in_a_named_formula_and_in_its_use_are_found_at_load() {
    let mut p = dues();
    p.add_named_formula("bad", "value_date + account.total_due");
    assert!(bad_formula(p).starts_with("in named formula 'bad' `value_date + account.total_due`:"));

    let mut p = dues();
    p.add_named_formula("bad", "account.nope");
    assert!(bad_formula(p).starts_with("in named formula 'bad' `account.nope`: unknown"));

    // the type of a named formula is that of its result, through any number of steps
    let mut p = dues();
    p.add_named_formula("same", "account.total_due");
    p.add_constraint("typed", "value_date + account.same > value_date", "no");
    assert!(bad_formula(p).contains("constraint 'typed'"));

    let mut p = dues();
    p.add_named_formula("is_late", "account.total_due > 0");
    p.scheduled_transactions[0].amount_expression = "account.is_late".into();
    assert!(bad_formula(p).ends_with("the result must be a number, not a bool"));

    let rt = AccountTypeRuntime::new(dues()).unwrap();
    let acc = rt.open(OpenParams::new(d(2027, 1, 1))).unwrap();
    rt.evaluate(&acc, "value_date + account.total_due", d(2027, 1, 1))
        .unwrap_err();
}

#[test]
fn named_formulas_are_saved_with_the_product_and_store_nothing_on_the_account() {
    let product = dues();
    let json = serde_json::to_string(&product).unwrap();
    assert!(json.contains(
        r#""named_formulas":[{"name":"total_due","expression":"account.principal_due + account.interest_due"}]"#
    ));
    let read: AccountType = serde_json::from_str(&json).unwrap();
    assert_eq!(read, product);

    let start = d(2027, 1, 1);
    let rt = AccountTypeRuntime::new(read).unwrap();
    let mut acc = rt.open_live(OpenParams::new(start)).unwrap();
    rt.post(&mut acc, &external("bill_interest", dec!(50), start))
        .unwrap();
    rt.take_postings(&mut acc).unwrap();
    let state = rt.save_state(&acc).unwrap();
    assert!(!serde_json::to_string(&state).unwrap().contains("total_due"));

    // like any other formula, a named one can change without invalidating saved accounts
    let mut changed = product.clone();
    changed.named_formulas[0].expression = "account.interest_due * 2".into();
    assert_eq!(changed.shape_hash(), product.shape_hash());
    let rt = AccountTypeRuntime::new(changed).unwrap();
    let acc = rt.load_state(state).unwrap();
    assert_eq!(
        rt.evaluate(&acc, "account.total_due", start).unwrap(),
        Value::Num(dec!(100))
    );
}

/// 1,000 over six months at 1 % a month. Each payment goes to principal first, and only then to
/// interest, so the loan is repaid when the sum of the two positions is zero, not when the
/// principal is. `owed` is that sum kept by hand, as a third position.
fn principal_first(solve_for: &str) -> AccountTypeRuntime {
    let mut p = AccountType::new("principal_first");
    for name in ["principal", "interest", "owed"] {
        p.add_position_type(name);
    }
    p.add_date_type("maturity");
    p.add_named_formula("total_owed", "account.principal + account.interest");
    p.add_named_formula("bad", "0");
    p.add_transaction_type("advance", false)
        .credit("principal")
        .credit("owed");
    p.add_transaction_type("interest", false)
        .credit("interest")
        .credit("owed");
    p.add_transaction_type("payment", false).debit("owed");
    p.add_transaction_type("to_interest", false)
        .debit("interest");
    p.add_transaction_type("to_principal", false)
        .debit("principal");
    p.add_schedule_type(open_schedule());
    p.add_schedule_type(monthly("monthly", "account.maturity"));
    p.add_scheduled_transaction("advance", "opening", Timing::StartOfDay, "advance", "1000");
    p.add_scheduled_transaction(
        "interest",
        "monthly",
        Timing::EndOfDay,
        "interest",
        "account.principal * 0.01",
    );
    // interest first, while the principal still tells how much of the payment it will take
    p.add_trigger_transaction(
        "to_interest",
        "payment",
        "to_interest",
        "transaction.amount - min(transaction.amount, account.principal)",
    );
    p.add_trigger_transaction(
        "to_principal",
        "payment",
        "to_principal",
        "min(transaction.amount, account.principal)",
    );
    p.add_instalment_type(InstalmentType {
        timing: Timing::EndOfDay,
        schedule: "monthly".into(),
        transaction_type: "payment".into(),
        solve_for_zero: solve_for.into(),
        solve_for_date: "maturity".into(),
    });
    AccountTypeRuntime::new(p).unwrap()
}

fn loan_params() -> OpenParams {
    OpenParams::new(d(2027, 1, 15)).with_date("maturity", d(2027, 7, 15))
}

#[test]
fn an_instalment_is_solved_for_a_named_total_of_two_positions() {
    // Worked outside the engine. Interest is 1 % of what principal is left before each payment:
    // 10.00, 8.28, 6.55, 4.83, 3.11 and 1.38, in all 34.15. Six payments of 172.35 leave 0.05
    // owed and six of 172.36 repay 0.01 too much, so the last one is 172.35.
    for (adjust, last, balance) in [
        (true, dec!(172.35), dec!(0)),
        (false, dec!(172.36), dec!(-0.01)),
    ] {
        let rt = principal_first("total_owed");
        let mut acc = rt.open(loan_params()).unwrap();
        let solved = rt.calculate_payment(&mut acc, adjust).unwrap();
        assert_eq!(solved.payment, dec!(172.36));
        assert_eq!(solved.last_payment, last);
        assert_eq!(solved.balance, balance);
        rt.forecast(&mut acc, d(2027, 7, 16)).unwrap();
        let interest: Decimal = acc
            .transactions()
            .iter()
            .filter(|t| rt.product().transaction_type_name(t.transaction_type) == Some("interest"))
            .map(|t| t.amount)
            .sum();
        assert_eq!(interest, dec!(34.15));
        assert_eq!(acc.positions(), [dec!(0), balance, balance]);

        // the same loan solved through the position kept by hand
        let by_hand = principal_first("owed");
        let mut other = by_hand.open(loan_params()).unwrap();
        assert_eq!(
            by_hand.calculate_payment(&mut other, adjust).unwrap(),
            solved
        );
        by_hand.forecast(&mut other, d(2027, 7, 16)).unwrap();
        assert_eq!(other.transactions(), acc.transactions());
    }
}

#[test]
fn live_solves_and_solves_after_a_change_use_the_named_total() {
    let run = |solve_for: &str| {
        let rt = principal_first(solve_for);
        let mut live = rt.open_live(loan_params()).unwrap();
        let first = rt.calculate_payment(&mut live, false).unwrap();
        assert_eq!(first.payment, dec!(172.36));
        rt.advance(&mut live, d(2027, 3, 20)).unwrap();
        // after two payments: 655.28 of principal and 18.28 of interest
        assert_eq!(
            rt.evaluate(&live, "account.total_owed", d(2027, 3, 20))
                .unwrap(),
            Value::Num(dec!(673.56))
        );
        rt.take_postings(&mut live).unwrap();
        let longer = [AccountChange::Date {
            name: "maturity".into(),
            from: d(2027, 3, 20),
            value: d(2027, 9, 15),
        }];
        let solved = rt.apply_changes(&mut live, &longer, &[]).unwrap().solved;
        let mut end = rt.projection(&live).unwrap();
        rt.forecast(&mut end, d(2027, 9, 16)).unwrap();
        rt.advance(&mut live, d(2027, 9, 16)).unwrap();
        assert_eq!(live.positions(), end.positions());
        (solved.unwrap(), live.positions().to_vec())
    };
    let named = run("total_owed");
    assert_eq!(named, run("owed"));
    // six payments left instead of four, so a smaller one, again to the cent
    assert!(named.0.payment < dec!(172.36));
    assert!(named.0.balance <= dec!(0) && named.0.balance > dec!(-0.06));
}

#[test]
fn an_early_settlement_leaves_nothing_to_solve() {
    // the maturity moves to 20 March, before the next instalment: only a zero total is accepted
    let settle = |paid: bool| {
        let rt = principal_first("total_owed");
        let mut live = rt.open_live(loan_params()).unwrap();
        rt.calculate_payment(&mut live, false).unwrap();
        rt.advance(&mut live, d(2027, 3, 17)).unwrap();
        if paid {
            let rest = external("payment", dec!(673.56), d(2027, 3, 17));
            rt.post(&mut live, &rest).unwrap();
        }
        rt.take_postings(&mut live).unwrap();
        let change = AccountChange::Date {
            name: "maturity".into(),
            from: d(2027, 3, 17),
            value: d(2027, 3, 20),
        };
        rt.apply_changes(&mut live, &[change], &[])
    };
    assert_eq!(settle(true).unwrap().solved, None);
    assert!(matches!(settle(false), Err(Error::UnsolvablePayment(_))));
}

#[test]
fn an_instalment_can_only_be_solved_for_a_position_or_a_numeric_named_formula() {
    let target = |name: &str| {
        let mut p = principal_first("owed").product().clone();
        p.add_named_formula("due_on", "account.maturity");
        p.instalment.as_mut().unwrap().solve_for_zero = name.into();
        invalid(p)
    };
    assert_eq!(
        target("due_on"),
        "the instalment is solved for named formula 'due_on', which must be a number, not a date"
    );
    for other in ["maturity", "start_date", "nope"] {
        assert_eq!(
            target(other),
            format!("unknown position or named formula '{other}'")
        );
    }
}

/// `a` divides by a position that is zero, and `b` reads `a`.
fn failing() -> AccountType {
    let mut p = dues();
    p.add_named_formula("b", "account.a + 1");
    p.add_named_formula("a", "100 / account.notices");
    p.scheduled_transactions.clear();
    p.triggered_transactions.clear();
    p.constraints.clear();
    p
}

const CAUSE: &str = "in named formula 'b': in named formula 'a': division by zero";

#[test]
fn an_error_names_the_reader_and_every_named_formula_it_came_through() {
    let start = d(2027, 1, 1);
    let bill = external("bill_interest", dec!(1), start);
    let check = |edit: fn(&mut AccountType), reader: &str| {
        let mut p = failing();
        edit(&mut p);
        let rt = AccountTypeRuntime::new(p).unwrap();
        let expected = format!("{reader}: {CAUSE}");
        let mut live = rt.open_live(OpenParams::new(start)).unwrap();
        let posted = rt
            .post(&mut live, &bill)
            .and_then(|_| rt.advance(&mut live, d(2027, 1, 2)));
        assert_eq!(posted.unwrap_err().message(), expected);
        if rt.product().constraints.is_empty() {
            let mut forecast = rt.open(OpenParams::new(start)).unwrap();
            let external = BTreeMap::from([(start, vec![bill.clone()])]);
            let e = rt
                .forecast_with_external(&mut forecast, d(2027, 1, 2), &external)
                .unwrap_err();
            assert_eq!(e.message(), expected);
        }
    };
    check(
        |p| p.add_scheduled_transaction("s", "daily", Timing::EndOfDay, "charge", "account.b"),
        "error calculating charge on 2027-01-01",
    );
    check(
        |p| p.add_trigger_transaction("t", "bill_interest", "notice", "account.b"),
        "error calculating notice on 2027-01-01",
    );
    check(
        |p| p.add_constraint("c", "account.b > 0", "no"),
        "error checking constraint c on 2027-01-01: `account.b > 0`",
    );

    let rt = AccountTypeRuntime::new(failing()).unwrap();
    let acc = rt.open(OpenParams::new(start)).unwrap();
    let e = rt.evaluate(&acc, "account.b", start).unwrap_err();
    assert_eq!(e.message(), CAUSE);

    let mut p = failing();
    p.schedule_types[0].interval_expression = "account.b".into();
    let rt = AccountTypeRuntime::new(p).unwrap();
    let e = rt.open(OpenParams::new(start)).unwrap_err();
    assert_eq!(
        e.message(),
        format!("error calculating schedule 'daily': {CAUSE}")
    );

    let mut p = principal_first("bad").product().clone();
    p.named_formulas[1].expression = "1 / (account.principal - account.principal)".into();
    let rt = AccountTypeRuntime::new(p).unwrap();
    let mut acc = rt.open(loan_params()).unwrap();
    let e = rt.calculate_payment(&mut acc, false).unwrap_err();
    assert_eq!(
        e.message(),
        "error solving the instalment for 2027-07-15: in named formula 'bad': division by zero"
    );
}

/// `f1` reads a position and every other formula the one before it, each followed by `tail`.
fn chain(length: usize, forwards: bool, tail: &str) -> AccountType {
    let mut p = AccountType::new("chain");
    p.add_position_type("balance");
    p.add_named_formula("f1", &format!("account.balance{tail}"));
    for i in 2..=length {
        p.add_named_formula(&format!("f{i}"), &format!("account.f{}{tail}", i - 1));
    }
    if !forwards {
        p.named_formulas.reverse();
    }
    p
}

/// Each formula counts 2 and each operator along the deepest way 1, up to 90 along a chain.
#[test]
fn named_formulas_that_nest_too_deep_are_refused() {
    let start = d(2027, 1, 1);
    // tail, the longest chain, and what its last formula gives
    for (tail, longest, value) in [
        ("", 45, dec!(0)),
        (" + 1", 30, dec!(30)),
        (" >= 0 ? 7 : max(1, 2)", 22, dec!(7)),
    ] {
        for forwards in [true, false] {
            let rt = AccountTypeRuntime::new(chain(longest, forwards, tail)).unwrap();
            let acc = rt.open(OpenParams::new(start)).unwrap();
            let last = format!("account.f{longest}");
            assert_eq!(rt.evaluate(&acc, &last, start).unwrap(), Value::Num(value));
            for length in [longest + 1, 5000] {
                let m = invalid(chain(length, forwards, tail));
                assert!(
                    m.starts_with("named formula 'f") && m.contains("too deep"),
                    "{m}"
                );
            }
        }
    }
}

/// A chain is given up at the 46th formula, before anything is compiled: the message then names the
/// formula it began with, not the first one that is too deep.
#[test]
fn a_long_chain_is_not_followed_to_its_end() {
    for length in [46, 47, 100] {
        let m = invalid(chain(length, false, ""));
        assert!(
            m.starts_with(&format!("named formula 'f{length}' is too deep")),
            "{m}"
        );
    }
}

/// The worst that is accepted, on a thread of Rust's default size, in a debug build too.
#[test]
fn the_deepest_named_formulas_do_not_exhaust_a_2_mb_stack() {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(|| {
            let start = d(2027, 1, 1);
            for (length, tail) in [(45, String::new()), (1, "+0".repeat(88))] {
                let rt = AccountTypeRuntime::new(chain(length, false, &tail)).unwrap();
                let acc = rt.open(OpenParams::new(start)).unwrap();
                // the tallest formula safe-expr compiles
                let reader = format!("account.f{length}{}", "+0".repeat(254));
                assert_eq!(
                    rt.evaluate(&acc, &reader, start).unwrap(),
                    Value::Num(dec!(0))
                );
                rt.evaluate(&acc, &(reader + "+0"), start).unwrap_err();
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

/// `f1` has 1 part, and each other formula twice the parts of the one before and 2 of its own: 1,
/// 4, 10, 22, 46, 94, 190, 382, 766, 1534.
#[test]
fn named_formulas_that_grow_too_large_are_refused() {
    let doubling = |length: usize| {
        let mut p = AccountType::new("doubling");
        p.add_position_type("balance");
        p.add_named_formula("f1", "account.balance");
        for i in 2..=length {
            let read = format!("account.f{}", i - 1);
            p.add_named_formula(&format!("f{i}"), &format!("{read} + {read}"));
        }
        p
    };
    AccountTypeRuntime::new(doubling(9)).unwrap();
    let m = invalid(doubling(10));
    assert!(m.starts_with("named formula 'f10' is too large"), "{m}");
}

/// Exactly 1,000 parts are accepted. `f9` has 766, `f7` 190 and `f4` 22; the total adds a part for
/// each of its 21 operators and one of its own.
#[test]
fn a_named_formula_may_have_1_000_parts() {
    let with = |more: usize| {
        let mut p = AccountType::new("largest");
        p.add_position_type("balance");
        p.add_named_formula("f1", "account.balance");
        for i in 2..=9 {
            let read = format!("account.f{}", i - 1);
            p.add_named_formula(&format!("f{i}"), &format!("{read} + {read}"));
        }
        let ones = " + 1".repeat(more);
        p.add_named_formula(
            "total",
            &format!("account.f9 + account.f7 + account.f4{ones}"),
        );
        p
    };
    AccountTypeRuntime::new(with(19)).unwrap();
    let m = invalid(with(20));
    assert!(m.starts_with("named formula 'total' is too large"), "{m}");
}

#[test]
fn a_named_formula_needs_a_name_that_can_be_read() {
    let with = |name: &str| {
        let mut p = dues();
        p.add_named_formula(name, "7");
        p
    };
    for name in ["", "a.b", "a b", "1x", "\u{e9}", "a-b", " a"] {
        let m = invalid(with(name));
        assert!(
            m.starts_with(&format!("named formula name '{name}' cannot be read")),
            "{m}"
        );
    }
    for name in ["_", "x1", "Total_Due", "value_date", "true"] {
        let rt = AccountTypeRuntime::new(with(name)).unwrap();
        let acc = rt.open(OpenParams::new(d(2027, 1, 1))).unwrap();
        let read = format!("account.{name}");
        assert_eq!(
            rt.evaluate(&acc, &read, d(2027, 1, 1)).unwrap(),
            Value::Num(dec!(7))
        );
    }
}

#[test]
fn every_expression_a_product_lists_has_an_id() {
    let rt = AccountTypeRuntime::new(dues()).unwrap();
    let listed = rt.product().expressions();
    assert!(!listed.is_empty());
    for source in listed {
        assert!(rt.expressions().expr_id(source).is_some(), "{source}");
    }
}

/// 10,000 at 1 % a month over 12 months, solved for `target`.
fn loan_product(target: &str, timing: Timing, exact: bool) -> AccountType {
    let mut p = AccountType::new("loan");
    p.add_position_type("principal");
    p.add_date_type("maturity");
    p.add_named_formula("target", target);
    p.add_transaction_type("advance", false).credit("principal");
    p.add_transaction_type("interest", exact)
        .credit("principal");
    p.add_transaction_type("payment", exact).debit("principal");
    p.add_schedule_type(
        ScheduleType::new(
            "opening",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.start_date",
        )
        .with_end_date("account.start_date"),
    );
    p.add_schedule_type(
        ScheduleType::new(
            "monthly",
            Frequency::Monthly,
            EndType::EndDate,
            "1",
            "account.start_date + months(1)",
        )
        .with_end_date("account.maturity"),
    );
    p.add_scheduled_transaction("advance", "opening", Timing::StartOfDay, "advance", "10000");
    p.add_scheduled_transaction(
        "interest",
        "monthly",
        Timing::StartOfDay,
        "interest",
        "account.principal * 0.01",
    );
    p.add_instalment_type(InstalmentType {
        timing,
        schedule: "monthly".into(),
        transaction_type: "payment".into(),
        solve_for_zero: "target".into(),
        solve_for_date: "maturity".into(),
    });
    p
}

fn solve_loan(target: &str, timing: Timing, adjust: bool, exact: bool) -> Result<Solved, Error> {
    let rt = AccountTypeRuntime::new(loan_product(target, timing, exact)).unwrap();
    let params = OpenParams::new(d(2027, 1, 15)).with_date("maturity", d(2028, 1, 15));
    let mut acc = rt.open(params)?;
    let before = serde_json::to_string(&acc).unwrap();
    let solved = rt.calculate_payment(&mut acc, adjust);
    if solved.is_err() {
        assert_eq!(serde_json::to_string(&acc).unwrap(), before);
    }
    solved
}

#[test]
fn an_instalment_is_solved_for_a_formula_that_stays_at_zero() {
    // the annuity is 100 / (1 - 1.01^-12) = 888.4879
    for timing in [Timing::StartOfDay, Timing::EndOfDay] {
        for target in [
            "account.principal",
            "max(account.principal, 0)",
            "account.principal > 0 ? account.principal : 0",
        ] {
            let solved = solve_loan(target, timing, false, false).unwrap();
            assert_eq!(solved.payment, dec!(888.49), "{target}");
        }
        // the overpayment is not in the balance, so there is nothing to adjust by
        let e = solve_loan("max(account.principal, 0)", timing, true, false).unwrap_err();
        assert!(matches!(e, Error::UnsolvablePayment(_)));
        assert!(e.message().contains("does not show an overpayment"), "{e}");
        for never in ["0", "min(account.principal, 0)"] {
            let e = solve_loan(never, timing, false, false).unwrap_err();
            assert!(matches!(e, Error::UnsolvablePayment(_)), "{never}: {e}");
        }
    }
}

/// The annuity is 1,000,000 / (1 - 1.01^-12) = 8,884,878.8678. Worked outside the engine, with each
/// month's interest rounded to the cent, 8,884,878.86 leaves a debt and 8,884,878.87 repays.
#[test]
fn a_formula_that_stays_at_zero_is_solved_for_a_payment_of_millions() {
    let mut p = loan_product("max(account.principal, 0)", Timing::StartOfDay, false);
    p.scheduled_transactions[0].amount_expression = "100000000".into();
    let rt = AccountTypeRuntime::new(p).unwrap();
    let params = OpenParams::new(d(2027, 1, 15)).with_date("maturity", d(2028, 1, 15));
    let mut acc = rt.open(params).unwrap();
    let solved = rt.calculate_payment(&mut acc, false).unwrap();
    assert_eq!(solved.payment, dec!(8884878.87));
}

#[test]
fn an_adjusted_last_payment_is_always_whole_cents() {
    for timing in [Timing::StartOfDay, Timing::EndOfDay] {
        // The last payment is worked outside the engine, with interest rounded to the cent each month
        for target in ["account.principal", "account.principal * 0.95"] {
            let solved = solve_loan(target, timing, true, false).unwrap();
            let expected = (dec!(888.49), dec!(888.47), dec!(0));
            assert_eq!(
                (solved.payment, solved.last_payment, solved.balance),
                expected
            );
        }
        // twice the overpayment is taken off, then added back, for ever
        let e = solve_loan("account.principal * 2", timing, true, false).unwrap_err();
        assert!(
            e.message()
                .contains("last-payment adjustment did not reach zero"),
            "{e}"
        );
        // with interest and payments kept at full precision no whole cent ends at zero
        let e = solve_loan("account.principal", timing, true, true).unwrap_err();
        assert!(
            e.message()
                .contains("last-payment adjustment did not reach zero"),
            "{e}"
        );
    }
}

/// What the message advises works: parts that do not read each other, and one more for the total.
#[test]
fn a_long_sum_can_be_split_into_named_formulas() {
    let start = d(2027, 1, 1);
    let sum = |terms: usize| vec!["(account.balance + 1) * 2"; terms].join(" + ");
    let build = |formulas: &[(&str, &str)]| {
        let mut p = AccountType::new("sums");
        p.add_position_type("balance");
        for (name, expression) in formulas {
            p.add_named_formula(name, expression);
        }
        p
    };
    let value = |p: AccountType| {
        let rt = AccountTypeRuntime::new(p).unwrap();
        let acc = rt.open(OpenParams::new(start)).unwrap();
        rt.evaluate(&acc, "account.total", start).unwrap()
    };
    assert_eq!(value(build(&[("total", &sum(50))])), Value::Num(dec!(100)));
    let m = invalid(build(&[("total", &sum(100))]));
    assert!(
        m.starts_with("named formula 'total' is too deep") && m.contains("Split"),
        "{m}"
    );
    let split = build(&[
        ("first", &sum(50)),
        ("second", &sum(50)),
        ("total", "account.first + account.second"),
    ]);
    assert_eq!(value(split), Value::Num(dec!(200)));
}

/// The exact payment, as `Solved::rounded` says to find it.
#[test]
fn two_forecasts_give_the_exact_payment() {
    let (start, maturity) = (d(2027, 1, 15), d(2028, 1, 15));
    let rt = AccountTypeRuntime::new(loan_product("account.principal", Timing::StartOfDay, true))
        .unwrap();
    let mut acc = rt
        .open(OpenParams::new(start).with_date("maturity", maturity))
        .unwrap();
    let mut balance = |payment| {
        rt.apply_calculated_instalment(&mut acc, payment).unwrap();
        rt.forecast(&mut acc, maturity).unwrap();
        acc.positions()[0]
    };
    let (a, b) = (balance(dec!(0)), balance(dec!(1000)));
    // 100 / (1 - 1.01^-12), worked outside the engine
    assert_eq!(
        (a * dec!(1000) / (a - b)).round_dp(15),
        dec!(888.487886783417073)
    );
}
