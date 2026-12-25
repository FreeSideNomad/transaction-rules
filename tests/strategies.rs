//! One account type, two products: a deposit whose interest is added to the balance or paid out.
//! Both are compared with the same products written out in full by hand (`strategies/*_in_full.json`).
mod common;
use common::rules::{d, rule, scheduled, suppress};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde_json::{Value, json};
use transaction_rules::*;

const DEPOSIT: &str = include_str!("../examples/products/savings/account_type.json");
const GROWTH: &str = include_str!("../examples/products/savings/growth_saver.json");
const GROWTH_IN_FULL: &str = include_str!("strategies/growth_saver_in_full.json");
const INCOME: &str = include_str!("../examples/products/savings/income_saver.json");
const INCOME_IN_FULL: &str = include_str!("strategies/income_saver_in_full.json");

fn read<T: serde::de::DeserializeOwned>(json: &str) -> T {
    serde_json::from_str(json).unwrap()
}

fn resolved(product: &str) -> AccountType {
    let deposit: AccountTypeDefinition = read(DEPOSIT);
    deposit.resolve(&read(product)).unwrap()
}

fn deposit(on: Date, amount: Decimal) -> ExternalTransaction {
    ExternalTransaction {
        transaction_type: "deposit".into(),
        amount,
        value_date: on,
        detail: None,
    }
}

/// 36,500.00 at 3.65 %, so 3.65 a night, until 10 March; then 3,650.00 more from 11 February on.
fn life(rt: &AccountTypeRuntime) -> (LiveAccount, Vec<Transaction>) {
    let params = OpenParams::new(d(2027, 1, 1)).with_property("annual_rate", dec!(0.0365));
    let mut acc = rt.open_live(params).unwrap();
    rt.post(&mut acc, &deposit(d(2027, 1, 1), dec!(36500)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 3, 10)).unwrap();
    let mut all = rt.take_postings(&mut acc).unwrap();
    let late = deposit(d(2027, 2, 11), dec!(3650));
    let since = all.iter().filter(|t| t.value_date >= late.value_date);
    let since: Vec<_> = since.cloned().collect();
    rt.post_back_valued(&mut acc, &late, &since).unwrap();
    all.extend(rt.take_postings(&mut acc).unwrap());
    (acc, all)
}

/// Each posting of a type: value date and amount.
fn of(rt: &AccountTypeRuntime, all: &[Transaction], name: &str) -> Vec<(Date, Decimal)> {
    let types = &rt.product().transaction_types;
    let of_type = all
        .iter()
        .filter(|t| types[usize::from(t.transaction_type)].name == name);
    of_type.map(|t| (t.value_date, t.amount)).collect()
}

#[test]
fn a_product_resolves_to_what_one_would_write_by_hand() {
    assert_eq!(resolved(GROWTH), read(GROWTH_IN_FULL));
    assert_eq!(resolved(INCOME), read(INCOME_IN_FULL));
}

/// Capitalised: January gives 31 x 3.65 = 113.15, so February has 36,613.15 and 28 x 3.661315 =
/// 102.52. The late 3,650.00 add 18 x 0.365 = 6.57 to that: 109.09 in all.
/// Paid out: 113.15, then 28 x 3.65 = 102.20, and 108.77 with the late deposit.
#[test]
fn both_run_like_the_products_written_by_hand() {
    let (jan, feb) = (d(2027, 1, 31), d(2027, 2, 28));
    let cases = [
        (
            GROWTH,
            GROWTH_IN_FULL,
            "interest_capitalized",
            [dec!(102.52), dec!(6.57)],
            dec!(40372.24), // 36,500.00 + 113.15 + 109.09 + 3,650.00
        ),
        (
            INCOME,
            INCOME_IN_FULL,
            "interest_paid",
            [dec!(102.20), dec!(6.57)],
            dec!(40150),
        ),
    ];
    for (product, in_full, interest, february, balance) in cases {
        let rt = AccountTypeRuntime::new(resolved(product)).unwrap();
        let by_hand = AccountTypeRuntime::new(read(in_full)).unwrap();
        let ((acc, all), (acc_by_hand, all_by_hand)) = (life(&rt), life(&by_hand));
        let [first, late] = february;
        let expected = [(jan, dec!(113.15)), (feb, first), (feb, late)];
        assert_eq!(of(&rt, &all, interest), expected);
        assert_eq!(rt.position(&acc, "balance").unwrap(), balance);

        assert_eq!(all, all_by_hand);
        assert_eq!(
            rt.save_state(&acc).unwrap(),
            by_hand.save_state(&acc_by_hand).unwrap()
        );
        // What the product did not choose is not in the plan at all.
        let planned = rt.resolved_on(&acc, jan).unwrap().scheduled_transactions;
        let planned: Vec<_> = planned.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(planned, ["interest_accrued", interest]);
    }
}

