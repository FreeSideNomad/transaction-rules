//! Configuration, accounts and the forecast engine.
//! Semantics deliberately mirror Python 0.2.1 so results can be compared exactly.
use crate::expressions::Expressions;
use crate::schedule::{Schedule, HORIZON_YEARS};
use safe_expr::Error;
use std::any::{Any, TypeId};
use std::cell::Cell;
use std::sync::Arc;
use chrono::{Months, NaiveDate};
use rust_decimal::prelude::*;
use rust_decimal::RoundingStrategy;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::str::FromStr;

pub(crate) fn err<T>(msg: impl Into<String>) -> Result<T, Error> {
    Err(Error::new(msg.into()))
}

// ---- configuration (mirrors accounts.metadata) ----------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op { Credit, Debit, Set }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Timing { StartOfDay, EndOfDay }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Frequency { Daily, Monthly }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EndType { NoEnd, EndDate, EndRepeats }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BusinessDayAdjustment {
    #[default]
    NoAdjustment,
    NextWorkingDay,
    PreviousWorkingDay,
    ClosestWorkingDay,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RateTier { pub from: Decimal, pub to: Decimal, pub rate: Decimal }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RateType { pub name: String, pub tiers: BTreeMap<NaiveDate, Vec<RateTier>> }

impl RateType {
    pub fn new(name: &str) -> Self {
        RateType { name: name.into(), tiers: BTreeMap::new() }
    }

    /// Same as Python `add_tier`: the new tier starts where the previous highest one ended.
    pub fn add_tier(&mut self, value_date: NaiveDate, to: Decimal, rate: Decimal) -> &mut Self {
        let from = self.get_max_to_amount(value_date);
        self.tiers.entry(value_date).or_default().push(RateTier { from, to, rate });
        self
    }

    /// Highest `to` among the tiers keyed exactly on `value_date` (0 if none).
    pub fn get_max_to_amount(&self, value_date: NaiveDate) -> Decimal {
        self.tiers
            .get(&value_date)
            .and_then(|t| t.iter().map(|t| t.to).max())
            .unwrap_or(Decimal::ZERO)
    }

    fn tiers_at(&self, value_date: NaiveDate) -> Result<&[RateTier], Error> {
        self.tiers
            .range(..=value_date)
            .next_back()
            .map(|(_, t)| t.as_slice())
            .ok_or_else(|| Error::new(format!("no rate tiers for {value_date} in rate table {}", self.name)))
    }

    pub fn get_rate(&self, value_date: NaiveDate, amount: Decimal) -> Result<Decimal, Error> {
        match self.tiers_at(value_date)?.iter().find(|t| t.from <= amount && amount <= t.to) {
            Some(t) => Ok(t.rate),
            None if amount < Decimal::ZERO => Ok(Decimal::ZERO),
            None => err(format!("no rate tier for amount {amount} on {value_date} in {}", self.name)),
        }
    }

    /// Tiered fee for the band [from, to) (Python `get_fee`).
    pub fn get_fee(&self, value_date: NaiveDate, from: Decimal, to: Decimal) -> Result<Decimal, Error> {
        let mut processed = from;
        let mut fee = Decimal::ZERO;
        for t in self.tiers_at(value_date)? {
            if t.from <= processed && processed < t.to {
                let (part, last) = if to < t.to { (to - processed, true) } else { (t.to - processed, false) };
                fee += part * t.rate;
                processed += part;
                if last {
                    break;
                }
            }
        }
        Ok(fee)
    }

