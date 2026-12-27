//! `reverse` takes an external posting out of a live account, without deleting anything.
mod common;
use common::deposit::{d, deposit_product};
use proptest::prelude::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use std::collections::BTreeMap;
use transaction_rules::jiff::Span;
use transaction_rules::*;

fn ext(name: &str, amount: Decimal, value_date: Date) -> ExternalTransaction {
    ExternalTransaction {
        transaction_type: name.into(),
        amount,
        value_date,
        detail: None,
    }
}

fn since(ts: &[Transaction], v: Date) -> Vec<Transaction> {
    ts.iter().filter(|t| t.value_date >= v).cloned().collect()
}

fn days(date: Date, n: i64) -> Date {
    date.checked_add(Span::new().days(n)).unwrap()
}

/// Savings at 0.01% a day, so 1,000.00 earns 0.10. A cheque costs a fee of 1%, and the fee a tax
/// of 10%. A card payment is frozen, and so is the fee of 2% it triggers.
fn savings() -> AccountType {
    let mut p = AccountType::new("savings");
    p.max_back_value_days = 10;
    for name in ["balance", "accrued", "fees"] {
        p.add_position_type(name);
    }
    p.add_transaction_type("cash", false).credit("balance");
    p.add_transaction_type("cheque", false).credit("balance");
    p.add_transaction_type("fee", false)
        .debit("balance")
        .credit("fees");
    p.add_transaction_type("tax", false).debit("balance");
    p.add_transaction_type("accrual", false).credit("accrued");
    p.add_transaction_type("card", false)
        .debit("balance")
        .frozen();
    p.add_transaction_type("card_fee", false)
        .debit("balance")
        .credit("fees")
        .frozen();
    p.add_trigger_transaction("cheque_fee", "cheque", "fee", "transaction.amount * 0.01");
    p.add_trigger_transaction("fee_tax", "fee", "tax", "transaction.amount * 0.1");
    p.add_trigger_transaction("card_fee", "card", "card_fee", "transaction.amount * 0.02");
    p.add_constraint("covered", "account.balance >= 0", "insufficient_funds");
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_scheduled_transaction(
        "accrual",
        "daily",
        Timing::EndOfDay,
        "accrual",
        "account.balance * 0.0001",
    );
    p
}

/// A live account and what its host stores. After every step it checks the rule that postings are
/// never deleted.
#[derive(Clone)]
struct Host<'a> {
    rt: &'a AccountTypeRuntime,
    acc: LiveAccount,
    stored: Vec<Transaction>,
    /// Everything issued so far, stored or not taken yet.
    issued: Vec<Transaction>,
    /// The business date after the last step.
    open: Date,
}

impl<'a> Host<'a> {
    fn new(rt: &'a AccountTypeRuntime, params: OpenParams) -> Self {
        let acc = rt.open_live(params).unwrap();
        let mut host = Self {
            rt,
            open: acc.business_date(),
            acc,
            stored: Vec::new(),
            issued: Vec::new(),
        };
        host.check();
        host
    }

    /// What was issued is still there, unchanged and in its place; sequences run on without a gap;
    /// what this step added was booked during it; and the postings add up to every position that no
    /// internal or setting type changes.
    fn check(&mut self) {
        let mut all = self.stored.clone();
        all.extend_from_slice(self.acc.transactions());
        assert!(all.len() >= self.issued.len(), "a posting is gone");
        let (old, new) = all.split_at(self.issued.len());
        assert_eq!(old, &self.issued[..]);
        for (n, t) in all.iter().enumerate() {
            assert_eq!(t.sequence, n as u64);
            assert!(t.value_date <= t.action_date, "{t:?}");
        }
        assert!(all.is_sorted_by_key(|t| t.action_date));
        for t in new {
            assert!((self.open..=self.acc.business_date()).contains(&t.action_date));
            if self.open < self.acc.business_date() {
                assert_eq!(t.value_date, t.action_date);
            }
        }
        self.open = self.acc.business_date();

        let p = self.rt.product();
        for (position, now) in p.positions.iter().zip(self.acc.positions()) {
            let hidden = p.transaction_types.iter().any(|ty| {
                let mut rules = ty.rules.iter().filter(|r| r.1 == *position);
                rules.any(|r| ty.internal || r.0 == Op::Set)
            });
            if hidden {
                continue;
            }
            let mut sum = Decimal::ZERO;
            for t in &all {
                let ty = &p.transaction_types[usize::from(t.transaction_type)];
                for (op, _) in ty.rules.iter().filter(|r| r.1 == *position) {
                    sum += if *op == Op::Credit {
                        t.amount
                    } else {
                        -t.amount
                    };
                }
            }
            assert_eq!(sum, *now, "{position}");
        }
        self.issued = all;
    }

    fn take(&mut self) {
        self.stored
            .extend(self.rt.take_postings(&mut self.acc).unwrap());
        self.check();
    }

