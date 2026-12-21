mod common;
use common::deposit::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn key(t: &Transaction) -> (Date, u16, Decimal, bool) {
    (
        t.value_date,
        t.transaction_type,
        t.amount,
        t.system_generated,
    )
}

#[test]
fn live_forecast_projection_align_across_month_end() {
    let rt = runtime();
    let start = d(2027, 1, 30);
    let cut = d(2027, 1, 31);
    let end = d(2027, 2, 2);
    let first = deposit(dec!(12000), start);
    let second = withdrawal(dec!(300), d(2027, 2, 1));
    let mut live = opened(&rt, start);
    assert_eq!(rt.post(&mut live, &first).unwrap(), PostOutcome::Posted);
    let before_reject = serde_json::to_value(&live).unwrap();
    let bad = withdrawal(dec!(13000), start);
    assert!(matches!(
        rt.post(&mut live, &bad).unwrap(),
        PostOutcome::Rejected { .. }
    ));
    assert_eq!(serde_json::to_value(&live).unwrap(), before_reject);
    assert_eq!(
        rt.post(&mut live, &deposit(dec!(1), start)).unwrap(),
        PostOutcome::Posted
    );
    rt.advance(&mut live, cut).unwrap();
    let prefix = rt.take_postings(&mut live).unwrap();
    let mut projection = rt.projection(&live).unwrap();
    let mut forecast = rt.open(OpenParams::new(start)).unwrap();
    let full = group_by_date(vec![first, deposit(dec!(1), start), second.clone()]);
    let suffix = group_by_date(vec![second.clone()]);
    let mut tail = Vec::new();
    for date in [d(2027, 2, 1), end] {
        rt.advance(&mut live, date).unwrap();
        if date == second.value_date {
            assert_eq!(rt.post(&mut live, &second).unwrap(), PostOutcome::Posted);
        }
        tail.extend(rt.take_postings(&mut live).unwrap());
    }
    rt.forecast_with_external(&mut forecast, end, &full)
        .unwrap();
    rt.forecast_with_external(&mut projection, end, &suffix)
        .unwrap();
    let visible = |t: &&Transaction| {
        !rt.product().transaction_types[usize::from(t.transaction_type)].internal
    };
    assert_eq!(
        forecast
            .transactions()
            .iter()
            .filter(visible)
            .map(key)
            .collect::<Vec<_>>(),
        prefix.iter().chain(&tail).map(key).collect::<Vec<_>>()
    );
    assert_eq!(
        projection
            .transactions()
            .iter()
            .filter(visible)
            .map(key)
            .collect::<Vec<_>>(),
        tail.iter().map(key).collect::<Vec<_>>()
    );
    assert_eq!(forecast.positions(), live.positions());
    assert_eq!(projection.positions(), live.positions());
    println!(
        "month-end positions: {:?}; prefix {}, tail {}",
        live.positions(),
        prefix.len(),
        tail.len()
    );
}

#[test]
fn identical_external_commands_are_two_postings_and_invalidate_pending() {
    let rt = runtime();
    let start = d(2027, 1, 30);
    let mut live = opened(&rt, start);
    let tx = deposit(dec!(10), start);
    assert_eq!(rt.post(&mut live, &tx).unwrap(), PostOutcome::Posted);
    let stale = rt.pending(&live).unwrap();
    assert_eq!(rt.post(&mut live, &tx).unwrap(), PostOutcome::Posted);
    let before = serde_json::to_value(&live).unwrap();
    assert!(matches!(
        rt.roll(&mut live, &stale),
        Err(Error::StalePending {
            reason: PendingStaleReason::AccountChanged,
            ..
        })
    ));
    assert_eq!(serde_json::to_value(&live).unwrap(), before);
    let ts = rt.take_postings(&mut live).unwrap();
    assert_eq!(rt.position(&live, "balance").unwrap(), dec!(20));
    assert_eq!(
        ts.iter().map(|t| t.sequence).collect::<Vec<_>>(),
        vec![0, 1]
    );
    let fresh = rt.pending(&live).unwrap();
    rt.roll(&mut live, &fresh).unwrap();
    println!(
        "identical inputs add 20, sequence 0 and 1; stale roll rejected, fresh roll open {}",
        live.open_day()
    );
}

#[test]
fn frozen_replay_preserves_one_posting_per_original_across_phases() {
    let start = d(2027, 1, 1);
    let due = d(2027, 1, 2);
    let open = d(2027, 1, 3);
    let mut p = AccountType::new("frozen_phase");
    p.max_back_value_days = 5;
    p.add_position_type("principal");
    p.add_position_type("independent");
    p.add_date_type("maturity");
    p.add_transaction_type("repay", false)
        .debit("principal")
        .frozen();
    p.add_transaction_type("note", false).credit("independent");
    p.add_schedule_type(
        ScheduleType::new(
            "repay",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.start_date + days(1)",
        )
        .with_end_date("account.maturity"),
    );
    p.add_scheduled_transaction("charge", "repay", Timing::StartOfDay, "repay", "7");
    p.add_instalment_type(InstalmentType {
        timing: Timing::EndOfDay,
        schedule: "repay".into(),
        transaction_type: "repay".into(),
        solve_for_zero_position: "principal".into(),
        solve_for_date: "maturity".into(),
    });
    let rt = AccountTypeRuntime::new(p).unwrap();
    let mut live = rt
        .open_live(OpenParams::new(start).with_date("maturity", due))
        .unwrap();
    rt.fix_instalment(&mut live, due, dec!(5)).unwrap();
    rt.advance(&mut live, open).unwrap();
    let history = rt.take_postings(&mut live).unwrap();
    assert_eq!(
        history.iter().map(|t| t.amount).collect::<Vec<_>>(),
        vec![dec!(7), dec!(5)]
    );
    let original = rt.position(&live, "principal").unwrap();
    assert_eq!(original, dec!(-12));
    let note = ExternalTransaction {
        transaction_type: "note".into(),
        amount: dec!(1),
        value_date: due,
    };
    assert_eq!(
        rt.post_back_valued(&mut live, &note, &history).unwrap(),
        PostOutcome::Posted
    );
    let postings = rt.take_postings(&mut live).unwrap();
    let replayed = rt.position(&live, "principal").unwrap();
    println!(
        "complete history [7, 5], principal before {original}, after {replayed}, returned {:?}",
        postings.iter().map(key).collect::<Vec<_>>()
    );
    assert_eq!(rt.position(&live, "independent").unwrap(), dec!(1));
    assert_eq!(postings.len(), 1);
    assert_eq!(
        replayed, original,
        "an independent posting must not apply closed amounts twice"
    );
}
