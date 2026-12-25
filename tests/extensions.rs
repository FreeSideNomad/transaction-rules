//! A product with an extension that keeps a list of invoices.
use proptest::prelude::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU32, Ordering};
use transaction_rules::jiff::Span;
use transaction_rules::*;

/// Purchases of a customer: each is put on the invoice of the next billing date. A payment goes to
/// the oldest invoice first, unless its detail names one by its due date.
struct Invoices;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    billing: String,
    purchase: String,
    payment: String,
    settled: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Invoice {
    due: Date,
    amount: Decimal,
    paid: Decimal,
}

impl Extension for Invoices {
    const NAME: &'static str = "invoices";
    const VERSION: u32 = 2;
    type Config = Settings;
    type State = Vec<Invoice>;

    fn check(config: &Settings, product: &AccountType) -> Result<(), Error> {
        for name in [&config.purchase, &config.payment, &config.settled] {
            if !product.transaction_types.iter().any(|t| t.name == *name) {
                return Err(Error::InvalidProduct(format!(
                    "no transaction type '{name}'"
                )));
            }
        }
        Ok(())
    }

    fn open(_: &Settings, _: &ExtensionContext) -> Result<Vec<Invoice>, Error> {
        Ok(Vec::new())
    }

    fn on_event(
        config: &Settings,
        context: &ExtensionContext,
        event: &ExtensionEvent,
        mut invoices: StateMut<Self>,
    ) -> Result<Vec<(String, Decimal)>, Error> {
        let day = context.day();
        let mut settled = Decimal::ZERO;
        match *event {
            ExtensionEvent::Transaction {
                transaction_type,
                amount,
                ..
            } if transaction_type == config.purchase => {
                let next = context.due_dates(&config.billing, plus(day, 1), plus(day, 62))?;
                let due = *next
                    .first()
                    .ok_or_else(|| Error::InvalidParams("no billing date is left".into()))?;
                match invoices.last_mut().filter(|i| i.due == due) {
                    Some(invoice) => invoice.amount += amount,
                    None => invoices.push(Invoice {
                        due,
                        amount,
                        paid: Decimal::ZERO,
                    }),
                }
            }
            ExtensionEvent::Transaction {
                transaction_type,
                amount,
                detail,
                ..
            } if transaction_type == config.payment => {
                let named = detail.and_then(|d| Date::deserialize(d).ok());
                let mut invoices: Vec<_> = invoices.iter_mut().collect();
                invoices.sort_by_key(|i| Some(i.due) != named);
                for invoice in invoices {
                    let part = (amount - settled).min(invoice.amount - invoice.paid);
                    invoice.paid += part;
                    settled += part;
                }
            }
            _ => {}
        }
        Ok(vec![(config.settled.clone(), settled)])
    }

    fn numbers(_: &Settings) -> Vec<String> {
        vec!["unpaid".into(), "overdue".into()]
    }

    fn number(_: &Settings, invoices: &Vec<Invoice>, name: &str, day: Date) -> Decimal {
        let counts = |i: &&Invoice| name == "unpaid" || i.due <= day;
        invoices
            .iter()
            .filter(counts)
            .map(|i| i.amount - i.paid)
            .sum()
    }
}

fn plus(date: Date, days: i64) -> Date {
    date.checked_add(Span::new().days(days)).unwrap()
}

fn d(month: i8, day: i8) -> Date {
    Date::new(2027, month, day).unwrap()
}

/// Invoices are due on the 10th. Each night costs `rate` of what is overdue, and that a tax of a
/// quarter.
fn product() -> AccountType {
    let mut p = AccountType::new("customer");
    p.max_back_value_days = 40;
    for name in ["owed", "late", "tax"] {
        p.add_position_type(name);
    }
    p.add_property_type("rate");
    p.add_date_type("last_billing");
    p.add_transaction_type("purchase", false);
    p.add_transaction_type("payment", false)
        .validate("transaction.amount > 0", "positive");
    p.add_transaction_type("settled", false).debit("owed");
    p.add_transaction_type("booked", false).credit("owed");
    p.add_transaction_type("late", false).credit("late");
    p.add_transaction_type("tax", false).credit("tax");
    p.add_trigger_transaction("booked", "purchase", "booked", "transaction.amount");
    p.add_trigger_transaction("tax", "late", "tax", "transaction.amount / 4");
    p.add_schedule_type(
        ScheduleType::new(
            "billing",
            Frequency::Monthly,
            EndType::EndDate,
            "1",
            "account.start_date + months(1)",
        )
        .with_end_date("account.last_billing"),
    );
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_scheduled_transaction(
        "late",
        "daily",
        Timing::EndOfDay,
        "late",
        "account.invoices.overdue * account.rate",
    );
    p.add_constraint("limit", "account.invoices.unpaid <= 1000", "too_much");
    let settings = r#"{"version": 2, "config": {
        "billing": "billing", "purchase": "purchase", "payment": "payment", "settled": "settled"}}"#;
    let settings = serde_json::from_str(settings).unwrap();
    p.extensions.insert("invoices".into(), settings);
    p
}

