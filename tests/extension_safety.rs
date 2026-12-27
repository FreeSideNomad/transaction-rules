//! What a failed call, another runtime, a store of JSON and a stale day-end can do to the state of an
//! extension: nothing.
mod common;
use common::rules::d as on;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use transaction_rules::*;

/// Posts a fee each night, remembers what payments were for, and fails on one day.
struct Fees;

#[derive(Deserialize)]
struct Terms {
    fee: Decimal,
    fail_on: Option<Date>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Heard {
    details: Vec<Value>,
    level: f64,
}

fn hear(
    terms: &Terms,
    context: &ExtensionContext,
    event: &ExtensionEvent,
    mut heard: impl std::ops::DerefMut<Target = Heard>,
) -> Result<Vec<(String, Decimal)>, Error> {
    if let ExtensionEvent::Transaction { detail, .. } = event {
        heard.details.extend(detail.map(Clone::clone));
        heard.level = detail.and_then(Value::as_f64).unwrap_or(heard.level);
    }
    if *event != ExtensionEvent::EndOfDay {
        return Ok(Vec::new());
    }
    if Some(context.day()) == terms.fail_on {
        return Err(Error::InvalidParams("no".into()));
    }
    Ok(vec![("fee".into(), terms.fee)])
}

impl Extension for Fees {
    const NAME: &'static str = "fees";
    const VERSION: u32 = 1;
    type Config = Terms;
    type State = Heard;

    fn check(_: &Terms, _: &AccountType) -> Result<(), Error> {
        Ok(())
    }
    fn open(_: &Terms, _: &ExtensionContext) -> Result<Heard, Error> {
        Ok(Heard::default())
    }
    fn on_event(
        terms: &Terms,
        context: &ExtensionContext,
        event: &ExtensionEvent,
        heard: StateMut<Self>,
    ) -> Result<Vec<(String, Decimal)>, Error> {
        hear(terms, context, event, heard)
    }
}

/// Another extension, which some versions of the product have too.
struct Other;

impl Extension for Other {
    const NAME: &'static str = "other";
    const VERSION: u32 = 1;
    type Config = Value;
    /// JSON has no maps with such keys, so this state can only be saved while it is empty.
    type State = BTreeMap<(u8, u8), u8>;

    fn check(_: &Value, _: &AccountType) -> Result<(), Error> {
        Ok(())
    }
    fn open(_: &Value, _: &ExtensionContext) -> Result<Self::State, Error> {
        Ok(BTreeMap::new())
    }
    fn on_event(
        _: &Value,
        _: &ExtensionContext,
        event: &ExtensionEvent,
        mut state: StateMut<Self>,
    ) -> Result<Vec<(String, Decimal)>, Error> {
        if matches!(event, ExtensionEvent::Transaction { .. }) {
            state.insert((1, 1), 1);
        }
        Ok(Vec::new())
    }
}

/// Writes down what it hears, and starts with a term of the account.
struct Diary;

/// What `Diary` does that an extension must not do: something else each time.
static TIMES: AtomicU32 = AtomicU32::new(0);

impl Extension for Diary {
    const NAME: &'static str = "diary";
    const VERSION: u32 = 1;
    /// `""`, or what to do differently each time: `"state"` or `"posting"`.
    type Config = String;
    type State = Vec<String>;

