use rust_decimal::Decimal;
use transaction_rules::{AccountType, Date, Transaction, valuation_difference};

fn tx(date: Date, transaction_type: u16, amount: Decimal) -> Transaction {
    Transaction {
        value_date: date,
        transaction_type,
        amount,
        ..Default::default()
    }
}

#[test]
fn valuation_difference_omits_equal_totals_and_names_unknown_transaction_indices() {
    let product = AccountType::new("coverage review");
    let date = Date::new(2026, 4, 3).unwrap();
    let original = [tx(date, 1, Decimal::ONE), tx(date, 9, Decimal::new(2, 0))];
    let new = [
        tx(date, 1, Decimal::new(25, 2)),
        tx(date, 1, Decimal::new(75, 2)),
        tx(date, 9, Decimal::new(3, 0)),
    ];

    let differences = valuation_difference(&product, &original, &new);
    let date_differences = &differences[&date];
    assert_eq!(date_differences.len(), 1, "equal totals should be omitted");
    assert_eq!(date_differences[0].transaction_type, "#9");
    assert_eq!(date_differences[0].amount, Decimal::ONE);
    assert_eq!(date_differences[0].original, vec![original[1].clone()]);
    assert_eq!(date_differences[0].new, vec![new[2].clone()]);
}