fn runtime(p: AccountType) -> Result<AccountTypeRuntime, Error> {
    AccountTypeRuntime::builder(p)
        .extension::<Invoices>()
        .build()
}

fn params() -> OpenParams {
    OpenParams::new(d(1, 10))
        .with_property("rate", dec!(0.01))
        .with_date("last_billing", d(12, 10))
}

fn tx(name: &str, amount: Decimal, value_date: Date) -> ExternalTransaction {
    ExternalTransaction {
        transaction_type: name.into(),
        amount,
        value_date,
        detail: None,
    }
}

/// A payment of the invoice due on this day.
fn payment_of(due: Date, amount: Decimal, value_date: Date) -> ExternalTransaction {
    ExternalTransaction {
        detail: Some(Box::new(serde_json::to_value(due).unwrap())),
        ..tx("payment", amount, value_date)
    }
}

/// An account with every posting it has made and their details.
struct Host<'a> {
    rt: &'a AccountTypeRuntime,
    acc: LiveAccount,
    all: Vec<Transaction>,
    details: Details,
}

impl<'a> Host<'a> {
    fn open(rt: &'a AccountTypeRuntime) -> Self {
        let acc = rt.open_live(params()).unwrap();
        Self {
            rt,
            acc,
            all: Vec::new(),
            details: Details::default(),
        }
        .taken()
    }
    fn taken(mut self) -> Self {
        self.take();
        self
    }
    fn take(&mut self) -> Vec<Transaction> {
        let new = self.rt.take_postings(&mut self.acc).unwrap();
        self.all.extend(new.iter().cloned());
        let details = self.rt.take_details(&mut self.acc).unwrap();
        self.details.0.extend(details.0);
        new
    }
    fn history(&self, date: Date) -> Vec<Transaction> {
        self.all
            .iter()
            .filter(|t| t.value_date >= date)
            .cloned()
            .collect()
    }
    fn to(&mut self, date: Date) -> Vec<Transaction> {
        self.rt.advance(&mut self.acc, date).unwrap();
        self.take()
    }
    /// Post on the transaction's own date, today or before.
    fn post(&mut self, t: &ExternalTransaction) -> Vec<Transaction> {
        let outcome = if t.value_date == self.acc.business_date() {
            self.rt.post(&mut self.acc, t)
        } else {
            let history = self.history(t.value_date);
            let past = PostingHistory {
                postings: &history,
                details: &self.details,
            };
            self.rt.post_back_valued(&mut self.acc, t, past)
        };
        assert_eq!(outcome.unwrap(), PostOutcome::Posted);
        self.take()
    }
    fn invoices(&self) -> &Vec<Invoice> {
        self.acc.extension_state::<Invoices>().unwrap()
    }
    fn number(&self, src: &str) -> Decimal {
        let day = self.acc.business_date();
        self.rt
            .evaluate(&self.acc, src, day)
            .unwrap()
            .as_num()
            .unwrap()
    }
    /// Date, type and amount.
    fn told(&self, ts: &[Transaction]) -> Vec<(Date, String, Decimal)> {
        let name = |t: &Transaction| {
            let ty = &self.rt.product().transaction_types[usize::from(t.transaction_type)];
            (t.value_date, ty.name.clone(), t.amount.normalize())
        };
        ts.iter().map(name).collect()
    }
    fn sums(&self) -> std::collections::BTreeMap<(Date, String), Decimal> {
        let mut sums = std::collections::BTreeMap::new();
        for (date, name, amount) in self.told(&self.all) {
            *sums.entry((date, name)).or_default() += amount;
        }
        sums.retain(|_, amount: &mut Decimal| !amount.is_zero());
        sums
    }
}

fn told(date: Date, name: &str, amount: Decimal) -> (Date, String, Decimal) {
    (date, name.into(), amount)
}

