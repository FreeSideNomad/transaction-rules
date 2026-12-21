use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn day(n: i8) -> Date {
    Date::new(2027, 1, n).unwrap()
}

fn cash(cents: i64) -> Decimal {
    Decimal::new(cents, 2)
}

fn once(name: &str, date: &str) -> ScheduleType {
    ScheduleType::new(name, Frequency::Daily, EndType::EndDate, "1", date).with_end_date(date)
}

fn loan(
    timing: Timing,
    first_payment: &str,
    maturity: i8,
    interest: bool,
    advance: Decimal,
) -> (AccountTypeRuntime, ForecastAccount) {
    let mut product = AccountType::new("audit-loan");
    product.add_position_type("principal");
    product.add_date_type("maturity");
    product.add_property_type("advance");
    product
        .add_transaction_type("advance", false)
        .credit("principal");
    product
        .add_transaction_type("interest", false)
        .credit("principal");
    product
        .add_transaction_type("payment", false)
        .debit("principal");
    product.add_schedule_type(once("advance", "account.start_date"));
    product.add_schedule_type(
        ScheduleType::new(
            "payments",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            first_payment,
        )
        .with_end_date("account.maturity"),
    );
    product.add_scheduled_transaction(
        "advance",
        "advance",
        Timing::StartOfDay,
        "advance",
        "account.advance",
    );
    if interest {
        product.add_schedule_type(
            ScheduleType::new(
                "interest",
                Frequency::Daily,
                EndType::EndDate,
                "1",
                "account.start_date",
            )
            .with_end_date("account.maturity - days(1)"),
        );
        product.add_scheduled_transaction(
            "interest",
            "interest",
            Timing::EndOfDay,
            "interest",
            "account.principal / 100",
        );
    }
    product.add_instalment_type(InstalmentType {
        timing,
        schedule: "payments".into(),
        transaction_type: "payment".into(),
        solve_for_zero_position: "principal".into(),
        solve_for_date: "maturity".into(),
    });
    let runtime = AccountTypeRuntime::new(product).unwrap();
    let mut params = OpenParams::new(day(1));
    params.dates.push(("maturity".into(), day(maturity).into()));
    params.properties.push(("advance".into(), advance.into()));
    let account = runtime.open(params).unwrap();
    (runtime, account)
}

// Independent integer-cents calculation. The interest is one cent per 100 cents of principal.
fn interest_cent(principal: i64) -> i64 {
    let whole = principal.abs() / 100;
    let remainder = principal.abs() % 100;
    let increment = i64::from(remainder > 50 || (remainder == 50 && whole % 2 != 0));
    principal.signum() * (whole + increment)
}

fn reference_schedule(advance: i64, payments: &[i64]) -> Vec<(i64, i64)> {
    let mut balance = advance;
    payments
        .iter()
        .map(|payment| {
            let interest = interest_cent(balance);
            balance += interest - payment;
            (interest, balance)
        })
        .collect()
}

fn minimum_payment(advance: i64, fixed_first: Option<i64>) -> i64 {
    (0..=advance)
        .find(|&candidate| {
            let payments = [fixed_first.unwrap_or(candidate), candidate, candidate];
            reference_schedule(advance, &payments).last().unwrap().1 <= 0
        })
        .unwrap()
}

fn position(runtime: &AccountTypeRuntime, account: &ForecastAccount) -> Decimal {
    runtime.position(account, "principal").unwrap()
}

#[test]
fn start_of_day_amortization_matches_integer_cent_reference() {
    for (advance, first_interest) in [(10_050, 100), (10_150, 102)] {
        let (runtime, mut account) = loan(
            Timing::StartOfDay,
            "account.start_date + days(1)",
            4,
            true,
            cash(advance),
        );
        let expected_payment = minimum_payment(advance, None);
        let regular = reference_schedule(advance, &[expected_payment; 3]);
        let adjusted = expected_payment + regular.last().unwrap().1;
        let expected = reference_schedule(advance, &[expected_payment, expected_payment, adjusted]);
        let solved = runtime.calculate_payment(&mut account, true).unwrap();
        assert_eq!(
            (solved.payment, solved.last_payment, solved.balance),
            (cash(expected_payment), cash(adjusted), Decimal::ZERO)
        );
        assert_eq!(expected[0].0, first_interest);
        for (offset, (_, balance)) in expected.iter().enumerate() {
            runtime
                .forecast(&mut account, day(i8::try_from(offset).unwrap() + 2))
                .unwrap();
            assert_eq!(position(&runtime, &account), cash(*balance));
        }
        let tx_amounts = |name| {
            account
                .transactions()
                .iter()
                .filter(|tx| {
                    runtime.product().transaction_type_name(tx.transaction_type) == Some(name)
                })
                .map(|tx| tx.amount)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            tx_amounts("interest"),
            expected.iter().map(|&(i, _)| cash(i)).collect::<Vec<_>>()
        );
        assert_eq!(
            tx_amounts("payment"),
            [
                cash(expected_payment),
                cash(expected_payment),
                cash(adjusted)
            ]
        );
    }
}

