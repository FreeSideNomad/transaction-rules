//! Accounts: opening parameters, runtime state, derived schedules and instalments.
use crate::expressions::Expressions;
use crate::model::{
    AccountType, ScheduleType, Transaction, check_business_day_adjustment, err, index_of,
};
use crate::plan::{Plan, SchedRef, account_plan, evaluate_schedule_bodies, plan_with_rules};
use crate::rules::{AccountRule, CheckCtx, DateValue, check_attach};
use crate::runtime::AccountTypeRuntime;
use crate::schedule::{Schedule, add_days, days_from, horizon};
use jiff::civil::Date;
use rust_decimal::Decimal;
use safe_expr::{Error, Value};
use serde::{Deserialize, Serialize};
use std::any::{Any, TypeId};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::Arc;

type DatedSlots<T> = Vec<Option<BTreeMap<Date, T>>>;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct Instalment {
    pub(crate) amount: Decimal,
    pub(crate) is_fixed: bool,
}

/// A property value: a plain value, or value-dated (latest value on or before a date).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum PropertyValue {
    /// One value for the life of the account.
    Scalar(Decimal),
    /// Values by effective date; read as `account.<name>` or indexed with an explicit date.
    Dated(BTreeMap<Date, Decimal>),
}

impl PropertyValue {
    /// A value-dated property from `(effective date, value)` pairs.
    pub fn dated<I: IntoIterator<Item = (Date, Decimal)>>(values: I) -> Self {
        PropertyValue::Dated(values.into_iter().collect())
    }
}

impl From<Decimal> for PropertyValue {
    fn from(v: Decimal) -> Self {
        PropertyValue::Scalar(v)
    }
}

/// Parameters for opening an account.
#[derive(Debug, Clone, Default)]
pub struct OpenParams {
    /// Start date (required).
    pub start_date: Option<Date>,
    /// A value for every property of the account type.
    pub properties: Vec<(String, PropertyValue)>,
    /// Plain or dated values for the account type's dates. Omitted dates default to the start date.
    pub dates: Vec<(String, DateValue)>,
    /// Pre-built schedules that replace the ones computed from the schedule types.
    pub schedules: Vec<(String, Schedule)>,
    /// Rules to attach before evaluating schedules and opening the account.
    pub rules: Vec<AccountRule>,
}

impl OpenParams {
    /// Opening parameters for `start_date`, with no properties, dates, schedules or rules yet.
    pub fn new(start_date: Date) -> Self {
        Self {
            start_date: Some(start_date),
            ..Default::default()
        }
    }

    /// Add a property value (scalar or value-dated).
    pub fn with_property(
        mut self,
        name: impl Into<String>,
        value: impl Into<PropertyValue>,
    ) -> Self {
        self.properties.push((name.into(), value.into()));
        self
    }

    /// Add an account date (plain or value-dated).
    pub fn with_date(mut self, name: impl Into<String>, value: impl Into<DateValue>) -> Self {
        self.dates.push((name.into(), value.into()));
        self
    }

    /// Supply a pre-built schedule for a product schedule name.
    pub fn with_schedule(mut self, name: impl Into<String>, schedule: Schedule) -> Self {
        self.schedules.push((name.into(), schedule));
        self
    }

    /// Attach an account rule at open.
    pub fn with_rule(mut self, rule: AccountRule) -> Self {
        self.rules.push(rule);
        self
    }
}