/// 100 is bought on 15 January, so due on 10 February. That night costs 1.00 and a tax of 0.25.
/// 60 is paid on the 12th, so from that night on it is 0.40 and 0.10.
#[test]
fn an_extension_keeps_state_and_posts_and_formulas_read_it() {
    let rt = runtime(product()).unwrap();
    let mut host = Host::open(&rt);
    host.to(d(1, 15));
    let new = host.post(&tx("purchase", dec!(100), d(1, 15)));
    let bought = [
        told(d(1, 15), "purchase", dec!(100)),
        told(d(1, 15), "booked", dec!(100)),
    ];
    assert_eq!(host.told(&new), bought);
    assert_eq!(host.number("account.invoices.unpaid"), dec!(100));
    assert_eq!(host.number("account.invoices.overdue"), dec!(0));

    assert!(host.to(d(2, 10)).is_empty());
    assert_eq!(host.number("account.invoices.overdue"), dec!(100));
    let nights = host.to(d(2, 12));
    let expected = [
        told(d(2, 10), "late", dec!(1)),
        told(d(2, 10), "tax", dec!(0.25)),
        told(d(2, 11), "late", dec!(1)),
        told(d(2, 11), "tax", dec!(0.25)),
    ];
    assert_eq!(host.told(&nights), expected);

    let paid = host.post(&tx("payment", dec!(60), d(2, 12)));
    let expected = [
        told(d(2, 12), "payment", dec!(60)),
        told(d(2, 12), "settled", dec!(60)),
    ];
    assert_eq!(host.told(&paid), expected);
    assert_eq!(paid[1].parent, Some(paid[0].sequence));
    assert!(paid[1].system_generated);
    let night = host.to(d(2, 13));
    let expected = [
        told(d(2, 12), "late", dec!(0.4)),
        told(d(2, 12), "tax", dec!(0.1)),
    ];
    assert_eq!(host.told(&night), expected);
    let invoice = Invoice {
        due: d(2, 10),
        amount: dec!(100),
        paid: dec!(60),
    };
    assert_eq!(*host.invoices(), [invoice]);
    assert_eq!(rt.position(&host.acc, "owed").unwrap(), dec!(40));
}

/// As above, and on 15 February a payment of 40 of the 11th comes in. The night of the 11th should
/// have cost 0.60 and 0.15, and those from the 12th nothing.
#[test]
fn a_late_entry_gives_adjustments_and_the_state_of_an_entry_in_time() {
    let rt = runtime(product()).unwrap();
    let mut host = Host::open(&rt);
    host.to(d(1, 15));
    host.post(&tx("purchase", dec!(100), d(1, 15)));
    host.to(d(2, 12));
    let payment = host.post(&tx("payment", dec!(60), d(2, 12)))[0].sequence;
    host.to(d(2, 15));

    let before = (host.sums(), host.invoices().clone());
    let new = host.post(&tx("payment", dec!(40), d(2, 11)));
    let mut expected = vec![
        told(d(2, 11), "payment", dec!(40)),
        told(d(2, 11), "settled", dec!(40)),
        told(d(2, 11), "late", dec!(-0.4)),
        told(d(2, 11), "tax", dec!(-0.1)),
    ];
    for day in 12..15 {
        expected.push(told(d(2, day), "late", dec!(-0.4)));
        expected.push(told(d(2, day), "tax", dec!(-0.1)));
    }
    assert_eq!(host.told(&new), expected);
    assert!(new[2..].iter().all(|t| t.adjustment));
    let invoice = Invoice {
        due: d(2, 10),
        amount: dec!(100),
        paid: dec!(100),
    };
    assert_eq!(*host.invoices(), [invoice]);

    // taking it back gives what was there before
    let history = host.history(d(2, 11));
    rt.reverse(&mut host.acc, new[0].sequence, &history)
        .unwrap();
    host.take();
    assert_eq!((host.sums(), host.invoices().clone()), before);

    // without the first payment every night costs 1.00
    let history = host.history(d(2, 12));
    rt.reverse(&mut host.acc, payment, &history).unwrap();
    host.take();
    assert_eq!(rt.position(&host.acc, "late").unwrap(), dec!(5));
    assert_eq!(host.number("account.invoices.unpaid"), dec!(100));
    let from = host.history(d(1, 20));
    rt.check_run_again(&host.acc, d(1, 20), &from).unwrap();

    // One copy for all days until the state changes. The older one goes when no day before 23 March
    // can be run again.
    let copies = |host: &Host| {
        let copies = rt.save_state(&host.acc).unwrap().extension_snapshots;
        copies.iter().map(|(day, _)| *day).collect::<Vec<_>>()
    };
    host.to(d(3, 22));
    assert_eq!(copies(&host), [d(1, 16)]);
    host.post(&tx("payment", dec!(10), d(3, 22)));
    host.to(d(5, 1));
    assert_eq!(copies(&host), [d(1, 16), d(3, 23)]);
    host.to(d(5, 2));
    assert_eq!(copies(&host), [d(3, 23)]);
}