    /// Post on the business date or before it. Returns the posting's sequence, if it is not rejected.
    fn post(&mut self, name: &str, amount: Decimal, on: Date) -> Option<u64> {
        let tx = ext(name, amount, on);
        let outcome = if on < self.acc.business_date() {
            self.take();
            let history = since(&self.stored, on);
            self.rt.post_back_valued(&mut self.acc, &tx, &history)
        } else {
            self.rt.post(&mut self.acc, &tx)
        }
        .unwrap();
        let sequence = self.issued.len() as u64;
        self.check();
        (outcome == PostOutcome::Posted).then_some(sequence)
    }

    /// Reverse a posting; it need not have been taken yet.
    fn reverse(&mut self, sequence: u64) -> Result<(), Error> {
        let on = self.issued[usize::try_from(sequence).unwrap()].value_date;
        if sequence < self.stored.len() as u64 {
            self.take();
        }
        let history = since(&self.stored, on);
        let result = self.rt.reverse(&mut self.acc, sequence, &history);
        self.check();
        result
    }

    fn advance(&mut self, to: Date) {
        self.rt.advance(&mut self.acc, to).unwrap();
        self.check();
    }

    fn change(&mut self, changes: &[AccountChange], from: Date) {
        self.take();
        let history = since(&self.stored, from);
        self.rt
            .apply_changes(&mut self.acc, changes, &history)
            .unwrap();
        self.check();
    }

    /// The saved account without its next sequence and what it issued, which show its mistakes.
    fn state(&mut self) -> serde_json::Value {
        self.take();
        let state = self.rt.save_state(&self.acc).unwrap();
        let mut json = serde_json::to_value(state).unwrap();
        for field in ["next_sequence", "issued"] {
            assert!(json.as_object_mut().unwrap().remove(field).is_some());
        }
        json
    }

    /// Issued amounts per value date and type, without those that cancel out.
    fn totals(&self) -> BTreeMap<(Date, u16), Decimal> {
        let mut totals: BTreeMap<_, Decimal> = BTreeMap::new();
        for t in &self.issued {
            *totals
                .entry((t.value_date, t.transaction_type))
                .or_default() += t.amount;
        }
        totals.retain(|_, sum| !sum.is_zero());
        totals
    }

    fn name(&self, t: &Transaction) -> &str {
        self.rt
            .product()
            .transaction_type_name(t.transaction_type)
            .unwrap()
    }

    fn position(&self, name: &str) -> Decimal {
        self.rt.position(&self.acc, name).unwrap()
    }
}

// ---- worked by hand ------------------------------------------------------------------------

/// 1,000.00 cash on 1 January, a cheque of 500.00 on 2 January (fee 5.00, tax 0.50, so 494.50),
/// business date 4 January, everything taken. The cheque's sequence is 2, after the cash and 1 accrual.
fn with_cheque(rt: &AccountTypeRuntime) -> Host<'_> {
    let mut host = Host::new(rt, OpenParams::new(d(2027, 1, 1)));
    host.post("cash", dec!(1000), d(2027, 1, 1));
    host.advance(d(2027, 1, 2));
    assert_eq!(host.post("cheque", dec!(500), d(2027, 1, 2)), Some(2));
    host.advance(d(2027, 1, 4));
    host.take();
    host
}

#[test]
fn a_returned_cheque_is_reversed_with_all_it_triggered() {
    let rt = AccountTypeRuntime::new(savings()).unwrap();
    let mut host = with_cheque(&rt);
    // 0.10, then twice 0.14945, each rounded to the cent
    assert_eq!(host.position("balance"), dec!(1494.50));
    assert_eq!(host.position("accrued"), dec!(0.40));

    host.reverse(2).unwrap();
    let returned = host.acc.transactions();
    let seen: Vec<_> = returned
        .iter()
        .map(|t| (t.value_date.day(), host.name(t), t.amount, t.reverses))
        .collect();
    assert_eq!(
        seen,
        [
            (2, "cheque", dec!(-500), Some(2)),
            (2, "fee", dec!(-5), Some(3)),
            (2, "tax", dec!(-0.5), Some(4)),
            // 1,000.00 earns 0.10
            (2, "accrual", dec!(-0.05), None),
            (3, "accrual", dec!(-0.05), None),
        ]
    );
    let first = returned[0].sequence;
    for (n, t) in returned.iter().enumerate() {
        assert!(t.adjustment && t.system_generated);
        assert_eq!(t.parent, (n > 0).then_some(first));
        assert_eq!(t.action_date, d(2027, 1, 4));
    }
    assert_eq!(returned[0].positions_after, [(0, dec!(1000))]);
    assert_eq!(host.position("balance"), dec!(1000));
    assert_eq!(host.position("accrued"), dec!(0.30));
    assert_eq!(host.position("fees"), dec!(0));
}

