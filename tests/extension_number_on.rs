//! An extension reads a named formula for a day to come.
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde::Deserialize;
use transaction_rules::jiff::civil::date;
use transaction_rules::*;

/// What `ask` was told last: the price on a fixed day. It also posts it.
struct Quote;

#[derive(Deserialize)]
struct Settings {
    formula: String,
    on: Date,
    declared: Vec<String>,
}

impl Extension for Quote {
    const NAME: &'static str = "quote";
    const VERSION: u32 = 1;
    type Config = Settings;
    type State = Option<Decimal>;

    fn check(_: &Settings, _: &AccountType) -> Result<(), Error> {
        Ok(())
    }
    fn open(_: &Settings, _: &ExtensionContext) -> Result<Self::State, Error> {
        Ok(None)
    }
    fn on_event(
        config: &Settings,
        context: &ExtensionContext,
        event: &ExtensionEvent,
        mut state: StateMut<Self>,
    ) -> Result<Vec<(String, Decimal)>, Error> {
        let ExtensionEvent::Transaction { .. } = event else {
            return Ok(Vec::new());
        };
        // a formula of today reads today's value date before and after
        let today = Decimal::from(context.day().day());
        assert_eq!(context.number("today")?, today);
        let price = context.number_on(&config.formula, config.on)?;
        assert_eq!(context.number("today")?, today);
        *state = Some(price);
        Ok(vec![("quoted".into(), price)])
    }
    fn reads_on(config: &Settings) -> Vec<String> {
        config.declared.clone()
    }
    fn numbers(_: &Settings) -> Vec<String> {
        vec!["last".into()]
    }
}

/// `formula` is asked for the 20th of April 2027.
fn product(formula: &str, declared: &[&str]) -> AccountType {
    let mut p = AccountType::new("shop");
    p.max_back_value_days = 60;
    p.add_position_type("quoted");
    p.add_property_type("rate");
    p.add_date_type("last_day");
    p.add_transaction_type("ask", false);
    p.add_transaction_type("quoted", false).credit("quoted");
    let table = p.add_rate_type("table");
    table.add_tier(day(1, 1), dec!(1000), dec!(3));
    table.add_tier(day(4, 1), dec!(1000), dec!(5));
    for (name, expression) in [
        ("today", "day(value_date)"),
        ("price", "account.rate * day(value_date)"),
        ("twice", "account.price * 2"),
        ("indexed", "account.rate[value_date + days(5)]"),
        ("last", "day(account.last_day)"),
        ("from_table", "accountType.table.get_rate(value_date, 1)"),
        ("owing", "account.price + account.quoted"),
        ("more_owing", "account.owing * 2"),
        ("told", "account.quote.last"),
    ] {
        p.add_named_formula(name, expression);
    }
    let config = serde_json::json!({"formula": formula, "on": "2027-04-20", "declared": declared});
    p.extensions.insert(
        "quote".into(),
        ExtensionSettings {
            version: 1,
            publish: Vec::new(),
            config,
        },
    );
    p
}

fn build(p: AccountType) -> Result<AccountTypeRuntime, Error> {
    AccountTypeRuntime::builder(p).extension::<Quote>().build()
}

fn day(month: i8, day: i8) -> Date {
    date(2027, month, day)
}

fn params() -> OpenParams {
    OpenParams::new(day(2, 1))
        .with_property("rate", dec!(0.01))
        .with_date("last_day", day(4, 30))
}

fn ask(on: Date) -> ExternalTransaction {
    ExternalTransaction {
        transaction_type: "ask".into(),
        amount: dec!(1),
        value_date: on,
        detail: None,
    }
}

fn rate_from(from: Date, value: Decimal) -> AccountChange {
    AccountChange::Property {
        name: "rate".into(),
        from,
        value,
    }
}

fn quote(acc: &AccountCore) -> Option<Decimal> {
    *acc.extension_state::<Quote>().unwrap()
}

