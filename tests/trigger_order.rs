//! Triggers on one transaction type run in the order they were added, each after everything the
//! ones before it did.
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use std::collections::BTreeMap;
use transaction_rules::*;

fn d(day: i8) -> Date {
    Date::new(2027, 1, day).unwrap()
}

/// A payment pays fees, then interest, then up to 4.00 of principal: each step takes what the steps
/// before it left in `cash`. The types are declared in another order than the triggers.
fn waterfall() -> AccountType {
    let mut p = AccountType::new("waterfall");
    p.max_back_value_days = 5;
    for name in ["cash", "principal", "interest", "fees"] {
        p.add_position_type(name);
    }
    p.add_transaction_type("owe_principal", false)
        .credit("principal");
    p.add_transaction_type("owe_interest", false)
        .credit("interest");
    p.add_transaction_type("owe_fees", false).credit("fees");
    p.add_transaction_type("rest", false).debit("cash");
    for name in ["principal", "interest", "fees"] {
        p.add_transaction_type(&format!("pay_{name}"), false)
            .debit("cash")
            .debit(name);
    }
    p.add_transaction_type("receipt", false);
    p.add_transaction_type("payment", false).credit("cash");
    for (part, most) in [("fees", "100"), ("interest", "100"), ("principal", "4")] {
        p.add_trigger_transaction(
            &format!("z_{part}"),
            "payment",
            &format!("pay_{part}"),
            &format!("min(account.cash, account.{part}, {most})"),
        );
        // declared between two triggers of the payment, and run between them
        p.add_trigger_transaction(
            &format!("receipt_{part}"),
            &format!("pay_{part}"),
            "receipt",
            "account.cash",
        );
    }
    p
}

/// The account's own trigger, and a version of the interest step that takes at most 1.00.
fn rules() -> Vec<AccountRule> {
    let trigger = |name: &str, generated: &str, amount: &str| {
        RuleBody::Trigger(TriggeredTransaction {
            name: name.into(),
            trigger: "payment".into(),
            generated: generated.into(),
            amount_expression: amount.into(),
        })
    };
    [
        RuleAction::Add(trigger("a_rest", "rest", "account.cash")),
        RuleAction::Replace(trigger(
            "z_interest",
            "pay_interest",
            "min(account.cash, account.interest, 1)",
        )),
    ]
    .into_iter()
    .enumerate()
    .map(|(n, action)| AccountRule {
        id: format!("r{n}"),
        effective_from: d(1),
        effective_to: None,
        recorded_on: d(1),
        action,
    })
    .collect()
}

#[test]
fn triggers_run_in_declaration_order_and_see_what_the_ones_before_did() {
    let rt = AccountTypeRuntime::new(waterfall()).unwrap();
    let tx = |name: &str, amount: Decimal| ExternalTransaction {
        transaction_type: name.into(),
        amount,
        value_date: d(1),
        detail: None,
    };
    let owed = [
        tx("owe_principal", dec!(100)),
        tx("owe_interest", dec!(3)),
        tx("owe_fees", dec!(2)),
    ];
    let payment = tx("payment", dec!(10));
    // 10.00 pays 2.00 of fees, 3.00 of interest and 4.00 of principal, and 1.00 is left
    let product = [
        ("payment", dec!(10)),
        ("pay_fees", dec!(2)),
        ("receipt", dec!(8)),
        ("pay_interest", dec!(3)),
        ("receipt", dec!(5)),
        ("pay_principal", dec!(4)),
        ("receipt", dec!(1)),
    ];
    // a replacement keeps its place, and the account's own trigger comes last
    let account = [
        ("payment", dec!(10)),
        ("pay_fees", dec!(2)),
        ("receipt", dec!(8)),
        ("pay_interest", dec!(1)),
        ("receipt", dec!(7)),
        ("pay_principal", dec!(4)),
        ("receipt", dec!(3)),
        ("rest", dec!(3)),
    ];
    for (rules, expected) in [(Vec::new(), &product[..]), (rules(), &account[..])] {
        let params = OpenParams {
            rules,
            ..OpenParams::new(d(1))
        };
        let seen = |ts: &[Transaction]| {
            let name = |t: &Transaction| rt.product().transaction_type_name(t.transaction_type);
            let ts: Vec<_> = ts.iter().map(|t| (name(t).unwrap(), t.amount)).collect();
            assert_eq!(ts, expected);
        };

        let mut forecast = rt.open(params.clone()).unwrap();
        let external = owed.iter().chain([&payment]).cloned().collect();
        rt.forecast_with_external(&mut forecast, d(2), &BTreeMap::from([(d(1), external)]))
            .unwrap();
        seen(&forecast.transactions()[3..]);

        let mut live = rt.open_live(params).unwrap();
        for tx in &owed {
            rt.post(&mut live, tx).unwrap();
        }
        let mut later = live.clone();
        rt.post(&mut live, &payment).unwrap();
        seen(&live.transactions()[3..]);

        rt.advance(&mut later, d(3)).unwrap();
        let history = rt.take_postings(&mut later).unwrap();
        rt.post_back_valued(&mut later, &payment, &history).unwrap();
        seen(later.transactions());
    }
}
