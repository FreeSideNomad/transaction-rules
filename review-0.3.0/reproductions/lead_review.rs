// Characterization tests. A passing test with a defect ID confirms the discrepancy on 1d73886.
use transaction_rules::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
fn day(d:i8)->Date { Date::new(2027,1,d).unwrap() }
fn deposit(amount: Decimal, d:i8)->ExternalTransaction {
 ExternalTransaction{transaction_type:"deposit".into(),amount,value_date:day(d)}
}
struct Count;
impl Namespace<AccountCore> for Count {
 fn root(&self)->&str{"ext"}
 fn field(&self,path:&[&str])->Option<safe_expr::Reader<AccountCore>> {
   if path!=["count"] {return None}
   Some(std::sync::Arc::new(|acc:&AccountCore| Ok(safe_expr::Value::Num(Decimal::from(acc.transactions().len())))))
 }
}
fn runtime(formula:&str)->AccountTypeRuntime{
 let mut p=AccountType::new("bonus");
 p.add_position_type("balance");
 p.add_date_type("due");
 p.max_back_value_days=5;
 p.add_transaction_type("deposit",true).credit("balance");
 p.add_transaction_type("bonus",false).credit("balance");
 p.add_schedule_type(ScheduleType::new("daily",Frequency::Daily,EndType::NoEnd,"1","account.due"));
 p.add_scheduled_transaction("add_bonus","daily",Timing::EndOfDay,"bonus",formula);
 AccountTypeRuntime::builder(p).namespace(Count).build().unwrap()
}
#[test]
fn drain_after_pending(){
 let rt=runtime("ext.count * 10");
 let mut a=rt.open_live(OpenParams::new(day(1))).unwrap();
 assert_eq!(rt.post(&mut a,&deposit(dec!(100),1)).unwrap(),PostOutcome::Posted);
 let pending=rt.pending(&a).unwrap();
 let mut same=a.clone();
 rt.roll(&mut same,&pending).unwrap();
 rt.take_postings(&mut a);
 let mut direct=a.clone();
 rt.advance(&mut direct,day(2)).unwrap();
 let fresh=rt.pending(&a).unwrap();
 assert_eq!(fresh.positions,direct.positions());
 rt.roll(&mut a,&pending).unwrap();
 assert_eq!(direct.positions(),&[dec!(100)]);
 assert_eq!(a.positions(),&[dec!(110)]);
 assert_eq!(same.positions(),a.positions());
 println!("roll after draining = {:?}, fresh pending/advance = {:?}",a.positions(),direct.positions());
}
#[test]
fn plain_date_pending(){
 let rt=runtime("10");
 let a=rt.open_live(OpenParams::new(day(1)).with_date("due",day(1))).unwrap();
 let mut b=rt.open_live(OpenParams::new(day(1)).with_date("due",day(2))).unwrap();
 let mut direct=b.clone();
 rt.advance(&mut direct,day(2)).unwrap();
 let pending=rt.pending(&a).unwrap();
 assert_eq!(pending.terms_hash,rt.pending(&b).unwrap().terms_hash);
 rt.roll(&mut b,&pending).unwrap();
 assert_eq!(b.positions(),&[dec!(10)]);
 assert_eq!(direct.positions(),&[dec!(0)]);
 println!("different due dates, roll = {:?}, direct = {:?}",b.positions(),direct.positions());
}
#[test]
fn same_day_value_difference_overflow(){
 let rt=runtime("10");
 let mut a=rt.open_live(OpenParams::new(day(1))).unwrap();
 rt.post(&mut a,&deposit(Decimal::MAX,1)).unwrap();
 let mut b=rt.open_live(OpenParams::new(day(1))).unwrap();
 rt.post(&mut b,&deposit(dec!(-1),1)).unwrap();
 let orig=rt.take_postings(&mut a);
 let new=rt.take_postings(&mut b);
 let product=rt.product().clone();
 assert!(std::panic::catch_unwind(move||valuation_difference(&product,&orig,&new)).is_err());
}
fn positions_product(reverse:bool)->AccountTypeRuntime {
 let mut p=AccountType::new("savings");
 let names=if reverse { ["fees","balance"] } else { ["balance","fees"] };
 for n in names { p.add_position_type(n); }
 p.add_transaction_type("deposit",true).credit("balance");
 AccountTypeRuntime::new(p).unwrap()
}
#[test]
fn reordered_positions_have_the_wrong_meaning_after_reopen(){
 let rt=positions_product(false);
 let rt2=positions_product(true);
 let mut a=rt.open_live(OpenParams::new(day(1))).unwrap();
 rt.post(&mut a,&deposit(dec!(100),1)).unwrap();
 rt.take_postings(&mut a);
 let state=rt.save_state(&a).unwrap();
 assert!(rt2.load_state(state).is_err());
 let raw=serde_json::to_string(&a).unwrap();
 let b=rt2.reopen_live(serde_json::from_str(&raw).unwrap()).unwrap();
 assert_eq!(rt2.position(&b,"balance").unwrap(),dec!(0));
 assert_eq!(rt2.position(&b,"fees").unwrap(),dec!(100));
 println!("live before [balance 100, fees 0], directly reopened [balance 0, fees 100]");
 let mut f=rt.open(OpenParams::new(day(1))).unwrap();
 rt.forecast_with_external(&mut f,day(1),&group_by_date(vec![deposit(dec!(100),1)])).unwrap();
 let raw=serde_json::to_string(&f).unwrap();
 let g=rt2.reopen(serde_json::from_str(&raw).unwrap()).unwrap();
 assert_eq!(rt2.position(&g,"balance").unwrap(),dec!(0));
 assert_eq!(rt2.position(&g,"fees").unwrap(),dec!(100));
}
#[test]
fn other_runtime_can_drain_postings(){
 let rt=runtime("10");
 let other=positions_product(true);
 let mut a=rt.open_live(OpenParams::new(day(1))).unwrap();
 rt.post(&mut a,&deposit(dec!(100),1)).unwrap();
 assert!(other.position(&a,"balance").is_err());
 assert_eq!(other.take_postings(&mut a).len(),1);
 assert!(rt.take_postings(&mut a).is_empty());
}