/// An open account: its parameters, positions and posted transactions.
///
/// Created by [`AccountTypeRuntime::open`](crate::AccountTypeRuntime::open). Serialisable; a
/// deserialised account must be reopened with
/// [`AccountTypeRuntime::reopen`](crate::AccountTypeRuntime::reopen) before it can be forecast.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    /// Name of the product that opened the account.
    product: String,
    /// Start date.
    pub(crate) start_date: Date,
    /// Position balances, in [`AccountType::positions`] order.
    pub(crate) positions: Vec<Decimal>,
    /// Scalar property values (value-dated ones hold zero here).
    pub(crate) properties: Vec<Decimal>,
    /// Value-dated property series, by property index.
    #[serde(with = "opt_arc_vec")]
    pub(crate) dated_properties: Option<Arc<DatedSlots<Decimal>>>,
    /// Date values in effect on the start date, in [`AccountType::dates`] order.
    pub(crate) dates: Vec<Date>,
    /// Value-dated date series, by date index.
    #[serde(default, with = "opt_arc_vec")]
    pub(crate) dated_dates: Option<Arc<DatedSlots<Date>>>,
    /// Account rule versions, in attach order.
    #[serde(default, with = "opt_arc_vec")]
    pub(crate) rules: Option<Arc<Vec<AccountRule>>>,
    /// Schedules in effect on the start date, in [`AccountType::schedule_types`] order.
    pub(crate) schedules: Vec<Schedule>,
    /// Whether each schedule was supplied at open, by schedule index.
    #[serde(default)]
    pub(crate) supplied_schedules: Vec<bool>,
    /// Posted transactions, in posting order.
    pub(crate) transactions: Vec<Transaction>,
    /// Instalment amounts, by day offset from the start date.
    #[serde(with = "sparse_instalments")]
    pub(crate) instalments: Vec<Option<Instalment>>,
    /// Offset of a last instalment fixed by `calculate_payment(.., adjust_last_payment = true)`.
    pub(crate) adjusted_last: Option<usize>,
    // ---- derived at open (not serialised; reopen an account to rebuild) ----
    #[serde(skip)]
    opened: bool,
    #[serde(skip)]
    frame: Cell<Frame>,
    #[serde(skip)]
    extensions: Extensions,
    #[serde(skip)]
    pub(crate) due: Vec<Vec<bool>>,
    /// The open day of a live account; `None` for an account used for forecasts.
    #[serde(default)]
    pub(crate) open_day: Option<Date>,
    /// The sequence the next returned posting takes (live accounts).
    #[serde(default)]
    pub(crate) next_sequence: u64,
    /// Positions before start-of-day processing, by day, oldest first (live accounts).
    #[serde(default)]
    pub(crate) snapshots: Vec<(Date, Vec<Decimal>)>,
    #[serde(skip)]
    pub(crate) plan: Arc<Plan>,
    #[serde(skip)]
    pub(crate) terms_hash: u64,
}

/// Per-evaluation values (`value_date`, `transaction.amount`), set by the engine before each eval.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Frame {
    pub(crate) value_date: Date,
    pub(crate) transaction_amount: Option<Decimal>,
}

/// Typed per-account objects supplied by the application (customer data, ...).
#[derive(Clone, Default)]
pub(crate) struct Extensions(Vec<(TypeId, Arc<dyn Any + Send + Sync>)>);

impl std::fmt::Debug for Extensions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Extensions({})", self.0.len())
    }
}