#[test]
fn an_account_names_its_product_and_that_version() {
    let growth = AccountTypeRuntime::new(resolved(GROWTH)).unwrap();
    let state = growth.save_state(&life(&growth).0).unwrap();
    assert_eq!((state.product.as_str(), state.version), ("growth_saver", 2));

    let refused = |product: AccountType| {
        let rt = AccountTypeRuntime::new(product).unwrap();
        rt.load_state(state.clone()).unwrap_err().to_string()
    };
    assert!(refused(resolved(INCOME)).contains("state belongs to product 'growth_saver'"));
    // The product makes another choice: a new version, which refuses the account unless it is told.
    let mut next: Product = read(GROWTH);
    next.version = 3;
    next.choices.insert("interest".into(), "paid".into());
    let definition: AccountTypeDefinition = read(DEPOSIT);
    assert!(refused(definition.resolve(&next).unwrap()).contains("version 2"));
    next.compatible_versions = vec![2];
    let rt = AccountTypeRuntime::new(definition.resolve(&next).unwrap()).unwrap();
    // The amounts of a stored state, and the numbers of the types, mean the same in both.
    assert!(rt.load_state(state).is_ok());
}

/// Change the account type and the growth saver, and give the reason why they do not go together.
fn refusal(change: impl Fn(&mut Value, &mut Value)) -> String {
    let (mut definition, mut product) = (read(DEPOSIT), read(GROWTH));
    change(&mut definition, &mut product);
    let read = serde_json::from_value::<AccountTypeDefinition>(definition);
    let product: Product = serde_json::from_value(product).unwrap();
    match read.map(|d| d.resolve(&product)) {
        Ok(Ok(full)) => match AccountTypeRuntime::new(full) {
            Ok(_) => panic!("accepted"),
            Err(e) => e.to_string(),
        },
        Ok(Err(e)) => e.to_string(),
        Err(e) => e.to_string(),
    }
}

fn condition(definition: &mut Value) -> &mut Value {
    &mut definition["scheduled_transactions"][1]["active_when"]
}

#[test]
fn a_wrong_choice_is_refused() {
    let says = |text: &str, change: fn(&mut Value, &mut Value)| {
        let why = refusal(change);
        assert!(why.contains(text), "{why}");
    };
    says("there is no strategy 'intrest'", |_, p| {
        p["choices"]["intrest"] = json!("paid");
    });
    says(
        "strategy 'interest' has no choice 'kept', only 'capitalized', 'paid'",
        |_, p| {
            p["choices"]["interest"] = json!("kept");
        },
    );
    says("it makes no choice for strategy 'interest'", |_, p| {
        p["choices"] = json!({});
    });
    says("it is for version 2 of account type 'deposit'", |_, p| {
        p["account_type_version"] = json!(2);
    });
    says("the account type has no extension 'fees'", |_, p| {
        p["extensions"] = json!({"fees": {}});
    });
}

#[test]
fn a_wrong_condition_is_refused() {
    let says = |text: &str, change: fn(&mut Value, &mut Value)| {
        let why = refusal(change);
        assert!(why.contains(text), "{why}");
    };
    says(
        "scheduled transaction 'interest_capitalized' names an unknown strategy 'intrest'",
        |d, _| *condition(d) = json!({"intrest": "capitalized"}),
    );
    says(
        "scheduled transaction 'interest_capitalized': 'interest' has no choice 'capitalised'",
        |d, _| *condition(d) = json!({"interest": "capitalised"}),
    );
    says(
        "scheduled transaction 'interest_capitalized' is active with no choice of 'interest'",
        |d, _| *condition(d) = json!({"interest": []}),
    );
    says("has an unknown field 'activ_when'", |d, _| {
        d["scheduled_transactions"][1]["activ_when"] = json!({"interest": "paid"});
    });
    says("nothing depends on strategy 'tax'", |d, _| {
        d["strategies"]["tax"] = json!(["withheld", "gross"]);
    });
    says("strategy 'interest' needs different choices", |d, _| {
        d["strategies"]["interest"] = json!(["capitalized"]);
    });
    says("strategy 'interest' needs different choices", |d, _| {
        d["strategies"]["interest"] = json!(["capitalized", "paid", "paid"]);
    });
    says(
        "a product could have two of scheduled transaction 'interest_paid'",
        |d, _| {
            let one = &mut d["scheduled_transactions"][1];
            one["name"] = json!("interest_paid");
            one["active_when"] = json!({"interest": ["capitalized", "paid"]});
        },
    );
    says(
        "the forms of transaction type 'interest_paid' must follow one another",
        |d, _| {
            let types = d["transaction_types"].as_array_mut().unwrap();
            types[3]["active_when"] = json!({"interest": "paid"});
            let mut other = types[3].clone();
            other["active_when"] = json!({"interest": "capitalized"});
            types.insert(0, other);
        },
    );
}

/// A formula of the account type has one form for each choice, and can be missing for one.
#[test]
fn a_choice_can_give_a_formula() {
    let mut definition: AccountTypeDefinition = read(DEPOSIT);
    let formula = |expression: &str| {
        Conditional::from(NamedFormula {
            name: "interest_base".into(),
            expression: expression.into(),
        })
    };
    let capitalized = formula("account.balance").when("interest", "capitalized");
    definition.named_formulas.push(capitalized);
    let accrual = &mut definition.scheduled_transactions[0].item.amount_expression;
    *accrual = "account.interest_base * account.annual_rate / 365".into();
    assert!(definition.resolve(&read(GROWTH)).is_ok());
    let why = definition.resolve(&read(INCOME)).unwrap_err().to_string();
    let inactive = "reads 'interest_base', which is not active with its choices";
    assert!(why.contains(inactive), "{why}");

    // Only half of a balance that pays its interest out earns any.
    let paid = formula("account.balance / 2").when("interest", "paid");
    definition.named_formulas.push(paid);
    for (product, name, january) in [
        (GROWTH, "interest_capitalized", dec!(113.15)),
        (INCOME, "interest_paid", dec!(56.58)), // 56.575
    ] {
        let rt = AccountTypeRuntime::new(definition.resolve(&read(product)).unwrap()).unwrap();
        assert_eq!(of(&rt, &life(&rt).1, name)[0].1, january);
    }
}