#[test]
fn a_posting_of_the_business_date_can_be_reversed_before_and_after_it_is_taken() {
    let rt = AccountTypeRuntime::new(savings()).unwrap();
    for taken in [false, true] {
        let mut host = with_cheque(&rt);
        let mut expected = host.acc.positions().to_vec();
        let sequence = host.post("cheque", dec!(200), d(2027, 1, 4)).unwrap();
        host.post("cash", dec!(7), d(2027, 1, 4)).unwrap();
        if taken {
            host.take();
        }
        let before = host.issued.len();
        host.reverse(sequence).unwrap();
        expected[0] += dec!(7);
        assert_eq!(host.acc.positions(), expected);
        let reversed: Vec<_> = host.issued[before..].iter().map(|t| t.reverses).collect();
        // the cheque, its fee and the tax
        assert_eq!(
            reversed,
            [Some(sequence), Some(sequence + 1), Some(sequence + 2)]
        );
    }
}

/// Such a reversal leaves the positions as they were, but a pending day-end is stale after it.
#[test]
fn a_posting_of_zero_can_be_reversed_once() {
    let rt = AccountTypeRuntime::new(savings()).unwrap();
    let mut host = with_cheque(&rt);
    let sequence = host.post("cash", dec!(0), d(2027, 1, 4)).unwrap();
    host.take();
    let pending = rt.pending(&host.acc).unwrap();
    host.reverse(sequence).unwrap();
    host.take();
    let reversal = host.stored.last().unwrap();
    assert_eq!(reversal.reverses, Some(sequence));
    assert_eq!(reversal.amount.to_string(), "0");
    assert!(matches!(
        rt.roll(&mut host.acc, &pending),
        Err(Error::StalePending { .. })
    ));
    let again = host.reverse(sequence).unwrap_err();
    assert!(again.message().contains("is already reversed"), "{again}");
}

/// An untaken back-valued posting and its adjustments belong to earlier days than the reversed one.
#[test]
fn untaken_postings_of_earlier_days_do_not_matter() {
    let rt = AccountTypeRuntime::new(savings()).unwrap();
    let mut host = with_cheque(&rt);
    host.post("cash", dec!(100), d(2027, 1, 3)).unwrap();
    let sequence = host.post("cash", dec!(9), d(2027, 1, 4)).unwrap();
    host.reverse(sequence).unwrap();
    assert_eq!(host.position("balance"), dec!(1594.50));
}

#[test]
fn a_frozen_posting_and_the_frozen_ones_it_triggered_are_reversed() {
    let rt = AccountTypeRuntime::new(savings()).unwrap();
    for reversed_on in [2, 4] {
        let mut host = Host::new(&rt, OpenParams::new(d(2027, 1, 1)));
        host.post("cash", dec!(1000), d(2027, 1, 1)).unwrap();
        host.advance(d(2027, 1, 2));
        let sequence = host.post("card", dec!(100), d(2027, 1, 2)).unwrap();
        host.advance(d(2027, 1, reversed_on));
        host.take();
        host.reverse(sequence).unwrap();
        assert_eq!(host.position("balance"), dec!(1000));
        assert_eq!(host.position("fees"), dec!(0));
        // and they stay out when the days are run again
        host.advance(d(2027, 1, 5));
        host.post("cash", dec!(1), d(2027, 1, 1)).unwrap();
        assert_eq!(host.position("balance"), dec!(1001));
        assert_eq!(host.position("accrued"), dec!(0.40));
    }
}

#[test]
fn a_constraint_never_refuses_a_reversal() {
    let rt = AccountTypeRuntime::new(savings()).unwrap();
    let mut host = with_cheque(&rt);
    host.post("card", dec!(1400), d(2027, 1, 4)).unwrap();
    host.reverse(2).unwrap();
    assert_eq!(host.position("balance"), dec!(-428)); // 1000 - 1400 - 28
}

// ---- action dates --------------------------------------------------------------------------

/// 100.00 is paid with value date 1 February, and bounces on 10 February.
#[test]
fn a_bounced_payment_keeps_its_value_date_and_gets_a_new_action_date() {
    let rt = AccountTypeRuntime::new(savings()).unwrap();
    let mut host = Host::new(&rt, OpenParams::new(d(2027, 2, 1)));
    let sequence = host.post("cash", dec!(100), d(2027, 2, 1)).unwrap();
    host.advance(d(2027, 2, 10));
    host.reverse(sequence).unwrap();
    let cash: Vec<_> = host
        .issued
        .iter()
        .filter(|t| host.name(t) == "cash")
        .map(|t| (t.value_date, t.action_date, t.amount))
        .collect();
    assert_eq!(
        cash,
        [
            (d(2027, 2, 1), d(2027, 2, 1), dec!(100)),
            (d(2027, 2, 1), d(2027, 2, 10), dec!(-100)),
        ]
    );
}

