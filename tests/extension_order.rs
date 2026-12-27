//! Two extensions in one product: the order in which they run, and what one reads of the other.
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde::Deserialize;
use transaction_rules::jiff::civil::date;
use transaction_rules::*;

/// The sales so far and the day of the last one. By name it comes after [`Bonus`].
struct Sales;

impl Extension for Sales {
    const NAME: &'static str = "sales";
    const VERSION: u32 = 1;
    type Config = ();
    type State = (Decimal, Option<Date>);

    fn check((): &(), _: &AccountType) -> Result<(), Error> {
        Ok(())
    }
    fn open((): &(), _: &ExtensionContext) -> Result<Self::State, Error> {
        Ok((dec!(1000), None))
    }
    fn on_event(
        (): &(),
        context: &ExtensionContext,
        event: &ExtensionEvent,
        mut state: StateMut<Self>,
    ) -> Result<Vec<(String, Decimal)>, Error> {
        if let ExtensionEvent::Transaction { amount, .. } = event {
            *state = (state.0 + amount, Some(context.day()));
        }
        Ok(Vec::new())
    }
    fn numbers((): &()) -> Vec<String> {
        vec!["sum".into()]
    }
    fn number((): &(), state: &Self::State, _: &str, _: Date) -> Decimal {
        state.0
    }
    fn dates((): &()) -> Vec<String> {
        vec!["last".into()]
    }
    fn date((): &(), state: &Self::State, _: &str, _: Date) -> Option<Date> {
        state.1
    }
}

/// Posts a tenth of the sales so far for each sale, and keeps what it has read.
struct Bonus;

#[derive(Deserialize)]
struct From {
    sum: String,
    last: String,
    reads: Vec<String>,
}

impl Extension for Bonus {
    const NAME: &'static str = "bonus";
    const VERSION: u32 = 1;
    type Config = From;
    type State = (Decimal, Option<Date>);

    fn check(_: &From, _: &AccountType) -> Result<(), Error> {
        Ok(())
    }
    /// It can read the other one from the start.
    fn open(from: &From, context: &ExtensionContext) -> Result<Self::State, Error> {
        Ok((context.number(&from.sum)?, None))
    }
    fn on_event(
        from: &From,
        context: &ExtensionContext,
        event: &ExtensionEvent,
        mut state: StateMut<Self>,
    ) -> Result<Vec<(String, Decimal)>, Error> {
        if *event == ExtensionEvent::EndOfDay {
            // before the first sale there is no date
            let last = context.date_if_any(&from.last)?;
            assert_eq!(last, state.1);
            assert_eq!(last.is_none(), context.date(&from.last).is_err());
        }
        let ExtensionEvent::Transaction { .. } = event else {
            return Ok(Vec::new());
        };
        *state = (context.number(&from.sum)?, Some(context.date(&from.last)?));
        Ok(vec![("bonus".into(), state.0 / Decimal::TEN)])
    }
    fn reads(from: &From) -> Vec<String> {
        from.reads.clone()
    }
}

/// `sum` is what the bonus reads: the number itself or a formula with it.
fn product(sum: &str, reads: &[&str], order: &[&str]) -> AccountType {
    let mut p = AccountType::new("shop");
    p.add_position_type("bonus");
    p.add_transaction_type("sale", false);
    p.add_transaction_type("bonus", false).credit("bonus");
    p.add_named_formula("twice", "account.sales.sum * 2");
    p.add_named_formula("next", "account.sales.last + days(1)");
    let config = serde_json::json!({"sum": sum, "last": "sales.last", "reads": reads});
    let settings = |config| ExtensionSettings {
        version: 1,
        config,
        publish: Vec::new(),
    };
    p.extensions.insert("bonus".into(), settings(config));
    p.extensions
        .insert("sales".into(), settings(serde_json::Value::Null));
    p.extension_order = order.iter().map(|&n| n.into()).collect();
    p
}

fn build(p: AccountType) -> Result<AccountTypeRuntime, Error> {
    AccountTypeRuntime::builder(p)
        .extension::<Bonus>()
        .extension::<Sales>()
        .build()
}

fn day(n: i8) -> Date {
    date(2027, 1, n)
}

fn sale(on: Date) -> ExternalTransaction {
    ExternalTransaction {
        transaction_type: "sale".into(),
        amount: dec!(50),
        value_date: on,
        detail: None,
    }
}

const READS: [&str; 2] = ["sales.sum", "sales.last"];

