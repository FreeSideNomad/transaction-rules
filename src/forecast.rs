//! Daily forecast loop and transaction posting helpers.
use crate::account::{AccountCore, ForecastAccount};
use crate::error::Error;
use crate::expressions::Expressions;
use crate::extension::{self, ExtensionEvent};
use crate::model::{AccountType, ExternalTransaction, Op, Timing, Transaction};
use crate::plan::{Plan, eval_expr};
use business_calendar::{HORIZON_YEARS, horizon};
use jiff::civil::Date;
use rust_decimal::{Decimal, RoundingStrategy};
use std::collections::BTreeMap;

/// Group external transactions by value date, as `forecast_with_external` expects.
#[must_use]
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
pub fn round_for(plan: &Plan, tt: usize, amount: Decimal) -> Decimal {
    if plan.tx_max_precision[tt] {
        amount
    } else {
        round2(amount)
    }
}

/// Apply transaction type `tt`'s rules to the positions, with checked arithmetic.
pub fn apply_rules(
    acc: &mut AccountCore,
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
                return Err(Error::Arithmetic(format!(
                    "overflow posting {} of {amount} on {value_date}",
                    acc.plan.tx_names[tt]
                )));
            }
        }
    }
    Ok(())
}

/// Where a posting comes from.
enum Origin<'a> {
    /// Outside, with its detail.
    External(Option<&'a serde_json::Value>),
    Product,
    /// An extension, or a trigger of its posting: extensions do not hear it.
    Extension,
}

/// Tell the extensions of an event on `d` and post what they answer.
#[cold]
fn tell_extensions(
    p: &AccountType,
    b: &Expressions,
    acc: &mut ForecastAccount,
    d: Date,
    event: &ExtensionEvent,
) -> Result<(), Error> {
    for i in 0..acc.core.plan.extensions.iter().len() {
        for (tt, amount) in extension::hear(p, b, &mut acc.core, i, d, event)? {
            create_transaction(p, b, acc, tt, d, amount, &Origin::Extension)?;
        }
    }
    Ok(())
}

/// Tell the extensions of the last posting.
#[cold]
fn tell_of_posting(
    p: &AccountType,
    b: &Expressions,
    acc: &mut ForecastAccount,
    tt: usize,
    value_date: Date,
    amount: Decimal,
    origin: &Origin,
) -> Result<(), Error> {
    let (external, detail) = match *origin {
        Origin::Extension => return Ok(()),
        Origin::Product => (false, None),
        Origin::External(detail) => (true, detail),
    };
    let event = ExtensionEvent::Transaction {
        transaction_type: &p.transaction_types[tt].name,
        amount,
        external,
        detail,
    };
    tell_extensions(p, b, acc, value_date, &event)
}

fn create_transaction(
    p: &AccountType,
    b: &Expressions,
    acc: &mut ForecastAccount,
    tt: usize,
    value_date: Date,
    amount: Decimal,
    origin: &Origin,
) -> Result<(), Error> {
    // every posting is rounded as its transaction type says; triggers see the posted amount
    let amount = round_for(&acc.core.plan, tt, amount);
    apply_rules(&mut acc.core, tt, value_date, amount)?;
    let external = matches!(origin, Origin::External(_));
    acc.core.transactions.push(Transaction {
        value_date,
        action_date: value_date,
        transaction_type: crate::model::type_index(tt),
        amount,
        system_generated: !external,
        ..Default::default()
    });
    if !acc.core.plan.extensions.is_empty() {
        tell_of_posting(p, b, acc, tt, value_date, amount, origin)?;
    }
    let origin = if external { &Origin::Product } else { origin };
    for k in 0..acc.core.plan.triggers[tt].len() {
        let entry = &acc.core.plan.triggers[tt][k];
        if !entry.active.on(value_date) {
            continue;
        }
        acc.core.set_frame(value_date, Some(amount));
        let amount = eval_expr(b, &entry.expr, &acc.core)
            .and_then(|v| Ok(v.as_num()?))
            .map_err(|x| {
                Error::Formula(safe_expr::Error::new(format!(
                    "error calculating {} on {value_date}: {x}",
                    acc.core.plan.tx_names[entry.generated]
                )))
            })?;
        create_transaction(p, b, acc, entry.generated, value_date, amount, origin)?;
    }
    Ok(())
}