/// The rate becomes 0.02 from 11 February: one night more of 1.00 for each of the 11th to the 14th.
/// Billing ends on 10 January from the start, so a later purchase has no billing date.
#[test]
fn a_transaction_can_say_more_to_the_extension() {
    let rt = runtime(product()).unwrap();
    let mut host = Host::open(&rt);
    host.post(&tx("purchase", dec!(100), d(1, 10)));
    host.to(d(2, 10));
    host.post(&tx("purchase", dec!(50), d(2, 10)));
    host.to(d(3, 12));
    let paid = |host: &Host| host.invoices().iter().map(|i| i.paid).collect::<Vec<_>>();
    let made = host.post(&payment_of(d(3, 10), dec!(60), d(3, 12)));
    let details = [(made[0].sequence, "2027-03-10".into())];
    assert_eq!(host.details, Details(details.into()));
    assert_eq!(paid(&host), [dec!(10), dec!(50)]);
    // it counts again when the day is run again
    host.post(&tx("payment", dec!(20), d(3, 11)));
    assert_eq!(paid(&host), [dec!(30), dec!(50)]);

    // the history needs the same detail
    let postings = host.history(d(3, 11));
    let late = tx("payment", dec!(1), d(3, 11));
    let other = |sequence, detail: &str| Details([(sequence, detail.into())].into());
    let wrong = [
        Details::default(),
        other(made[0].sequence, "2027-02-10"),
        other(made[1].sequence, "2027-03-10"),
    ];
    for details in &wrong {
        let history = PostingHistory {
            postings: &postings,
            details,
        };
        let e = rt.post_back_valued(&mut host.acc, &late, history);
        assert!(e.unwrap_err().to_string().contains("not what was issued"));
    }

    // a detail not taken yet: the account cannot be saved, but the payment can be reversed
    rt.post(&mut host.acc, &payment_of(d(3, 10), dec!(5), d(3, 12)))
        .unwrap();
    host.all.extend(rt.take_postings(&mut host.acc).unwrap());
    let untaken = rt.save_state(&host.acc).unwrap_err();
    assert!(untaken.to_string().contains("take the details"));
    assert_eq!(paid(&host), [dec!(35), dec!(50)]);
    let last = host.all.iter().rfind(|t| !t.system_generated).unwrap();
    let postings = host.history(d(3, 12));
    let history = PostingHistory {
        postings: &postings,
        details: &host.details,
    };
    rt.reverse(&mut host.acc, last.sequence, history).unwrap();
    assert_eq!(paid(&host), [dec!(30), dec!(50)]);
}

#[test]
fn a_back_dated_change_of_terms_runs_the_extension_again() {
    let rt = runtime(product()).unwrap();
    let mut host = Host::open(&rt);
    host.to(d(1, 15));
    host.post(&tx("purchase", dec!(100), d(1, 15)));
    host.to(d(2, 15));
    let (name, from) = ("rate".into(), d(2, 11));
    let rate = AccountChange::Property {
        name,
        from,
        value: dec!(0.02),
    };
    let history = host.history(from);
    rt.apply_changes(&mut host.acc, &[rate], &history).unwrap();
    let new = host.take();
    assert_eq!(new.len(), 8);
    assert_eq!(new[0].value_date, d(2, 11));
    assert_eq!(rt.position(&host.acc, "late").unwrap(), dec!(9));

    let (name, from) = ("last_billing".into(), d(1, 10));
    let end = AccountChange::Date {
        name,
        from,
        value: d(2, 9),
    };
    let (before, history) = (host.acc.clone(), host.history(from));
    let error = rt
        .apply_changes(&mut host.acc, &[end], &history)
        .unwrap_err();
    let message = "extension 'invoices' on 2027-01-15: no billing date is left";
    assert!(error.to_string().contains(message), "{error}");
    assert_eq!(host.acc.positions(), before.positions());
    assert_eq!(
        host.invoices(),
        before.extension_state::<Invoices>().unwrap()
    );
}