/// 1000 and a sale of 50 give 1050, so a bonus of 105. By name the bonus would come first and see
/// 1000. A formula that the later extension reads sees the same.
#[test]
fn a_later_extension_reads_an_earlier_one() {
    for (sum, first, bonus) in [
        ("sales.sum", dec!(1000), dec!(105)),
        ("twice", dec!(2000), dec!(210)),
    ] {
        let rt = build(product(sum, &READS, &["sales", "bonus"])).unwrap();
        let mut acc = rt.open_live(OpenParams::new(day(1))).unwrap();
        assert_eq!(acc.extension_state::<Bonus>(), Some(&(first, None)));
        rt.advance(&mut acc, day(3)).unwrap();
        // no sale yet: a formula cannot read its date
        let error = rt.evaluate(&acc, "account.next", day(3)).unwrap_err();
        assert!(error.to_string().contains("no date 'last'"), "{error}");
        rt.post(&mut acc, &sale(day(3))).unwrap();
        assert_eq!(rt.position(&acc, "bonus").unwrap(), bonus);
        let state = acc.extension_state::<Bonus>().unwrap();
        assert_eq!(*state, (bonus * Decimal::TEN, Some(day(3))));
        let next = rt.evaluate(&acc, "account.next", day(3)).unwrap();
        assert_eq!(next.as_date().unwrap(), day(4));

        let mut forecast = rt.open(OpenParams::new(day(1))).unwrap();
        let sales = group_by_date(vec![sale(day(3))]);
        rt.forecast_with_external(&mut forecast, day(4), &sales)
            .unwrap();
        assert_eq!(rt.position(&forecast, "bonus").unwrap(), bonus);
        assert_eq!(forecast.extension_state::<Bonus>(), Some(state));
    }
}

/// A name that is not a date, or not there, is an error also where the date may be missing.
#[test]
fn a_date_that_is_wrong_is_not_a_date_that_is_missing() {
    for (last, why) in [
        ("sales.sum", "'sales.sum' is a number, not a date"),
        ("sales.first", "unknown name 'sales.first'"),
        ("first", "'first'"),
        ("bonus.last", "unknown name 'bonus.last'"),
    ] {
        let mut p = product("sales.sum", &READS, &["sales", "bonus"]);
        p.extensions.get_mut("bonus").unwrap().config["last"] = last.into();
        let rt = build(p).unwrap();
        let mut acc = rt.open_live(OpenParams::new(day(1))).unwrap();
        let error = rt.advance(&mut acc, day(2)).unwrap_err().to_string();
        assert!(error.contains(why), "{error}");
    }
}

#[test]
fn a_wrong_order_does_not_build() {
    let refused = |p: AccountType, why: &str| {
        let error = build(p).expect_err(why).to_string();
        assert!(error.contains(why), "{error}");
    };
    for order in [
        &[][..],
        &["sales"],
        &["sales", "bonus", "sales"],
        &["sales", "bonsu"],
    ] {
        let p = product("sales.sum", &READS, order);
        refused(p, r#"must have each of ["bonus", "sales"] once"#);
    }
    let late = "'bonus' reads 'sales.sum', which no extension before it has";
    refused(product("sales.sum", &READS, &["bonus", "sales"]), late);
    let unknown = "'bonus' reads 'sales.total', which no extension before it has";
    let p = product("sales.sum", &["sales.total"], &["sales", "bonus"]);
    refused(p, unknown);

    // One extension needs no order, but a wrong one is refused.
    let mut p = product("sales.sum", &[], &[]);
    p.extensions.remove("bonus");
    assert!(build(p.clone()).is_ok());
    p.extension_order = vec!["bonus".into()];
    refused(p, r#"must have each of ["sales"] once"#);
}

/// An extension that does not say what it reads is stopped when it reads too early, also through a
/// formula.
#[test]
fn a_later_extension_cannot_be_read() {
    for sum in ["sales.sum", "twice"] {
        let rt = build(product(sum, &[], &["bonus", "sales"])).unwrap();
        let error = rt.open_live(OpenParams::new(day(1))).unwrap_err();
        assert!(error.to_string().contains("runs later"), "{error}");
    }
    // The same while an event is told: `last` is read only then.
    let rt = build(product("bonus", &[], &["bonus", "sales"])).unwrap();
    let mut acc = rt.open_live(OpenParams::new(day(1))).unwrap();
    let error = rt.post(&mut acc, &sale(day(1))).unwrap_err();
    assert!(error.to_string().contains("runs later"), "{error}");
}

#[test]
fn the_order_is_part_of_the_product() {
    let p = product("sales.sum", &READS, &["sales", "bonus"]);
    let json = serde_json::to_value(&p).unwrap();
    assert_eq!(
        json["extension_order"],
        serde_json::json!(["sales", "bonus"])
    );
    assert_eq!(serde_json::from_value::<AccountType>(json).unwrap(), p);
    let none = serde_json::to_value(AccountType::new("none")).unwrap();
    assert!(none.get("extension_order").is_none());
}