impl Account {
    /// Whether two accounts use the same compiled plan allocation.
    #[doc(hidden)]
    pub fn shares_plan_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.plan, &other.plan)
    }

    /// Attach an application object of type `T` (one per type; replaces an earlier one).
    /// Expose it to expressions with [`per_account`](crate::per_account).
    pub fn insert_extension<T: Any + Send + Sync>(&mut self, value: T) {
        self.extensions.0.retain(|(t, _)| *t != TypeId::of::<T>());
        self.extensions.0.push((TypeId::of::<T>(), Arc::new(value)));
    }

    /// Name of the product that opened the account.
    pub fn product(&self) -> &str {
        &self.product
    }

    /// Start date.
    pub fn start_date(&self) -> Date {
        self.start_date
    }

    /// Position balances, in [`AccountType::positions`] order.
    pub fn positions(&self) -> &[Decimal] {
        &self.positions
    }

    /// Scalar property values (value-dated ones hold zero here), in [`AccountType::properties`]
    /// order.
    pub fn properties(&self) -> &[Decimal] {
        &self.properties
    }

    /// Value-dated property series, by property index.
    pub fn dated_properties(&self) -> &[Option<BTreeMap<Date, Decimal>>] {
        self.dated_properties.as_deref().map_or(&[], Vec::as_slice)
    }

    /// Date values in effect on the start date, in [`AccountType::dates`] order.
    pub fn dates(&self) -> &[Date] {
        &self.dates
    }

    /// Value-dated date series, by date index.
    pub fn dated_dates(&self) -> &[Option<BTreeMap<Date, Date>>] {
        self.dated_dates.as_deref().map_or(&[], Vec::as_slice)
    }

    /// Schedules in effect on the start date, in [`AccountType::schedule_types`] order.
    pub fn schedules(&self) -> &[Schedule] {
        &self.schedules
    }

    /// Posted transactions, in posting order.
    pub fn transactions(&self) -> &[Transaction] {
        &self.transactions
    }

    pub(crate) fn dated_properties_mut(&mut self) -> &mut Vec<Option<BTreeMap<Date, Decimal>>> {
        Arc::make_mut(
            self.dated_properties
                .get_or_insert_with(|| Arc::new(Vec::new())),
        )
    }

    pub(crate) fn dated_dates_mut(&mut self) -> &mut Vec<Option<BTreeMap<Date, Date>>> {
        Arc::make_mut(self.dated_dates.get_or_insert_with(|| Arc::new(Vec::new())))
    }

    /// The attached object of type `T`, if any.
    pub fn extension<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.extensions
            .0
            .iter()
            .find(|(t, _)| *t == TypeId::of::<T>())
            .and_then(|(_, v)| v.downcast_ref())
    }

    /// The value date of the evaluation in progress.
    #[inline]
    pub fn value_date(&self) -> Date {
        self.frame.get().value_date
    }

    /// The triggering transaction's amount, while a triggered transaction is evaluated.
    #[inline]
    pub fn transaction_amount(&self) -> Option<Decimal> {
        self.frame.get().transaction_amount
    }

    /// Set the value date and triggering amount seen by the next evaluation, for evaluating
    /// compiled [`Expressions`] directly.
    #[inline]
    pub fn set_frame(&self, value_date: Date, transaction_amount: Option<Decimal>) {
        self.frame.set(Frame {
            value_date,
            transaction_amount,
        });
    }

    #[inline]
    pub(crate) fn rules_slice(&self) -> &[AccountRule] {
        self.rules.as_deref().map_or(&[], Vec::as_slice)
    }

    pub(crate) fn rules_mut(&mut self) -> &mut Vec<AccountRule> {
        Arc::make_mut(self.rules.get_or_insert_with(|| Arc::new(Vec::new())))
    }

    /// Lightweight clone for `pending`: shares rules and plan, skips snapshots and untaken
    /// postings that day-end evaluation never reads.
    pub(crate) fn clone_for_pending(&self) -> Self {
        Account {
            product: self.product.clone(),
            start_date: self.start_date,
            positions: self.positions.clone(),
            properties: self.properties.clone(),
            dated_properties: self.dated_properties.clone(),
            dates: self.dates.clone(),
            dated_dates: self.dated_dates.clone(),
            rules: self.rules.clone(),
            schedules: self.schedules.clone(),
            supplied_schedules: Vec::new(),
            transactions: Vec::new(),
            instalments: Vec::new(),
            adjusted_last: None,
            opened: self.opened,
            frame: self.frame.clone(),
            extensions: self.extensions.clone(),
            due: Vec::new(),
            open_day: self.open_day,
            next_sequence: self.next_sequence,
            snapshots: Vec::new(),
            plan: self.plan.clone(),
            terms_hash: self.terms_hash,
        }
    }

    /// Check the parameters and evaluate the start-date schedules.
    pub(crate) fn open_base(rt: &AccountTypeRuntime, params: OpenParams) -> Result<Account, Error> {
        let p = rt.product();
        let b = rt.expressions();
        let start_date = params
            .start_date
            .ok_or_else(|| Error::new("start_date is required"))?;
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
            return err(format!(
                "property {} is required for account type {}",
                p.properties[i], p.name
            ));
        }
        let mut dates = vec![start_date; p.dates.len()];
        let mut dated_dates = vec![None; p.dates.len()];
        for (k, v) in params.dates {
            let i = index_of(&p.dates, &k, "date")?;
            match v {
                DateValue::Plain(date) => {
                    dates[i] = date;
                    dated_dates[i] = None;
                }
                DateValue::Dated(series) => {
                    let (_, date) = series.range(..=start_date).next_back().ok_or_else(|| {
                        Error::new(format!(
                            "date {k} has no value on the start date {start_date}"
                        ))
                    })?;
                    dates[i] = *date;
                    dated_dates[i] = Some(series);
                }
            }
        }
        if !params.rules.is_empty() {
            check_attach(
                &CheckCtx {
                    p,
                    rt,
                    start_date: Some(start_date),
                    check_evaluated: false,
                },
                &[],
                &params.rules,
            )?;
        }
        for (name, given) in &params.schedules {
            check_business_day_adjustment(name, given.adjustment)?;
        }
        let plan = plan_with_rules(rt, &params.rules, false)?;
        let mut acc = Account {
            product: p.name.clone(),
            start_date,
            positions: vec![Decimal::ZERO; p.positions.len()],
            properties,
            dated_properties: (!dated_properties.is_empty()).then(|| Arc::new(dated_properties)),
            dates,
            dated_dates: (!dated_dates.is_empty()).then(|| Arc::new(dated_dates)),
            rules: (!params.rules.is_empty()).then(|| Arc::new(params.rules)),
            schedules: Vec::new(),
            supplied_schedules: Vec::new(),
            transactions: Vec::new(),
            instalments: Vec::new(),
            adjusted_last: None,
            open_day: None,
            next_sequence: 0,
            snapshots: Vec::new(),
            opened: false,
            frame: Cell::new(Frame {
                value_date: start_date,
                transaction_amount: None,
            }),
            extensions: Extensions::default(),
            due: Vec::new(),
            plan,
            terms_hash: 0,
        };

        // schedules: expressions evaluated with value_date = account start
        for (i, s) in p.schedule_types.iter().enumerate() {
            acc.set_frame(start_date, None);
            let schedule =
                if let Some((_, given)) = params.schedules.iter().find(|(n, _)| n == &s.name) {
                    check_interval(&s.name, given.interval)?;
                    if acc.supplied_schedules.is_empty() {
                        acc.supplied_schedules.resize(p.schedule_types.len(), false);
                    }
                    acc.supplied_schedules[i] = true;
                    given.clone()
                } else {
                    evaluate_schedule(s, b, &acc)?
                };
            acc.schedules.push(schedule);
        }
        evaluate_schedule_bodies(rt, &mut acc, &[])?;
        acc.plan = account_plan(rt, &acc)?;
        acc.terms_hash = crate::state::terms_hash(&acc);
        Ok(acc)
    }

    /// A live account from saved state (checked by `state::load`).
    pub(crate) fn live(p: &AccountType, plan: Arc<Plan>, s: crate::state::AccountState) -> Account {
        Account {
            product: p.name.clone(),
            start_date: s.start_date,
            positions: s.positions,
            properties: s.properties,
            dated_properties: (!s.dated_properties.is_empty())
                .then(|| Arc::new(s.dated_properties)),
            dates: s.dates,
            dated_dates: (!s.dated_dates.is_empty()).then(|| Arc::new(s.dated_dates)),
            rules: (!s.rules.is_empty()).then(|| Arc::new(s.rules)),
            schedules: s.schedules,
            supplied_schedules: s.supplied_schedules,
            transactions: Vec::new(),
            instalments: Vec::new(),
            adjusted_last: None,
            open_day: Some(s.open_day),
            next_sequence: s.next_sequence,
            snapshots: s.snapshots,
            opened: false,
            frame: Cell::new(Frame {
                value_date: s.open_day,
                transaction_amount: None,
            }),
            extensions: Extensions::default(),
            due: Vec::new(),
            plan,
            terms_hash: 0,
        }
    }

    /// The open day of a live account
    /// ([`AccountTypeRuntime::open_live`](crate::AccountTypeRuntime::open_live)).
    pub fn open_day(&self) -> Option<Date> {
        self.open_day
    }

    /// Rebuild what `open` derives (plan, due dates, instalment slots) for a loaded account.
    pub(crate) fn reopen(rt: &AccountTypeRuntime, mut acc: Account) -> Result<Account, Error> {
        let p = rt.product();
        acc.check_product(p)?;
        let shape = [
            (acc.positions.len(), p.positions.len(), "positions"),
            (acc.properties.len(), p.properties.len(), "properties"),
            (
                acc.dated_properties().len(),
                p.properties.len(),
                "properties",
            ),
            (acc.dates.len(), p.dates.len(), "dates"),
            (acc.schedules.len(), p.schedule_types.len(), "schedules"),
        ];
        if let Some((has, wants, what)) = shape.into_iter().find(|(a, b, _)| a != b) {
            return err(format!(
                "account has {has} {what} but product '{}' has {wants}; it was opened with a different version of the product",
                p.name
            ));
        }
        if let Some(t) = acc
            .transactions
            .iter()
            .find(|t| usize::from(t.transaction_type) >= p.transaction_types.len())
        {
            return err(format!(
                "account has a transaction of type {} but product '{}' has {} transaction types; it was opened with a different version of the product",
                t.transaction_type,
                p.name,
                p.transaction_types.len()
            ));
        }
        rt.restore_plan(&mut acc)?;
        acc.derive(p)?;
        Ok(acc)
    }

    /// The account belongs to `p`, and (with `opened`) has its derived state.
    pub(crate) fn check(&self, p: &AccountType, opened: bool) -> Result<(), Error> {
        self.check_product(p)?;
        if opened && self.open_day.is_some() {
            return err(
                "a live account is advanced with advance, post and post_back_valued, not forecast",
            );
        }
        if opened && !self.opened {
            return err("account must be reopened with AccountTypeRuntime::reopen after loading");
        }
        Ok(())
    }

    pub(crate) fn check_product(&self, p: &AccountType) -> Result<(), Error> {
        if self.product != p.name {
            return err(format!(
                "account was opened with product '{}', not '{}'",
                self.product, p.name
            ));
        }
        Ok(())
    }

    /// Due flags from the schedules, and an instalment slot on every instalment date (keeping
    /// amounts already set, e.g. by a loaded account).
    pub(crate) fn derive(&mut self, p: &AccountType) -> Result<(), Error> {
        let days = horizon_days(self.start_date)?;
        let start_date = self.start_date;
        self.due = if self.plan.has_account_terms {
            let mut flags = vec![Vec::new(); self.plan.due_index.len()];
            for (&schedule, &index) in &self.plan.due_index {
                flags[index] = self.resolved_due_flags(schedule, days);
            }
            flags
        } else {
            self.schedules
                .iter_mut()
                .map(|s| s.due_flags(start_date, days))
                .collect()
        };
        let mut instalments = vec![None; days];
        if let Some(i) = &p.instalment {
            let sched = self
                .plan
                .instalment_sched
                .map_or_else(|| p.schedule_type(&i.schedule), Ok)?;
            let slot = self
                .plan
                .due_slot(SchedRef::Product(sched))
                .expect("the instalment schedule has due flags");
            for (off, due) in self.due[slot].iter().enumerate() {
                if *due {
                    instalments[off] = Some(
                        self.instalments
                            .get(off)
                            .copied()
                            .flatten()
                            .unwrap_or(Instalment {
                                amount: Decimal::ZERO,
                                is_fixed: false,
                            }),
                    );
                }
            }
        }
        self.instalments = instalments;
        if self
            .adjusted_last
            .is_some_and(|o| self.instalments.get(o).copied().flatten().is_none())
        {
            self.adjusted_last = None;
        }
        if let (Some(solve), Some(i)) = (self.maturity(), &p.instalment) {
            let last = add_days(self.start_date, days as i64 - 1).unwrap_or(Date::MAX);
            if solve < self.start_date || solve > last {
                return err(format!(
                    "{} {solve} must be between the start date {} and the account horizon {last}",
                    i.solve_for_date, self.start_date
                ));
            }
        }
        self.opened = true;
        Ok(())
    }

    /// Set the amount of every calculated (not fixed) instalment, e.g. a known payment.
    pub fn apply_calculated_instalment(&mut self, amount: Decimal) {
        self.apply_calculated_instalment_from(0, amount);
    }

    /// Set the amount of every calculated (not fixed) instalment at offset `from_off` or later.
    pub(crate) fn apply_calculated_instalment_from(&mut self, from_off: usize, amount: Decimal) {
        for i in self.instalments.iter_mut().skip(from_off).flatten() {
            if !i.is_fixed {
                i.amount = amount;
            }
        }
    }

    /// Every instalment slot: its date and amount (R7.7).
    pub(crate) fn instalment_list(&self) -> Vec<(Date, Decimal)> {
        self.instalments
            .iter()
            .enumerate()
            .filter_map(|(off, i)| {
                Some((add_days(self.start_date, off as i64)?, i.as_ref()?.amount))
            })
            .collect()
    }

    /// The instalment's maturity: the latest value of its solve date (R7.1).
    pub(crate) fn maturity(&self) -> Option<Date> {
        let (_, _, _, date) = self.plan.instalment?;
        Some(self.date_at(date, Date::MAX))
    }

    /// Whether an instalment slot falls on `from` or later, up to `to`.
    pub(crate) fn has_instalment_between(&self, from: Date, to: Date) -> bool {
        self.instalments.iter().enumerate().any(|(off, i)| {
            i.is_some()
                && add_days(self.start_date, off as i64).is_some_and(|d| from <= d && d <= to)
        })
    }

    pub(crate) fn position(&self, p: &AccountType, name: &str) -> Result<Decimal, Error> {
        Ok(self.positions[index_of(&p.positions, name, "position")?])
    }

    pub(crate) fn schedule(&self, p: &AccountType, name: &str) -> Result<&Schedule, Error> {
        Ok(&self.schedules[p.schedule_type(name)?])
    }

    pub(crate) fn schedule_dates(&self, p: &AccountType, name: &str) -> Result<Vec<Date>, Error> {
        let schedule = SchedRef::Product(p.schedule_type(name)?);
        let uncached;
        let flags = if let Some(slot) = self.plan.due_slot(schedule) {
            &self.due[slot]
        } else {
            uncached = self.resolved_due_flags(schedule, horizon_days(self.start_date)?);
            &uncached
        };
        Ok(flags
            .iter()
            .enumerate()
            .filter(|(_, due)| **due)
            .filter_map(|(off, _)| add_days(self.start_date, off as i64))
            .collect())
    }

    fn resolved_due_flags(&self, schedule: SchedRef, days: usize) -> Vec<bool> {
        (0..days)
            .map(|offset| {
                add_days(self.start_date, offset as i64)
                    .is_some_and(|day| self.plan.is_due(self, schedule, day))
            })
            .collect()
    }

    /// Value-dated property on `d`, or the scalar value for a plain property.
    pub(crate) fn property_at(&self, i: usize, d: Date) -> Result<Decimal, Error> {
        match &self.dated_properties()[i] {
            None => Ok(self.properties[i]),
            Some(series) => series
                .range(..=d)
                .next_back()
                .map(|(_, v)| *v)
                .ok_or_else(|| Error::new(format!("no property value on or before {d}"))),
        }
    }

    /// Date value on `d`, falling back to the start-date value when no entry applies.
    pub(crate) fn date_at(&self, i: usize, d: Date) -> Date {
        self.dated_dates()
            .get(i)
            .and_then(Option::as_ref)
            .and_then(|series| series.range(..=d).next_back())
            .map_or(self.dates[i], |(_, date)| *date)
    }

    pub(crate) fn reset(&mut self) {
        self.positions.iter_mut().for_each(|p| *p = Decimal::ZERO);
        self.transactions.clear();
    }

    #[inline]
    pub(crate) fn offset(&self, d: Date) -> usize {
        days_from(self.start_date, d) as usize
    }
}