/// Entered on 5 March: from 20 February the bill comes on the 5th, or billing ends on 9 March.
/// What was bought on 15 February stays on the bill of 10 March.
#[test]
fn a_change_in_the_middle_of_a_month_leaves_the_days_before_it_alone() {
    let rt = runtime(product()).unwrap();
    let mut host = Host::open(&rt);
    host.to(d(2, 15));
    host.post(&tx("purchase", dec!(100), d(2, 15)));
    host.to(d(3, 5));
    let billing = AccountRule {
        id: "fifth".into(),
        effective_from: d(2, 20),
        effective_to: None,
        recorded_on: d(3, 5),
        action: RuleAction::Replace(RuleBody::Schedule {
            definition: ScheduleType::new(
                "billing",
                Frequency::Monthly,
                EndType::NoEnd,
                "1",
                "date(2027, 2, 5)",
            ),
            evaluated: None,
        }),
    };
    let end = AccountChange::Date {
        name: "last_billing".into(),
        from: d(2, 20),
        value: d(3, 9),
    };
    for change in [AccountChange::Attach(billing), end] {
        let mut host = Host {
            rt: &rt,
            acc: host.acc.clone(),
            all: host.all.clone(),
            details: host.details.clone(),
        };
        let history = host.history(d(2, 20));
        rt.apply_changes(&mut host.acc, std::slice::from_ref(&change), &history)
            .unwrap();
        assert_eq!(host.take(), []);
        assert_eq!(host.invoices()[0].due, d(3, 10));
        if matches!(change, AccountChange::Attach(_)) {
            host.post(&tx("purchase", dec!(50), d(2, 25)));
            let due: Vec<_> = host.invoices().iter().map(|i| (i.due, i.amount)).collect();
            assert_eq!(due, [(d(3, 10), dec!(100)), (d(3, 5), dec!(50))]);
        }
    }
}

#[test]
fn a_rejected_or_failed_posting_changes_nothing() {
    let rt = runtime(product()).unwrap();
    let mut host = Host::open(&rt);
    host.to(d(1, 15));
    host.post(&tx("purchase", dec!(600), d(1, 15)));
    host.to(d(2, 15));
    let saved = rt.save_state(&host.acc).unwrap();
    for date in [d(2, 15), d(2, 11)] {
        let too_much = tx("purchase", dec!(401), date);
        let outcome = if date == d(2, 15) {
            rt.post(&mut host.acc, &too_much)
        } else {
            let history = host.history(date);
            rt.post_back_valued(&mut host.acc, &too_much, &history)
        };
        let PostOutcome::Rejected { reason, .. } = outcome.unwrap() else {
            panic!("the limit is 1000")
        };
        assert_eq!(reason, "too_much");
        assert_eq!(rt.save_state(&host.acc).unwrap(), saved);
    }
    host.to(d(12, 11));
    let saved = rt.save_state(&host.acc).unwrap();
    let error = rt.post(&mut host.acc, &tx("purchase", dec!(1), d(12, 11)));
    assert!(
        error
            .unwrap_err()
            .to_string()
            .contains("no billing date is left")
    );
    assert_eq!(rt.save_state(&host.acc).unwrap(), saved);
}

#[test]
fn a_product_is_refused_whose_extension_does_not_fit() {
    let error = |p: AccountType| runtime(p).unwrap_err().to_string();
    let with = |change: &dyn Fn(&mut ExtensionSettings)| {
        let mut p = product();
        change(p.extensions.get_mut("invoices").unwrap());
        error(p)
    };
    let unknown = AccountTypeRuntime::new(product()).unwrap_err().to_string();
    assert_eq!(unknown, "extension 'invoices' is not registered");
    let version = with(&|e| e.version = 1);
    assert_eq!(version, "extension 'invoices' has version 2, not 1");
    let config = with(&|e| e.config["colour"] = "red".into());
    assert!(config.contains("the configuration of 'invoices': unknown field `colour`"));
    let checked = with(&|e| e.config["settled"] = "paid".into());
    assert_eq!(checked, "no transaction type 'paid'");
    let mut p = product();
    p.add_transaction_type("fee", false).frozen();
    assert_eq!(
        error(p),
        "extension 'invoices' cannot work with frozen type 'fee'"
    );
    let mut p = product();
    p.add_constraint("none", "account.invoices.nothing == 0", "none");
    assert!(error(p).contains("account.invoices.nothing"));
    // the settings are part of the product's JSON, and absent without extensions
    let json = serde_json::to_string(&product()).unwrap();
    assert_eq!(
        serde_json::from_str::<AccountType>(&json).unwrap(),
        product()
    );
    let plain = serde_json::to_string(&AccountType::new("p")).unwrap();
    assert!(!plain.contains("extensions"));
}