    fn check(_: &String, _: &AccountType) -> Result<(), Error> {
        Ok(())
    }
    fn open(_: &String, context: &ExtensionContext) -> Result<Vec<String>, Error> {
        Ok(vec![format!("limit {}", context.number("limit")?)])
    }
    fn on_event(
        wrong: &String,
        context: &ExtensionContext,
        event: &ExtensionEvent,
        mut diary: StateMut<Self>,
    ) -> Result<Vec<(String, Decimal)>, Error> {
        let what = match event {
            ExtensionEvent::StartOfDay => "start",
            ExtensionEvent::EndOfDay => "end",
            ExtensionEvent::Transaction {
                transaction_type, ..
            } => {
                let times = TIMES.fetch_add(1, Ordering::Relaxed);
                if wrong == "posting" {
                    return Ok(vec![("hidden".into(), times.into())]);
                }
                if wrong == "state" {
                    diary.push(times.to_string());
                }
                transaction_type
            }
            _ => "?",
        };
        diary.push(format!("{} {what}", context.day().day()));
        Ok(Vec::new())
    }
}

fn diary(wrong: &str) -> AccountTypeRuntime {
    let mut p = runtime(1, &[]).product().clone();
    p.add_property_type("limit");
    p.add_position_type("hidden");
    let hidden = p.add_transaction_type("hidden", false);
    hidden.credit("hidden").internal();
    let settings = json!({"version": 1, "config": wrong});
    let settings = serde_json::from_value(settings).unwrap();
    p.extensions.insert("diary".into(), settings);
    let builder = AccountTypeRuntime::builder(p).extension::<Diary>();
    builder.build().unwrap()
}

fn limit() -> OpenParams {
    OpenParams::new(d(1, 1)).with_property("limit", dec!(5))
}

fn d(month: i8, day: i8) -> Date {
    on(2027, month, day)
}

fn runtime(version: u32, extensions: &[(&str, Value)]) -> AccountTypeRuntime {
    let mut p = AccountType::new("p");
    p.version = version;
    p.compatible_versions = (1..version).collect();
    p.max_back_value_days = 5;
    p.add_position_type("balance");
    p.add_position_type("fees");
    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("fee", false).credit("fees");
    for (name, config) in extensions {
        let settings = json!({"version": 1, "config": config});
        let settings = serde_json::from_value(settings).unwrap();
        p.extensions.insert((*name).into(), settings);
    }
    p.extension_order = extensions.iter().map(|(name, _)| (*name).into()).collect();
    let builder = AccountTypeRuntime::builder(p).extension::<Fees>();
    builder.extension::<Other>().build().unwrap()
}

fn fees(version: u32, fee: &str) -> AccountTypeRuntime {
    runtime(version, &[("fees", json!({"fee": fee}))])
}

fn open(rt: &AccountTypeRuntime) -> LiveAccount {
    rt.open_live(OpenParams::new(d(1, 1))).unwrap()
}

fn deposit(amount: Decimal, day: Date) -> ExternalTransaction {
    ExternalTransaction::new("deposit", amount, day)
}

fn json<T: Serialize + serde::de::DeserializeOwned>(value: &T) -> T {
    serde_json::from_str(&serde_json::to_string(value).unwrap()).unwrap()
}

/// The days before the failure are more than the window, so all that was issued had left it.
#[test]
fn an_advance_that_fails_beyond_the_window_changes_nothing() {
    let config = json!({"fee": "1", "fail_on": "2027-01-20"});
    let rt = runtime(1, &[("fees", config)]);
    let mut acc = open(&rt);
    rt.advance(&mut acc, d(1, 10)).unwrap();
    rt.post(&mut acc, &deposit(dec!(1000), d(1, 10))).unwrap();
    let stored = rt.take_postings(&mut acc).unwrap();
    let before = rt.save_state(&acc).unwrap();
    rt.advance(&mut acc, d(1, 25)).unwrap_err();
    assert_eq!(rt.save_state(&acc).unwrap(), before);

    let from = d(1, 9);
    let late = deposit(dec!(1), from);
    assert!(rt.post_back_valued(&mut acc, &late, &[]).is_err());
    let since: Vec<_> = stored
        .into_iter()
        .filter(|t| t.value_date >= from)
        .collect();
    rt.post_back_valued(&mut acc, &late, &since).unwrap();
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(1001));
}

/// The same without an extension, where a formula fails: 1 / (20 January - the day).
#[test]
fn a_formula_that_fails_beyond_the_window_changes_nothing() {
    let mut p = AccountType::new("p");
    p.max_back_value_days = 5;
    p.add_position_type("fees");
    p.add_date_type("last");
    p.add_transaction_type("fee", false).credit("fees");
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    let amount = "1 / (account.last - value_date)";
    p.add_scheduled_transaction("fee", "daily", Timing::EndOfDay, "fee", amount);
    let rt = AccountTypeRuntime::new(p).unwrap();
    let params = OpenParams::new(d(1, 1)).with_date("last", d(1, 20));
    let mut acc = rt.open_live(params).unwrap();
    rt.advance(&mut acc, d(1, 10)).unwrap();
    rt.take_postings(&mut acc).unwrap();
    let before = rt.save_state(&acc).unwrap();
    rt.advance(&mut acc, d(1, 25)).unwrap_err();
    assert_eq!(rt.save_state(&acc).unwrap(), before);
}

/// A state is a value: it can go from one runtime to another without JSON between them.
#[test]
fn a_state_that_was_never_json_loads_like_one_that_was() {
    let (old, new) = (fees(1, "1"), fees(2, "2"));
    let acc = open(&old);
    let night = |mut acc: LiveAccount| {
        new.advance(&mut acc, d(1, 2)).unwrap();
        new.position(&acc, "fees").unwrap()
    };
    let state = old.save_state(&acc).unwrap();
    assert_eq!(night(new.load_state(json(&state)).unwrap()), dec!(2));
    assert_eq!(night(new.load_state(state).unwrap()), dec!(2));
    assert_eq!(night(new.reopen_live(acc).unwrap()), dec!(2));

    let two = runtime(2, &[("fees", json!({"fee": "2"})), ("other", json!({}))]);
    let none = runtime(2, &[]);
    let other = runtime(2, &[("other", json!({}))]);
    for (rt, why) in [
        (two, "there is no saved state of extension 'other'"),
        (none, "the product has no extension 'fees'"),
        (other, "there is no saved state of extension 'other'"),
    ] {
        let state = old.save_state(&open(&old)).unwrap();
        for state in [json(&state), state] {
            let says = rt.load_state(state).unwrap_err().to_string();
            assert!(says.contains(why), "{says}");
        }
    }
}