/// A transaction type that a product does not have keeps its number, but nobody can enter it.
#[test]
fn an_inactive_transaction_type_is_refused() {
    let mut definition: AccountTypeDefinition = read(DEPOSIT);
    let bonus = TransactionType {
        name: "bonus".into(),
        rules: vec![(Op::Credit, "balance".into())],
        ..TransactionType::default()
    };
    let bonus = Conditional::from(bonus).when("interest", "capitalized");
    definition.transaction_types.insert(1, bonus);
    for (product, balance) in [(GROWTH, Some(dec!(5))), (INCOME, None)] {
        let rt = AccountTypeRuntime::new(definition.resolve(&read(product)).unwrap()).unwrap();
        assert_eq!(
            rt.product().transaction_type_name(2),
            Some("interest_accrued")
        );
        let params = OpenParams::new(d(2027, 1, 1)).with_property("annual_rate", Decimal::ZERO);
        let mut acc = rt.open_live(params).unwrap();
        let entry = ExternalTransaction {
            transaction_type: "bonus".into(),
            ..deposit(d(2027, 1, 1), dec!(5))
        };
        let refused = "the product does not have transaction type 'bonus': it is inactive";
        let posted = rt.post(&mut acc, &entry);
        let day = d(2027, 1, 1);
        let params = OpenParams::new(day).with_property("annual_rate", Decimal::ZERO);
        let mut forecast = rt.open(params).unwrap();
        let external = group_by_date(vec![entry.clone()]);
        let forecasted = rt.forecast_with_external(&mut forecast, day, &external);
        rt.take_postings(&mut acc).unwrap();
        rt.advance(&mut acc, d(2027, 1, 2)).unwrap();
        if let Some(balance) = balance {
            posted.unwrap();
            forecasted.unwrap();
            assert_eq!(rt.position(&acc, "balance").unwrap(), balance);
            assert_eq!(rt.position(&forecast, "balance").unwrap(), balance);
            continue;
        }
        assert_eq!(posted.unwrap_err().to_string(), refused);
        assert_eq!(forecasted.unwrap_err().to_string(), refused);
        let late = rt.post_back_valued(&mut acc, &entry, &[]);
        assert_eq!(late.unwrap_err().to_string(), refused);
        assert_eq!(rt.position(&acc, "balance").unwrap(), Decimal::ZERO);
    }
}

/// Two strategies are independent, and an item can depend on both.
#[test]
fn an_item_can_depend_on_two_strategies() {
    let mut definition: Value = read(DEPOSIT);
    definition["strategies"]["tax"] = json!(["withheld", "gross"]);
    let types = definition["transaction_types"].as_array_mut().unwrap();
    types.push(json!({"name": "tax", "maximum_precision": false, "rules": [["Debit", "balance"]]}));
    definition["triggered_transactions"] = json!([{
        "name": "tax", "trigger": "interest_capitalized", "generated": "tax",
        "amount_expression": "transaction.amount * 0.2",
        "active_when": {"interest": "capitalized", "tax": "withheld"}
    }]);
    let definition: AccountTypeDefinition = serde_json::from_value(definition).unwrap();
    let text = serde_json::to_string(&definition).unwrap();
    assert_eq!(read::<AccountTypeDefinition>(&text), definition);
    for (interest, tax, triggers) in [
        ("capitalized", "withheld", 1),
        ("capitalized", "gross", 0),
        ("paid", "withheld", 0),
        ("paid", "gross", 0),
    ] {
        let mut product: Product = read(GROWTH);
        product.choices = [("interest", interest), ("tax", tax)]
            .map(|(a, b)| (a.into(), b.into()))
            .into();
        let full = definition.resolve(&product).unwrap();
        assert_eq!(full.triggered_transactions.len(), triggers);
    }
}

