// Verifier A: bound the scope of LIVE-001 by varying phases and types.
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn d(y: i16, m: i8, dd: i8) -> Date { Date::new(y, m, dd).unwrap() }

fn run(sched: Timing, inst: Timing, same_type: bool) -> (Decimal, Decimal, usize) {
    let start = d(2027, 1, 1);
    let due = d(2027, 1, 2);
    let open = d(2027, 1, 3);
    let mut p = AccountType::new("frozen_phase_variant");
    p.max_back_value_days = 5;
    p.add_position_type("principal");
    p.add_position_type("independent");
    p.add_date_type("maturity");
    p.add_transaction_type("repay", false).debit("principal").frozen();
    p.add_transaction_type("fee", false).debit("principal").frozen();
    p.add_transaction_type("note", false).credit("independent");
    p.add_schedule_type(
        ScheduleType::new("repay", Frequency::Daily, EndType::EndDate, "1", "account.start_date + days(1)")
            .with_end_date("account.maturity"),
    );
    let sched_type = if same_type { "repay" } else { "fee" };
    p.add_scheduled_transaction("charge", "repay", sched, sched_type, "7");
    p.add_instalment_type(InstalmentType {
        timing: inst,
        schedule: "repay".into(),
        transaction_type: "repay".into(),
        solve_for_zero_position: "principal".into(),
        solve_for_date: "maturity".into(),
    });
    let rt = AccountTypeRuntime::new(p).unwrap();
    let mut live = rt.open_live(OpenParams::new(start).with_date("maturity", due)).unwrap();
    rt.fix_instalment(&mut live, due, dec!(5)).unwrap();
    rt.advance(&mut live, open).unwrap();
    let history = rt.take_postings(&mut live).unwrap();
    let stored: Decimal = history.iter().map(|t| t.amount).sum();
    let note = ExternalTransaction { transaction_type: "note".into(), amount: dec!(1), value_date: due };
    assert_eq!(rt.post_back_valued(&mut live, &note, &history).unwrap(), PostOutcome::Posted);
    let returned = rt.take_postings(&mut live).unwrap();
    (rt.position(&live, "principal").unwrap(), -stored, returned.len())
}

#[test]
fn variants() {
    use Timing::*;
    for (s, i, same) in [
        (StartOfDay, EndOfDay, true),
        (EndOfDay, StartOfDay, true),
        (StartOfDay, StartOfDay, true),
        (EndOfDay, EndOfDay, true),
        (StartOfDay, EndOfDay, false),
        (EndOfDay, StartOfDay, false),
    ] {
        let (after, ledger, n) = run(s, i, same);
        println!("sched={s:?} inst={i:?} same_type={same}: ledger principal {ledger}, after replay {after}, returned {n}");
    }
}