/// Within one runtime a state stays what it is. This one cannot be JSON.
#[test]
fn a_state_of_this_runtime_is_not_converted() {
    let rt = runtime(1, &[("other", json!({}))]);
    let mut acc = open(&rt);
    rt.post(&mut acc, &deposit(dec!(5), d(1, 1))).unwrap();
    rt.take_postings(&mut acc).unwrap();
    let pending = rt.pending(&acc).unwrap();
    rt.roll(&mut acc, &pending).unwrap();
    let state = rt.save_state(&acc).unwrap();
    assert!(serde_json::to_string(&state).is_err());
    let loaded = rt.load_state(state).unwrap();
    assert_eq!(loaded.extension_state::<Other>().unwrap().len(), 1);
    assert!(format!("{loaded:?}").contains("[\"other\"]"));
}

/// The events of a day come in the same order live and in a forecast.
#[test]
fn a_forecast_tells_an_extension_the_same() {
    let rt = diary("");
    let payment = deposit(dec!(5), d(1, 1));
    let mut live = rt.open_live(limit()).unwrap();
    rt.post(&mut live, &payment).unwrap();
    rt.advance(&mut live, d(1, 3)).unwrap();
    let expected = [
        "limit 5",
        "1 start",
        "1 deposit",
        "1 end",
        "2 start",
        "2 end",
        "3 start",
    ];
    assert_eq!(live.extension_state::<Diary>().unwrap(), &expected);

    let mut forecast = rt.open(limit()).unwrap();
    let external = [(d(1, 1), vec![payment])].into();
    rt.forecast_with_external(&mut forecast, d(1, 3), &external)
        .unwrap();
    assert_eq!(forecast.extension_state::<Diary>().unwrap(), &expected);
}

/// The state from before the first day is made again, with the terms as they are now.
#[test]
fn a_term_changed_from_the_first_day_leaves_no_old_copy() {
    let rt = diary("");
    let mut acc = rt.open_live(limit()).unwrap();
    rt.advance(&mut acc, d(1, 3)).unwrap();
    let change = AccountChange::Property {
        name: "limit".into(),
        from: d(1, 1),
        value: dec!(99),
    };
    rt.apply_changes(&mut acc, &[change], &[]).unwrap();
    assert_eq!(acc.extension_state::<Diary>().unwrap()[0], "limit 99");
    let state = rt.save_state(&acc).unwrap();
    let days: Vec<_> = state.extension_snapshots.iter().map(|(d, _)| *d).collect();
    assert_eq!(days, [d(1, 1), d(1, 2), d(1, 3)]);
    assert!(!format!("{:?}", state.extension_snapshots).contains("limit 5"));
    rt.check_run_again(&acc, d(1, 1), &[]).unwrap();
}

/// Something that is different each time on the last day only: no copy of a day shows it.
#[test]
fn check_run_again_looks_at_the_last_day() {
    for (wrong, why) in [
        ("state", "another extension state"),
        ("posting", "other balances"),
    ] {
        let rt = diary(wrong);
        let mut acc = rt.open_live(limit()).unwrap();
        rt.post(&mut acc, &deposit(dec!(5), d(1, 1))).unwrap();
        let history = rt.take_postings(&mut acc).unwrap();
        let says = rt.check_run_again(&acc, d(1, 1), &history).unwrap_err();
        assert!(says.to_string().contains(why), "{says}");
    }
}

/// The payment was undone and entered again for another invoice after the day-end was computed. All
/// numbers are the same.
#[test]
fn a_day_end_of_another_state_is_stale() {
    let rt = fees(1, "0");
    let post = |invoice: &str| {
        let mut acc = open(&rt);
        let payment = deposit(dec!(5), d(1, 1)).with_detail(invoice);
        rt.post(&mut acc, &payment).unwrap();
        acc
    };
    let pending = rt.pending(&post("A")).unwrap();
    let mut b = post("B");
    let before = serde_json::to_value(&b).unwrap();
    for pending in [json(&pending), pending.clone()] {
        let stale = rt.roll(&mut b, &pending).unwrap_err();
        let reason = PendingStaleReason::AccountChanged;
        assert!(
            matches!(stale, Error::StalePending { reason: ref r, .. } if *r == reason),
            "{stale}"
        );
        assert_eq!(serde_json::to_value(&b).unwrap(), before);
    }
    for pending in [json(&pending), pending] {
        rt.roll(&mut post("A"), &pending).unwrap();
    }
}

