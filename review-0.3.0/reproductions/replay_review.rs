use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn day(n: i8) -> Date {
    Date::new(2027, 1, n).unwrap()
}

fn amount(cents: i64) -> Decimal {
    Decimal::new(cents, 2)
}

fn once(name: &str, date: &str) -> ScheduleType {
    ScheduleType::new(name, Frequency::Daily, EndType::EndDate, "1", date).with_end_date(date)
}

fn product() -> AccountTypeRuntime {
    let mut p = AccountType::new("audit-replay");
    p.version = 1;
    p.max_back_value_days = 10;
    p.add_position_type("balance");
    p.add_position_type("accrued");
    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("withdrawal", false).debit("balance");
    p.add_transaction_type("interest", false).credit("accrued");
    p.add_transaction_type("frozen_fee", false)
        .debit("balance")
        .frozen();
    p.add_transaction_type("service", false).debit("balance");
    p.add_rate_type("daily_rate")
        .add_tier(day(1), dec!(1000000), dec!(0.01));
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(once("fee_day", "account.start_date + days(2)"));
    p.add_schedule_type(once("service_day", "account.start_date + days(3)"));
    p.add_scheduled_transaction(
        "interest",
        "daily",
        Timing::EndOfDay,
        "interest",
        "account.balance * accountType.daily_rate.get_rate(value_date, account.balance)",
    );
    p.add_scheduled_transaction("frozen_fee", "fee_day", Timing::EndOfDay, "frozen_fee", "5");
    p.add_scheduled_transaction("service", "service_day", Timing::EndOfDay, "service", "2");
    AccountTypeRuntime::new(p).unwrap()
}

fn external(name: &str, cents: i64, date: i8) -> ExternalTransaction {
    ExternalTransaction {
        transaction_type: name.into(),
        amount: amount(cents),
        value_date: day(date),
    }
}

fn setup(runtime: &AccountTypeRuntime, rules: Vec<AccountRule>) -> (LiveAccount, Vec<Transaction>) {
    let mut params = OpenParams::new(day(1));
    params.rules = rules;
    let mut account = runtime.open_live(params).unwrap();
    runtime
        .post(&mut account, &external("deposit", 100_000, 1))
        .unwrap();
    runtime.advance(&mut account, day(6)).unwrap();
    let ledger = runtime.take_postings(&mut account);
    (account, ledger)
}

fn rule(id: &str, start: i8, end: Option<i8>, action: RuleAction) -> AccountRule {
    AccountRule {
        id: id.into(),
        effective_from: day(start),
        effective_to: end.map(day),
        recorded_on: day(6),
        action,
    }
}

fn rate(start: i8, id: &str, fraction: Decimal) -> AccountRule {
    rule(
        id,
        start,
        None,
        RuleAction::Replace(RuleBody::Rate {
            name: "daily_rate".into(),
            tiers: vec![RateTier {
                from: Decimal::ZERO,
                to: dec!(1000000),
                rate: fraction,
            }],
        }),
    )
}

fn scheduled(name: &str, schedule: &str, timing: Timing, tx: &str, expression: &str) -> RuleBody {
    RuleBody::ScheduledTransaction(ScheduledTransaction {
        name: name.into(),
        schedule: schedule.into(),
        timing,
        transaction_type: tx.into(),
        amount_expression: expression.into(),
    })
}

fn since(ledger: &[Transaction], start: i8) -> Vec<Transaction> {
    ledger
        .iter()
        .filter(|tx| tx.value_date >= day(start))
        .cloned()
        .collect()
}

fn by_type(
    runtime: &AccountTypeRuntime,
    postings: &[Transaction],
    name: &str,
) -> Vec<(Date, Decimal)> {
    postings
        .iter()
        .filter(|tx| runtime.product().transaction_type_name(tx.transaction_type) == Some(name))
        .map(|tx| (tx.value_date, tx.amount))
        .collect()
}

#[derive(Clone, Copy)]
struct Expected {
    interest: [i64; 5],
    balance: i64,
}

fn reference(
    movements: [i64; 5],
    rates: [i64; 5],
    morning_fees: [i64; 5],
    evening_fees: [i64; 5],
) -> Expected {
    let mut balance = 0;
    let mut interest = [0; 5];
    for i in 0..5 {
        balance += movements[i] - morning_fees[i];
        let numerator = balance * rates[i];
        let (whole, remainder) = (numerator / 100, numerator % 100);
        interest[i] = whole + i64::from(remainder > 50 || (remainder == 50 && whole % 2 == 1));
        balance -= evening_fees[i];
    }
    Expected { interest, balance }
}

