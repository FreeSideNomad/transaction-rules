//! Functional scenarios: a live loan run from disbursement to payoff, with its future instalments
//! re-calculated after a prepayment, a forward rate change, a back-dated rate change and a payment
//! holiday. Throughout, every posted instalment is the amount its slot held when it fell due, no
//! instalment on or before the business date ever changes, each re-solve repays the loan exactly by
//! maturity from that day's positions, and the stored postings reconcile with the positions.
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use std::collections::BTreeMap;
use transaction_rules::*;

fn d(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).unwrap()
}

const START: (i16, i8, i8) = (2027, 1, 15);
const MATURITY: (i16, i8, i8) = (2030, 1, 15);

/// A personal loan priced off a value-dated `rate` property: daily accrual, monthly end-of-day
/// capitalisation and an end-of-day instalment solved to clear `principal` on `maturity`.
fn runtime() -> AccountTypeRuntime {
    let mut p = AccountType::new("live_loan");
    p.add_position_type("principal");
    p.add_position_type("accrued");
    p.add_property_type("advance");
    p.add_property_type("rate");
    p.add_date_type("maturity");
    p.add_transaction_type("disburse", false)
        .credit("principal");
    p.add_transaction_type("accrual", true).credit("accrued");
    p.add_transaction_type("cap", false)
        .credit("principal")
        .debit("accrued");
    p.add_transaction_type("repay", false).debit("principal");
    p.add_transaction_type("prepay", false).debit("principal");
    p.add_schedule_type(
        ScheduleType::new(
            "init",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.start_date",
        )
        .with_end_date("account.start_date"),
    );
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "monthly",
            Frequency::Monthly,
            EndType::EndDate,
            "1",
            "account.start_date + months(1)",
        )
        .with_end_date("account.maturity"),
    );
    p.add_scheduled_transaction(
        "disburse",
        "init",
        Timing::StartOfDay,
        "disburse",
        "account.advance",
    );
    p.add_scheduled_transaction(
        "accrual",
        "daily",
        Timing::EndOfDay,
        "accrual",
        "account.principal * account.rate / 365",
    );
    p.add_scheduled_transaction("cap", "monthly", Timing::EndOfDay, "cap", "account.accrued");
    p.add_instalment_type(InstalmentType {
        timing: Timing::EndOfDay,
        schedule: "monthly".into(),
        transaction_type: "repay".into(),
        solve_for_zero: "principal".into(),
        solve_for_date: "maturity".into(),
    });
    p.max_back_value_days = 40;
    AccountTypeRuntime::new(p).unwrap()
}

fn params() -> OpenParams {
    let (y, m, day) = START;
    let (my, mm, mday) = MATURITY;
    OpenParams::new(d(y, m, day))
        .with_property("advance", dec!(24_000))
        .with_property("rate", PropertyValue::dated([(d(y, m, day), dec!(0.08))]))
        .with_date("maturity", d(my, mm, mday))
}

/// The application side of a live account: the ledger of every posting taken, and what each
/// instalment slot held whenever the account was looked at.
struct Ledger {
    postings: Vec<Transaction>,
    seen: Vec<(Date, Vec<(Date, Decimal)>)>,
}

impl Ledger {
    fn take(&mut self, rt: &AccountTypeRuntime, acc: &mut LiveAccount) -> Vec<Transaction> {
        let taken = rt.take_postings(acc).unwrap();
        self.postings.extend(taken.iter().cloned());
        taken
    }

    /// Postings with a value date on or after `from`, as `post_back_valued` and a back-dated
    /// `apply_changes` expect.
    fn since(&self, from: Date) -> Vec<Transaction> {
        self.postings
            .iter()
            .filter(|t| t.value_date >= from)
            .cloned()
            .collect()
    }

