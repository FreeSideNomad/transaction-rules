use transaction_rules::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
fn day(n:i8)->Date {Date::new(2028,2,n).unwrap()}
fn product(cap:usize)->AccountTypeRuntime{
 let mut p=AccountType::new("audit");
 p.max_back_value_days=20;
 p.add_position_type("balance");
 p.add_property_type("unit");
 p.add_transaction_type("credit",false).credit("balance");
 p.add_schedule_type(ScheduleType::new("daily",Frequency::Daily,EndType::NoEnd,"1","account.start_date"));
 p.add_scheduled_transaction("credit","daily",Timing::EndOfDay,"credit","account.unit");
 AccountTypeRuntime::builder(p).expression_cache_capacity(cap).build().unwrap()
}
fn check(rt:&AccountTypeRuntime,seed:usize){
 let x=(seed%5+1) as i8;
 let y=(seed/5%5+7) as i8;
 let v=(seed/25%12+1) as i8;
 let m=(seed/300%6+2) as i64;
 let unit=Decimal::from(seed%31+2);
 let rule=AccountRule{id:"boost".into(),effective_from:day(x),effective_to:Some(day(y)),recorded_on:day(1),
   action:RuleAction::Replace(RuleBody::ScheduledTransaction(ScheduledTransaction{
   name:"credit".into(),schedule:"daily".into(),timing:Timing::EndOfDay,transaction_type:"credit".into(),
   amount_expression:format!("account.unit * {m}")}))};
 let params=OpenParams::new(day(1)).with_property("unit",dec!(1));
 let mut a=rt.open_live(params.clone()).unwrap();
 let mut b=rt.open(params.clone().with_property("unit",PropertyValue::dated([(day(1),dec!(1)),(day(v),unit)])).with_rule(rule.clone())).unwrap();
 rt.advance(&mut a,day(15)).unwrap();
 let mut ledger=rt.take_postings(&mut a);
 // First apply a backdated property, then a retroactive rule, passing the complete relevant history each time.
 for (from,change) in [(v,AccountChange::Property{name:"unit".into(),from:day(v),value:unit}),(x,AccountChange::Attach(rule))]{
   let history=ledger.iter().filter(|t|t.value_date>=day(from)).cloned().collect::<Vec<_>>();
   rt.apply_changes(&mut a,&[change],&history).unwrap();
   ledger.extend(rt.take_postings(&mut a));
   let stored=serde_json::to_vec(&rt.save_state(&a).unwrap()).unwrap();
   a=rt.load_state(serde_json::from_slice(&stored).unwrap()).unwrap();
 }
 let mut total=Decimal::ZERO;
 for i in 1..=14{
    let expected=(if i>=v {unit}else{dec!(1)}) * if (x..y).contains(&i){Decimal::from(m)}else{dec!(1)};
    let net:Decimal=ledger.iter().filter(|t|t.value_date==day(i)).map(|t|t.amount).sum();
    assert_eq!(net,expected,"case {seed} day {i}");
    total+=expected;
 }
 rt.forecast(&mut b,day(15)).unwrap();
 assert_eq!(a.positions(),&[total],"case {seed}");
 assert_eq!(b.positions(),&[total],"case {seed}");
 let pending=rt.pending(&a).unwrap();
 let mut c=a.clone();
 rt.roll(&mut c,&pending).unwrap();
 rt.advance(&mut a,day(16)).unwrap();
 assert_eq!(c.positions(),a.positions());
 assert_eq!(a.positions(),&[total+unit]);
}
#[test]
fn independent_rule_arithmetic(){
 for cap in [0,2,100_000]{
  let rt=product(cap);
  std::thread::scope(|s| {
   for worker in 0..4 {
     let rt=&rt;
     s.spawn(move||for id in (worker..1800).step_by(4){check(rt,id);});
   }
  });
  println!("cache capacity {cap}: 1800 combinations passed on four threads");
 }
}