/// Days processed for an account opened on `start`: up to and including its horizon.
fn horizon_days(start: Date) -> Result<usize, Error> {
    horizon(start)
        .map(|h| days_from(start, h) as usize + 1)
        .ok_or_else(|| {
            Error::new(format!(
                "start_date {start} is too late: accounts are processed for {} years",
                crate::schedule::HORIZON_YEARS
            ))
        })
}

fn check_interval(schedule: &str, interval: i64) -> Result<(), Error> {
    if interval < 1 {
        return err(format!(
            "schedule '{schedule}' interval must be at least 1, got {interval}"
        ));
    }
    Ok(())
}

/// Evaluate a product schedule with the account positioned at the segment boundary.
pub(crate) fn evaluate_schedule(
    s: &ScheduleType,
    b: &Expressions,
    acc: &Account,
) -> Result<Schedule, Error> {
    evaluate_schedule_with(s, |src| b.eval(expr_id(b, src)?, acc))
}

pub(crate) fn evaluate_schedule_with(
    s: &ScheduleType,
    eval: impl Fn(&str) -> Result<Value, Error>,
) -> Result<Schedule, Error> {
    check_business_day_adjustment(&s.name, s.business_day_adjustment)?;
    let start = eval(&s.start_date_expression)?.as_date()?;
    let interval = eval(&s.interval_expression)?.as_int()?;
    check_interval(&s.name, interval)?;
    let mut sched = Schedule::new(start, s.end_type, s.frequency, interval);
    sched.adjustment = s.business_day_adjustment;
    if let Some(e) = &s.end_date_expression {
        sched.end_date = Some(eval(e)?.as_date()?);
    }
    if let Some(e) = &s.number_of_repeats_expression {
        sched.number_of_repeats = eval(e)?.as_int()?;
    }
    Ok(sched)
}