#[test]
fn a_saved_state_needs_the_same_extensions_and_versions() {
    let rt = runtime(product()).unwrap();
    let mut host = Host::open(&rt);
    host.post(&tx("purchase", dec!(100), d(1, 10)));
    host.to(d(2, 3));
    let json = serde_json::to_value(rt.save_state(&host.acc).unwrap()).unwrap();
    let invoice = serde_json::json!([{"due": "2027-02-10", "amount": "100", "paid": "0"}]);
    let expected = serde_json::json!({"invoices": {"version": 2, "state": invoice}});
    assert_eq!(json["extensions"], expected);
    let snapshots = json["extension_snapshots"].as_array().unwrap();
    assert_eq!(snapshots.len(), 2); // before 10 January, and before all days after it

    let load = |json: serde_json::Value| rt.load_state(serde_json::from_value(json).unwrap());
    let loaded = load(json.clone()).unwrap();
    assert_eq!(loaded.extension_state::<Invoices>(), Some(host.invoices()));
    assert_eq!(
        rt.save_state(&loaded).unwrap(),
        rt.save_state(&host.acc).unwrap()
    );
    let refused = |change: &dyn Fn(&mut serde_json::Value)| {
        let mut json = json.clone();
        change(&mut json);
        load(json).unwrap_err().to_string()
    };
    let old = refused(&|j| j["extensions"]["invoices"]["version"] = 1.into());
    assert_eq!(
        old,
        "the saved state of extension 'invoices' has version 1, not 2"
    );
    let old = refused(&|j| j["extension_snapshots"][0][1]["invoices"]["version"] = 1.into());
    assert_eq!(
        old,
        "the saved state of extension 'invoices' has version 1, not 2"
    );
    let none = refused(&|j| j["extensions"] = serde_json::json!({}));
    assert_eq!(none, "there is no saved state of extension 'invoices'");
    let other = refused(&|j| j["extensions"]["other"] = j["extensions"]["invoices"].clone());
    assert_eq!(
        other,
        "the product has no extension 'other', but the saved account has"
    );
    let bad = refused(&|j| j["extensions"]["invoices"]["state"] = 7.into());
    assert!(bad.starts_with("the saved state of extension 'invoices' cannot be read"));
}

/// Counts nights and the transactions it hears, from a number of the product. It posts 2 each
/// night. If it is unsteady, every other run of 5 January has 1 more, in its posting or its count.
struct Counter;
static RUNS: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Count {
    first: Decimal,
    nights: u32,
    heard: Vec<String>,
}

impl Extension for Counter {
    const NAME: &'static str = "counter";
    const VERSION: u32 = 1;
    /// The type it posts, and whether its postings and its count are unsteady.
    type Config = (String, bool, bool);
    type State = Count;
    fn check(_: &Self::Config, _: &AccountType) -> Result<(), Error> {
        Ok(())
    }
    fn open(_: &Self::Config, context: &ExtensionContext) -> Result<Count, Error> {
        assert_eq!(context.start_date(), context.day());
        let first = context.number("base")?;
        Ok(Count {
            first,
            nights: 0,
            heard: Vec::new(),
        })
    }
    fn on_event(
        (own, posting, counting): &Self::Config,
        context: &ExtensionContext,
        event: &ExtensionEvent,
        mut count: StateMut<Self>,
    ) -> Result<Vec<(String, Decimal)>, Error> {
        match event {
            ExtensionEvent::Transaction {
                transaction_type, ..
            } => {
                count.heard.push((*transaction_type).into());
            }
            ExtensionEvent::EndOfDay => {
                let more = match (*posting || *counting) && context.day() == d(1, 5) {
                    true => RUNS.fetch_add(1, Ordering::Relaxed) % 2,
                    false => 0,
                };
                count.nights += 1 + more * u32::from(*counting);
                let amount = 2 + more * u32::from(*posting);
                return Ok(vec![(own.clone(), amount.into())]);
            }
            _ => {}
        }
        Ok(Vec::new())
    }
}

/// `own` triggers `after`, a posting of 1. Neither it nor `hidden` is heard.
fn counter(own: &str, posting: bool, counting: bool) -> AccountTypeRuntime {
    let mut p = AccountType::new("counted");
    p.max_back_value_days = 40;
    p.add_position_type("total");
    p.add_property_type("begin");
    for name in ["seen", "own", "after"] {
        p.add_transaction_type(name, false).credit("total");
    }
    p.add_transaction_type("hidden", true)
        .credit("total")
        .internal();
    p.add_trigger_transaction("after", "own", "after", "1");
    p.add_named_formula("base", "account.begin * 2");
    let config = serde_json::json!([own, posting, counting]);
    p.extensions.insert(
        "counter".into(),
        ExtensionSettings {
            version: 1,
            config,
            publish: Vec::new(),
        },
    );
    AccountTypeRuntime::builder(p)
        .extension::<Counter>()
        .build()
        .unwrap()
}