/// What the engine can do already for one account, without strategies: from 1 February on, entered on
/// 10 March, interest is paid out. The days run again, and end as if it had been known from the start.
#[test]
fn an_account_rule_changes_from_a_date_on() {
    let growth = resolved(GROWTH);
    let rt = AccountTypeRuntime::new(growth).unwrap();
    let from = d(2027, 2, 1);
    let not_capitalized = suppress(RuleKind::ScheduledTransaction, "interest_capitalized");
    let paid = RuleAction::Add(scheduled(
        "interest_paid",
        "month_ends",
        Timing::EndOfDay,
        "interest_paid",
        "account.accrued",
    ));
    let change = [("no", not_capitalized), ("yes", paid)]
        .map(|(id, action)| AccountChange::Attach(rule(id, from, None, action)));
    let params = OpenParams::new(d(2027, 1, 1)).with_property("annual_rate", dec!(0.0365));
    let mut acc = rt.open_live(params).unwrap();
    rt.post(&mut acc, &deposit(d(2027, 1, 1), dec!(36500)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 3, 10)).unwrap();
    let before = rt.take_postings(&mut acc).unwrap();
    let since: Vec<_> = before
        .into_iter()
        .filter(|t| t.value_date >= from)
        .collect();
    let small = serde_json::to_vec(&rt.save_state(&acc).unwrap())
        .unwrap()
        .len();
    rt.apply_changes(&mut acc, &change, &since).unwrap();
    let made = rt.take_postings(&mut acc).unwrap();
    let feb = d(2027, 2, 28);
    assert_eq!(
        of(&rt, &made, "interest_capitalized"),
        [(feb, dec!(-102.52))]
    );
    assert_eq!(of(&rt, &made, "interest_paid"), [(feb, dec!(102.52))]);
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(36613.15));
    let state = rt.save_state(&acc).unwrap();
    let rules = serde_json::to_vec(&state.rules).unwrap().len();
    println!("the two rules: {rules} bytes of JSON; the state was {small} bytes");
}

/// An inactive type is refused when somebody enters it. The engine does not validate its own postings, so
/// whatever would post such a type is refused before there is an account.
#[test]
fn nothing_posts_an_inactive_type() {
    // Interest is added to the balance, and all of these post the type that only pays it out.
    let refused = |change: fn(&mut Value)| {
        let why = refusal(|d, _| {
            d["transaction_types"][3]["active_when"] = json!({"interest": "paid"});
            change(d);
        });
        assert!(
            why.contains("posts 'interest_paid', which is not active in this product"),
            "{why}"
        );
    };
    refused(|d| {
        let item = d["scheduled_transactions"][2].as_object_mut().unwrap();
        item.remove("active_when");
    });
    refused(|d| {
        d["triggered_transactions"] = json!([{
            "name": "out", "trigger": "deposit", "generated": "interest_paid",
            "amount_expression": "account.accrued"
        }]);
    });
    refused(|d| {
        d["dates"] = json!(["end_date"]);
        d["instalment"] = json!({
            "timing": "EndOfDay", "schedule": "month_ends", "transaction_type": "interest_paid",
            "solve_for_zero": "balance", "solve_for_date": "end_date"
        });
    });

    // Nor can a rule of one account.
    let mut definition: Value = read(DEPOSIT);
    definition["transaction_types"][3]["active_when"] = json!({"interest": "paid"});
    let definition: AccountTypeDefinition = serde_json::from_value(definition).unwrap();
    let rt = AccountTypeRuntime::new(definition.resolve(&read(GROWTH)).unwrap()).unwrap();
    let item = scheduled(
        "out",
        "month_ends",
        Timing::EndOfDay,
        "interest_paid",
        "account.accrued",
    );
    let mut params = OpenParams::new(d(2027, 1, 1)).with_property("annual_rate", Decimal::ZERO);
    params.rules = vec![rule("out", d(2027, 1, 1), None, RuleAction::Add(item))];
    let why = rt.open_live(params).unwrap_err().to_string();
    assert!(
        why.contains("the product does not have transaction type 'interest_paid'"),
        "{why}"
    );
}

/// Posts a gift with every deposit.
struct Gift;

#[derive(serde::Deserialize)]
struct Gifts {
    posts: String,
}

impl Extension for Gift {
    const NAME: &'static str = "gift";
    const VERSION: u32 = 1;
    type Config = Gifts;
    type State = ();

    fn check(config: &Gifts, product: &AccountType) -> Result<(), Error> {
        let mut types = product.transaction_types.iter();
        if types.any(|t| t.name == config.posts) {
            return Ok(());
        }
        let message = format!("no transaction type '{}'", config.posts);
        Err(Error::InvalidProduct(message))
    }

    fn open(_: &Gifts, _: &ExtensionContext) -> Result<(), Error> {
        Ok(())
    }

    fn on_event(
        config: &Gifts,
        _: &ExtensionContext,
        event: &ExtensionEvent,
        _: StateMut<Self>,
    ) -> Result<Vec<(String, Decimal)>, Error> {
        Ok(match event {
            ExtensionEvent::Transaction {
                transaction_type: "deposit",
                ..
            } => {
                vec![(config.posts.clone(), Decimal::ONE)]
            }
            _ => Vec::new(),
        })
    }
}

/// The deposit with a gift for some products.
fn with_gifts() -> Value {
    let mut definition: Value = read(DEPOSIT);
    definition["strategies"]["gifts"] = json!(["none", "yes"]);
    let types = definition["transaction_types"].as_array_mut().unwrap();
    types.push(json!({
        "name": "gift", "maximum_precision": false, "rules": [["Credit", "balance"]],
        "active_when": {"gifts": "yes"}
    }));
    definition["extensions"]["gift"] = json!({"version": 1, "config": {"posts": "gift"}});
    definition
}

