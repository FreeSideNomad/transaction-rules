//! What a host stores reads back the same from JSON and from `postcard`, a binary format that does not
//! describe itself.
#[path = "common/mortgage.rs"]
mod mortgage;

use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde::{Serialize, de::DeserializeOwned};
use transaction_rules::*;

fn d(year: i16, month: i8, day: i8) -> Date {
    Date::constant(year, month, day)
}

/// Written and read in both formats.
fn both<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) -> T {
    let json = serde_json::to_string(value).unwrap();
    assert_eq!(serde_json::from_str::<T>(&json).unwrap(), *value);
    let binary = postcard::to_stdvec(value).unwrap();
    let read = postcard::from_bytes::<T>(&binary).unwrap();
    assert_eq!(read, *value);
    // the scale of each decimal too, which `==` does not compare
    assert_eq!(serde_json::to_string(&read).unwrap(), json);
    read
}

/// Remembers what each deposit was for.
struct Purposes;

impl Extension for Purposes {
    const NAME: &'static str = "purposes";
    const VERSION: u32 = 1;
    type Config = ();
    type State = Vec<(Decimal, Option<String>)>;
    fn check((): &(), _: &AccountType) -> Result<(), Error> {
        Ok(())
    }
    fn open((): &(), _: &ExtensionContext) -> Result<Self::State, Error> {
        Ok(Vec::new())
    }
    fn on_event(
        (): &(),
        _: &ExtensionContext,
        event: &ExtensionEvent,
        mut state: StateMut<Self>,
    ) -> Result<Vec<(String, Decimal)>, Error> {
        if let ExtensionEvent::Transaction { amount, detail, .. } = event {
            state.push((*amount, detail.map(ToString::to_string)));
        }
        Ok(Vec::new())
    }
}

fn savings(with_extension: bool) -> AccountTypeRuntime {
    let mut p = AccountType::new("savings");
    p.max_back_value_days = 30;
    p.add_position_type("balance");
    p.add_property_type("rate");
    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("interest", false).credit("balance");
    let month = |name: &str| {
        let start = "account.start_date";
        ScheduleType::new(name, Frequency::Monthly, EndType::NoEnd, "1", start)
    };
    p.add_schedule_type(month("month"));
    p.add_schedule_type(month("month_end").with_day_of_month("31"));
    let amount = "account.balance * account.rate";
    let end = Timing::EndOfDay;
    p.add_scheduled_transaction("interest", "month_end", end, "interest", amount);
    if with_extension {
        let settings = r#"{"version": 1, "config": null}"#;
        let settings = serde_json::from_str(settings).unwrap();
        p.extensions.insert("purposes".into(), settings);
    }
    let runtime = AccountTypeRuntime::builder(p).extension::<Purposes>();
    runtime.build().unwrap()
}

fn deposit(detail: Option<&str>, value_date: Date) -> ExternalTransaction {
    ExternalTransaction {
        transaction_type: "deposit".into(),
        amount: dec!(100.10),
        value_date,
        detail: detail.map(|d| Box::new(serde_json::json!({ "for": d }))),
    }
}

/// An account that is stored after each step is the same as one that never is.
#[test]
fn a_live_account_with_its_postings_and_pending_day_end() {
    for with_extension in [false, true] {
        let rt = savings(with_extension);
        let run = |stored: bool| {
            let rate =
                PropertyValue::dated([(d(2027, 1, 1), dec!(0.010)), (d(2027, 2, 10), dec!(0.02))]);
            let params = OpenParams::new(d(2027, 1, 1)).with_property("rate", rate);
            let mut acc = rt.open_live(params).unwrap();
            let (mut all, mut details) = (Vec::new(), Details::default());
            let mut store = |acc: &mut LiveAccount| {
                all.extend(rt.take_postings(acc).unwrap());
                details.0.extend(rt.take_details(acc).unwrap().0);
                if stored {
                    all = both(&all);
                    details = both(&details);
                    *acc = rt.load_state(both(&rt.save_state(acc).unwrap())).unwrap();
                }
                (all.clone(), details.clone())
            };
            let first = deposit(Some("a boat"), d(2027, 1, 1));
            rt.post(&mut acc, &both(&first)).unwrap();
            store(&mut acc);
            rt.advance(&mut acc, d(2027, 1, 31)).unwrap();
            store(&mut acc);
            let pending = rt.pending(&acc).unwrap();
            let pending = if stored { both(&pending) } else { pending };
            rt.roll(&mut acc, &pending).unwrap();
            let (postings, details) = store(&mut acc);
            let rule = AccountRule {
                id: "holiday".into(),
                effective_from: d(2027, 2, 20),
                effective_to: None,
                recorded_on: d(2027, 2, 1),
                action: RuleAction::Suppress {
                    kind: RuleKind::ScheduledTransaction,
                    name: "interest".into(),
                },
            };
            let nothing: [Transaction; 0] = [];
            rt.apply_changes(&mut acc, &[AccountChange::Attach(rule)], &nothing)
                .unwrap();
            store(&mut acc);
            let from = d(2027, 1, 3);
            let past: Vec<_> = postings
                .into_iter()
                .filter(|t| t.value_date >= from)
                .collect();
            let history = PostingHistory {
                postings: &past,
                details: &details,
            };
            let late = deposit(None, d(2027, 1, 3));
            rt.post_back_valued(&mut acc, &late, history).unwrap();
            store(&mut acc);
            rt.advance(&mut acc, d(2027, 3, 2)).unwrap();
            (store(&mut acc), rt.save_state(&acc).unwrap())
        };
        let ((all, details), state) = run(false);
        assert_eq!(run(true), ((all.clone(), details.clone()), state.clone()));
        // 100.10 and 100.10 with 1 % for January; none for February
        assert_eq!(state.positions, [dec!(202.20)]);
        assert_eq!(details.0.len(), 1);
        assert!(all.iter().any(|t| t.adjustment && t.amount == dec!(1.00)));
        assert_eq!(
            state.extensions == ExtensionStates::default(),
            !with_extension
        );
    }
}

#[test]
fn a_loan_with_instalments() {
    let rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    let mut acc = rt.open_live(mortgage::params()).unwrap();
    rt.calculate_payment(&mut acc, true).unwrap();
    rt.take_postings(&mut acc).unwrap();
    let state = rt.save_state(&acc).unwrap();
    assert!(state.instalments.len() > 100);
    let loaded = rt.load_state(both(&state)).unwrap();
    assert_eq!(rt.save_state(&loaded).unwrap(), state);
}
