//! Regression tests for the 0.4.0 independent review (review-0.4.0/FINDINGS.md).
//!
//! TR-001: a frozen type posted by both a scheduled transaction and the instalment in different
//! day phases was reposted twice on a back-dated re-run, silently doubling the frozen debit.
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn d(y: i16, m: i8, dd: i8) -> Date {
    Date::new(y, m, dd).unwrap()
}

/// A one-instalment loan: a scheduled debit of 7 and the instalment (fixed at 5) on Jan 2, both
/// frozen. `same_type` puts both on `repay`; otherwise the scheduled debit uses `fee`.
fn product(scheduled: Timing, instalment: Timing, same_type: bool) -> AccountType {
    let mut p = AccountType::new("frozen_phase");
    p.max_back_value_days = 5;
    p.add_position_type("principal");
    p.add_position_type("independent");
    p.add_date_type("maturity");
    p.add_transaction_type("repay", false)
        .debit("principal")
        .frozen();
    p.add_transaction_type("fee", false)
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
    let ty = if same_type { "repay" } else { "fee" };
    p.add_scheduled_transaction("charge", "repay", scheduled, ty, "7");
    p.add_instalment_type(InstalmentType {
        timing: instalment,
        schedule: "repay".into(),
        transaction_type: "repay".into(),
        solve_for_zero: "principal".into(),
        solve_for_date: "maturity".into(),
    });
    p
}

/// Opens, fixes the instalment, advances past Jan 2, then back-values an unrelated credit.
/// Returns (principal after the re-run, principal implied by the stored postings, postings
/// returned by the re-run).
fn replay_unrelated_credit(rt: &AccountTypeRuntime) -> (Decimal, Decimal, Vec<Transaction>) {
    let due = d(2027, 1, 2);
    let mut live = rt
        .open_live(OpenParams::new(d(2027, 1, 1)).with_date("maturity", due))
        .unwrap();
    rt.fix_instalment(&mut live, due, dec!(5)).unwrap();
    rt.advance(&mut live, d(2027, 1, 3)).unwrap();
    let history = rt.take_postings(&mut live).unwrap();
    let ledger: Decimal = -history.iter().map(|t| t.amount).sum::<Decimal>();
    let note = ExternalTransaction {
        transaction_type: "note".into(),
        amount: dec!(1),
        value_date: due,
        detail: None,
    };
    assert_eq!(
        rt.post_back_valued(&mut live, &note, &history).unwrap(),
        PostOutcome::Posted
    );
    let returned = rt.take_postings(&mut live).unwrap();
    (rt.position(&live, "principal").unwrap(), ledger, returned)
}

#[test]
fn tr001_frozen_type_shared_by_schedule_and_instalment_across_phases_is_refused() {
    use Timing::*;
    for (scheduled, instalment) in [(StartOfDay, EndOfDay), (EndOfDay, StartOfDay)] {
        let e = AccountTypeRuntime::new(product(scheduled, instalment, true))
            .err()
            .unwrap_or_else(|| panic!("{scheduled:?}/{instalment:?} must be refused"));
        assert!(matches!(e, Error::InvalidProduct(_)), "{e:?}");
        assert!(
            e.message().contains("frozen type 'repay'"),
            "{}",
            e.message()
        );
    }
}

#[test]
fn tr001_accepted_frozen_shapes_keep_principal_on_unrelated_replay() {
    use Timing::*;
    for (scheduled, instalment, same_type) in [
        (StartOfDay, StartOfDay, true),
        (EndOfDay, EndOfDay, true),
        (StartOfDay, EndOfDay, false),
        (EndOfDay, StartOfDay, false),
    ] {
        let rt = AccountTypeRuntime::new(product(scheduled, instalment, same_type)).unwrap();
        let (after, ledger, returned) = replay_unrelated_credit(&rt);
        let case = format!("{scheduled:?}/{instalment:?} same_type={same_type}");
        assert_eq!(ledger, dec!(-12), "{case}");
        assert_eq!(
            after, ledger,
            "{case}: principal must match stored postings"
        );
        assert_eq!(returned.len(), 1, "{case}: only the unrelated credit");
        assert_eq!(
            rt.product()
                .transaction_type_name(returned[0].transaction_type),
            Some("note"),
            "{case}"
        );
    }
}

#[test]
fn tr001_account_rule_cannot_add_the_cross_phase_shape() {
    let rt = AccountTypeRuntime::new(product(Timing::EndOfDay, Timing::EndOfDay, false)).unwrap();
    let rule = AccountRule {
        id: "extra_repay".into(),
        effective_from: d(2027, 1, 2),
        effective_to: None,
        recorded_on: d(2027, 1, 1),
        action: RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
            name: "extra_repay".into(),
            schedule: "repay".into(),
            timing: Timing::StartOfDay,
            transaction_type: "repay".into(),
            amount_expression: "1".into(),
        })),
    };
    let e = rt.check_rules(&[rule], &[]).unwrap_err();
    assert!(matches!(e, Error::InvalidRule(_)), "{e:?}");
    assert!(
        e.message().contains("frozen type 'repay'"),
        "{}",
        e.message()
    );
}