/// 0.01 x 20 = 0.20. From 11 February the rate is 0.02, so 0.40, entered in time or not. The question
/// of the 10th keeps its answer, also if the change is entered before it.
#[test]
fn terms_count_from_their_own_day() {
    let rt = build(product("price", &["price"])).unwrap();
    for entered in [5, 11, 15] {
        let mut acc = rt.open_live(params()).unwrap();
        let mut all = Vec::new();
        for n in 1..=20 {
            rt.advance(&mut acc, day(2, n)).unwrap();
            all.extend(rt.take_postings(&mut acc).unwrap());
            if n == entered {
                let from = day(2, 11);
                let since = all.iter().filter(|t: &&Transaction| t.value_date >= from);
                let since: Vec<_> = since.cloned().collect();
                rt.apply_changes(&mut acc, &[rate_from(from, dec!(0.02))], &since)
                    .unwrap();
            }
            all.extend(rt.take_postings(&mut acc).unwrap());
            if n == 10 || n == 12 {
                rt.post(&mut acc, &ask(day(2, n))).unwrap();
                let known = n == 12 && entered < 15;
                let price = if known { dec!(0.40) } else { dec!(0.20) };
                assert_eq!(
                    quote(&acc),
                    Some(price),
                    "asked on {n}, entered on {entered}"
                );
            }
            all.extend(rt.take_postings(&mut acc).unwrap());
        }
        assert_eq!(quote(&acc), Some(dec!(0.40)));
        assert_eq!(rt.position(&acc, "quoted").unwrap(), dec!(0.60));
        rt.check_run_again(&acc, day(2, 1), &all).unwrap();

        let state = serde_json::to_string(&rt.save_state(&acc).unwrap()).unwrap();
        let mut loaded = rt
            .load_state(serde_json::from_str(&state).unwrap())
            .unwrap();
        for acc in [&mut acc, &mut loaded] {
            rt.post_back_valued(acc, &ask(day(2, 9)), &all).unwrap();
            assert_eq!(rt.position(acc, "quoted").unwrap(), dec!(0.80));
            rt.post(acc, &ask(day(2, 20))).unwrap();
            assert_eq!(rt.position(acc, "quoted").unwrap(), dec!(1.20));
        }
        assert_eq!(rt.save_state(&loaded), rt.save_state(&acc));
    }

    let dated = PropertyValue::dated([(day(2, 1), dec!(0.01)), (day(2, 11), dec!(0.02))]);
    let mut forecast = rt.open(params().with_property("rate", dated)).unwrap();
    let asks = group_by_date(vec![ask(day(2, 10)), ask(day(2, 12))]);
    rt.forecast_with_external(&mut forecast, day(2, 20), &asks)
        .unwrap();
    assert_eq!(quote(&forecast), Some(dec!(0.40)));
    assert_eq!(rt.position(&forecast, "quoted").unwrap(), dec!(0.60));
}

/// Asked on 10 February for 20 April. Terms that change on 1 March are not seen, also not with an
/// index or as a date or an account's own rate table. The product's own table is read by date.
#[test]
fn every_kind_of_term_is_that_of_the_event() {
    for (formula, expected) in [
        ("twice", dec!(0.40)),
        ("indexed", dec!(0.01)),
        ("last", dec!(30)),
        ("from_table", dec!(5)),
    ] {
        let rt = build(product(formula, &[formula])).unwrap();
        let mut acc = rt.open_live(params()).unwrap();
        let table = AccountRule {
            id: "own".into(),
            effective_from: day(3, 1),
            effective_to: None,
            recorded_on: day(2, 1),
            action: RuleAction::Replace(RuleBody::Rate {
                name: "table".into(),
                tiers: vec![RateTier {
                    from: dec!(0),
                    to: dec!(1000),
                    rate: dec!(7),
                }],
            }),
        };
        let last = AccountChange::Date {
            name: "last_day".into(),
            from: day(3, 1),
            value: day(5, 31),
        };
        let changes = [
            rate_from(day(3, 1), dec!(0.09)),
            last,
            AccountChange::Attach(table),
        ];
        rt.apply_changes(&mut acc, &changes, &[]).unwrap();
        rt.advance(&mut acc, day(2, 10)).unwrap();
        rt.post(&mut acc, &ask(day(2, 10))).unwrap();
        assert_eq!(quote(&acc), Some(expected), "{formula}");
        rt.advance(&mut acc, day(3, 1)).unwrap();
        rt.post(&mut acc, &ask(day(3, 1))).unwrap();
        let after = match formula {
            "twice" => dec!(3.60),
            "indexed" => dec!(0.09),
            "last" => dec!(31),
            _ => dec!(7),
        };
        assert_eq!(quote(&acc), Some(after), "{formula}");
    }
}

#[test]
fn a_balance_of_a_day_to_come_is_refused() {
    for (formula, why) in [
        ("owing", "'owing' reads 'account.quoted'"),
        ("more_owing", "'more_owing' reads 'account.quoted'"),
        ("told", "'told' reads 'account.quote.last'"),
        ("rate", "there is no named formula 'rate'"),
    ] {
        let error = build(product(formula, &[formula])).unwrap_err().to_string();
        assert!(error.contains("extension 'quote': "), "{error}");
        assert!(error.contains(why), "{error}");
        // not declared: found when it is read
        let rt = build(product(formula, &[])).unwrap();
        let mut acc = rt.open_live(params()).unwrap();
        let error = rt.post(&mut acc, &ask(day(2, 1))).unwrap_err().to_string();
        assert!(error.contains(why), "{error}");
        assert_eq!(rt.position(&acc, "quoted").unwrap(), dec!(0));
    }
}