#[test]
fn a_back_valued_posting_and_what_follows_from_it_are_booked_on_the_business_date() {
    let rt = AccountTypeRuntime::new(savings()).unwrap();
    let mut host = with_cheque(&rt);
    for t in &host.stored {
        assert_eq!(t.action_date, t.value_date);
    }
    let n = host.stored.len();
    // itself, its fee and tax, and an accrual of 0.05 more on 3 January: 1,989.00 earns 0.1989
    host.post("cheque", dec!(500), d(2027, 1, 3)).unwrap();
    let dates: Vec<_> = host.issued[n..]
        .iter()
        .map(|t| (host.name(t), t.value_date.day(), t.action_date.day()))
        .collect();
    assert_eq!(
        dates,
        [
            ("cheque", 3, 4),
            ("fee", 3, 4),
            ("tax", 3, 4),
            ("accrual", 3, 4)
        ]
    );
}

/// A forecast, a projection, `advance` and `roll` all book a day's postings on that day.
#[test]
fn a_posting_of_the_day_being_processed_is_booked_on_it() {
    let rt = AccountTypeRuntime::new(savings()).unwrap();
    let start = d(2027, 1, 1);
    let cash = BTreeMap::from([(start, vec![ext("cash", dec!(1000), start)])]);
    let mut forecast = rt.open(OpenParams::new(start)).unwrap();
    rt.forecast_with_external(&mut forecast, d(2027, 1, 5), &cash)
        .unwrap();
    let mut live = rt.open_live(OpenParams::new(start)).unwrap();
    rt.post(&mut live, &cash[&start][0]).unwrap();
    let mut projection = rt.projection(&live).unwrap();
    rt.forecast(&mut projection, d(2027, 1, 5)).unwrap();
    let mut rolled = live.clone();
    for _ in 1..5 {
        let pending = rt.pending(&rolled).unwrap();
        rt.roll(&mut rolled, &pending).unwrap();
    }
    rt.advance(&mut live, d(2027, 1, 5)).unwrap();

    let dates = |ts: &[Transaction]| -> Vec<(Date, Date)> {
        ts.iter().map(|t| (t.value_date, t.action_date)).collect()
    };
    let expected: Vec<_> = [1, 1, 2, 3, 4]
        .map(|day| (d(2027, 1, day), d(2027, 1, day)))
        .into();
    assert_eq!(dates(forecast.transactions()), expected);
    assert_eq!(dates(live.transactions()), expected);
    assert_eq!(dates(rolled.transactions()), expected);
    assert_eq!(dates(projection.transactions()), expected[1..]);
}

/// The action date tells when, not what: two lists that differ only in it have the same value.
#[test]
fn valuation_difference_ignores_action_dates() {
    let rt = AccountTypeRuntime::new(savings()).unwrap();
    let posting = |action: i8| Transaction {
        value_date: d(2027, 1, 1),
        action_date: d(2027, 1, action),
        amount: dec!(5),
        ..Default::default()
    };
    let difference = valuation_difference(rt.product(), &[posting(1)], &[posting(9)]).unwrap();
    assert!(difference.is_empty());
}

#[test]
fn a_history_with_a_changed_action_date_is_refused() {
    let rt = AccountTypeRuntime::new(savings()).unwrap();
    let mut host = with_cheque(&rt);
    host.reverse(2).unwrap();
    host.take();
    let from = d(2027, 1, 2);
    let last = host.stored.len() - 1;
    // before the value date; after the business date; before that of the posting before it
    for (n, action) in [
        (2, d(2027, 1, 1)),
        (last, d(2027, 1, 5)),
        (last, d(2027, 1, 3)),
    ] {
        let mut stored = host.stored.clone();
        stored[n].action_date = action;
        let tx = ext("cash", dec!(1), from);
        let e = rt
            .post_back_valued(&mut host.acc.clone(), &tx, &since(&stored, from))
            .unwrap_err();
        let date = stored[n].value_date;
        let start = format!("the history is not what was issued for value date {date}: ");
        assert!(e.message().starts_with(&start), "{e}");
    }
}

// ---- errors --------------------------------------------------------------------------------

/// `reverse` fails with a message that contains `reason`, and the account is as it was.
fn refused(host: &Host, sequence: u64, history: &[Transaction], reason: &str) -> Error {
    let mut acc = host.acc.clone();
    let before = serde_json::to_string(&acc).unwrap();
    let e = host.rt.reverse(&mut acc, sequence, history).unwrap_err();
    assert!(e.message().contains(reason), "{e}");
    assert_eq!(serde_json::to_string(&acc).unwrap(), before);
    e
}