fn build_with_gifts(
    definition: &Value,
    gifts: &str,
    own: Value,
) -> Result<AccountTypeRuntime, Error> {
    let definition: AccountTypeDefinition = serde_json::from_value(definition.clone()).unwrap();
    let mut product: Product = read(GROWTH);
    product.choices.insert("gifts".into(), gifts.into());
    product.extensions = serde_json::from_value(own).unwrap();
    AccountTypeRuntime::builder(definition.resolve(&product)?)
        .extension::<Gift>()
        .build()
}

/// The code of an extension is known only when the runtime is built, so its postings are checked there:
/// still before there is an account.
#[test]
fn an_extension_cannot_post_an_inactive_type() {
    let rt = build_with_gifts(&with_gifts(), "yes", json!({})).unwrap();
    let params = OpenParams::new(d(2027, 1, 1)).with_property("annual_rate", Decimal::ZERO);
    let mut acc = rt.open_live(params).unwrap();
    rt.post(&mut acc, &deposit(d(2027, 1, 1), dec!(5))).unwrap();
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(6));

    let why = build_with_gifts(&with_gifts(), "none", json!({})).unwrap_err();
    assert!(
        why.to_string().contains("no transaction type 'gift'"),
        "{why}"
    );
}

/// One that does not check its types is stopped at its first posting, and the call changes nothing.
struct Careless;

impl Extension for Careless {
    const NAME: &'static str = "careless";
    const VERSION: u32 = 1;
    type Config = ();
    type State = u32;

    fn check((): &(), _: &AccountType) -> Result<(), Error> {
        Ok(())
    }

    fn open((): &(), _: &ExtensionContext) -> Result<u32, Error> {
        Ok(0)
    }

    fn on_event(
        (): &(),
        _: &ExtensionContext,
        event: &ExtensionEvent,
        mut entries: StateMut<Self>,
    ) -> Result<Vec<(String, Decimal)>, Error> {
        if !matches!(event, ExtensionEvent::Transaction { external: true, .. }) {
            return Ok(Vec::new());
        }
        *entries += 1;
        Ok(vec![("gift".into(), Decimal::ONE)])
    }
}

#[test]
fn an_extension_that_posts_an_inactive_type_is_stopped() {
    let mut definition = with_gifts();
    definition["extensions"] = json!({"careless": {"version": 1}});
    definition["extensions"]["careless"]["config"] = json!({});
    let definition: AccountTypeDefinition = serde_json::from_value(definition).unwrap();
    let mut product: Product = read(GROWTH);
    product.choices.insert("gifts".into(), "none".into());
    let mut full = definition.resolve(&product).unwrap();
    full.extensions.get_mut("careless").unwrap().config = Value::Null;
    let rt = AccountTypeRuntime::builder(full)
        .extension::<Careless>()
        .build()
        .unwrap();
    let day = d(2027, 1, 1);
    let params = || OpenParams::new(day).with_property("annual_rate", Decimal::ZERO);
    let entry = deposit(day, dec!(5));
    let why = "extension 'careless' on 2027-01-01: the product does not have transaction type 'gift': it is inactive";
    let mut acc = rt.open_live(params()).unwrap();
    assert_eq!(rt.post(&mut acc, &entry).unwrap_err().to_string(), why);
    assert_eq!(acc.extension_state::<Careless>(), Some(&0));
    assert_eq!(rt.position(&acc, "balance").unwrap(), Decimal::ZERO);
    let mut forecast = rt.open(params()).unwrap();
    let external = group_by_date(vec![entry]);
    let forecasted = rt.forecast_with_external(&mut forecast, day, &external);
    assert_eq!(forecasted.unwrap_err().to_string(), why);
}

/// The same holds for a full definition that somebody writes by hand.
#[test]
fn a_full_definition_can_have_an_inactive_type() {
    let mut full = resolved(GROWTH);
    assert!(!serde_json::to_string(&full).unwrap().contains("inactive"));
    full.transaction_types[3].inactive = true;
    let json = serde_json::to_value(&full).unwrap();
    assert_eq!(json["transaction_types"][3]["inactive"], json!(true));
    assert!(AccountTypeRuntime::new(serde_json::from_value(json).unwrap()).is_ok());
    full.transaction_types[2].inactive = true;
    let why = AccountTypeRuntime::new(full).unwrap_err().to_string();
    assert_eq!(
        why,
        "'interest_capitalized' posts 'interest_capitalized', which is not active in this product"
    );
}

/// In Rust as in JSON, an item can apply for several choices.
#[test]
fn an_item_can_apply_for_several_choices() {
    let ty = TransactionType::new("bonus", false);
    let item = Conditional::from(ty).when_any("interest", &["capitalized", "paid"]);
    let json = serde_json::to_value(&item).unwrap();
    assert_eq!(
        json["active_when"],
        json!({"interest": ["capitalized", "paid"]})
    );
    assert_eq!(
        serde_json::from_value::<Conditional<TransactionType>>(json).unwrap(),
        item
    );
}

