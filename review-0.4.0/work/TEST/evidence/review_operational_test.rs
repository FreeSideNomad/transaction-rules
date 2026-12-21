use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

#[test]
fn multi_day_advance_overflow_restores_prior_work_and_can_retry() {
    let start = Date::new(2027, 1, 1).unwrap();
    let second = Date::new(2027, 1, 2).unwrap();
    let third = Date::new(2027, 1, 3).unwrap();
    let mut p = AccountType::new("near_decimal_limit");
    p.add_position_type("balance");
    p.add_transaction_type("deposit", true).credit("balance");
    p.add_transaction_type("withdraw", true).debit("balance");
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_scheduled_transaction("interest", "daily", Timing::EndOfDay, "deposit", "1");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let mut live = rt.open_live(OpenParams::new(start)).unwrap();
    let seed = ExternalTransaction {
        transaction_type: "deposit".into(),
        amount: Decimal::MAX - Decimal::ONE,
        value_date: start,
    };
    rt.post(&mut live, &seed).unwrap();
    let before = serde_json::to_value(&live).unwrap();
    assert!(matches!(
        rt.advance(&mut live, third),
        Err(Error::Arithmetic(_))
    ));
    assert_eq!(serde_json::to_value(&live).unwrap(), before);
    assert_eq!(rt.take_postings(&mut live).unwrap().len(), 1);
    rt.post(
        &mut live,
        &ExternalTransaction {
            transaction_type: "withdraw".into(),
            amount: dec!(5),
            value_date: start,
        },
    )
    .unwrap();
    rt.advance(&mut live, third).unwrap();
    let postings = rt.take_postings(&mut live).unwrap();
    assert_eq!(live.open_day(), third);
    assert_eq!(
        rt.position(&live, "balance").unwrap(),
        Decimal::MAX - dec!(4)
    );
    let observed: Vec<_> = postings
        .iter()
        .map(|tx| (tx.value_date, tx.sequence))
        .collect();
    assert_eq!(observed, vec![(start, 1), (start, 2), (second, 3)]);
    println!(
        "open {third}, exact near-limit balance {}, sequences {observed:?}",
        live.positions()[0]
    );
}