#[test]
fn what_cannot_be_reversed_is_refused() {
    let rt = AccountTypeRuntime::new(savings()).unwrap();
    let mut host = with_cheque(&rt);
    let all = host.stored.clone();
    refused(&host, 99, &all, "posting 99 is not in the history");
    refused(&host, 1, &all, "was posted by the product");
    refused(
        &host,
        3,
        &all,
        "was triggered by posting 2: reverse that one",
    );
    refused(
        &host,
        4,
        &all,
        "was triggered by posting 3: reverse that one",
    );
    refused(&host, 2, &all, "outside 2027-01-02..=2027-01-04");

    host.post("cash", dec!(1), d(2027, 1, 4)).unwrap();
    let e = refused(&host, 2, &since(&all, d(2027, 1, 2)), "take the postings");
    assert_eq!(e, Error::UntakenPostings);
    host.take();

    host.reverse(2).unwrap();
    host.take();
    let all = since(&host.stored, d(2027, 1, 2));
    let n = all.iter().find(|t| t.reverses == Some(2)).unwrap().sequence;
    refused(&host, 2, &all, &format!("already reversed, by posting {n}"));
    refused(&host, 3, &all, "is already reversed");
    refused(&host, n, &all, "is an adjustment");
}

#[test]
fn a_posting_can_be_reversed_for_max_back_value_days() {
    let rt = AccountTypeRuntime::new(savings()).unwrap();
    let mut host = with_cheque(&rt);
    host.advance(d(2027, 1, 12));
    host.clone().reverse(2).unwrap();
    host.advance(d(2027, 1, 13));
    host.take();
    let too_far = |from: Date, earliest: Date| Error::OutsideBackValueWindow {
        value_date: from,
        earliest,
    };
    let e = refused(&host, 2, &since(&host.stored, d(2027, 1, 2)), "");
    assert_eq!(e, too_far(d(2027, 1, 2), d(2027, 1, 3)));

    let mut p = savings();
    p.max_back_value_days = 0;
    let rt = AccountTypeRuntime::new(p).unwrap();
    let start = d(2027, 1, 1);
    let mut host = Host::new(&rt, OpenParams::new(start));
    host.post("cash", dec!(1000), start).unwrap();
    host.clone().reverse(0).unwrap();
    host.advance(d(2027, 1, 2));
    host.take();
    let e = refused(&host, 0, &host.stored, "");
    assert_eq!(e, too_far(start, d(2027, 1, 2)));
}

/// Every stored posting must be passed, to `reverse` and to later re-runs.
#[test]
fn a_history_with_a_posting_left_out_is_refused() {
    let rt = AccountTypeRuntime::new(savings()).unwrap();
    let mut host = with_cheque(&rt);
    let from = d(2027, 1, 2);
    let without = |history: &[Transaction], sequence: u64| -> Vec<Transaction> {
        let kept = history.iter().filter(|t| t.sequence != sequence);
        kept.cloned().collect()
    };
    let one_missing = |history: &[Transaction], t: &Transaction| {
        let n = history.iter().filter(|h| h.value_date == t.value_date);
        let (n, date) = (n.count(), t.value_date);
        format!(
            "not what was issued for value date {date}: {n} postings were issued and it has {} (1 missing)",
            n - 1
        )
    };
    let history = since(&host.stored, from);
    for t in history.iter().filter(|t| t.sequence != 2) {
        let reason = one_missing(&history, t);
        refused(&host, 2, &without(&history, t.sequence), &reason);
    }

    host.reverse(2).unwrap();
    host.take();
    let history = since(&host.stored, from);
    let later = |history: &[Transaction]| {
        let tx = ext("cash", dec!(1), from);
        rt.post_back_valued(&mut host.acc.clone(), &tx, history)
    };
    assert_eq!(later(&history).unwrap(), PostOutcome::Posted);
    for t in &history {
        let e = later(&without(&history, t.sequence)).unwrap_err();
        assert!(e.message().contains(&one_missing(&history, t)), "{e}");
    }
}

/// The pattern in GUIDE for payments that can fail: the schedule posts what is due, and an external
/// payment settles it.
#[test]
fn a_failed_payment_is_due_again() {
    let mut p = AccountType::new("loan");
    p.max_back_value_days = 30;
    p.add_position_type("balance");
    p.add_position_type("due");
    p.add_property_type("instalment");
    p.add_transaction_type("advance", false).credit("balance");
    p.add_transaction_type("instalment_due", false)
        .credit("due");
    p.add_transaction_type("payment", false)
        .debit("due")
        .debit("balance");
    let start = "account.start_date + months(1)";
    p.add_schedule_type(ScheduleType::new(
        "monthly",
        Frequency::Monthly,
        EndType::NoEnd,
        "1",
        start,
    ));
    p.add_scheduled_transaction(
        "instalment",
        "monthly",
        Timing::StartOfDay,
        "instalment_due",
        "account.instalment",
    );
    let rt = AccountTypeRuntime::new(p).unwrap();
    let params = OpenParams::new(d(2027, 1, 1)).with_property("instalment", dec!(100));
    let mut host = Host::new(&rt, params);
    host.post("advance", dec!(1100), d(2027, 1, 1)).unwrap();
    host.advance(d(2027, 2, 1));
    let payment = host.post("payment", dec!(100), d(2027, 2, 1)).unwrap();
    assert_eq!(host.acc.positions(), [dec!(1000), dec!(0)]);
    host.advance(d(2027, 2, 5));
    host.reverse(payment).unwrap();
    assert_eq!(host.acc.positions(), [dec!(1100), dec!(100)]);
}