fn count(first: Decimal, nights: u32, heard: &[&str]) -> Count {
    let heard = heard.iter().map(|&h| h.into()).collect();
    Count {
        first,
        nights,
        heard,
    }
}

/// A forecast does the same, and again when it is repeated.
#[test]
fn an_extension_does_not_hear_its_own_postings_nor_what_they_trigger() {
    let rt = counter("own", false, false);
    let params = OpenParams::new(d(1, 1)).with_property("begin", dec!(3));
    let mut acc = rt.open_live(params.clone()).unwrap();
    rt.post(&mut acc, &tx("seen", dec!(1), d(1, 1))).unwrap();
    rt.advance(&mut acc, d(1, 5)).unwrap();
    let expected = count(dec!(6), 4, &["seen"]);
    assert_eq!(acc.extension_state::<Counter>(), Some(&expected));
    assert_eq!(rt.position(&acc, "total").unwrap(), dec!(13)); // 1, and four nights of 2 and 1

    let seen = || group_by_date(vec![tx("seen", dec!(1), d(1, 1))]);
    let mut forecast = rt.open(params).unwrap();
    let mut view = rt.projection(&acc).unwrap();
    for _ in 0..2 {
        rt.forecast_with_external(&mut forecast, d(1, 5), &seen())
            .unwrap();
        assert_eq!(forecast.extension_state::<Counter>(), Some(&expected));
        assert_eq!(rt.position(&forecast, "total").unwrap(), dec!(13));
        rt.forecast(&mut view, d(1, 7)).unwrap();
        let later = count(dec!(6), 6, &["seen"]);
        assert_eq!(view.extension_state::<Counter>(), Some(&later));
        assert_eq!(rt.position(&view, "total").unwrap(), dec!(19));
    }

    let pending = rt.pending(&acc).unwrap();
    rt.roll(&mut acc, &pending).unwrap();
    assert_eq!(acc.extension_state::<Counter>().unwrap().nights, 5);

    // a change from the first day also changes how the state begins
    let history = rt.take_postings(&mut acc).unwrap();
    let (name, from) = ("begin".into(), d(1, 1));
    let change = AccountChange::Property {
        name,
        from,
        value: dec!(4),
    };
    rt.apply_changes(&mut acc, &[change], &history).unwrap();
    let changed = count(dec!(8), 5, &["seen"]);
    assert_eq!(acc.extension_state::<Counter>(), Some(&changed));
}

/// In what is posted, in a posting that only the balances show, or in nothing but its state.
#[test]
fn an_extension_that_does_not_repeat_itself_is_found() {
    for (own, posting, counting, message) in [
        ("own", true, false, "1 more of 'own' on 2027-01-05"),
        ("hidden", true, false, "other balances"),
        ("own", false, true, "another extension state"),
    ] {
        let rt = counter(own, posting, counting);
        RUNS.store(0, Ordering::Relaxed);
        let params = OpenParams::new(d(1, 1)).with_property("begin", dec!(3));
        let mut acc = rt.open_live(params).unwrap();
        rt.advance(&mut acc, d(1, 9)).unwrap();
        let mut all = rt.take_postings(&mut acc).unwrap();
        let from = |all: &[Transaction], day| {
            let past = all.iter().filter(|t| t.value_date >= d(1, day));
            past.cloned().collect::<Vec<_>>()
        };
        rt.check_run_again(&acc, d(1, 6), &from(&all, 6)).unwrap();
        let check = rt.check_run_again(&acc, d(1, 3), &from(&all, 3));
        let error = check.unwrap_err().to_string();
        assert!(error.contains(&format!("running again gives {message}")));

        // a late entry does not run the days before it again, so they stay as they are
        let copies = |acc: &LiveAccount| {
            let mut copies = rt.save_state(acc).unwrap().extension_snapshots;
            copies.retain(|(day, _)| *day <= d(1, 6));
            copies
        };
        let before = copies(&acc);
        assert_eq!(before.len(), 6);
        let late = tx("seen", dec!(1), d(1, 6));
        let ok = rt.post_back_valued(&mut acc, &late, &from(&all, 6));
        assert_eq!(ok.unwrap(), PostOutcome::Posted);
        all = rt.take_postings(&mut acc).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(copies(&acc), before);
        assert_eq!(acc.extension_state::<Counter>().unwrap().nights, 8);
    }
}