/// Numbers that JSON readers often get wrong by the last bit.
#[test]
fn a_fraction_in_a_detail_or_a_state_survives_json() {
    let rt = fees(1, "1");
    for n in 1..2_000_u32 {
        let level = f64::from(n) / 7.0;
        assert_eq!(json(&level).to_bits(), level.to_bits());
    }
    let mut acc = open(&rt);
    let level = 1.171_428_571_428_571_5_f64;
    let payment = deposit(dec!(5), d(1, 1)).with_detail(level);
    rt.post(&mut acc, &payment).unwrap();
    rt.advance(&mut acc, d(1, 3)).unwrap();
    let postings = json(&rt.take_postings(&mut acc).unwrap());
    let details = json(&rt.take_details(&mut acc).unwrap());
    let history = PostingHistory::new(&postings, &details);
    let mut acc = rt.load_state(json(&rt.save_state(&acc).unwrap())).unwrap();
    rt.check_run_again(&acc, d(1, 1), history).unwrap();
    rt.post_back_valued(&mut acc, &deposit(dec!(1), d(1, 1)), history)
        .unwrap();
}

/// The digest of a detail is saved with the account. It must be the same in every build and for every
/// order of the keys. The number was computed once and is written down here.
#[test]
fn a_detail_has_one_digest() {
    let rt = fees(1, "0");
    let issued = |detail: &str| {
        let mut acc = open(&rt);
        let detail: Value = serde_json::from_str(detail).unwrap();
        let payment = deposit(dec!(5), d(1, 1)).with_detail(detail);
        rt.post(&mut acc, &payment).unwrap();
        rt.take_postings(&mut acc).unwrap();
        rt.take_details(&mut acc).unwrap();
        rt.save_state(&acc).unwrap().issued[0].postings
    };
    let one = issued(r#"{"to": [7, 1.5, null, true], "for": {"a": "x", "b": -1}}"#);
    let same = issued(r#"{"for": {"b": -1, "a": "x"}, "to": [7, 1.50, null, true]}"#);
    assert_eq!(one, same);
    assert_eq!(one, 4_897_011_823_889_250_565);
    // Each of these is another detail.
    let all = [
        r#""1""#,
        "1",
        "1.0",
        "-1",
        "true",
        "false",
        "[]",
        "{}",
        "[null]",
        "[1]",
        r#"["1"]"#,
        "[[1]]",
        "[1, 1]",
        r#"{"a": 1}"#,
        r#"{"a": "1"}"#,
        r#"{"b": 1}"#,
        r#"["a", 1]"#,
        r#"{"a": {"b": 1}}"#,
        r#"{"a": {}, "b": 1}"#,
        r#"["ab", "c"]"#,
        r#"["a", "bc"]"#,
        "18446744073709551615",
        "18446744073709551614",
        "0.1",
        "0.2",
    ];
    let digests: std::collections::BTreeSet<_> = all.iter().map(|detail| issued(detail)).collect();
    assert_eq!(digests.len(), all.len());
}
/// `null` is what a store gives for no detail, so it is none.
#[test]
fn null_is_no_detail() {
    assert_eq!(
        deposit(dec!(5), d(1, 1)).with_detail(Value::Null),
        deposit(dec!(5), d(1, 1))
    );
    let rt = fees(1, "0");
    let mut acc = open(&rt);
    let mut payment = deposit(dec!(5), d(1, 1));
    payment.detail = Some(Box::new(Value::Null));
    rt.post(&mut acc, &payment).unwrap();
    assert!(rt.take_details(&mut acc).unwrap().0.is_empty());
    assert!(acc.extension_state::<Fees>().unwrap().details.is_empty());
}

/// The test for extensions finds a state that cannot be saved.
#[test]
fn check_run_again_finds_a_state_that_json_cannot_hold() {
    let rt = runtime(1, &[("other", json!({}))]);
    let mut acc = open(&rt);
    rt.check_run_again(&acc, d(1, 1), &[]).unwrap();
    rt.post(&mut acc, &deposit(dec!(5), d(1, 1))).unwrap();
    let history = rt.take_postings(&mut acc).unwrap();
    let says = rt.check_run_again(&acc, d(1, 1), &history).unwrap_err();
    assert!(says.to_string().contains("cannot be saved"), "{says}");
}