/// A frozen late fee that was not made because the customer had paid stays unmade when the payment
/// bounces; the host posts it. Without `frozen` the re-run makes it.
#[test]
fn a_frozen_posting_that_was_not_made_stays_unmade() {
    let mut p = AccountType::new("loan");
    p.max_back_value_days = 30;
    p.add_position_type("fees");
    p.add_position_type("paid");
    p.add_transaction_type("payment", false).credit("paid");
    p.add_transaction_type("late_fee", false).credit("fees");
    let fifth = "date(2027, 2, 5)";
    p.add_schedule_type(ScheduleType::new(
        "fifth",
        Frequency::Monthly,
        EndType::NoEnd,
        "1",
        fifth,
    ));
    p.add_scheduled_transaction(
        "late_fee",
        "fifth",
        Timing::StartOfDay,
        "late_fee",
        "account.paid < 100 ? 25 : 0",
    );
    for frozen in [true, false] {
        p.transaction_types[1].frozen = frozen;
        let rt = AccountTypeRuntime::new(p.clone()).unwrap();
        let mut host = Host::new(&rt, OpenParams::new(d(2027, 2, 1)));
        let payment = host.post("payment", dec!(100), d(2027, 2, 1)).unwrap();
        host.advance(d(2027, 2, 10));
        host.reverse(payment).unwrap();
        let fee = if frozen { dec!(0) } else { dec!(25) };
        assert_eq!(host.position("fees"), fee);
        if frozen {
            host.post("late_fee", dec!(25), d(2027, 2, 5)).unwrap();
            assert_eq!(host.position("fees"), dec!(25));
            // a later re-run keeps it
            host.post("payment", dec!(1), d(2027, 2, 2)).unwrap();
            assert_eq!(host.position("fees"), dec!(25));
        }
    }
}

/// Internal types are not issued, so they do not make a history incomplete.
#[test]
fn internal_types_do_not_count_as_missing() {
    let mut p = AccountType::new("meter");
    p.add_position_type("level");
    p.add_position_type("readings");
    p.add_transaction_type("reading", false).set("level");
    p.add_transaction_type("tick", false)
        .credit("readings")
        .internal();
    p.add_trigger_transaction("tick", "reading", "tick", "1");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let start = d(2027, 1, 1);
    let mut host = Host::new(&rt, OpenParams::new(start));
    host.post("reading", dec!(5), start).unwrap();
    let wrong = host.post("reading", dec!(80), start).unwrap();
    assert_eq!(host.acc.positions(), [dec!(80), dec!(2)]);
    host.reverse(wrong).unwrap();
    assert_eq!(host.acc.positions(), [dec!(5), dec!(1)]);
}

/// A reversal must be passed as it was issued, and only once.
#[test]
fn a_changed_reversal_is_refused() {
    let rt = AccountTypeRuntime::new(savings()).unwrap();
    let mut host = with_cheque(&rt);
    host.reverse(2).unwrap();
    host.take();
    let history = since(&host.stored, d(2027, 1, 2));
    let at = history.iter().position(|t| t.reverses == Some(2)).unwrap();
    let later = |history: &[Transaction]| {
        let tx = ext("cash", dec!(1), d(2027, 1, 2));
        let e = rt
            .post_back_valued(&mut host.acc.clone(), &tx, history)
            .unwrap_err();
        e.message().to_string()
    };
    let edits: [fn(&mut Transaction); 4] = [
        |t| t.amount = dec!(-499),
        |t| t.value_date = d(2027, 1, 3),
        |t| t.transaction_type = 0,
        |t| t.reverses = Some(t.sequence),
    ];
    for edit in edits {
        let mut history = history.clone();
        edit(&mut history[at]);
        let m = later(&history);
        assert!(m.contains("the history is not what was issued"), "{m}");
    }
    let mut twice = history.clone();
    twice.push(Transaction {
        sequence: 1000,
        ..history[at].clone()
    });
    let m = later(&twice);
    assert!(m.contains("1 too many"), "{m}");
}

// ---- properties ----------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Step {
    /// Post `kind` `back` days before the business date; a mistake is reversed later.
    Post {
        kind: usize,
        back: i64,
        cents: i64,
        mistake: bool,
    },
    Reverse(usize),
    Advance(i64),
    Take,
    /// Change the rate from tomorrow (0) or from so many days back.
    Rate(i64, i64),
    /// Attach the account's own rules from tomorrow.
    Rules,
}