    /// Record the slots, and check that none on or before an earlier business date has changed.
    fn observe(&mut self, rt: &AccountTypeRuntime, acc: &LiveAccount) {
        let now = rt.instalments(acc);
        let by_date: BTreeMap<Date, Decimal> = now.iter().copied().collect();
        for (business_date, earlier) in &self.seen {
            for (date, amount) in earlier.iter().filter(|(date, _)| date <= business_date) {
                assert_eq!(
                    by_date.get(date),
                    Some(amount),
                    "instalment on {date}, history since {business_date}, changed"
                );
            }
        }
        self.seen.push((acc.business_date(), now));
    }

    fn amounts(&self, rt: &AccountTypeRuntime, name: &str) -> BTreeMap<Date, Decimal> {
        let mut m = BTreeMap::new();
        for t in &self.postings {
            if rt.product().transaction_type_name(t.transaction_type) == Some(name) {
                *m.entry(t.value_date).or_insert(Decimal::ZERO) += t.amount;
            }
        }
        m
    }
}

/// The solve holds from today: a projection from today's positions ends past the cutoff at exactly
/// the balance the solve reported (zero when the last payment is adjusted, else a few cents
/// overpaid at most).
fn assert_repays(rt: &AccountTypeRuntime, acc: &LiveAccount, solved: &Solved) {
    let cutoff = rt.payment_cutoff(acc).unwrap().unwrap();
    let end = {
        let mut p = rt.projection(acc).unwrap();
        rt.forecast(&mut p, cutoff.tomorrow().unwrap()).unwrap();
        p
    };
    assert_eq!(rt.position(&end, "principal").unwrap(), solved.balance);
    assert!(solved.balance <= dec!(0) && solved.balance > dec!(-1));
}

fn amount_on(rt: &AccountTypeRuntime, acc: &LiveAccount, date: Date) -> Decimal {
    rt.instalments(acc)
        .into_iter()
        .find(|(d, _)| *d == date)
        .unwrap_or_else(|| panic!("no instalment on {date}"))
        .1
}

