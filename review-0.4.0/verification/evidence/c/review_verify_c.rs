// Verifier C probes: API-001 financial effect, API-002 reverse direction, API-004 diagnostics.
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::{
    AccountType, AccountTypeRuntime, Date, EndType, ExternalTransaction, Frequency, OpenParams,
    ScheduleType, Timing, group_by_date,
};

fn date(y: i16, m: i8, d: i8) -> Date { Date::new(y, m, d).unwrap() }

fn mortgage() -> AccountTypeRuntime {
    let json = include_str!("../examples/products/mortgage.json");
    AccountTypeRuntime::new(serde_json::from_str(json).unwrap()).unwrap()
}
fn params() -> OpenParams {
    OpenParams::new(date(2025, 1, 15))
        .with_property("advance", dec!(500_000))
        .with_property("payment", Decimal::ZERO)
        .with_date("end_date", date(2055, 1, 15))
}

#[test]
fn api001_projection_past_fix_effect() {
    let rt = mortgage();
    let mut live = rt.open_live(params()).unwrap();
    rt.calculate_payment(&mut live, true).unwrap();
    rt.advance(&mut live, date(2025, 3, 20)).unwrap();
    let past = rt.instalments(&live)[0].0;
    let mut a = rt.projection(&live).unwrap();
    let mut b = rt.projection(&live).unwrap();
    rt.fix_instalment(&mut b, past, Decimal::ONE).unwrap();
    rt.unfix_instalment(&mut b, past).unwrap();
    rt.fix_instalment(&mut b, past, Decimal::ONE).unwrap();
    // apply_calculated on projection respects the open-day boundary (contrast)
    let mut c = rt.projection(&live).unwrap();
    rt.apply_calculated_instalment(&mut c, dec!(5)).unwrap();
    println!("apply_calculated on projection: past slot = {}", rt.instalments(&c)[0].1);
    let end = date(2030, 1, 15);
    rt.forecast(&mut a, end).unwrap();
    rt.forecast(&mut b, end).unwrap();
    let pa = rt.position(&a, "principal").unwrap();
    let pb = rt.position(&b, "principal").unwrap();
    println!("principal unfixed={pa} past-fixed={pb}; tx counts {} {}", a.transactions().len(), b.transactions().len());
    assert_eq!(pa, pb);
    assert_eq!(a.transactions(), b.transactions());
    assert_eq!(rt.instalments(&b)[0], (past, Decimal::ONE));
    let snap = serde_json::to_string(&b).unwrap();
    println!("snapshot contains fixed past slot amount 1: {}", snap.contains("\"amount\":\"1\"") || snap.contains("\"amount\":1"));
}

fn savings() -> AccountTypeRuntime {
    let mut p = AccountType::new("s");
    p.add_position_type("balance");
    p.add_position_type("accrued");
    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("accrue", true).credit("accrued");
    p.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
    p.add_scheduled_transaction("i", "daily", Timing::EndOfDay, "accrue", "account.balance * 0.001");
    AccountTypeRuntime::new(p).unwrap()
}

#[test]
fn api002_later_bucket_earlier_value_date() {
    let rt = savings();
    let d1 = date(2025, 1, 1);
    let mut f = rt.open(OpenParams::new(d1)).unwrap();
    let mut m = group_by_date(vec![ExternalTransaction { transaction_type: "deposit".into(), amount: dec!(1000), value_date: d1 }]);
    let v = m.remove(&d1).unwrap();
    m.insert(date(2025, 1, 3), v); // bucket Jan 3, value_date Jan 1
    rt.forecast_with_external(&mut f, date(2025, 1, 5), &m).unwrap();
    let dep = f.transactions().iter().find(|t| !t.system_generated).unwrap();
    println!("deposit value_date field Jan 1, posted on {}; accrued {}", dep.value_date, rt.position(&f, "accrued").unwrap());
    assert_eq!(dep.value_date, date(2025, 1, 3));
}

#[test]
fn api004_formula_error_has_no_field_path() {
    let mut p = AccountType::new("bad");
    p.add_position_type("balance");
    p.add_transaction_type("deposit", false).credit("balance")
        .validate("transaction.amount >* 0", "bad validation");
    let e1 = AccountTypeRuntime::new(p).err().unwrap();
    println!("validation syntax error: {e1}\n  debug: {e1:?}");
    let mut q = AccountType::new("bad2");
    q.add_position_type("balance");
    q.add_transaction_type("accrue", false).credit("balance");
    q.add_schedule_type(ScheduleType::new("daily", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
    q.add_scheduled_transaction("interest", "daily", Timing::EndOfDay, "accrue", "account.balanse * 2");
    let e2 = AccountTypeRuntime::new(q).err().unwrap();
    println!("scheduled unknown-name error: {e2}\n  debug: {e2:?}");
    for e in [format!("{e1}"), format!("{e2}")] {
        assert!(!e.contains("deposit") && !e.contains("interest"), "path present: {e}");
    }
}