/// A choice and the setting that it needs cannot disagree.
#[test]
fn a_choice_brings_the_setting_it_needs() {
    let mut definition = with_gifts();
    let posts = |choice: &str, value: Value| json!({"name": "posts", "value": value, "active_when": {"gifts": choice}});
    let set = |definition: &mut Value, settings: Value| {
        definition["extensions"]["gift"] =
            json!({"version": 1, "optional": true, "settings": settings});
    };
    let posted = |definition: &Value, gifts, own| {
        let rt = build_with_gifts(definition, gifts, own).map_err(|e| e.to_string())?;
        let gift = rt.product().extensions.get("gift");
        Ok::<_, String>(gift.map(|g| g.config["posts"].clone()))
    };
    let own = json!({"gift": {"posts": "deposit"}});
    let refused = |definition: &Value, gifts, own: &Value, why: &str| {
        let says = posted(definition, gifts, own.clone()).unwrap_err();
        assert!(says.contains(why), "{says}");
    };
    // One form: the choice is enough, a product can replace it, and without the choice it is not there.
    set(&mut definition, json!([posts("yes", json!("gift"))]));
    assert_eq!(
        posted(&definition, "yes", json!({})),
        Ok(Some(json!("gift")))
    );
    assert_eq!(
        posted(&definition, "yes", own.clone()),
        Ok(Some(json!("deposit")))
    );
    assert_eq!(posted(&definition, "none", json!({})), Ok(None));
    let wrong = "extension 'gift': setting 'posts' does not go with its choices";
    refused(&definition, "none", &own, wrong);
    // The account type does not say what it is, so the product must.
    set(
        &mut definition,
        json!([{"name": "posts", "active_when": {"gifts": "yes"}}]),
    );
    refused(
        &definition,
        "yes",
        &json!({}),
        "its choices need setting 'posts'",
    );
    assert_eq!(
        posted(&definition, "yes", own.clone()),
        Ok(Some(json!("deposit")))
    );
    // Several forms: the choices alone decide.
    let forms = [("yes", "gift"), ("none", "deposit")];
    set(
        &mut definition,
        forms.map(|(c, v)| posts(c, json!(v))).into(),
    );
    assert_eq!(
        posted(&definition, "yes", json!({})),
        Ok(Some(json!("gift")))
    );
    assert_eq!(
        posted(&definition, "none", json!({})),
        Ok(Some(json!("deposit")))
    );
    refused(
        &definition,
        "none",
        &own,
        "setting 'posts' follows from its choices",
    );
    // None of the forms has a gift with interest that is capitalized.
    let mut paid = [posts("yes", json!("gift")), posts("none", json!("deposit"))];
    paid[0]["active_when"]["interest"] = json!("paid");
    set(&mut definition, paid.into());
    definition["extensions"]["gift"]["optional"] = json!(false);
    refused(
        &definition,
        "yes",
        &json!({}),
        "no form of setting 'posts' has its choices",
    );

    set(&mut definition, json!([posts("maybe", json!("gift"))]));
    let unknown = "extension 'gift': setting 'posts': 'gifts' has no choice 'maybe'";
    refused(&definition, "yes", &json!({}), unknown);
    set(&mut definition, json!([posts("yes", json!("gift"))]));
    definition["extensions"]["gift"]["config"] = json!({"posts": "gift"});
    refused(&definition, "yes", &json!({}), "is in its config too");
}

/// Three products with one rule: nothing over what was applied for, 50 % more, or 10,000 more.
/// C3767: 1,000 applied for and 50 % more is 1,500, so after 1,200 there are 300 left and 301 is
/// refused. C3769: 1,000 and 10,000 more, so after 9,900 there are 1,100 left and 1,200 is refused.
#[test]
fn a_product_sets_the_numbers_of_a_rule() {
    let definition: AccountTypeDefinition = serde_json::from_value(json!({
        "name": "loan", "version": 1,
        "values": {"over_applied_percent": "0", "over_applied_flat": "0"},
        "positions": ["paid_out"], "properties": ["applied"],
        "transaction_types": [{
            "name": "payout", "maximum_precision": false, "rules": [["Credit", "paid_out"]],
            "validations": [{
                "name": "over_applied", "reason": "more than was applied for",
                "expression": "account.paid_out + transaction.amount <= account.applied * (1 + account.over_applied_percent / 100) + account.over_applied_flat"
            }]
        }]
    }))
    .unwrap();
    let product = |values: Value| Product {
        name: "a_loan".into(),
        version: 1,
        account_type: "loan".into(),
        account_type_version: 1,
        values: serde_json::from_value(values).unwrap(),
        ..Product::default()
    };
    for (values, first, left, too_much) in [
        (json!({}), dec!(900), dec!(100), dec!(100.01)),
        (
            json!({"over_applied_percent": "50"}),
            dec!(1200),
            dec!(300),
            dec!(301),
        ),
        (
            json!({"over_applied_flat": "10000"}),
            dec!(9900),
            dec!(1100),
            dec!(1200),
        ),
    ] {
        let rt = AccountTypeRuntime::new(definition.resolve(&product(values)).unwrap()).unwrap();
        let start = d(2024, 1, 1);
        let params = OpenParams::new(start).with_property("applied", dec!(1000));
        let mut acc = rt.open_live(params).unwrap();
        for (amount, accepted) in [(first, true), (too_much, false), (left, true)] {
            let payout = ExternalTransaction {
                transaction_type: "payout".into(),
                ..deposit(start, amount)
            };
            let refused = matches!(
                rt.post(&mut acc, &payout).unwrap(),
                PostOutcome::Rejected { reason, .. } if reason == "more than was applied for"
            );
            assert_eq!(!refused, accepted, "{amount}");
        }
    }
    let why = definition
        .resolve(&product(json!({"over": "1"})))
        .unwrap_err();
    assert!(
        why.to_string()
            .contains("the account type has no value 'over'"),
        "{why}"
    );
}

