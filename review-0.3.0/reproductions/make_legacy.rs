use transaction_rules::*;
use rust_decimal_macros::dec;
#[test]
fn save_legacy_fixture(){
 let d=|x| Date::new(2027,1,x).unwrap();
 let mut p=AccountType::new("loan");
 p.add_position_type("principal");
 p.add_date_type("maturity");
 p.add_property_type("draw");
 p.add_transaction_type("advance",false).credit("principal");
 p.add_transaction_type("payment",false).debit("principal");
 p.add_schedule_type(ScheduleType::new("init",Frequency::Daily,EndType::EndDate,"1","account.start_date").with_end_date("account.start_date"));
 p.add_schedule_type(ScheduleType::new("slots",Frequency::Daily,EndType::EndDate,"1","account.start_date + days(1)").with_end_date("account.maturity"));
 p.add_scheduled_transaction("init",Timing::StartOfDay,"advance","account.draw");
 p.add_instalment_type(InstalmentType {timing:Timing::StartOfDay,schedule:"slots".into(),transaction_type:"payment".into(),solve_for_zero_position:"principal".into(),solve_for_date:"maturity".into()});
 let rt=AccountTypeRuntime::new(p).unwrap();
 let params=OpenParams{start_date:Some(d(1)),dates:vec![("maturity".into(),d(4))],properties:vec![("draw".into(),dec!(100.01).into())],..Default::default()};
 let mut a=rt.open(params).unwrap();
 let solved=rt.calculate_payment(&mut a,true).unwrap();
 assert_eq!((solved.payment,solved.last_payment),(dec!(33.34),dec!(33.33)));
 std::fs::write(std::env::var("FIXTURE_OUT").unwrap(),serde_json::to_vec_pretty(&a).unwrap()).unwrap();
}

#[test]
fn save_supplied(){
 let d=|x| Date::new(2027,1,x).unwrap();
 let mut p=AccountType::new("supplied");
 p.add_position_type("balance");
 p.add_date_type("review");
 p.add_transaction_type("bonus",false).credit("balance");
 p.add_schedule_type(ScheduleType::new("cadence",Frequency::Daily,EndType::NoEnd,"1","account.start_date"));
 p.add_scheduled_transaction("cadence",Timing::EndOfDay,"bonus","10");
 let rt=AccountTypeRuntime::new(p).unwrap();
 let params=OpenParams{start_date:Some(d(1)),dates:vec![("review".into(),d(7))],schedules:vec![("cadence".into(),Schedule::new(d(1),EndType::NoEnd,Frequency::Daily,2))],..Default::default()};
 let a=rt.open_live(params).unwrap();
 std::fs::write(std::env::var("SCHEDULE_OUT").unwrap(),serde_json::to_vec_pretty(&rt.save_state(&a).unwrap()).unwrap()).unwrap();
}
