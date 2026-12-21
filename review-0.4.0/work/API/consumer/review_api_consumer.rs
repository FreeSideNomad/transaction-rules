// Put in a pinned checkout under examples/. Uses only crate exports.
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::{
    AccountChange, AccountRule, AccountState, AccountType, AccountTypeRuntime, Date, EndType,
    ExternalTransaction, ForecastAccount, Frequency, LiveAccount, OpenParams, PostOutcome,
    RateTier, RuleAction, RuleBody, ScheduleType, ScheduledTransaction, Timing, group_by_date,
};

fn date(y: i16, m: i8, d: i8) -> Date {
    Date::new(y, m, d).unwrap()
}

fn savings_runtime() -> Result<AccountTypeRuntime, transaction_rules::Error> {
    let mut p = AccountType::new("consumer_savings");
    p.add_position_type("balance");
    p.add_position_type("accrued");
    p.add_rate_type("interest")
        .add_tier(date(2025, 1, 1), dec!(1_000_000), dec!(0.0365));
    p.add_transaction_type("deposit", false)
        .credit("balance")
        .validate("transaction.amount > 0", "deposit must be positive");
    p.add_transaction_type("withdrawal", false).debit("balance");
    p.add_constraint("no overdraft", "account.balance >= 0", "insufficient funds");
    p.add_transaction_type("accrue", true).credit("accrued");
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_scheduled_transaction(
        "interest",
        "daily",
        Timing::EndOfDay,
        "accrue",
        "account.balance * accountType.interest.get_rate(value_date, account.balance) / 365",
    );
    AccountTypeRuntime::new(p)
}

fn mortgage_params() -> OpenParams {
    OpenParams::new(date(2025, 1, 15))
        .with_property("advance", dec!(500_000))
        .with_property("payment", Decimal::ZERO)
        .with_date("end_date", date(2055, 1, 15))
}

fn external(name: &str, value_date: Date, amount: Decimal) -> ExternalTransaction {
    ExternalTransaction {
        transaction_type: name.into(),
        value_date,
        amount,
    }
}