/// The definition of the deposit with a change, and what one of its products says.
fn build_changed(change: impl Fn(&mut Value), product: &str) -> Result<AccountTypeRuntime, String> {
    let mut definition: Value = read(DEPOSIT);
    change(&mut definition);
    let definition: AccountTypeDefinition =
        serde_json::from_value(definition).map_err(|e| e.to_string())?;
    let product = definition
        .resolve(&read(product))
        .map_err(|e| e.to_string())?;
    AccountTypeRuntime::new(product).map_err(|e| e.to_string())
}

fn push(list: &mut Value, item: Value) {
    if list.is_null() {
        *list = json!([]);
    }
    list.as_array_mut().unwrap().push(item);
}

/// A constraint, a rate table and the instalment can depend on a choice, like every other item.
#[test]
fn a_constraint_a_rate_and_the_instalment_can_depend_on_a_choice() {
    let change = |definition: &mut Value| {
        let paid = json!({"interest": "paid"});
        definition["constraints"] = json!([{"name": "minimum", "reason": "too_low",
            "expression": "account.balance >= 5000", "active_when": paid}]);
        definition["rates"] = json!([{"name": "bonus", "tiers": {}, "active_when": paid}]);
        definition["instalment"] = json!({"timing": "EndOfDay", "schedule": "nights", "transaction_type": "deposit", "solve_for_zero": "balance",
            "solve_for_date": "maturity", "active_when": paid});
        definition["dates"] = json!(["maturity"]);
    };
    let mut definition: Value = read(DEPOSIT);
    change(&mut definition);
    let definition: AccountTypeDefinition = serde_json::from_value(definition).unwrap();
    for (product, there) in [(GROWTH, 0), (INCOME, 1)] {
        let full = definition.resolve(&read(product)).unwrap();
        assert_eq!(full.constraints.len(), there);
        assert_eq!(full.rates.len(), there);
        assert_eq!(full.instalment.iter().count(), there);
    }
}

/// A condition where none can stand is refused, not ignored.
#[test]
fn a_condition_on_a_validation_is_refused() {
    let says = build_changed(
        |definition| {
            definition["transaction_types"][0]["validations"] = json!([{"name": "v", "reason": "r",
                "expression": "transaction.amount > 0", "active_when": {"interest": "paid"}}]);
        },
        GROWTH,
    );
    let says = says.map(drop).unwrap_err();
    assert!(
        says.contains("validation 'v' cannot have 'active_when'"),
        "{says}"
    );
}

/// A type that the product does not have brings no formulas: they may read what the product does not
/// have either.
#[test]
fn the_validations_of_an_inactive_type_are_not_there() {
    let change = |definition: &mut Value| {
        let paid = json!({"interest": "paid"});
        push(
            &mut definition["named_formulas"],
            json!({"name": "payout_limit", "expression": "account.balance / 2", "active_when": paid}),
        );
        push(
            &mut definition["transaction_types"],
            json!({"name": "payout", "maximum_precision": false, "rules": [["Debit", "balance"]],
                "validations": [{"name": "l", "reason": "limit",
                    "expression": "transaction.amount <= account.payout_limit"}],
                "active_when": paid}),
        );
    };
    let validations = |product| {
        let rt = build_changed(change, product).unwrap();
        let types = &rt.product().transaction_types;
        types.last().unwrap().validations.len()
    };
    assert_eq!(validations(INCOME), 1);
    assert_eq!(validations(GROWTH), 0);
}

/// A frozen type stops an extension only in a product that has it.
#[test]
fn an_inactive_frozen_type_does_not_stop_an_extension() {
    let mut definition = with_gifts();
    push(
        &mut definition["transaction_types"],
        json!({"name": "fee", "maximum_precision": false, "frozen": true,
            "rules": [["Debit", "balance"]], "active_when": {"gifts": "none"}}),
    );
    let gift = json!({"gift": {"posts": "deposit"}});
    build_with_gifts(&definition, "yes", gift.clone()).unwrap();
    let says = build_with_gifts(&definition, "none", gift).err().unwrap();
    assert!(
        says.to_string()
            .contains("cannot work with frozen type 'fee'"),
        "{says}"
    );
}

type Change<'a> = &'a dyn Fn(&mut Value);