fn step() -> impl Strategy<Value = Step> {
    let post = (
        0..3usize,
        prop_oneof![Just(0), 0..40i64],
        1..200_000i64,
        any::<bool>(),
    );
    prop_oneof![
        6 => post.prop_map(|(kind, back, cents, mistake)| Step::Post { kind, back, cents, mistake }),
        3 => any::<usize>().prop_map(Step::Reverse),
        3 => (1..12i64).prop_map(Step::Advance),
        1 => Just(Step::Take),
        1 => (0..20i64, 0..20i64).prop_map(|(back, rate)| Step::Rate(back, rate)),
        1 => Just(Step::Rules),
    ]
}

/// Everything a posting can influence, and nothing frozen: triggers that read what the ones before
/// did, interest that is capitalised and taxed, an internal flag and a fee by it, a dated rate and,
/// if asked for, instalments.
fn everything(instalments: bool) -> AccountType {
    let mut p = AccountType::new("everything");
    p.max_back_value_days = 40;
    for name in ["balance", "accrued", "charged", "points", "overdrawn"] {
        p.add_position_type(name);
    }
    p.add_property_type("rate");
    p.add_date_type("maturity");
    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("withdrawal", false).debit("balance");
    p.add_transaction_type("transfer", false).debit("balance");
    p.add_transaction_type("charge", false)
        .debit("balance")
        .credit("charged");
    p.add_transaction_type("reward", false).credit("points");
    p.add_transaction_type("accrual", true).credit("accrued");
    p.add_transaction_type("capitalise", true)
        .credit("balance")
        .debit("accrued");
    p.add_transaction_type("tax", false).debit("balance");
    p.add_transaction_type("instalment", false).debit("balance");
    p.add_transaction_type("flag", false)
        .set("overdrawn")
        .internal();
    p.add_trigger_transaction(
        "charge",
        "withdrawal",
        "charge",
        "account.balance < 0 ? 5 : transaction.amount * 0.01",
    );
    p.add_trigger_transaction("reward", "withdrawal", "reward", "account.charged * 0.1");
    p.add_trigger_transaction("tax", "capitalise", "tax", "transaction.amount * 0.2");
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
    let accrual = "round(account.balance * account.rate / 365, 10)";
    let flag = "max(account.overdrawn, account.balance < 0 ? 1 : 0)";
    for (schedule, timing, name, amount) in [
        ("daily", Timing::EndOfDay, "accrual", accrual),
        ("daily", Timing::EndOfDay, "flag", flag),
        (
            "monthly",
            Timing::StartOfDay,
            "capitalise",
            "account.accrued",
        ),
        (
            "monthly",
            Timing::StartOfDay,
            "charge",
            "account.overdrawn == 1 ? 12 : 3",
        ),
    ] {
        p.add_scheduled_transaction(name, schedule, timing, name, amount);
    }
    if !instalments {
        return p;
    }
    p.add_instalment_type(InstalmentType {
        timing: Timing::StartOfDay,
        schedule: "monthly".into(),
        transaction_type: "instalment".into(),
        solve_for_zero: "balance".into(),
        solve_for_date: "maturity".into(),
    });
    p
}

/// A daily reward by the balance, and a second charge on each withdrawal by the first one.
fn own_rules(from: Date) -> [AccountChange; 2] {
    let loyalty = RuleBody::ScheduledTransaction(ScheduledTransaction {
        name: "loyalty".into(),
        schedule: "daily".into(),
        timing: Timing::EndOfDay,
        transaction_type: "reward".into(),
        amount_expression: "max(account.balance, 0) * 0.001".into(),
    });
    let surcharge = RuleBody::Trigger(TriggeredTransaction {
        name: "surcharge".into(),
        trigger: "withdrawal".into(),
        generated: "charge".into(),
        amount_expression: "account.charged * 0.01".into(),
    });
    [("loyalty", loyalty), ("surcharge", surcharge)].map(|(id, body)| {
        AccountChange::Attach(AccountRule {
            id: id.into(),
            effective_from: from,
            effective_to: None,
            recorded_on: from,
            action: RuleAction::Add(body),
        })
    })
}

