// Use the same source on both tags. The common helper selects the release's own product builder.
mod common;
use common::deposit::*;
use transaction_rules::*;
use rust_decimal::Decimal;
use std::io::{BufWriter, Write};
#[test]
fn savings_replay() {
    let rt=runtime();
    let mut output=BufWriter::new(std::fs::File::create(std::env::var("REVIEW_OUT").unwrap()).unwrap());
    let mut rng=0x97e2b314a88u64;
    let mut next=|n:u64| { rng=rng.wrapping_mul(6364136223846793005).wrapping_add(1); (rng>>19)%n };
    let mut replayed=0;
    let mut rejected=0;
    let mut posted=0;
    for case in 0..1024 {
        let mut date=d(2027+(case%2) as i16, 1, 23);
        let mut a=opened(&rt,date);
        let mut ledger:Vec<Transaction>=Vec::new();
        for offset in 0..45 {
            let value=Decimal::new(1+next(800_000) as i64,2);
            let mut v=date;
            if offset>0 && next(4)==0 {
                for _ in 0..=next(10.min(offset)) { v=v.yesterday().unwrap(); }
            }
            let tx=if next(3)==0{withdrawal(value,v)} else {deposit(value,v)};
            let outcome=if v==date {rt.post(&mut a,&tx).unwrap()} else {
                let h=ledger.iter().filter(|t|t.value_date>=v).cloned().collect::<Vec<_>>();
                replayed+=1;
                rt.post_back_valued(&mut a,&tx,&h).unwrap()
            };
            match outcome {PostOutcome::Posted=>posted+=1,PostOutcome::Rejected{..}=>rejected+=1,_=>unreachable!()}
            ledger.extend(rt.take_postings(&mut a));
            let mut via_pending=a.clone();
            let pending=rt.pending(&via_pending).unwrap();
            rt.roll(&mut via_pending,&pending).unwrap();
            date=date.tomorrow().unwrap();
            rt.advance(&mut a,date).unwrap();
            let today=rt.take_postings(&mut a);
            assert_eq!(rt.take_postings(&mut via_pending),today,"case {case}, day {date}");
            ledger.extend(today);
            let state=rt.save_state(&a).unwrap();
            assert_eq!(rt.save_state(&via_pending).unwrap(),state,"case {case}, day {date}");
            if offset%7==0 {
                a=rt.load_state(serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap()).unwrap();
                assert_eq!(rt.save_state(&a).unwrap(),state);
            }
        }
        let state=rt.save_state(&a).unwrap();
        serde_json::to_writer(&mut output,&(case,state.positions,state.snapshots,state.next_sequence,ledger)).unwrap();
        writeln!(output).unwrap();
    }
    output.flush().unwrap();
    println!("1024 x 45 days, {posted} posted, {rejected} rejected, {replayed} backdated attempts");
}