#[test]
fn a_live_loan_recalculates_its_future_instalments_through_its_life() {
    let rt = runtime();
    let mut acc = rt.open_live(params()).unwrap();
    let mut ledger = Ledger {
        postings: Vec::new(),
        seen: Vec::new(),
    };
    ledger.take(&rt, &mut acc);

    // 1. Disbursement day: solve the 36 instalments from the opening positions.
    let p0 = rt.calculate_payment(&mut acc, true).unwrap();
    assert_eq!(rt.instalments(&acc).len(), 36);
    assert_repays(&rt, &acc, &p0);
    ledger.observe(&rt, &acc);

    // 2. Day-ends to 1 July post the five instalments from February to June at p0.
    rt.advance(&mut acc, d(2027, 7, 1)).unwrap();
    ledger.take(&rt, &mut acc);
    ledger.observe(&rt, &acc);
    let repaid = ledger.amounts(&rt, "repay");
    assert_eq!(repaid.len(), 5);
    assert!(repaid.values().all(|a| *a == p0.payment));

    // 3. A 2,000 prepayment today lowers the 31 instalments still to come.
    let prepay = ExternalTransaction {
        transaction_type: "prepay".into(),
        amount: dec!(2_000),
        value_date: d(2027, 7, 1),
        detail: None,
    };
    assert_eq!(rt.post(&mut acc, &prepay).unwrap(), PostOutcome::Posted);
    ledger.take(&rt, &mut acc);
    let p1 = rt.calculate_payment(&mut acc, true).unwrap();
    assert!(p1.payment < p0.payment);
    assert_eq!(amount_on(&rt, &acc, d(2027, 6, 15)), p0.payment);
    assert_eq!(amount_on(&rt, &acc, d(2027, 7, 15)), p1.payment);
    assert_repays(&rt, &acc, &p1);
    ledger.observe(&rt, &acc);

    // 4. A rate rise to 12 % from 1 September, agreed today: apply_changes re-solves from then.
    // The July and August instalments, after today but before the change, keep p1.
    let up = rt
        .apply_changes(
            &mut acc,
            &[AccountChange::Property {
                name: "rate".into(),
                from: d(2027, 9, 1),
                value: dec!(0.12),
            }],
            &[],
        )
        .unwrap()
        .solved
        .unwrap();
    assert!(up.payment > p1.payment);
    assert_eq!(amount_on(&rt, &acc, d(2027, 8, 15)), p1.payment);
    assert_eq!(amount_on(&rt, &acc, d(2027, 9, 15)), up.payment);
    assert_repays(&rt, &acc, &up);
    ledger.observe(&rt, &acc);

    // 5. Advance past the 15 October instalment, then learn the rate actually fell to 6 % from
    // 1 October: a back-dated change. The re-run reposts the 15 October instalment as it was,
    // adjusts the accrued and capitalised interest, and re-solves only the instalments after today.
    rt.advance(&mut acc, d(2027, 10, 20)).unwrap();
    ledger.take(&rt, &mut acc);
    ledger.observe(&rt, &acc);
    let history = ledger.since(d(2027, 10, 1));
    let down = rt
        .apply_changes(
            &mut acc,
            &[AccountChange::Property {
                name: "rate".into(),
                from: d(2027, 10, 1),
                value: dec!(0.06),
            }],
            &history,
        )
        .unwrap()
        .solved
        .unwrap();
    assert!(down.payment < up.payment);
    let adjustments = ledger.take(&rt, &mut acc);
    assert!(!adjustments.is_empty());
    assert!(adjustments.iter().all(|t| t.adjustment));
    let adjusted: Vec<&str> = adjustments
        .iter()
        .map(|t| {
            rt.product()
                .transaction_type_name(t.transaction_type)
                .unwrap()
        })
        .collect();
    // Interest is recomputed; the instalment already paid is not.
    assert!(adjusted.contains(&"cap") && adjusted.contains(&"accrual"));
    assert!(!adjusted.contains(&"repay"), "{adjusted:?}");
    assert_eq!(amount_on(&rt, &acc, d(2027, 10, 15)), up.payment);
    assert_eq!(amount_on(&rt, &acc, d(2027, 11, 15)), down.payment);
    assert_repays(&rt, &acc, &down);
    ledger.observe(&rt, &acc);

    // 6. A payment holiday over December and January: the slots in it go, the rest rise.
    let holiday = AccountRule {
        id: "holiday".into(),
        effective_from: d(2027, 12, 1),
        effective_to: Some(d(2028, 2, 1)),
        recorded_on: d(2027, 10, 20),
        action: RuleAction::Suppress {
            kind: RuleKind::Schedule,
            name: "monthly".into(),
        },
    };
    let skip = rt
        .apply_changes(&mut acc, &[AccountChange::Attach(holiday)], &[])
        .unwrap()
        .solved
        .unwrap();
    assert!(skip.payment > down.payment);
    let slots = rt.instalments(&acc);
    assert!(
        !slots
            .iter()
            .any(|(date, _)| *date >= d(2027, 12, 1) && *date < d(2028, 2, 1))
    );
    assert_eq!(slots.len(), 34);
    // The batch takes effect on 1 December: November keeps its amount, February onward rises.
    assert_eq!(amount_on(&rt, &acc, d(2027, 11, 15)), down.payment);
    assert_eq!(amount_on(&rt, &acc, d(2028, 2, 15)), skip.payment);
    assert_repays(&rt, &acc, &skip);
    ledger.observe(&rt, &acc);

    // 7. Save and load the account midway; the slots and their history survive.
    rt.advance(&mut acc, d(2028, 6, 1)).unwrap();
    ledger.take(&rt, &mut acc);
    let json = serde_json::to_string(&rt.save_state(&acc).unwrap()).unwrap();
    let mut acc = rt.load_state(serde_json::from_str(&json).unwrap()).unwrap();
    ledger.observe(&rt, &acc);
    // The re-solves by apply_changes overpay by a few cents; settle the last payment exactly.
    assert_eq!(
        rt.calculate_payment(&mut acc, false).unwrap().payment,
        skip.payment
    );
    let exact = rt.calculate_payment(&mut acc, true).unwrap();
    assert_eq!(exact.balance, dec!(0));
    assert_eq!(exact.payment, skip.payment);
    assert_repays(&rt, &acc, &exact);
    ledger.observe(&rt, &acc);

    // 8. Day-ends through the maturity pay the loan off exactly.
    rt.advance(&mut acc, d(2030, 1, 16)).unwrap();
    ledger.take(&rt, &mut acc);
    ledger.observe(&rt, &acc);
    assert_eq!(rt.position(&acc, "principal").unwrap(), dec!(0));

    // Every instalment posted is the amount its slot holds, and each slot was posted once.
    let slots: BTreeMap<Date, Decimal> = rt.instalments(&acc).into_iter().collect();
    assert_eq!(ledger.amounts(&rt, "repay"), slots);
    let changes = [
        p0.payment,
        p1.payment,
        up.payment,
        down.payment,
        skip.payment,
    ];
    assert!(slots.values().take(33).all(|a| changes.contains(a)));
    assert_eq!(slots.values().last(), Some(&exact.last_payment));

    // The ledger reconciles with the principal: disbursed + capitalised − repaid − prepaid.
    let total = |name| -> Decimal { ledger.amounts(&rt, name).values().copied().sum() };
    assert_eq!(
        total("disburse") + total("cap") - total("repay") - total("prepay"),
        rt.position(&acc, "principal").unwrap()
    );
}