fn assert_same(a: &mut Host, b: &mut Host) {
    assert_eq!(a.acc.positions(), b.acc.positions());
    assert_eq!(a.totals(), b.totals());
    assert_eq!(a.rt.instalments(&a.acc), b.rt.instalments(&b.acc));
    assert_eq!(a.state(), b.state());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// `a` makes mistakes and reverses them; `b` never makes them. Whenever all are reversed, both have
    /// the same balances, slots, snapshots and totals per day, and they go on in the same way.
    ///
    /// A change solves the instalments to come again, and a reversal does not: with instalments the
    /// mistakes are reversed before a change.
    #[test]
    fn a_reversed_posting_leaves_the_account_as_if_never_made(
        steps in prop::collection::vec(step(), 1..40),
        instalments in any::<bool>(),
    ) {
        let rt = AccountTypeRuntime::new(everything(instalments)).unwrap();
        let start = d(2027, 1, 15);
        let mut a = Host::new(&rt, OpenParams::new(start)
            .with_property("rate", dec!(0.05))
            .with_date("maturity", d(2027, 12, 15)));
        if instalments {
            rt.calculate_payment(&mut a.acc, false).unwrap();
            for month in 2..=10 {
                let amount = Decimal::from(100 + month);
                rt.fix_instalment(&mut a.acc, d(2027, month, 15), amount).unwrap();
            }
        }
        let mut b = a.clone();
        let mut mistakes: Vec<(u64, Date)> = Vec::new();
        let mut attached = false;
        for step in steps {
            let open = a.acc.business_date();
            if instalments && matches!(step, Step::Rate(..) | Step::Rules) {
                for (sequence, _) in mistakes.drain(..) {
                    a.reverse(sequence).unwrap();
                }
            }
            match step {
                Step::Post { kind, back, cents, mistake } => {
                    let on = days(open, -back).max(start);
                    let kind = ["deposit", "withdrawal", "transfer"][kind];
                    let amount = Decimal::new(cents, 2);
                    let sequence = a.post(kind, amount, on).unwrap();
                    if mistake {
                        mistakes.push((sequence, on));
                    } else {
                        b.post(kind, amount, on).unwrap();
                    }
                }
                Step::Reverse(pick) => {
                    if !mistakes.is_empty() {
                        let (sequence, _) = mistakes.remove(pick % mistakes.len());
                        a.reverse(sequence).unwrap();
                    }
                }
                Step::Advance(n) => {
                    let to = days(open, n);
                    // the last chance for some
                    for &(sequence, on) in &mistakes {
                        if on < days(to, -40) {
                            a.reverse(sequence).unwrap();
                        }
                    }
                    mistakes.retain(|&(_, on)| on >= days(to, -40));
                    a.advance(to);
                    b.advance(to);
                }
                Step::Take => a.take(),
                Step::Rate(back, rate) => {
                    let from = days(open, if back == 0 { 1 } else { -back });
                    if from > start {
                        let change = [AccountChange::Property {
                            name: "rate".into(),
                            from,
                            value: Decimal::new(rate, 2),
                        }];
                        a.change(&change, from);
                        b.change(&change, from);
                    }
                }
                Step::Rules => {
                    if !std::mem::replace(&mut attached, true) {
                        let from = days(open, 1);
                        a.change(&own_rules(from), from);
                        b.change(&own_rules(from), from);
                    }
                }
            }
            if mistakes.is_empty() {
                assert_same(&mut a, &mut b);
            }
        }
        for (sequence, _) in mistakes {
            a.reverse(sequence).unwrap();
        }
        assert_same(&mut a, &mut b);
        for host in [&mut a, &mut b] {
            let to = days(host.acc.business_date(), 35);
            host.advance(to);
            host.post("withdrawal", dec!(12.34), days(to, -34)).unwrap();
        }
        assert_same(&mut a, &mut b);
    }

    /// For a product with frozen and internal types, a constraint and untaken postings too:
    /// whatever is done, `Host::check` holds after every step.
    #[test]
    fn nothing_issued_is_ever_deleted_or_changed(
        steps in prop::collection::vec(step(), 1..60)
    ) {
        let mut p = deposit_product();
        p.add_transaction_type("card", false).debit("balance").frozen();
        p.add_trigger_transaction("card_fee", "card", "fee", "transaction.amount * 0.02");
        let rt = AccountTypeRuntime::new(p).unwrap();
        let start = d(2027, 1, 20);
        let mut host = Host::new(&rt, OpenParams::new(start));
        for step in steps {
            let open = host.acc.business_date();
            match step {
                Step::Post { kind, back, cents, .. } => {
                    let on = days(open, -(back % 11)).max(start);
                    let kind = ["deposit", "withdrawal", "card"][kind];
                    let amount = if kind == "deposit" { cents * 10 } else { cents };
                    host.post(kind, Decimal::new(amount, 2), on);
                }
                Step::Reverse(pick) => {
                    let reversed = |s: u64| host.issued.iter().any(|t| t.reverses == Some(s));
                    let external: Vec<u64> = host.issued.iter()
                        .filter(|t| !t.system_generated && !reversed(t.sequence))
                        .filter(|t| t.value_date >= days(open, -10))
                        .map(|t| t.sequence)
                        .collect();
                    if !external.is_empty() {
                        host.reverse(external[pick % external.len()]).unwrap();
                    }
                }
                Step::Advance(n) => host.advance(days(open, n)),
                Step::Take | Step::Rate(..) | Step::Rules => host.take(),
            }
        }
    }
}
