//! Formulas can read every extension, number and date by its name, and by one name only one.
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde_json::json;
use transaction_rules::*;

struct Named;

#[derive(serde::Deserialize)]
struct Names {
    numbers: Vec<String>,
    dates: Vec<String>,
}

impl Extension for Named {
    const NAME: &'static str = "named";
    const VERSION: u32 = 1;
    type Config = Names;
    type State = ();

    fn check(_: &Names, _: &AccountType) -> Result<(), Error> {
        Ok(())
    }
    fn open(_: &Names, _: &ExtensionContext) -> Result<(), Error> {
        Ok(())
    }
    fn on_event(
        _: &Names,
        _: &ExtensionContext,
        _: &ExtensionEvent,
        _: StateMut<Self>,
    ) -> Result<Vec<(String, Decimal)>, Error> {
        Ok(Vec::new())
    }
    fn numbers(names: &Names) -> Vec<String> {
        names.numbers.clone()
    }
    fn dates(names: &Names) -> Vec<String> {
        names.dates.clone()
    }
}

fn build(numbers: &[&str], dates: &[&str]) -> Result<AccountTypeRuntime, String> {
    let mut p = AccountType::new("p");
    let config = json!({"numbers": numbers, "dates": dates});
    let settings = json!({"version": 1, "config": config});
    p.extensions
        .insert("named".into(), serde_json::from_value(settings).unwrap());
    let builder = AccountTypeRuntime::builder(p).extension::<Named>();
    builder.build().map_err(|e| e.to_string())
}

#[test]
fn names_can_be_read_in_a_formula() {
    assert!(build(&["level", "_2nd"], &["since"]).is_ok());
    for (numbers, dates, name) in [
        (vec!["over.due"], vec![], "over.due"),
        (vec![], vec!["due date"], "due date"),
        (vec![""], vec![], ""),
        (vec!["2nd"], vec![], "2nd"),
    ] {
        let why = build(&numbers, &dates).unwrap_err();
        let expected =
            format!("extension 'named' has the name '{name}', which no formula can read");
        assert_eq!(why, expected);
    }
}

#[test]
fn a_name_is_used_once() {
    let twice = "extension 'named' has two numbers or dates named 'due'";
    assert_eq!(build(&["due", "due"], &[]).unwrap_err(), twice);
    assert_eq!(build(&["due"], &["due"]).unwrap_err(), twice);
}

#[test]
fn a_transaction_can_be_made_with_and_without_a_detail() {
    let day = Date::new(2027, 1, 1).unwrap();
    let plain = ExternalTransaction::new("payment", dec!(5), day);
    let by_hand = ExternalTransaction {
        transaction_type: "payment".into(),
        amount: dec!(5),
        value_date: day,
        detail: None,
    };
    assert_eq!(plain, by_hand);
    let detail = plain.with_detail(json!({"invoice": 7})).detail;
    assert_eq!(detail, Some(Box::new(json!({"invoice": 7}))));
}
