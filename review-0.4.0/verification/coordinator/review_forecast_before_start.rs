use rust_decimal_macros::dec;
use transaction_rules::*;

#[test]
fn target_before_product_opening_must_not_post_a_future_fee() {
    let mut p = AccountType::new("opening-fee");
    p.add_position_type("balance");
    p.add_transaction_type("fee", false).debit("balance");
    p.add_schedule_type(ScheduleType::new(
        "opening",
        Frequency::Daily,
        EndType::EndDate,
        "1",
        "account.start_date",
    ).with_end_date("account.start_date"));
    p.add_scheduled_transaction("fee", "opening", Timing::StartOfDay, "fee", "5");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let start = Date::new(2027, 1, 2).unwrap();
    let target = Date::new(2027, 1, 1).unwrap();
    let mut acc = rt.open(OpenParams::new(start)).unwrap();
    let result = rt.forecast(&mut acc, target);
    println!("target={target} opening={start} result={result:?} transactions={:?} balance={:?}",
             acc.transactions(), rt.position(&acc, "balance"));
    match result {
        Err(Error::InvalidParams(_)) => {}
        Ok(()) => {
            assert!(acc.transactions().iter().all(|posting| posting.value_date <= target));
            assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(0));
        }
        Err(error) => panic!("unexpected error: {error}"),
    }
}
