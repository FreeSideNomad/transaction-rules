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

/// An extension that has nothing to read.
struct Silent;

impl Extension for Silent {
    const NAME: &'static str = "silent";
    const VERSION: u32 = 1;
    type Config = serde_json::Value;
    type State = u8;

    fn check(_: &Self::Config, _: &AccountType) -> Result<(), Error> {
        Ok(())
    }
    fn open(_: &Self::Config, _: &ExtensionContext) -> Result<u8, Error> {
        Ok(7)
    }
    fn on_event(
        _: &Self::Config,
        _: &ExtensionContext,
        _: &ExtensionEvent,
        state: StateMut<Self>,
    ) -> Result<Vec<(String, Decimal)>, Error> {
        assert!(format!("{state:?}").contains('7'));
        Ok(Vec::new())
    }
}

fn silent() -> AccountType {
    let mut p = AccountType::new("p");
    let settings = serde_json::from_value(json!({"version": 1, "config": {}})).unwrap();
    p.extensions.insert("silent".into(), settings);
    p
}

#[test]
fn what_an_extension_does_not_say_cannot_be_read() {
    let build = |p| AccountTypeRuntime::builder(p).extension::<Silent>().build();
    build(silent()).unwrap();
    // These would be the names of a number or a date if the defaults gave any.
    for field in ["xyzzy", "anything"] {
        let mut p = silent();
        p.add_constraint("c", &format!("account.silent.{field} == 0"), "r");
        assert!(build(p).is_err(), "{field}");
        let mut p = silent();
        let publish = &mut p.extensions.get_mut("silent").unwrap().publish;
        publish.push(field.into());
        assert!(build(p).is_err(), "{field}");
    }
}

/// A name without a value: the number is zero, and a formula that needs the date fails.
#[test]
fn a_named_number_is_zero_and_a_named_date_is_not_there() {
    let mut p = AccountType::new("p");
    p.add_position_type("balance");
    p.add_transaction_type("deposit", false).credit("balance");
    let config = json!({"numbers": ["level"], "dates": ["since"]});
    let settings = json!({"version": 1, "config": config});
    p.extensions
        .insert("named".into(), serde_json::from_value(settings).unwrap());
    let post = |formula: &str| {
        let mut p = p.clone();
        p.add_constraint("c", formula, "r");
        let rt = AccountTypeRuntime::builder(p)
            .extension::<Named>()
            .build()
            .unwrap();
        let day = Date::new(2027, 1, 1).unwrap();
        let mut acc = rt.open_live(OpenParams::new(day)).unwrap();
        rt.post(&mut acc, &ExternalTransaction::new("deposit", dec!(1), day))
    };
    let zero = post("account.named.level == 0").unwrap();
    assert!(matches!(zero, PostOutcome::Posted { .. }), "{zero:?}");
    assert!(post("account.named.since < value_date").is_err());
}

/// The day of an account is known before anything has read it.
#[test]
fn an_account_knows_its_day_when_opened_and_when_loaded() {
    let build = AccountTypeRuntime::builder(silent()).extension::<Silent>();
    let rt = build.build().unwrap();
    let day = |n| Date::new(2027, 1, n).unwrap();
    let mut acc = rt.open_live(OpenParams::new(day(5))).unwrap();
    assert_eq!(acc.value_date(), day(5));
    rt.advance(&mut acc, day(9)).unwrap();
    let state = rt.save_state(&acc).unwrap();
    let loaded = rt.load_state(state).unwrap();
    assert_eq!(loaded.value_date(), day(9));
}