/// The same loan solved on day one and never touched again posts exactly what a forecast account
/// with the same terms projects, day by day.
#[test]
fn an_untouched_live_loan_follows_its_forecast() {
    let rt = runtime();
    let mut live = rt.open_live(params()).unwrap();
    let mut f = rt.open(params()).unwrap();
    assert_eq!(
        rt.calculate_payment(&mut live, true).unwrap(),
        rt.calculate_payment(&mut f, true).unwrap()
    );
    let mut day = live.business_date();
    let (my, mm, mday) = MATURITY;
    let end = d(my, mm, mday).tomorrow().unwrap();
    while day < end {
        day = day
            .checked_add(jiff::Span::new().days(30))
            .unwrap()
            .min(end);
        rt.advance(&mut live, day).unwrap();
        rt.forecast(&mut f, day).unwrap();
        assert_eq!(live.positions(), f.positions(), "on {day}");
    }
    assert_eq!(rt.position(&live, "principal").unwrap(), dec!(0));
}

/// Recalculating from a later day gives the payment a forecast solve gets when it holds the
/// instalments already paid fixed and starts from the same positions.
#[test]
fn a_mid_life_recalculation_matches_a_forecast_solve_with_the_paid_instalments_fixed() {
    let rt = runtime();
    let mut live = rt.open_live(params()).unwrap();
    rt.calculate_payment(&mut live, false).unwrap();
    rt.advance(&mut live, d(2028, 3, 1)).unwrap();
    rt.take_postings(&mut live).unwrap();
    let solved = rt
        .calculate_payment_from(&mut live, d(2028, 3, 2), false)
        .unwrap();

    let mut f = rt.open(params()).unwrap();
    for (date, amount) in rt.instalments(&live) {
        if date < d(2028, 3, 1) {
            rt.fix_instalment(&mut f, date, amount).unwrap();
        }
    }
    let expected = rt
        .calculate_payment_from(&mut f, d(2028, 3, 2), false)
        .unwrap();
    assert_eq!(solved.payment, expected.payment);
    assert_eq!(rt.instalments(&live), rt.instalments(&f));
}