pub(crate) fn expr_id(b: &Expressions, src: &str) -> Result<usize, Error> {
    b.expr_id(src)
        .ok_or_else(|| Error::new(format!("expression not prepared: {src}")))
}

/// Serialise instalments as `[offset, amount, is_fixed]` for the dates that have one.
mod sparse_instalments {
    use super::Instalment;
    use rust_decimal::Decimal;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub(super) fn serialize<S: Serializer>(
        v: &[Option<Instalment>],
        s: S,
    ) -> Result<S::Ok, S::Error> {
        v.iter()
            .enumerate()
            .filter_map(|(o, i)| i.map(|i| (o, i.amount, i.is_fixed)))
            .collect::<Vec<_>>()
            .serialize(s)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Vec<Option<Instalment>>, D::Error> {
        let sparse = Vec::<(usize, Decimal, bool)>::deserialize(d)?;
        let len = sparse.iter().map(|(o, ..)| o + 1).max().unwrap_or(0);
        let mut v = vec![None; len];
        for (o, amount, is_fixed) in sparse {
            v[o] = Some(Instalment { amount, is_fixed });
        }
        Ok(v)
    }
}

/// Serialise `Option<Arc<Vec<T>>>` as a plain JSON array, avoiding an `Arc` allocation when empty.
mod opt_arc_vec {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;

    pub(super) fn serialize<T: Serialize, S: Serializer>(
        v: &Option<Arc<Vec<T>>>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match v {
            Some(items) => items.as_slice().serialize(s),
            None => (&[] as &[T]).serialize(s),
        }
    }

    pub(super) fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<Arc<Vec<T>>>, D::Error> {
        let items = Vec::<T>::deserialize(d)?;
        Ok((!items.is_empty()).then(|| Arc::new(items)))
    }
}