    /// Monthly tiered fee for `users`, spread over the days of the month.
    pub fn get_daily_fee(&self, users: Decimal, value_date: NaiveDate) -> Result<Decimal, Error> {
        let monthly = self.get_fee(value_date, Decimal::ZERO, users)?;
        Ok(monthly / Decimal::from(safe_expr::days_in_month(value_date)))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransactionType { pub name: String, pub rules: Vec<(Op, String)>, pub maximum_precision: bool }

impl TransactionType {
    pub fn credit(&mut self, position: &str) -> &mut Self {
        self.rules.push((Op::Credit, position.into()));
        self
    }
    pub fn debit(&mut self, position: &str) -> &mut Self {
        self.rules.push((Op::Debit, position.into()));
        self
    }
    pub fn set(&mut self, position: &str) -> &mut Self {
        self.rules.push((Op::Set, position.into()));
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScheduleType {
    pub name: String,
    pub frequency: Frequency,
    pub end_type: EndType,
    #[serde(default)]
    pub business_day_adjustment: BusinessDayAdjustment,
    pub interval_expression: String,
    pub start_date_expression: String,
    pub end_date_expression: Option<String>,
    pub number_of_repeats_expression: Option<String>,
}

impl ScheduleType {
    pub fn new(name: &str, frequency: Frequency, end_type: EndType, interval: &str, start: &str) -> Self {
        ScheduleType {
            name: name.into(),
            frequency,
            end_type,
            business_day_adjustment: BusinessDayAdjustment::NoAdjustment,
            interval_expression: interval.into(),
            start_date_expression: start.into(),
            end_date_expression: None,
            number_of_repeats_expression: None,
        }
    }
    pub fn with_end_date(mut self, expression: &str) -> Self {
        self.end_date_expression = Some(expression.into());
        self
    }
    pub fn with_repeats(mut self, expression: &str) -> Self {
        self.number_of_repeats_expression = Some(expression.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScheduledTransaction {
    pub schedule: String,
    pub timing: Timing,
    pub transaction_type: String,
    pub amount_expression: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriggeredTransaction { pub trigger: String, pub generated: String, pub amount_expression: String }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstalmentType {
    pub timing: Timing,
    pub schedule: String,
    pub transaction_type: String,
    pub solve_for_zero_position: String,
    pub solve_for_date: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AccountType {
    pub name: String,
    pub positions: Vec<String>,
    pub properties: Vec<String>,
    pub dates: Vec<String>,
    pub rates: Vec<RateType>,
    pub transaction_types: Vec<TransactionType>,
    pub schedule_types: Vec<ScheduleType>,
    pub scheduled_transactions: Vec<ScheduledTransaction>,
    pub triggered_transactions: Vec<TriggeredTransaction>,
    pub instalment: Option<InstalmentType>,
}

fn index_of(names: &[String], name: &str, what: &str) -> Result<usize, Error> {
    names.iter().position(|n| n == name).ok_or_else(|| Error::new(format!("unknown {what} '{name}'")))
}

/// Builder API mirroring the Python `AccountType.add_*` methods.
impl AccountType {
    pub fn new(name: &str) -> Self {
        AccountType { name: name.into(), ..Default::default() }
    }
    pub fn add_position_type(&mut self, name: &str) {
        self.positions.push(name.into());
    }
    pub fn add_property_type(&mut self, name: &str) {
        self.properties.push(name.into());
    }
    pub fn add_date_type(&mut self, name: &str) {
        self.dates.push(name.into());
    }
    pub fn add_transaction_type(&mut self, name: &str, maximum_precision: bool) -> &mut TransactionType {
        self.transaction_types.push(TransactionType { name: name.into(), rules: Vec::new(), maximum_precision });
        self.transaction_types.last_mut().unwrap()
    }
    pub fn add_schedule_type(&mut self, s: ScheduleType) {
        self.schedule_types.push(s);
    }
    pub fn add_scheduled_transaction(&mut self, schedule: &str, timing: Timing, transaction_type: &str, amount_expression: &str) {
        self.scheduled_transactions.push(ScheduledTransaction {
            schedule: schedule.into(),
            timing,
            transaction_type: transaction_type.into(),
            amount_expression: amount_expression.into(),
        });
    }
    pub fn add_rate_type(&mut self, name: &str) -> &mut RateType {
        self.rates.push(RateType::new(name));
        self.rates.last_mut().unwrap()
    }
    pub fn add_trigger_transaction(&mut self, trigger: &str, generated: &str, amount_expression: &str) {
        self.triggered_transactions.push(TriggeredTransaction {
            trigger: trigger.into(),
            generated: generated.into(),
            amount_expression: amount_expression.into(),
        });
    }
    pub fn add_instalment_type(&mut self, i: InstalmentType) {
        self.instalment = Some(i);
    }

    /// Every expression string in the product (compiled up front by a backend).
    pub fn expressions(&self) -> Vec<&str> {
        let mut v: Vec<&str> = Vec::new();
        for s in &self.schedule_types {
            v.push(&s.interval_expression);
            v.push(&s.start_date_expression);
            v.extend(s.end_date_expression.as_deref());
            v.extend(s.number_of_repeats_expression.as_deref());
        }
        v.extend(self.scheduled_transactions.iter().map(|s| s.amount_expression.as_str()));
        v.extend(self.triggered_transactions.iter().map(|s| s.amount_expression.as_str()));
        v
    }
    fn transaction_type(&self, name: &str) -> Result<usize, Error> {
        self.transaction_types
            .iter()
            .position(|t| t.name == name)
            .ok_or_else(|| Error::new(format!("unknown transaction type '{name}'")))
    }
    fn schedule_type(&self, name: &str) -> Result<usize, Error> {
        self.schedule_types.iter().position(|t| t.name == name).ok_or_else(|| Error::new(format!("unknown schedule '{name}'")))
    }
}

// ---- runtime --------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Transaction { pub value_date: NaiveDate, pub transaction_type: u16, pub amount: Decimal, pub system_generated: bool }

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Instalment { pub amount: Decimal, pub is_fixed: bool }

/// A property value: a plain value, or value-dated (latest value on or before a date).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PropertyValue {
    Scalar(Decimal),
    Dated(BTreeMap<NaiveDate, Decimal>),
}

impl PropertyValue {
    pub fn dated<I: IntoIterator<Item = (NaiveDate, Decimal)>>(values: I) -> Self {
        PropertyValue::Dated(values.into_iter().collect())
    }
}

impl From<Decimal> for PropertyValue {
    fn from(v: Decimal) -> Self {
        PropertyValue::Scalar(v)
    }
}

#[derive(Debug, Clone, Default)]
pub struct OpenParams {
    pub start_date: Option<NaiveDate>,
    pub properties: Vec<(String, PropertyValue)>,
    pub dates: Vec<(String, NaiveDate)>,
    /// Pre-built schedules that replace the ones computed from the schedule types.
    pub schedules: Vec<(String, Schedule)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalTransaction { pub transaction_type: String, pub amount: Decimal, pub value_date: NaiveDate }

pub fn group_by_date(v: Vec<ExternalTransaction>) -> BTreeMap<NaiveDate, Vec<ExternalTransaction>> {
    let mut m: BTreeMap<NaiveDate, Vec<ExternalTransaction>> = BTreeMap::new();
    for t in v {
        m.entry(t.value_date).or_default().push(t);
    }
    m
}

/// Names resolved to indices once, at account opening.
#[derive(Debug, Clone, Default)]
struct Plan {
    tx_rules: Vec<Vec<(Op, usize)>>,
    tx_max_precision: Vec<bool>,
    scheduled: Vec<(usize, Timing, usize, usize)>, // schedule, timing, tx type, expr id
    triggers: Vec<Option<(usize, usize)>>,          // per tx type: generated tx type, expr id
    instalment: Option<(Timing, usize, usize, usize)>, // timing, tx type, position, date idx
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub start_date: NaiveDate,
    pub positions: Vec<Decimal>,
    /// Scalar property values (value-dated ones hold zero here).
    pub properties: Vec<Decimal>,
    /// Value-dated property series, by property index.
    pub dated_properties: Vec<Option<BTreeMap<NaiveDate, Decimal>>>,
    pub dates: Vec<NaiveDate>,
    pub schedules: Vec<Schedule>,
    pub transactions: Vec<Transaction>,
    // ---- derived at open (not serialised; reopen an account to rebuild) ----
    #[serde(skip)]
    frame: Cell<Frame>,
    #[serde(skip)]
    extensions: Extensions,
    #[serde(skip)]
    due: Vec<Vec<bool>>,
    #[serde(skip)]
    instalments: Vec<Option<Instalment>>,
    /// Offset of a last instalment fixed by `calculate_payment(.., adjust_last_payment = true)`.
    #[serde(skip)]
    adjusted_last: Option<usize>,
    #[serde(skip)]
    plan: Plan,
}

/// Per-evaluation values (`value_date`, `transaction.amount`), set by the engine before each eval.
#[derive(Debug, Clone, Copy, Default)]
pub struct Frame {
    pub value_date: NaiveDate,
    pub transaction_amount: Option<Decimal>,
}

/// Typed per-account objects supplied by the application (customer data, ...).
#[derive(Clone, Default)]
pub struct Extensions(Vec<(TypeId, Arc<dyn Any + Send + Sync>)>);

impl std::fmt::Debug for Extensions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Extensions({})", self.0.len())
    }
}

impl Account {
    pub fn insert_extension<T: Any + Send + Sync>(&mut self, value: T) {
        self.extensions.0.retain(|(t, _)| *t != TypeId::of::<T>());
        self.extensions.0.push((TypeId::of::<T>(), Arc::new(value)));
    }

    pub fn extension<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.extensions.0.iter().find(|(t, _)| *t == TypeId::of::<T>()).and_then(|(_, v)| v.downcast_ref())
    }

    /// The value date of the evaluation in progress.
    #[inline]
    pub fn value_date(&self) -> NaiveDate {
        self.frame.get().value_date
    }

    /// The triggering transaction's amount, while a triggered transaction is evaluated.
    #[inline]
    pub fn transaction_amount(&self) -> Option<Decimal> {
        self.frame.get().transaction_amount
    }

    /// Set the evaluation frame (used by the engine and ad-hoc evaluation).
    #[inline]
    pub fn set_frame(&self, value_date: NaiveDate, transaction_amount: Option<Decimal>) {
        self.frame.set(Frame { value_date, transaction_amount });
    }
}

impl Account {
    pub fn open(p: &AccountType, b: &Expressions, params: OpenParams) -> Result<Account, Error> {
        let start_date = params.start_date.ok_or_else(|| Error::new("start_date is required"))?;
        let mut properties = vec![Decimal::ZERO; p.properties.len()];
        let mut dated_properties = vec![None; p.properties.len()];
        let mut set = vec![false; p.properties.len()];
        for (k, v) in params.properties {
            let i = index_of(&p.properties, &k, "property")?;
            match v {
                PropertyValue::Scalar(x) => properties[i] = x,
                PropertyValue::Dated(series) => dated_properties[i] = Some(series),
            }
            set[i] = true;
        }
        if let Some(i) = set.iter().position(|s| !s) {
            return err(format!("property {} is required for account type {}", p.properties[i], p.name));
        }
        let mut dates = vec![start_date; p.dates.len()];
        for (k, v) in &params.dates {
            dates[index_of(&p.dates, k, "date")?] = *v;
        }
        let expr = |src: &str| b.expr_id(src).ok_or_else(|| Error::new(format!("expression not prepared: {src}")));

        let mut tx_rules = Vec::new();
        for t in &p.transaction_types {
            tx_rules.push(
                t.rules
                    .iter()
                    .map(|(op, pos)| Ok((*op, index_of(&p.positions, pos, "position")?)))
                    .collect::<Result<Vec<_>, Error>>()?,
            );
        }
        let mut triggers = vec![None; p.transaction_types.len()];
        for t in &p.triggered_transactions {
            triggers[p.transaction_type(&t.trigger)?] = Some((p.transaction_type(&t.generated)?, expr(&t.amount_expression)?));
        }
        let plan = Plan {
            tx_rules,
            tx_max_precision: p.transaction_types.iter().map(|t| t.maximum_precision).collect(),
            scheduled: p
                .scheduled_transactions
                .iter()
                .map(|s| Ok((p.schedule_type(&s.schedule)?, s.timing, p.transaction_type(&s.transaction_type)?, expr(&s.amount_expression)?)))
                .collect::<Result<_, Error>>()?,
            triggers,
            instalment: match &p.instalment {
                None => None,
                Some(i) => Some((
                    i.timing,
                    p.transaction_type(&i.transaction_type)?,
                    index_of(&p.positions, &i.solve_for_zero_position, "position")?,
                    index_of(&p.dates, &i.solve_for_date, "date")?,
                )),
            },
        };

        let horizon = start_date + Months::new(12 * HORIZON_YEARS);
        let days = (horizon - start_date).num_days() as usize + 1;
        let mut acc = Account {
            start_date,
            positions: vec![Decimal::ZERO; p.positions.len()],
            properties,
            dated_properties,
            dates,
            schedules: Vec::new(),
            transactions: Vec::new(),
            frame: Cell::new(Frame { value_date: start_date, transaction_amount: None }),
            extensions: Extensions::default(),
            due: Vec::new(),
            instalments: vec![None; days],
            adjusted_last: None,
            plan,
        };

        // schedules: expressions evaluated with value_date = account start (as in Python)
        for s in &p.schedule_types {
            if let Some((_, given)) = params.schedules.iter().find(|(n, _)| n == &s.name) {
                acc.schedules.push(given.clone());
                continue;
            }
            acc.set_frame(start_date, None);
            let start = b.eval(expr(&s.start_date_expression)?, &acc)?.as_date()?;
            let interval = b.eval(expr(&s.interval_expression)?, &acc)?.as_int()?;
            let mut sched = Schedule::new(start, s.end_type, s.frequency, interval);
            sched.adjustment = s.business_day_adjustment;
            if let Some(e) = &s.end_date_expression {
                sched.end_date = Some(b.eval(expr(e)?, &acc)?.as_date()?);
            }
            if let Some(e) = &s.number_of_repeats_expression {
                sched.number_of_repeats = b.eval(expr(e)?, &acc)?.as_int()?;
            }
            acc.schedules.push(sched);
        }
        acc.due = acc.schedules.iter_mut().map(|s| s.due_flags(start_date, days)).collect();
        if let Some(i) = &p.instalment {
            let sched = p.schedule_type(&i.schedule)?;
            for (off, due) in acc.due[sched].iter().enumerate() {
                if *due {
                    acc.instalments[off] = Some(Instalment { amount: Decimal::ZERO, is_fixed: false });
                }
            }
        }
        Ok(acc)
    }

    pub fn apply_calculated_instalment(&mut self, amount: Decimal) {
        for i in self.instalments.iter_mut().flatten() {
            if !i.is_fixed {
                i.amount = amount;
            }
        }
    }

    pub fn position(&self, p: &AccountType, name: &str) -> Decimal {
        self.positions[index_of(&p.positions, name, "position").unwrap()]
    }

    pub fn schedule(&self, p: &AccountType, name: &str) -> &Schedule {
        &self.schedules[p.schedule_type(name).unwrap()]
    }

    pub fn schedule_dates(&self, p: &AccountType, name: &str) -> Vec<NaiveDate> {
        let s = p.schedule_type(name).unwrap();
        self.due[s]
            .iter()
            .enumerate()
            .filter(|(_, due)| **due)
            .map(|(off, _)| self.start_date + chrono::Duration::days(off as i64))
            .collect()
    }

    /// Value-dated property on `d`, or the scalar value for a plain property.
    pub fn property_at(&self, i: usize, d: NaiveDate) -> Result<Decimal, Error> {
        match &self.dated_properties[i] {
            None => Ok(self.properties[i]),
            Some(series) => series
                .range(..=d)
                .next_back()
                .map(|(_, v)| *v)
                .ok_or_else(|| Error::new(format!("no property value on or before {d}"))),
        }
    }

    fn reset(&mut self) {
        self.positions.iter_mut().for_each(|p| *p = Decimal::ZERO);
        self.transactions.clear();
    }

    #[inline]
    fn offset(&self, d: NaiveDate) -> usize {
        (d - self.start_date).num_days() as usize
    }
}

fn round2(x: Decimal) -> Decimal {
    x.round_dp_with_strategy(2, RoundingStrategy::MidpointNearestEven)
}

fn create_transaction(
    p: &AccountType,
    b: &Expressions,
    acc: &mut Account,
    tt: usize,
    value_date: NaiveDate,
    amount: Decimal,
    system: bool,
) -> Result<(), Error> {
    for &(op, pos) in &acc.plan.tx_rules[tt] {
        let cur = &mut acc.positions[pos];
        *cur = match op {
            Op::Credit => *cur + amount,
            Op::Debit => *cur - amount,
            Op::Set => amount,
        };
    }
    acc.transactions.push(Transaction { value_date, transaction_type: tt as u16, amount, system_generated: system });
    if let Some((generated, e)) = acc.plan.triggers[tt] {
        acc.set_frame(value_date, Some(amount));
        let amount = b.eval(e, acc)?.as_num()?;
        create_transaction(p, b, acc, generated, value_date, amount, true)?;
    }
    Ok(())
}

fn run_scheduled(p: &AccountType, b: &Expressions, acc: &mut Account, value_date: NaiveDate, timing: Timing) -> Result<(), Error> {
    let off = acc.offset(value_date);
    for k in 0..acc.plan.scheduled.len() {
        let (sched, t, tt, e) = acc.plan.scheduled[k];
        if t != timing || !acc.due[sched].get(off).copied().unwrap_or(false) {
            continue;
        }
        acc.set_frame(value_date, None);
        let mut amount = b
            .eval(e, acc)
            .and_then(|v| v.as_num())
            .map_err(|x| Error::new(format!("error calculating {} on {value_date}: {x}", p.transaction_types[tt].name)))?;
        if !acc.plan.tx_max_precision[tt] {
            amount = round2(amount);
        }
        if !amount.is_zero() {
            create_transaction(p, b, acc, tt, value_date, amount, true)?;
        }
    }
    if let Some((it, tt, _, _)) = acc.plan.instalment {
        if it == timing {
            if let Some(Some(inst)) = acc.instalments.get(off).copied() {
                create_transaction(p, b, acc, tt, value_date, inst.amount, true)?;
            }
        }
    }
    Ok(())
}

fn run_external(
    p: &AccountType,
    b: &Expressions,
    acc: &mut Account,
    value_date: NaiveDate,
    external: &BTreeMap<NaiveDate, Vec<ExternalTransaction>>,
) -> Result<(), Error> {
    if let Some(list) = external.get(&value_date) {
        for t in list {
            let tt = p.transaction_type(&t.transaction_type)?;
            create_transaction(p, b, acc, tt, value_date, t.amount, false)?;
        }
    }
    Ok(())
}

/// Python `AccountValuation.forecast`.
pub fn forecast_with_external(
    p: &AccountType,
    b: &Expressions,
    acc: &mut Account,
    to: NaiveDate,
    external: &BTreeMap<NaiveDate, Vec<ExternalTransaction>>,
) -> Result<(), Error> {
    let mut d = acc.start_date;
    run_scheduled(p, b, acc, d, Timing::StartOfDay)?;
    run_external(p, b, acc, d, external)?;
    while d < to {
        run_scheduled(p, b, acc, d, Timing::EndOfDay)?;
        d = d.succ_opt().unwrap();
        run_scheduled(p, b, acc, d, Timing::StartOfDay)?;
        run_external(p, b, acc, d, external)?;
    }
    Ok(())
}

/// Forecast with no external transactions.
pub fn forecast(p: &AccountType, b: &Expressions, acc: &mut Account, to: NaiveDate) -> Result<(), Error> {
    forecast_with_external(p, b, acc, to, &BTreeMap::new())
}

#[derive(Debug, Clone, Copy)]
pub struct Solved {
    /// The regular payment: the smallest whole cent that repays the position in full.
    pub payment: Decimal,
    /// The final instalment: `payment`, or less when `adjust_last_payment` absorbs the overpayment.
    pub last_payment: Decimal,
    /// The position on the solve date with these payments: zero when adjusted, else `<= 0`.
    pub balance: Decimal,
    /// Brent's root rounded to the cent, before the cent search.
    pub rounded: Decimal,
    /// Forecasts run: Brent's steps, the cent search and the adjustment check.
    pub forecasts: usize,
}

/// Python `solve_instalment`, then a whole-cent search: Brent's method finds the instalment that
/// brings the configured position to zero on the configured date; the payment is then the smallest
/// cent that repays in full (position `<= 0`). With `adjust_last_payment` the final instalment is
/// reduced by the overpayment so the position ends at exactly zero.
///
/// The account is left with the solved instalments applied (and positions reset).
pub fn calculate_payment(p: &AccountType, b: &Expressions, acc: &mut Account, adjust_last_payment: bool) -> Result<Solved, Error> {
    let (_, _, pos, date_idx) = acc.plan.instalment.ok_or_else(|| Error::new("account type has no instalment"))?;
    let to = acc.dates[date_idx];
    if let Some(off) = acc.adjusted_last.take() {
        if let Some(i) = acc.instalments[off].as_mut() {
            i.is_fixed = false; // undo an earlier adjustment; it is recomputed below
        }
    }
    let mut forecasts = 0;
    let mut run = |acc: &mut Account| -> Result<Decimal, Error> {
        forecasts += 1;
        acc.reset();
        forecast(p, b, acc, to)?;
        Ok(acc.positions[pos])
    };

    let mut failure = None;
    let root = brentq(
        &mut |x: f64| {
            // pydantic v1 converts the float via str(), so do the same
            acc.apply_calculated_instalment(Decimal::from_str(&format!("{x}")).unwrap_or_default());
            match run(acc) {
                Ok(v) => v.to_f64().unwrap_or(f64::NAN),
                Err(e) => {
                    failure.get_or_insert(e);
                    f64::NAN
                }
            }
        },
        -100_000_000.0,
        100_000_000.0,
        0.01,
    );
    if let Some(e) = failure {
        return Err(e);
    }
    let root = root?;

    // Smallest cent with a balance <= 0. Rounding Brent's root lands on it or next to it; a larger
    // payment always leaves a smaller balance.
    let cent = Decimal::new(1, 2);
    let rounded = Decimal::from_str(&format!("{root:.2}")).map_err(|e| Error::new(e.to_string()))?;
    let mut payment = rounded;
    acc.apply_calculated_instalment(payment);
    let mut balance = run(acc)?;
    if balance > Decimal::ZERO {
        while balance > Decimal::ZERO {
            payment += cent;
            acc.apply_calculated_instalment(payment);
            balance = run(acc)?;
        }
    } else {
        loop {
            acc.apply_calculated_instalment(payment - cent);
            let less = run(acc)?;
            if less > Decimal::ZERO {
                break;
            }
            payment -= cent;
            balance = less;
        }
    }
    acc.apply_calculated_instalment(payment);

    let mut last_payment = payment;
    if adjust_last_payment && !balance.is_zero() {
        let to_off = acc.offset(to);
        let off = (0..=to_off.min(acc.instalments.len() - 1))
            .rev()
            .find(|&o| matches!(acc.instalments[o], Some(i) if !i.is_fixed))
            .ok_or_else(|| Error::new("no instalment on or before the solve date to adjust"))?;
        acc.adjusted_last = Some(off);
        // the overpayment is taken off the last instalment; interest on it between that instalment
        // and the solve date can leave a cent, so repeat until the balance is zero
        for _ in 0..5 {
            last_payment += balance; // balance < 0: overpaid
            acc.instalments[off] = Some(Instalment { amount: last_payment, is_fixed: true });
            balance = run(acc)?;
            if balance.is_zero() {
                break;
            }
        }
    }
    acc.reset();
    Ok(Solved { payment, last_payment, balance, rounded, forecasts })
}

/// Port of scipy's `brentq` (scipy/optimize/Zeros/brentq.c), rtol = 4*eps, maxiter = 100.
pub fn brentq(f: &mut dyn FnMut(f64) -> f64, xa: f64, xb: f64, xtol: f64) -> Result<f64, Error> {
    let rtol = 4.0 * f64::EPSILON;
    let (mut xpre, mut xcur) = (xa, xb);
    let (mut xblk, mut fblk, mut spre, mut scur) = (0.0, 0.0, 0.0, 0.0);
    let mut fpre = f(xpre);
    let mut fcur = f(xcur);
    if fpre.is_nan() || fcur.is_nan() {
        return err("objective returned NaN");
    }
    if fpre == 0.0 {
        return Ok(xpre);
    }
    if fcur == 0.0 {
        return Ok(xcur);
    }
    if fpre.is_sign_negative() == fcur.is_sign_negative() {
        return err("f(a) and f(b) must have different signs");
    }
    for _ in 0..100 {
        if fpre != 0.0 && fcur != 0.0 && fpre.is_sign_negative() != fcur.is_sign_negative() {
            xblk = xpre;
            fblk = fpre;
            spre = xcur - xpre;
            scur = spre;
        }
        if fblk.abs() < fcur.abs() {
            xpre = xcur;
            xcur = xblk;
            xblk = xpre;
            fpre = fcur;
            fcur = fblk;
            fblk = fpre;
        }
        let delta = (xtol + rtol * xcur.abs()) / 2.0;
        let sbis = (xblk - xcur) / 2.0;
        if fcur == 0.0 || sbis.abs() < delta {
            return Ok(xcur);
        }
        if spre.abs() > delta && fcur.abs() < fpre.abs() {
            let stry = if xpre == xblk {
                -fcur * (xcur - xpre) / (fcur - fpre)
            } else {
                let dpre = (fpre - fcur) / (xpre - xcur);
                let dblk = (fblk - fcur) / (xblk - xcur);
                -fcur * (fblk * dblk - fpre * dpre) / (dblk * dpre * (fblk - fpre))
            };
            if 2.0 * stry.abs() < spre.abs().min(3.0 * sbis.abs() - delta) {
                spre = scur;
                scur = stry;
            } else {
                spre = sbis;
                scur = sbis;
            }
        } else {
            spre = sbis;
            scur = sbis;
        }
        xpre = xcur;
        fpre = fcur;
        xcur += if scur.abs() > delta { scur } else if sbis > 0.0 { delta } else { -delta };
        fcur = f(xcur);
        if fcur.is_nan() {
            return err("objective returned NaN");
        }
    }
    err("brentq did not converge")
}

// ---- valuation difference -----------------------------------------------------------

#[derive(Debug, Clone)]
pub struct TransactionDifference {
    pub value_date: NaiveDate,
    pub transaction_type: String,
    /// new - original
    pub amount: Decimal,
    pub original: Vec<Transaction>,
    pub new: Vec<Transaction>,
}

/// Python `valuation_difference`: per (date, type), where the summed amounts differ.
pub fn valuation_difference(p: &AccountType, original: &[Transaction], new: &[Transaction]) -> BTreeMap<NaiveDate, Vec<TransactionDifference>> {
    type Key = (NaiveDate, u16);
    let group = |ts: &[Transaction]| {
        let mut m: BTreeMap<Key, Vec<Transaction>> = BTreeMap::new();
        for t in ts {
            m.entry((t.value_date, t.transaction_type)).or_default().push(*t);
        }
        m
    };
    let (o, n) = (group(original), group(new));
    let mut keys: Vec<Key> = o.keys().chain(n.keys()).copied().collect();
    keys.sort();
    keys.dedup();
    let mut out: BTreeMap<NaiveDate, Vec<TransactionDifference>> = BTreeMap::new();
    for k in keys {
        let (ot, nt) = (o.get(&k).cloned().unwrap_or_default(), n.get(&k).cloned().unwrap_or_default());
        let (os, ns): (Decimal, Decimal) = (ot.iter().map(|t| t.amount).sum(), nt.iter().map(|t| t.amount).sum());
        if os != ns {
            out.entry(k.0).or_default().push(TransactionDifference {
                value_date: k.0,
                transaction_type: p.transaction_types[k.1 as usize].name.clone(),
                amount: ns - os,
                original: ot,
                new: nt,
            });
        }
    }
    out
}