#[test]
fn resolve_preserves_caller_fixed_payment() {
    let advance = 10_050;
    let fixed = 2_000;
    let (runtime, mut account) = loan(
        Timing::StartOfDay,
        "account.start_date + days(1)",
        4,
        true,
        cash(advance),
    );
    runtime
        .fix_instalment(&mut account, day(2), cash(fixed))
        .unwrap();
    let expected = minimum_payment(advance, Some(fixed));
    let expected_schedule = reference_schedule(advance, &[fixed, expected, expected]);
    let solved = runtime
        .calculate_payment_from(&mut account, day(2), false)
        .unwrap();
    assert_eq!(solved.payment, cash(expected));
    assert_eq!(solved.balance, cash(expected_schedule.last().unwrap().1));
    assert_eq!(
        runtime.instalments(&account),
        [
            (day(2), cash(fixed)),
            (day(3), cash(expected)),
            (day(4), cash(expected))
        ]
    );
    runtime.forecast(&mut account, day(4)).unwrap();
    assert_eq!(position(&runtime, &account), solved.balance);
}

#[test]
fn end_of_day_maturity_payment_replays_as_overpayment_through_the_next_day() {
    let (runtime, mut account) = loan(Timing::EndOfDay, "account.start_date", 2, false, dec!(100));
    assert_eq!(
        runtime
            .instalments(&account)
            .iter()
            .map(|&(date, _)| date)
            .collect::<Vec<_>>(),
        [day(1), day(2)]
    );
    let expected = dec!(100) / dec!(2);
    let solved = runtime.calculate_payment(&mut account, true).unwrap();
    let slots = runtime.instalments(&account);
    runtime.forecast(&mut account, day(2)).unwrap();
    let at_maturity_open = position(&runtime, &account);
    runtime.forecast(&mut account, day(3)).unwrap();
    let after_maturity_close = position(&runtime, &account);
    let posted: Vec<_> = account
        .transactions()
        .iter()
        .filter(|tx| {
            runtime.product().transaction_type_name(tx.transaction_type) == Some("payment")
        })
        .map(|tx| (tx.value_date, tx.amount))
        .collect();
    assert_eq!(posted, slots);
    assert_eq!(
        (
            solved.payment,
            solved.last_payment,
            at_maturity_open,
            after_maturity_close
        ),
        (expected, expected, dec!(50), Decimal::ZERO)
    );
}

#[test]
fn only_maturity_end_of_day_slot_can_pay_off_the_remaining_balance() {
    let (runtime, mut account) = loan(Timing::EndOfDay, "account.start_date", 2, false, dec!(100));
    runtime
        .fix_instalment(&mut account, day(1), dec!(40))
        .unwrap();
    let solved = runtime
        .calculate_payment_from(&mut account, day(2), true)
        .unwrap();
    assert_eq!((solved.payment, solved.last_payment), (dec!(60), dec!(60)));
    runtime.forecast(&mut account, day(3)).unwrap();
    assert_eq!(position(&runtime, &account), Decimal::ZERO);
}

#[test]
fn end_of_day_final_adjustment_must_change_the_projected_balance() {
    let (runtime, mut account) = loan(
        Timing::EndOfDay,
        "account.start_date",
        3,
        false,
        dec!(100.01),
    );
    let solved = runtime.calculate_payment(&mut account, true).unwrap();
    runtime.forecast(&mut account, day(4)).unwrap();
    assert_eq!(
        (
            solved.payment,
            solved.last_payment,
            solved.balance,
            position(&runtime, &account)
        ),
        (dec!(33.34), dec!(33.33), Decimal::ZERO, Decimal::ZERO),
    );
}

#[test]
fn final_slot_fixed_is_distinct_from_last_adjustable_payment() {
    let (rt,mut account)=loan(Timing::StartOfDay,"account.start_date + days(1)",4,false,dec!(100.01));
    rt.fix_instalment(&mut account,day(4),dec!(20)).unwrap();
    let result=rt.calculate_payment(&mut account,true).unwrap();
    let slots=rt.instalments(&account);
    println!("solved {:?} slots {:?}",result,slots);
    assert_eq!(slots,vec![(day(2),dec!(40.01)),(day(3),dec!(40)),(day(4),dec!(20))]);
    assert_eq!(result.last_payment,slots.last().unwrap().1);
}

#[test]
fn matching_credit_cannot_hide_a_residual(){
    // A sponsor matches each scheduled payment on a cent-rounded product.
    let (base,_)=loan(Timing::StartOfDay,"account.start_date + days(1)",2,false,dec!(100.01));
    let mut p=base.product().clone();
    p.add_transaction_type("match_payment",false).debit("principal");
    p.add_trigger_transaction("employer_match","payment","match_payment","transaction.amount");
    let rt=AccountTypeRuntime::new(p).unwrap();
    let mut a=rt.open(OpenParams::new(day(1)).with_date("maturity",day(2)).with_property("advance",dec!(100.01))).unwrap();
    match rt.calculate_payment(&mut a,true) {
        Ok(result)=>{
            rt.forecast(&mut a,day(2)).unwrap();
            assert_eq!(position(&rt,&a),result.balance);
            println!("matched: {result:?}, slots {:?}",rt.instalments(&a));
            assert_eq!(result.balance,dec!(0),"matched cents cannot settle an odd cent, solver should refuse");
        }
        Err(Error::UnsolvablePayment(_))=>(),
        Err(e)=>panic!("{e:?}")
    }
}