fn assert_posted(outcome: PostOutcome) {
    assert!(matches!(outcome, PostOutcome::Posted), "{outcome:?}");
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let savings = savings_runtime()?;
    let day = date(2025, 1, 1);

    // 1. Open a savings account.
    let mut saver = savings.open_live(OpenParams::new(day))?;
    assert_eq!(savings.position(&saver, "balance")?, Decimal::ZERO);
    println!("1 savings opened at {}", saver.open_day());

    // 2. Calculate a forecast mortgage payment.
    let json = include_str!("products/mortgage.json");
    let mortgage = AccountTypeRuntime::new(serde_json::from_str(json)?)?;
    let mut forecast = mortgage.open(mortgage_params())?;
    let forecast_payment = mortgage.calculate_payment(&mut forecast, true)?.payment;
    mortgage.forecast(&mut forecast, date(2055, 1, 15))?;
    assert_eq!(mortgage.position(&forecast, "principal")?, Decimal::ZERO);
    println!("2 mortgage payment = {forecast_payment}");

    // 3. Post a live transaction and consume postings.
    assert_posted(savings.post(&mut saver, &external("deposit", day, dec!(1_000)))?);
    let postings = savings.take_postings(&mut saver)?;
    assert_eq!(postings.len(), 1);
    assert_eq!(postings[0].amount, dec!(1_000));
    assert!(matches!(
        savings.post(&mut saver, &external("withdrawal", day, dec!(1_001)))?,
        PostOutcome::Rejected { .. }
    ));
    assert_eq!(savings.position(&saver, "balance")?, dec!(1_000));
    println!("3 live deposit and overdraft rejection verified");

    // 4. Prepay a live mortgage and re-solve subsequent payments.
    let mut borrower = mortgage.open_live(mortgage_params())?;
    assert_eq!(
        mortgage.calculate_payment(&mut borrower, true)?.payment,
        forecast_payment
    );
    mortgage.advance(&mut borrower, date(2025, 3, 20))?;
    let _ = mortgage.take_postings(&mut borrower)?;
    let old_slots = mortgage.instalments(&borrower);
    assert_posted(mortgage.post(
        &mut borrower,
        &external("redemption", date(2025, 3, 20), dec!(50_000)),
    )?);
    let _ = mortgage.take_postings(&mut borrower)?;
    let revised = mortgage.calculate_payment(&mut borrower, true)?.payment;
    assert!(revised < forecast_payment);
    assert_eq!(mortgage.instalments(&borrower)[..2], old_slots[..2]);
    println!("4 prepayment reduced the regular payment to {revised}");

    // 5. Replace this account's rate from day two.
    let rate = AccountRule {
        id: "rate-step".into(),
        effective_from: date(2025, 1, 2),
        effective_to: None,
        recorded_on: day,
        action: RuleAction::Replace(RuleBody::Rate {
            name: "interest".into(),
            tiers: vec![RateTier {
                from: Decimal::ZERO,
                to: dec!(1_000_000),
                rate: dec!(0.073),
            }],
        }),
    };
    savings.apply_changes(&mut saver, &[AccountChange::Attach(rate)], &[])?;
    assert_eq!(savings.rules(&saver).len(), 1);
    println!("5 dated rate override attached");

    // 6. Add an account-specific posting rule from the same effective date.
    let bonus = AccountRule {
        id: "bonus-one".into(),
        effective_from: date(2025, 1, 2),
        effective_to: None,
        recorded_on: day,
        action: RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
            name: "bonus".into(),
            schedule: "daily".into(),
            timing: Timing::EndOfDay,
            transaction_type: "accrue".into(),
            amount_expression: "0.05".into(),
        })),
    };
    savings.apply_changes(&mut saver, &[AccountChange::Attach(bonus)], &[])?;
    savings.advance(&mut saver, date(2025, 1, 3))?;
    assert_eq!(savings.position(&saver, "accrued")?, dec!(0.35));
    let _ = savings.take_postings(&mut saver)?;
    println!("6 proved accrued interest plus bonus = 0.35");

    // 7. Project from the open day without altering the live account.
    let open_day = borrower.open_day();
    let balance_before = mortgage.position(&borrower, "principal")?;
    let mut projection = mortgage.projection(&borrower)?;
    assert_eq!(projection.forecast_from(), Some(open_day));
    mortgage.forecast(&mut projection, date(2055, 1, 15))?;
    assert_eq!(mortgage.position(&projection, "principal")?, Decimal::ZERO);
    assert_eq!(mortgage.position(&borrower, "principal")?, balance_before);
    println!("7 live projection reaches zero");

    // 8. Persist and restore a compact live account.
    let body = serde_json::to_vec(&savings.save_state(&saver)?)?;
    let state: AccountState = serde_json::from_slice(&body)?;
    let restored: LiveAccount = savings.load_state(state)?;
    assert_eq!(restored.open_day(), saver.open_day());
    assert_eq!(savings.position(&restored, "accrued")?, dec!(0.35));
    assert_eq!(savings.rules(&restored).len(), 2);
    println!("8 live save/load round trip retained positions and rules");

    // Falsification probe A. A mutable projection can change a historical slot
    // that is immutable on the source live account.
    let (past, amount) = old_slots[0];
    assert!(
        mortgage
            .fix_instalment(&mut borrower, past, Decimal::ONE)
            .is_err()
    );
    let mut mutable_projection = mortgage.projection(&borrower)?;
    mortgage.fix_instalment(&mut mutable_projection, past, Decimal::ONE)?;
    assert_eq!(
        mortgage.instalments(&mutable_projection)[0],
        (past, Decimal::ONE)
    );
    assert_eq!(mortgage.instalments(&borrower)[0], (past, amount));
    println!("A projection allows a historical instalment display change");

    // Falsification probe B. The map key controls posting dates even if a
    // transaction's value_date in that bucket differs.
    let mut f = savings.open(OpenParams::new(day))?;
    let mut external_by_day = group_by_date(vec![external("deposit", day, Decimal::ONE)]);
    external_by_day.get_mut(&day).unwrap()[0].value_date = date(2025, 1, 2);
    savings.forecast_with_external(&mut f, day, &external_by_day)?;
    assert_eq!(f.transactions()[0].value_date, day);
    println!("B bucket key overrides transaction value date");

    // Ordinary deserialisation accepts a value that has to be reopened before use.
    let snapshot = serde_json::to_vec(&forecast)?;
    let unrestored: ForecastAccount = serde_json::from_slice(&snapshot)?;
    assert!(mortgage.position(&unrestored, "principal").is_err());
    let reopened = mortgage.reopen(unrestored)?;
    assert_eq!(mortgage.position(&reopened, "principal")?, Decimal::ZERO);
    println!("C deserialised forecast must be reopened");
    Ok(())
}