fn assert_positions(runtime: &AccountTypeRuntime, account: &LiveAccount, expected: Expected) {
    assert_eq!(
        runtime.position(account, "balance").unwrap(),
        amount(expected.balance)
    );
    assert_eq!(
        runtime.position(account, "accrued").unwrap(),
        amount(expected.interest.iter().sum())
    );
}

fn interest_diff(before: Expected, after: Expected) -> Vec<(Date, Decimal)> {
    before
        .interest
        .into_iter()
        .zip(after.interest)
        .enumerate()
        .filter(|&(_, (before, after))| after != before)
        .map(|(i, (before, after))| (day(i8::try_from(i + 1).unwrap()), amount(after - before)))
        .collect()
}

#[test]
fn consecutive_back_dated_postings_match_reference_and_preserve_the_fee() {
    let runtime = product();
    let (mut account, mut ledger) = setup(&runtime, vec![]);
    let rates = [1; 5];
    let fees = [0, 0, 500, 200, 0];
    let base = reference([100_000, 0, 0, 0, 0], rates, [0; 5], fees);
    assert_positions(&runtime, &account, base);
    assert_eq!(
        by_type(&runtime, &ledger, "frozen_fee"),
        [(day(3), dec!(5))]
    );
    let mut before = base;
    for (name, cents, date, movements) in [
        ("deposit", 10_000, 2, [100_000, 10_000, 0, 0, 0]),
        ("withdrawal", 20_000, 3, [100_000, 10_000, -20_000, 0, 0]),
    ] {
        let after = reference(movements, rates, [0; 5], fees);
        assert_eq!(
            runtime
                .post_back_valued(
                    &mut account,
                    &external(name, cents, date),
                    &since(&ledger, date)
                )
                .unwrap(),
            PostOutcome::Posted
        );
        let posted = runtime.take_postings(&mut account);
        assert_eq!(
            by_type(&runtime, &posted, "interest"),
            interest_diff(before, after)
        );
        assert_eq!(
            by_type(&runtime, &posted, name),
            [(day(date), amount(cents))]
        );
        assert_eq!(posted.len(), 1 + interest_diff(before, after).len());
        assert!(
            posted[1..]
                .iter()
                .all(|tx| tx.adjustment && tx.parent == Some(posted[0].sequence))
        );
        assert_positions(&runtime, &account, after);
        account = runtime
            .load_state(runtime.save_state(&account).unwrap())
            .unwrap();
        ledger.extend(posted);
        before = after;
    }
}

#[test]
fn consecutive_back_dated_rate_and_fee_changes_match_reference() {
    let runtime = product();
    let (mut account, mut ledger) = setup(&runtime, vec![]);
    let movements = [100_000, 0, 0, 0, 0];
    let fees = [0, 0, 500, 200, 0];
    let base = reference(movements, [1; 5], [0; 5], fees);
    let first = reference(movements, [1, 2, 2, 2, 2], [0; 5], fees);
    let second = reference(movements, [1, 2, 2, 3, 3], [0; 5], [0, 0, 500, 400, 0]);
    let batches = [
        (
            2,
            base,
            first,
            vec![
                AccountChange::Attach(rate(2, "rate-2", dec!(0.02))),
                AccountChange::Attach(rule(
                    "waiver",
                    2,
                    None,
                    RuleAction::Suppress {
                        kind: RuleKind::ScheduledTransaction,
                        name: "frozen_fee".into(),
                    },
                )),
            ],
            vec![],
        ),
        (
            4,
            first,
            second,
            vec![
                AccountChange::Close {
                    id: "rate-2".into(),
                    effective_to: day(4),
                },
                AccountChange::Attach(rate(4, "rate-3", dec!(0.03))),
                AccountChange::Attach(rule(
                    "service-4",
                    4,
                    None,
                    RuleAction::Replace(scheduled(
                        "service",
                        "service_day",
                        Timing::EndOfDay,
                        "service",
                        "4",
                    )),
                )),
            ],
            vec![(day(4), dec!(2))],
        ),
    ];
    for (start, before, after, changes, service) in batches {
        runtime
            .apply_changes(&mut account, &changes, &since(&ledger, start))
            .unwrap();
        let posted = runtime.take_postings(&mut account);
        assert_eq!(
            by_type(&runtime, &posted, "interest"),
            interest_diff(before, after)
        );
        assert_eq!(by_type(&runtime, &posted, "service"), service);
        assert!(by_type(&runtime, &posted, "frozen_fee").is_empty());
        assert!(posted.iter().all(|tx| tx.adjustment && tx.parent.is_none()));
        assert_positions(&runtime, &account, after);
        ledger.extend(posted);
    }
}