/// Mistakes in an account type that no product is needed to find.
#[test]
fn a_wrong_order_or_name_is_found_without_a_product() {
    let check = |change: &dyn Fn(&mut Value)| {
        let mut definition = with_gifts();
        change(&mut definition);
        let definition: AccountTypeDefinition = serde_json::from_value(definition).unwrap();
        definition.check().map_err(|e| e.to_string())
    };
    assert_eq!(check(&|d| d["extension_order"] = json!(["gift"])), Ok(()));
    let wrong: [(Change, &str); 7] = [
        (
            &|d| d["extension_order"] = json!(["gift", "gfit"]),
            "extension_order names 'gfit', which is not an extension",
        ),
        (
            &|d| d["extension_order"] = json!(["gift", "gift"]),
            "extension_order names 'gift' twice",
        ),
        (
            &|d| d["values"] = json!({"balance": "1"}),
            "value 'balance' has the name of something else",
        ),
        (
            &|d| d["values"] = json!({"annual_rate": "1"}),
            "value 'annual_rate' has the name of something else",
        ),
        (
            &|d| {
                d["values"] = json!({"f": "1"});
                push(
                    &mut d["named_formulas"],
                    json!({"name": "f", "expression": "1"}),
                );
            },
            "value 'f' has the name of something else",
        ),
        (
            &|d| d["values"] = json!({"start_date": "1"}),
            "value 'start_date' has the name of something else",
        ),
        (
            &|d| d["values"] = json!({"interest-x": "1"}),
            "no formula can read a value named 'interest-x'",
        ),
    ];
    for (change, why) in wrong {
        let says = check(change).unwrap_err();
        assert!(says.contains(why), "{says}");
    }
}

/// A file that contradicts itself is refused. JSON readers usually take the last of two.
#[test]
fn a_key_that_is_there_twice_is_refused() {
    let product = |choices: &str, values: &str| {
        let json = format!(
            r#"{{"name": "p", "version": 1, "account_type": "a", "account_type_version": 1,
                "choices": {choices}, "values": {values}}}"#
        );
        serde_json::from_str::<Product>(&json)
            .map(drop)
            .map_err(|e| e.to_string())
    };
    assert_eq!(product(r#"{"i": "a"}"#, r#"{"v": "5"}"#), Ok(()));
    for (choices, values) in [
        (r#"{"i": "a", "i": "b"}"#, "{}"),
        ("{}", r#"{"i": "5", "i": "0"}"#),
    ] {
        let says = product(choices, values).unwrap_err();
        assert!(says.contains("'i' is there twice"), "{says}");
    }
    let says = product(r#"["i", "a"]"#, "{}").unwrap_err();
    assert!(says.contains("expected a map"), "{says}");
    let formula = r#"{"name": "f", "expression": "1", "active_when": {"i": "a", "i": "b"}}"#;
    let says = serde_json::from_str::<Conditional<NamedFormula>>(formula).unwrap_err();
    assert!(says.to_string().contains("'i' is there twice"), "{says}");
}

/// A setting can be `null`. That is not the same as one that the product must give.
#[test]
fn a_setting_can_be_null() {
    let null: Setting = read(r#"{"name": "cap", "value": null}"#);
    assert_eq!(null.value, Some(Value::Null));
    let json = serde_json::to_string(&null).unwrap();
    assert_eq!(read::<Setting>(&json), null);
    assert_eq!(read::<Setting>(r#"{"name": "cap"}"#).value, None);
}

/// A position can have the name of an extension. Reading it does not read the extension.
#[test]
fn a_position_with_the_name_of_an_extension_can_be_read() {
    let mut definition = with_gifts();
    push(&mut definition["positions"], json!("gift"));
    definition["extensions"]["gift"] = json!({"version": 1, "optional": true,
        "settings": [{"name": "posts", "value": "gift", "active_when": {"gifts": "yes"}}]});
    definition["constraints"] =
        json!([{"name": "c", "reason": "r", "expression": "account.gift >= 0"}]);
    build_with_gifts(&definition, "none", json!({})).unwrap();
}

/// An extension that every product has, with a setting that only one choice has.
#[test]
fn a_setting_is_left_out_without_its_choice() {
    let mut definition = with_gifts();
    definition["extensions"]["gift"] = json!({"version": 1, "config": {"other": 1},
        "settings": [{"name": "posts", "value": "gift", "active_when": {"gifts": "yes"}}]});
    let definition: AccountTypeDefinition = serde_json::from_value(definition).unwrap();
    let config = |gifts: &str| {
        let mut product: Product = read(GROWTH);
        product.choices.insert("gifts".into(), gifts.into());
        let full = definition.resolve(&product).unwrap();
        full.extensions["gift"].config.clone()
    };
    assert_eq!(config("yes"), json!({"other": 1, "posts": "gift"}));
    assert_eq!(config("none"), json!({"other": 1}));
}

/// The message says that the extension is missing with these choices.
#[test]
fn a_formula_cannot_read_an_extension_that_is_left_out() {
    let mut definition = with_gifts();
    definition["extensions"]["gift"] = json!({"version": 1, "optional": true,
        "settings": [{"name": "posts", "value": "gift", "active_when": {"gifts": "yes"}}]});
    definition["constraints"] =
        json!([{"name": "c", "reason": "r", "expression": "account.gift.given >= 0"}]);
    let definition: AccountTypeDefinition = serde_json::from_value(definition).unwrap();
    let resolve = |gifts: &str| {
        let mut product: Product = read(GROWTH);
        product.choices.insert("gifts".into(), gifts.into());
        definition
            .resolve(&product)
            .map(drop)
            .map_err(|e| e.to_string())
    };
    assert_eq!(resolve("yes"), Ok(()));
    let says = resolve("none").unwrap_err();
    let why = "'account.gift.given >= 0' reads 'gift', which is not active with its choices";
    assert!(says.contains(why), "{says}");
}