fn on(day: i64) -> Date {
    plus(d(1, 10), day)
}

/// Kind, amount, value date and how many days late it is entered.
fn entries() -> impl Strategy<Value = Vec<(bool, u32, i64, i64)>> {
    prop::collection::vec((any::<bool>(), 1..90_u32, 0..100_i64, 0..40_i64), 1..12)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(150))]
    /// Entered late, in time, through a pending day-end, through storage or as a forecast: the same
    /// sums for each day and type, and the same state.
    #[test]
    fn every_way_to_run_an_account_gives_the_same(mut entries in entries()) {
        let rt = runtime(product()).unwrap();
        // the order within a day is the order of entry
        entries.sort_by_key(|(_, _, day, late)| day + late);
        let transaction = |&(buys, amount, day, _): &(bool, u32, i64, i64)| {
            match (buys, amount % 2) {
                (true, _) => tx("purchase", amount.into(), on(day)),
                (_, 0) => tx("payment", amount.into(), on(day)),
                _ => payment_of(d(3, 10), amount.into(), on(day)),
            }
        };
        let end = 140;
        let mut late = Host::open(&rt);
        for day in 0..=end {
            late.to(on(day));
            for e in entries.iter().filter(|e| e.2 + e.3 == day) {
                late.post(&transaction(e));
            }
        }
        let history = late.history(on(end - 40));
        let history = PostingHistory { postings: &history, details: &late.details };
        rt.check_run_again(&late.acc, on(end - 40), history).unwrap();

        let mut in_time = Host::open(&rt);
        for day in 0..=end {
            in_time.to(on(day));
            for e in entries.iter().filter(|e| e.2 == day) {
                in_time.post(&transaction(e));
            }
        }
        prop_assert_eq!(late.sums(), in_time.sums());
        prop_assert_eq!(late.invoices(), in_time.invoices());
        prop_assert_eq!(late.acc.positions(), in_time.acc.positions());

        let mut stored = Host::open(&rt);
        for day in 0..=end {
            if day > 0 {
                let pending = serde_json::to_string(&rt.pending(&stored.acc).unwrap()).unwrap();
                rt.roll(&mut stored.acc, &serde_json::from_str(&pending).unwrap()).unwrap();
                stored.take();
            }
            for e in entries.iter().filter(|e| e.2 == day) {
                stored.post(&transaction(e));
            }
            let state = serde_json::to_string(&rt.save_state(&stored.acc).unwrap()).unwrap();
            stored.acc = rt.load_state(serde_json::from_str(&state).unwrap()).unwrap();
        }
        prop_assert_eq!(&stored.all, &in_time.all);
        prop_assert_eq!(&stored.details, &in_time.details);
        prop_assert_eq!(rt.save_state(&stored.acc), rt.save_state(&in_time.acc));

        // a forecast from the start, and one from a live account half way, stored and read again
        let external = |from: i64| {
            let later = entries.iter().filter(|e| e.2 >= from);
            group_by_date(later.map(&transaction).collect())
        };
        let mut forecast = rt.open(params()).unwrap();
        for _ in 0..2 {
            rt.forecast_with_external(&mut forecast, on(end), &external(0)).unwrap();
            let bare = |t: &Transaction| (t.value_date, t.transaction_type, t.amount);
            let made: Vec<_> = forecast.transactions().iter().map(bare).collect();
            prop_assert_eq!(made, in_time.all.iter().map(bare).collect::<Vec<_>>());
            prop_assert_eq!(forecast.extension_state::<Invoices>(), Some(in_time.invoices()));
        }
        let mut half = Host::open(&rt);
        for day in 0..70 {
            half.to(on(day));
            for e in entries.iter().filter(|e| e.2 == day) {
                half.post(&transaction(e));
            }
        }
        half.to(on(70));
        let view = serde_json::to_string(&rt.projection(&half.acc).unwrap()).unwrap();
        let mut view = rt.reopen(serde_json::from_str(&view).unwrap()).unwrap();
        rt.forecast_with_external(&mut view, on(end), &external(70)).unwrap();
        prop_assert_eq!(view.positions(), in_time.acc.positions());
        prop_assert_eq!(view.extension_state::<Invoices>(), Some(in_time.invoices()));
        let json = serde_json::to_string(&half.acc).unwrap();
        let again = rt.reopen_live(serde_json::from_str(&json).unwrap()).unwrap();
        prop_assert_eq!(rt.save_state(&again), rt.save_state(&half.acc));
    }
}