#[test]
fn replay_preserves_frozen_fee_between_same_day_non_frozen_postings() {
    let mut product = product().product().clone();
    let service = product
        .scheduled_transactions
        .iter_mut()
        .find(|tx| tx.name == "service")
        .unwrap();
    service.schedule = "fee_day".into();
    service.amount_expression = "account.balance / 100".into();
    let runtime = AccountTypeRuntime::new(product).unwrap();
    let (mut account, ledger) = setup(&runtime, vec![]);
    let postings: Vec<_> = ledger
        .iter()
        .filter(|tx| tx.value_date == day(3))
        .map(|tx| {
            (
                runtime
                    .product()
                    .transaction_type_name(tx.transaction_type)
                    .unwrap(),
                tx.amount,
            )
        })
        .collect();
    assert_eq!(
        postings,
        [
            ("interest", dec!(10)),
            ("frozen_fee", dec!(5)),
            ("service", dec!(9.95))
        ]
    );
    let original = reference([100_000, 0, 0, 0, 0], [1; 5], [0; 5], [0, 0, 1495, 0, 0]);
    assert_positions(&runtime, &account, original);
    // Interest is 1% of $1,100 before the fee. Service uses $1,095 after the fee.
    let revised = reference(
        [100_000, 10_000, 0, 0, 0],
        [1; 5],
        [0; 5],
        [0, 0, 1595, 0, 0],
    );
    assert_eq!(
        runtime
            .post_back_valued(
                &mut account,
                &external("deposit", 10_000, 2),
                &since(&ledger, 2)
            )
            .unwrap(),
        PostOutcome::Posted
    );
    let posted = runtime.take_postings(&mut account);
    assert_eq!(
        by_type(&runtime, &posted, "interest"),
        interest_diff(original, revised)
    );
    assert_eq!(by_type(&runtime, &posted, "service"), [(day(3), dec!(1))]);
    assert!(by_type(&runtime, &posted, "frozen_fee").is_empty());
    assert_positions(&runtime, &account, revised);
}

#[test]
fn retired_frozen_schedule_does_not_reverse_a_stored_fee_on_replay() {
    check_retired_frozen_schedule(0);
}

#[test]
fn positive_deposit_preserves_a_stored_fee_after_compatible_upgrade() {
    check_retired_frozen_schedule(1000);
}

fn check_retired_frozen_schedule(correction: i64) {
    let original = product();
    let (account, ledger) = setup(&original, vec![]);
    assert_eq!(
        by_type(&original, &ledger, "frozen_fee"),
        [(day(3), dec!(5))]
    );
    let original_fees = [0, 0, 500, 200, 0];
    let before = reference([100_000, 0, 0, 0, 0], [1; 5], [0; 5], original_fees);
    let after = reference(
        [100_000, correction, 0, 0, 0],
        [1; 5],
        [0; 5],
        original_fees,
    );
    assert_positions(&original, &account, before);

    let mut next_product = original.product().clone();
    next_product.version = 2;
    next_product.compatible_versions = vec![1];
    next_product
        .scheduled_transactions
        .retain(|tx| tx.name != "frozen_fee");
    assert_eq!(next_product.shape_hash(), original.product().shape_hash());
    let next = AccountTypeRuntime::new(next_product).unwrap();
    let mut account = next
        .load_state(original.save_state(&account).unwrap())
        .unwrap();
    assert_positions(&next, &account, before);

    assert_eq!(
        next.post_back_valued(
            &mut account,
            &external("deposit", correction, 2),
            &since(&ledger, 2)
        )
        .unwrap(),
        PostOutcome::Posted
    );
    let posted = next.take_postings(&mut account);
    assert!(by_type(&next, &posted, "frozen_fee").is_empty());
    assert_eq!(
        by_type(&next, &posted, "deposit"),
        [(day(2), amount(correction))]
    );
    let actual: Vec<_> = ["balance", "accrued"]
        .into_iter()
        .map(|name| next.position(&account, name).unwrap())
        .collect();
    assert_eq!(
        (actual, by_type(&next, &posted, "interest")),
        (
            vec![amount(after.balance), amount(after.interest.iter().sum())],
            interest_diff(before, after)
        )
    );
}
