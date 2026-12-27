//! What a call changed in the numbers of extensions that a product publishes.
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::jiff::civil::date;
use transaction_rules::*;

/// A bill and its payment. A bill is late from the day after it, and very late from the third day on.
struct Bill;

impl Extension for Bill {
    const NAME: &'static str = "bill";
    const VERSION: u32 = 1;
    type Config = ();
    type State = Option<Date>;

    fn check((): &(), _: &AccountType) -> Result<(), Error> {
        Ok(())
    }
    fn open((): &(), _: &ExtensionContext) -> Result<Self::State, Error> {
        Ok(None)
    }
    fn on_event(
        (): &(),
        context: &ExtensionContext,
        event: &ExtensionEvent,
        mut since: StateMut<Self>,
    ) -> Result<Vec<(String, Decimal)>, Error> {
        match event {
            ExtensionEvent::Transaction {
                transaction_type: "billed",
                ..
            } => *since = Some(context.day()),
            ExtensionEvent::Transaction { .. } => *since = None,
            _ => {}
        }
        Ok(Vec::new())
    }
    fn numbers((): &()) -> Vec<String> {
        ["level", "days"].map(String::from).into()
    }
    fn number((): &(), since: &Self::State, name: &str, day: Date) -> Decimal {
        let days = since.map_or(0, |since| (day - since).get_days());
        match name {
            "days" => days.into(),
            _ if days >= 3 => dec!(2),
            _ => days.min(1).into(),
        }
    }
    fn dates((): &()) -> Vec<String> {
        vec!["since".into()]
    }
}

fn product(publish: &[&str]) -> AccountType {
    let mut p = AccountType::new("bills");
    p.max_back_value_days = 30;
    p.add_transaction_type("billed", false);
    p.add_transaction_type("paid", false);
    let settings = ExtensionSettings {
        version: 1,
        config: serde_json::Value::Null,
        publish: publish.iter().map(|&n| n.into()).collect(),
    };
    p.extensions.insert("bill".into(), settings);
    p
}

fn build(p: AccountType) -> Result<AccountTypeRuntime, Error> {
    AccountTypeRuntime::builder(p).extension::<Bill>().build()
}

fn day(n: i8) -> Date {
    date(2027, 1, n)
}

struct Host {
    rt: AccountTypeRuntime,
    acc: LiveAccount,
    all: Vec<Transaction>,
}

impl Host {
    fn open(publish: &[&str]) -> Self {
        let rt = build(product(publish)).unwrap();
        let acc = rt.open_live(OpenParams::new(day(1))).unwrap();
        let all = Vec::new();
        Self { rt, acc, all }
    }

    fn from(&self, on: Date) -> Vec<Transaction> {
        let past = self.all.iter().filter(|t| t.value_date >= on);
        past.cloned().collect()
    }

    /// What `call` changes.
    fn changes(&mut self, call: impl FnOnce(&mut Self)) -> Vec<(String, Decimal, Decimal)> {
        let before = self.rt.published_numbers(&self.acc).unwrap();
        call(self);
        let new = self.rt.take_postings(&mut self.acc).unwrap();
        self.all.extend(new);
        let changes = self.rt.number_changes(&before, &self.acc).unwrap();
        let changes = changes.into_iter();
        changes.map(|c| (c.name, c.before, c.after)).collect()
    }

    fn to(&mut self, on: Date) -> Vec<(String, Decimal, Decimal)> {
        self.changes(|h| h.rt.advance(&mut h.acc, on).unwrap())
    }

    fn post(&mut self, name: &str, on: Date) -> Vec<(String, Decimal, Decimal)> {
        let tx = ExternalTransaction {
            transaction_type: name.into(),
            amount: dec!(10),
            value_date: on,
            detail: None,
        };
        let past = self.from(on);
        self.changes(|h| {
            let outcome = match on == h.acc.business_date() {
                true => h.rt.post(&mut h.acc, &tx),
                false => h.rt.post_back_valued(&mut h.acc, &tx, &past),
            };
            assert_eq!(outcome.unwrap(), PostOutcome::Posted);
        })
    }
}

fn level(before: Decimal, after: Decimal) -> Vec<(String, Decimal, Decimal)> {
    vec![("bill.level".into(), before, after)]
}

#[test]
fn a_listed_number_is_told_when_it_changes() {
    let mut host = Host::open(&["level"]);
    assert_eq!(host.post("billed", day(1)), []);
    assert_eq!(host.to(day(2)), level(dec!(0), dec!(1)));
    // the days change, but nobody asked for them
    assert_eq!(host.to(day(3)), []);
    assert_eq!(host.to(day(4)), level(dec!(1), dec!(2)));
    // the payment came in on the 2nd: one change of today, not one for each day
    assert_eq!(host.post("paid", day(2)), level(dec!(2), dec!(0)));
    // taken back by its reversal
    let paid = host.all.iter().rfind(|t| !t.adjustment).unwrap().sequence;
    let past = host.from(day(2));
    let again = host.changes(|h| h.rt.reverse(&mut h.acc, paid, &past).unwrap());
    assert_eq!(again, level(dec!(0), dec!(2)));
}

/// Billed on the 1st and advanced over many days in one call: the change from the day before the
/// call to the day after it.
#[test]
fn the_list_gives_the_order() {
    let mut host = Host::open(&["days", "level"]);
    host.post("billed", day(1));
    let days = ("bill.days".to_string(), dec!(0), dec!(9));
    let level = ("bill.level".to_string(), dec!(0), dec!(2));
    assert_eq!(host.to(day(10)), [days, level]);
}

#[test]
fn nothing_listed_nothing_told() {
    let mut host = Host::open(&[]);
    host.post("billed", day(1));
    assert_eq!(host.rt.published_numbers(&host.acc).unwrap(), []);
    assert_eq!(host.to(day(10)), []);
    let json = serde_json::to_value(host.rt.product()).unwrap();
    assert_eq!(json["extensions"]["bill"].get("publish"), None);
}

#[test]
fn an_unknown_number_does_not_build() {
    // a date is not a number
    for name in ["levle", "since"] {
        let error = build(product(&["level", name])).unwrap_err().to_string();
        let expected = format!("extension 'bill' has no number '{name}' to publish");
        assert!(error.contains(&expected), "{error}");
    }
}

#[test]
fn numbers_of_another_product_are_refused() {
    let one = Host::open(&["level"]);
    let two = Host::open(&["level", "days"]);
    let before = one.rt.published_numbers(&one.acc).unwrap();
    assert!(two.rt.number_changes(&before, &two.acc).is_err());
    assert!(two.rt.published_numbers(&one.acc).is_err());
}