fn run_scheduled(
    p: &AccountType,
    b: &Expressions,
    acc: &mut ForecastAccount,
    value_date: Date,
    timing: Timing,
) -> Result<(), Error> {
    if timing == Timing::StartOfDay && !acc.core.plan.extensions.is_empty() {
        tell_extensions(p, b, acc, value_date, &ExtensionEvent::StartOfDay)?;
    }
    let off = acc.core.offset(value_date);
    for k in 0..acc.core.plan.scheduled_for(timing).len() {
        let entry = &acc.core.plan.scheduled_for(timing)[k];
        if !entry.active.on(value_date) {
            continue;
        }
        if !acc.due[entry.due_slot].get(off).copied().unwrap_or(false) {
            continue;
        }
        let tt = entry.tt;
        acc.core.set_frame(value_date, None);
        let mut amount = eval_expr(b, &entry.expr, &acc.core)
            .and_then(|v| Ok(v.as_num()?))
            .map_err(|x| {
                Error::Formula(safe_expr::Error::new(format!(
                    "error calculating {} on {value_date}: {x}",
                    p.transaction_types[tt].name
                )))
            })?;
        amount = round_for(&acc.core.plan, tt, amount); // skip zero amounts unless the transaction sets a position
        if !amount.is_zero() || acc.core.plan.tx_sets_position[tt] {
            create_transaction(p, b, acc, tt, value_date, amount, &Origin::Product)?;
        }
    }
    if let Some((it, tt, _, _)) = acc.core.plan.instalment {
        if it == timing {
            if let Some(Some(inst)) = acc.instalments.get(off).copied() {
                create_transaction(p, b, acc, tt, value_date, inst.amount, &Origin::Product)?;
            }
        }
    }
    if timing == Timing::EndOfDay && !acc.core.plan.extensions.is_empty() {
        tell_extensions(p, b, acc, value_date, &ExtensionEvent::EndOfDay)?;
    }
    Ok(())
}

fn run_external(
    p: &AccountType,
    b: &Expressions,
    acc: &mut ForecastAccount,
    value_date: Date,
    external: &BTreeMap<Date, Vec<ExternalTransaction>>,
) -> Result<(), Error> {
    if let Some(list) = external.get(&value_date) {
        for t in list {
            let tt = p.transaction_type(&t.transaction_type)?;
            create_transaction(
                p,
                b,
                acc,
                tt,
                value_date,
                t.amount,
                &Origin::External(t.detail.as_deref()),
            )?;
        }
    }
    Ok(())
}

/// The daily forecast loop: see the guide for the order of a day.
pub fn forecast_with_external(
    p: &AccountType,
    b: &Expressions,
    acc: &mut ForecastAccount,
    to: Date,
    external: &BTreeMap<Date, Vec<ExternalTransaction>>,
) -> Result<(), Error> {
    let (mut d, resumed) = acc.first_day();
    if resumed && to < d {
        return Err(Error::InvalidParams(format!(
            "cannot forecast to {to}: the business date is already {d}"
        )));
    }
    let start = acc.core.start_date;
    if let Some(last) = horizon(start).filter(|last| to > *last) {
        return Err(Error::InvalidParams(format!(
            "cannot forecast to {to}: an account opened on {start} is forecast for {HORIZON_YEARS} \
             years, to {last}"
        )));
    }
    if let Some(early) = external.range(..d).next().map(|(d, _)| *d) {
        return Err(Error::InvalidParams(if resumed {
            format!("external transaction value date {early} is before the business date {d}")
        } else {
            format!("external transaction value date {early} is before the start date {d}")
        }));
    }
    acc.reset(p, b)?;
    if !resumed {
        // a live account's business date has had its start of day
        run_scheduled(p, b, acc, d, Timing::StartOfDay)?;
    }
    run_external(p, b, acc, d, external)?;
    while d < to {
        run_scheduled(p, b, acc, d, Timing::EndOfDay)?;
        d = d
            .tomorrow()
            .map_err(|_| Error::Arithmetic("date out of range".into()))?;
        run_scheduled(p, b, acc, d, Timing::StartOfDay)?;
        run_external(p, b, acc, d, external)?;
    }
    Ok(())
}

/// Forecast with no external transactions.
pub fn forecast(
    p: &AccountType,
    b: &Expressions,
    acc: &mut ForecastAccount,
    to: Date,
) -> Result<(), Error> {
    forecast_with_external(p, b, acc, to, &BTreeMap::new())
}

/// Forecast through end-of-day processing on `to`, used when solving end-of-day instalments so
/// instalments due on `to` itself are included in the maturity balance.
pub fn forecast_through_eod(
    p: &AccountType,
    b: &Expressions,
    acc: &mut ForecastAccount,
    to: Date,
) -> Result<(), Error> {
    forecast(p, b, acc, to)?;
    if to < acc.first_day().0 {
        return Ok(()); // a live account's positions on its business date, before `to`
    }
    run_scheduled(p, b, acc, to, Timing::EndOfDay)
}

#[cfg(test)]
mod tests {
    use crate::{
        AccountType, AccountTypeRuntime, EndType, Frequency, OpenParams, ScheduleType, Timing,
    };
    use jiff::civil::Date;
    use rust_decimal_macros::dec;

    #[test]
    fn forecast_creates_scheduled_transactions_and_updates_positions() {
        let mut p = AccountType::new("f");
        p.add_position_type("balance");
        p.add_transaction_type("fee", false).debit("balance");
        p.add_schedule_type(ScheduleType::new(
            "daily",
            Frequency::Daily,
            EndType::NoEnd,
            "1",
            "account.start_date",
        ));
        p.add_scheduled_transaction("fee", "daily", Timing::StartOfDay, "fee", "5");
        let rt = AccountTypeRuntime::new(p).unwrap();
        let start = Date::new(2027, 1, 1).unwrap();
        let mut acc = rt.open(OpenParams::new(start)).unwrap();
        rt.forecast(&mut acc, start).unwrap();
        assert_eq!(acc.transactions().len(), 1);
        assert_eq!(acc.positions(), &[dec!(-5)]);
    }
}
