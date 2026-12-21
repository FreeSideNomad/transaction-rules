use transaction_rules::*;
use rust_decimal_macros::dec;
#[test]
fn legacy_adjustment_is_not_a_user_fix(){
 let d=|x| Date::new(2027,1,x).unwrap();
 let mut p=AccountType::new("loan");
 p.add_position_type("principal");
 p.add_date_type("maturity");
 p.add_property_type("draw");
 p.add_transaction_type("advance",false).credit("principal");
 p.add_transaction_type("payment",false).debit("principal");
 p.add_schedule_type(ScheduleType::new("init",Frequency::Daily,EndType::EndDate,"1","account.start_date").with_end_date("account.start_date"));
 p.add_schedule_type(ScheduleType::new("slots",Frequency::Daily,EndType::EndDate,"1","account.start_date + days(1)").with_end_date("account.maturity"));
 p.add_scheduled_transaction("draw","init",Timing::StartOfDay,"advance","account.draw");
 p.add_instalment_type(InstalmentType {timing:Timing::StartOfDay,schedule:"slots".into(),transaction_type:"payment".into(),solve_for_zero_position:"principal".into(),solve_for_date:"maturity".into()});
 let rt=AccountTypeRuntime::new(p).unwrap();
 let params=OpenParams{start_date:Some(d(1)),dates:vec![("maturity".into(),d(4).into())],properties:vec![("draw".into(),dec!(100.01).into())],..Default::default()};

 let mut fresh=rt.open(params).unwrap();
 let mut legacy=rt.reopen(serde_json::from_str(include_str!("adjusted_02.json")).unwrap()).unwrap();
 rt.calculate_payment(&mut fresh,true).unwrap();
 assert_eq!(rt.instalments(&fresh),rt.instalments(&legacy));
 let batch=[AccountChange::Property{name:"draw".into(),from:d(1),value:dec!(120)}];
 for a in [&mut fresh,&mut legacy] {
    let solved=rt.apply_changes(a,&batch,&[]).unwrap().solved.unwrap();
    rt.forecast(a,d(4)).unwrap();
    println!("payment {} slots {:?}, principal {:?}",solved.payment,rt.instalments(a),a.positions());
 }
 assert_eq!(rt.instalments(&fresh),vec![(d(2),dec!(40)),(d(3),dec!(40)),(d(4),dec!(40))]);
 assert_eq!(rt.instalments(&legacy),rt.instalments(&fresh));
}
#[test]
fn custom_schedule_survives_a_later_unrelated_date_change(){
 let d=|x| Date::new(2027,1,x).unwrap();
 let mut p=AccountType::new("supplied");
 p.add_position_type("balance");
 p.add_date_type("review");
 p.add_transaction_type("bonus",false).credit("balance");
 p.add_schedule_type(ScheduleType::new("cadence",Frequency::Daily,EndType::NoEnd,"1","account.start_date"));
 p.add_scheduled_transaction("award","cadence",Timing::EndOfDay,"bonus","10");
 let rt=AccountTypeRuntime::new(p).unwrap();
 let mut native=rt.open_live(OpenParams::new(d(1)).with_date("review",d(7)).with_schedule("cadence", Schedule::new(d(1),EndType::NoEnd,Frequency::Daily,2))).unwrap();
 let mut legacy=rt.load_state(serde_json::from_str(include_str!("supplied_02.json")).unwrap()).unwrap();
 assert_eq!(native.schedules(),legacy.schedules());
 for a in [&mut native,&mut legacy]{
  rt.apply_changes(a,&[AccountChange::Date{name:"review".into(),from:d(2),value:d(8)}],&[]).unwrap();
  rt.advance(a,d(5)).unwrap();
  println!("bonus dates {:?}",rt.take_postings(a).iter().map(|t|t.value_date).collect::<Vec<_>>());
 }
 assert_eq!(native.positions(),&[dec!(20)]);
 assert_eq!(legacy.positions(),native.positions());
}
