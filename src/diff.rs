//! Valuation difference between two transaction lists.
use crate::model::{AccountType, Transaction};
use jiff::civil::Date;
use rust_decimal::Decimal;
use std::collections::BTreeMap;

/// Where two transaction lists differ for one date and transaction type.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TransactionDifference {
    /// Value date.
    pub value_date: Date,
    /// Transaction type name.
    pub transaction_type: String,
    /// New total minus original total.
    pub amount: Decimal,
    /// Original transactions of that date and type.
    pub original: Vec<Transaction>,
    /// New transactions of that date and type.
    pub new: Vec<Transaction>,
}

/// Compare two lists of transactions of product `p`, e.g. before and after a change: for each
/// (date, transaction type) whose summed amounts differ, the new total minus the original.
/// A transaction type `p` does not have is named by its index, e.g. `#7`.
pub fn valuation_difference(
    p: &AccountType,
    original: &[Transaction],
    new: &[Transaction],
) -> BTreeMap<Date, Vec<TransactionDifference>> {
    type Key = (Date, u16);
    let group = |ts: &[Transaction]| {
        let mut m: BTreeMap<Key, Vec<Transaction>> = BTreeMap::new();
        for t in ts {
            m.entry((t.value_date, t.transaction_type))
                .or_default()
                .push(t.clone());
        }
        m
    };
    let (o, n) = (group(original), group(new));
    let mut keys: Vec<Key> = o.keys().chain(n.keys()).copied().collect();
    keys.sort();
    keys.dedup();
    let mut out: BTreeMap<Date, Vec<TransactionDifference>> = BTreeMap::new();
    for k in keys {
        let (ot, nt) = (
            o.get(&k).cloned().unwrap_or_default(),
            n.get(&k).cloned().unwrap_or_default(),
        );
        let (os, ns): (Decimal, Decimal) = (
            ot.iter().map(|t| t.amount).sum(),
            nt.iter().map(|t| t.amount).sum(),
        );
        if os != ns {
            out.entry(k.0).or_default().push(TransactionDifference {
                value_date: k.0,
                transaction_type: p
                    .transaction_types
                    .get(usize::from(k.1))
                    .map_or_else(|| format!("#{}", k.1), |t| t.name.clone()),
                amount: ns - os,
                original: ot,
                new: nt,
            });
        }
    }
    out
}
