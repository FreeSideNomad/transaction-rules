//! Daily forecast loop and transaction posting helpers.
use crate::account::Account;
use crate::expressions::Expressions;
use crate::model::{AccountType, ExternalTransaction, Op, Timing, Transaction, err};
use crate::plan::{Plan, eval_expr};
use jiff::civil::Date;
use rust_decimal::{Decimal, RoundingStrategy};
use safe_expr::Error;
use std::collections::BTreeMap;

/// Group external transactions by value date, as `forecast_with_external` expects.
pub fn group_by_date(v: Vec<ExternalTransaction>) -> BTreeMap<Date, Vec<ExternalTransaction>> {
    let mut m: BTreeMap<Date, Vec<ExternalTransaction>> = BTreeMap::new();
    for t in v {
        m.entry(t.value_date).or_default().push(t);
    }
    m
}

fn round2(x: Decimal) -> Decimal {
    x.round_dp_with_strategy(2, RoundingStrategy::MidpointNearestEven)
}

/// `amount` rounded as transaction type `tt` says.
pub(crate) fn round_for(plan: &Plan, tt: usize, amount: Decimal) -> Decimal {
    if plan.tx_max_precision[tt] {
        amount
    } else {
        round2(amount)
    }
}

/// Apply transaction type `tt`'s rules to the positions, with checked arithmetic.
pub(crate) fn apply_rules(
    acc: &mut Account,
    tt: usize,
    value_date: Date,
    amount: Decimal,
) -> Result<(), Error> {
    for &(op, pos) in &acc.plan.tx_rules[tt] {
        let cur = acc.positions[pos];
        let next = match op {
            Op::Credit => cur.checked_add(amount),
            Op::Debit => cur.checked_sub(amount),
            Op::Set => Some(amount),
        };
        match next {
            Some(v) => acc.positions[pos] = v,
            None => {
                return err(format!(
                    "overflow posting {} of {amount} on {value_date}",
                    acc.plan.tx_names[tt]
                ));
            }
        }
    }
    Ok(())
}

fn create_transaction(
    b: &Expressions,
    acc: &mut Account,
    tt: usize,
    value_date: Date,
    amount: Decimal,
    system: bool,
) -> Result<(), Error> {
    // every posting is rounded as its transaction type says; triggers see the posted amount
    let amount = round_for(&acc.plan, tt, amount);
    apply_rules(acc, tt, value_date, amount)?;
    acc.transactions.push(Transaction {
        value_date,
        transaction_type: tt as u16,
        amount,
        system_generated: system,
        ..Default::default()
    });
    for k in 0..acc.plan.triggers[tt].len() {
        let entry = &acc.plan.triggers[tt][k];
        if !entry.active.on(value_date) {
            continue;
        }
        acc.set_frame(value_date, Some(amount));
        let amount = eval_expr(b, &entry.expr, acc)?.as_num()?;
        create_transaction(b, acc, entry.generated, value_date, amount, true)?;
    }
    Ok(())
}

fn run_scheduled(
    p: &AccountType,
    b: &Expressions,
    acc: &mut Account,
    value_date: Date,
    timing: Timing,
) -> Result<(), Error> {
    let off = acc.offset(value_date);
    for k in 0..acc.plan.scheduled_for(timing).len() {
        let entry = &acc.plan.scheduled_for(timing)[k];
        if !entry.active.on(value_date) {
            continue;
        }
        if !acc.due[entry.due_slot].get(off).copied().unwrap_or(false) {
            continue;
        }
        let tt = entry.tt;
        acc.set_frame(value_date, None);
        let mut amount = eval_expr(b, &entry.expr, acc)
            .and_then(|v| v.as_num())
            .map_err(|x| {
                Error::new(format!(
                    "error calculating {} on {value_date}: {x}",
                    p.transaction_types[tt].name
                ))
            })?;
        amount = round_for(&acc.plan, tt, amount); // here too, so an amount that rounds to zero is not posted
        if !amount.is_zero() {
            create_transaction(b, acc, tt, value_date, amount, true)?;
        }
    }
    if let Some((it, tt, _, _)) = acc.plan.instalment {
        if it == timing {
            if let Some(Some(inst)) = acc.instalments.get(off).copied() {
                create_transaction(b, acc, tt, value_date, inst.amount, true)?;
            }
        }
    }
    Ok(())
}

fn run_external(
    p: &AccountType,
    b: &Expressions,
    acc: &mut Account,
    value_date: Date,
    external: &BTreeMap<Date, Vec<ExternalTransaction>>,
) -> Result<(), Error> {
    if let Some(list) = external.get(&value_date) {
        for t in list {
            let tt = p.transaction_type(&t.transaction_type)?;
            create_transaction(b, acc, tt, value_date, t.amount, false)?;
        }
    }
    Ok(())
}

/// The daily forecast loop: see the guide for the order of a day.
pub(crate) fn forecast_with_external(
    p: &AccountType,
    b: &Expressions,
    acc: &mut Account,
    to: Date,
    external: &BTreeMap<Date, Vec<ExternalTransaction>>,
) -> Result<(), Error> {
    if let Some(early) = external.range(..acc.start_date).next().map(|(d, _)| *d) {
        return err(format!(
            "external transaction value date {early} is before the start date {}",
            acc.start_date
        ));
    }
    acc.reset();
    let mut d = acc.start_date;
    run_scheduled(p, b, acc, d, Timing::StartOfDay)?;
    run_external(p, b, acc, d, external)?;
    while d < to {
        run_scheduled(p, b, acc, d, Timing::EndOfDay)?;
        d = d.tomorrow().map_err(|_| Error::new("date out of range"))?;
        run_scheduled(p, b, acc, d, Timing::StartOfDay)?;
        run_external(p, b, acc, d, external)?;
    }
    Ok(())
}

/// Forecast with no external transactions.
pub(crate) fn forecast(
    p: &AccountType,
    b: &Expressions,
    acc: &mut Account,
    to: Date,
) -> Result<(), Error> {
    forecast_with_external(p, b, acc, to, &BTreeMap::new())
}
