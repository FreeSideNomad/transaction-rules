//! Accounts: opening parameters, runtime state, derived schedules and instalments.
use crate::calendars::{CalendarBinding, bind_schedule, compute_calendar_hash};
use crate::dates::{add_offset, days_from, offset_from};
use crate::error::{Error, schedule_error};
use crate::expressions::Expressions;
use crate::extension::{self, Extension, ExtensionStates};
use crate::issued::IssuedPostings;
use crate::model::{AccountType, Details, ScheduleType, Transaction, index_of};
use crate::plan::{Plan, SchedRef, account_plan, evaluate_schedule_bodies, plan_with_rules};
use crate::rules::{AccountRule, CheckCtx, DateValue, check_attach};
use crate::runtime::AccountTypeRuntime;
use business_calendar::CalendarIndex;
use business_calendar::{Occurrence, Schedule, horizon};
use jiff::civil::Date;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use safe_expr::Value;
use serde::{Deserialize, Serialize};
use std::any::{Any, TypeId};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::Arc;

type DatedSlots<T> = Vec<Option<BTreeMap<Date, T>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SolveWindow {
    pub(crate) maturity: Date,
    pub(crate) cutoff: Date,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instalment {
    pub(crate) amount: Decimal,
    pub(crate) is_fixed: bool,
}

/// Where a forecast of a live account starts: the live business date and its positions. The forecast
/// runs that day's end-of-day processing first; its start of day has already run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resume {
    pub(crate) day: Date,
    pub(crate) positions: Vec<Decimal>,
    #[serde(default, skip_serializing_if = "ExtensionStates::is_empty")]
    pub(crate) states: ExtensionStates,
}

/// A property value: a plain value, or value-dated (latest value on or before a date).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
        Self::Dated(values.into_iter().collect())
    }
}

impl From<Decimal> for PropertyValue {
    fn from(v: Decimal) -> Self {
        Self::Scalar(v)
    }
}

/// Parameters for opening an account.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
    /// Account-level calendar selection (joint intersection when multiple; empty = runtime default).
    pub calendar_names: Vec<String>,
}

impl OpenParams {
    /// Opening parameters for `start_date`, with no properties, dates, schedules or rules yet.
    #[must_use]
    pub fn new(start_date: Date) -> Self {
        Self {
            start_date: Some(start_date),
            ..Default::default()
        }
    }

    /// Add a property value (scalar or value-dated).
    #[must_use]
    pub fn with_property(
        mut self,
        name: impl Into<String>,
        value: impl Into<PropertyValue>,
    ) -> Self {
        self.properties.push((name.into(), value.into()));
        self
    }

    /// Add an account date (plain or value-dated).
    #[must_use]
    pub fn with_date(mut self, name: impl Into<String>, value: impl Into<DateValue>) -> Self {
        self.dates.push((name.into(), value.into()));
        self
    }

    /// Supply a pre-built schedule for a product schedule name.
    #[must_use]
    pub fn with_schedule(mut self, name: impl Into<String>, schedule: Schedule) -> Self {
        self.schedules.push((name.into(), schedule));
        self
    }

    /// Attach an account rule at open.
    #[must_use]
    pub fn with_rule(mut self, rule: AccountRule) -> Self {
        self.rules.push(rule);
        self
    }

    /// Select account-level calendars for joint adjustment (replaces any prior selection).
    #[must_use]
    pub fn with_calendars<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.calendar_names = names.into_iter().map(Into::into).collect();
        self
    }
}

/// Shared account state and expression context behind [`ForecastAccount`] and [`LiveAccount`].
///
/// Both account types dereference to `AccountCore`, so read-only getters (`start_date()`,
/// `positions()`, `transactions()`, ...), shared runtime queries (`position`, `rules`,
/// `resolved_on`, `evaluate`, `schedule`), [`Environment<AccountCore>`](crate::Environment) and
/// [`per_account`](crate::per_account) work uniformly for both.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountCore {
    /// Name of the product that opened the account.
    product: String,
    /// Shape hash of the product that opened the account.
    pub(crate) product_shape: u64,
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
    #[serde(with = "opt_arc_vec")]
    pub(crate) dated_dates: Option<Arc<DatedSlots<Date>>>,
    /// Account rule versions, in attach order.
    #[serde(with = "opt_arc_vec")]
    pub(crate) rules: Option<Arc<Vec<AccountRule>>>,
    /// Schedules in effect on the start date, in [`AccountType::schedule_types`] order.
    pub(crate) schedules: Vec<Schedule>,
    /// Whether each schedule was supplied at open, by schedule index.
    pub(crate) supplied_schedules: Vec<bool>,
    /// Account-level calendar selection (canonical sorted names; empty inherits runtime default).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) calendar_names: Vec<String>,
    /// Stable deterministic fingerprint of resolved calendar bindings (`None` when unadjusted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) calendar_hash: Option<u64>,
    /// Posted transactions, in posting order (all forecast postings, or untaken live postings).
    pub(crate) transactions: Vec<Transaction>,
    /// The states of the product's extensions.
    #[serde(
        default,
        rename = "extensions",
        skip_serializing_if = "ExtensionStates::is_empty"
    )]
    pub(crate) states: ExtensionStates,
    // ---- derived at open (not serialised; reopen or load to rebuild) ----
    #[serde(skip)]
    frame: Cell<Frame>,
    #[serde(skip)]
    pub(crate) transactions_read: Cell<bool>,
    #[serde(skip)]
    extensions: Extensions,
    #[serde(skip)]
    pub(crate) plan: Arc<Plan>,
    #[serde(skip)]
    pub(crate) schedule_calendars: Option<Arc<Vec<Option<Arc<CalendarBinding>>>>>,
}

/// An account used for forecasting and payment solving.
///
/// Created by [`AccountTypeRuntime::open`](crate::AccountTypeRuntime::open). Dereferences to
/// [`AccountCore`] for read-only getters and shared runtime operations. Serialisable; a
/// deserialised account must be reopened with
/// [`AccountTypeRuntime::reopen`](crate::AccountTypeRuntime::reopen) before it can be forecast or
/// solved.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForecastAccount {
    #[serde(flatten)]
    pub(crate) core: AccountCore,
    /// Instalment amounts, by day offset from the start date.
    #[serde(with = "sparse_instalments")]
    pub(crate) instalments: Vec<Option<Instalment>>,
    /// Offset of the instalment last adjusted by `calculate_payment(.., adjust_last_payment = true)`.
    #[serde(default)]
    pub(crate) adjusted_last: Option<usize>,
    /// Set on a projection of a live account: forecasts start from the live positions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) resume: Option<Resume>,
    // ---- derived at open (not serialised; reopen an account to rebuild) ----
    #[serde(skip)]
    pub(crate) opened: bool,
    #[serde(skip)]
    pub(crate) due: Vec<Vec<bool>>,
    #[serde(skip)]
    pub(crate) solve_window: Option<SolveWindow>,
}

/// A live account kept open on one day at a time.
///
/// Created by [`AccountTypeRuntime::open_live`](crate::AccountTypeRuntime::open_live) or
/// [`AccountTypeRuntime::load_state`](crate::AccountTypeRuntime::load_state). Dereferences to
/// [`AccountCore`] for read-only getters and shared runtime operations. Prefer
/// [`AccountTypeRuntime::save_state`](crate::AccountTypeRuntime::save_state) and
/// [`AccountTypeRuntime::load_state`](crate::AccountTypeRuntime::load_state) for persistence; a
/// directly deserialised `LiveAccount` must be passed to
/// [`AccountTypeRuntime::reopen_live`](crate::AccountTypeRuntime::reopen_live) before use.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveAccount {
    #[serde(flatten)]
    pub(crate) core: AccountCore,
    /// The business date of this live account.
    pub(crate) business_date: Date,
    /// The sequence the next returned posting takes.
    pub(crate) next_sequence: u64,
    /// The details of external postings that have not been taken yet.
    #[serde(default, skip_serializing_if = "Details::is_empty")]
    pub(crate) details: Details,
    /// Positions before start-of-day processing, by day, oldest first.
    pub(crate) snapshots: Vec<(Date, Vec<Decimal>)>,
    /// The states of the extensions at the same moment, for each day before which they changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) state_snapshots: Vec<(Date, ExtensionStates)>,
    /// The postings issued for each value date of the snapshots that has any, oldest first.
    pub(crate) issued: Vec<IssuedPostings>,
    /// Instalment amounts, by day offset from the start date (empty without an instalment).
    #[serde(
        default,
        with = "sparse_instalments",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(crate) instalments: Vec<Option<Instalment>>,
    /// Offset of the instalment last adjusted by a solve with `adjust_last_payment`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) adjusted_last: Option<usize>,
    #[serde(skip)]
    pub(crate) terms_hash: u64,
}

impl Deref for ForecastAccount {
    type Target = AccountCore;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.core
    }
}

impl AsRef<AccountCore> for ForecastAccount {
    #[inline]
    fn as_ref(&self) -> &AccountCore {
        &self.core
    }
}

impl Deref for LiveAccount {
    type Target = AccountCore;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.core
    }
}

impl AsRef<AccountCore> for LiveAccount {
    #[inline]
    fn as_ref(&self) -> &AccountCore {
        &self.core
    }
}

/// Per-evaluation values (`value_date`, `transaction.amount`), set by the engine before each eval.
#[derive(Debug, Clone, Copy)]
pub struct Frame {
    pub(crate) value_date: Date,
    pub(crate) transaction_amount: Option<Decimal>,
    /// Terms with a later value date are not seen.
    pub(crate) terms_until: Date,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            value_date: Date::default(),
            transaction_amount: None,
            terms_until: Date::MAX,
        }
    }
}

/// Typed per-account objects supplied by the application (customer data, ...).
#[derive(Clone, Default)]
pub struct Extensions(Vec<(TypeId, Arc<dyn Any + Send + Sync>)>);

impl std::fmt::Debug for Extensions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Extensions({})", self.0.len())
    }
}

impl AccountCore {
    /// Whether two accounts use the same compiled plan allocation.
    #[doc(hidden)]
    pub fn shares_plan_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.plan, &other.plan)
    }

    pub(crate) fn insert_extension<T: Any + Send + Sync>(&mut self, value: T) {
        self.extensions.0.retain(|(t, _)| *t != TypeId::of::<T>());
        self.extensions.0.push((TypeId::of::<T>(), Arc::new(value)));
    }

    /// Name of the product that opened the account.
    pub fn product(&self) -> &str {
        &self.product
    }

    /// Start date.
    pub const fn start_date(&self) -> Date {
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

    /// Account-level calendar selection (canonical sorted names; empty inherits runtime default).
    pub fn calendar_names(&self) -> &[String] {
        &self.calendar_names
    }

    #[inline]
    pub(crate) fn calendar_binding(&self, i: usize) -> Option<&CalendarBinding> {
        self.schedule_calendars
            .as_deref()
            .and_then(|v| v.get(i))
            .and_then(|b| b.as_deref())
    }

    #[inline]
    pub(crate) fn calendar_index(&self, i: usize) -> Option<&CalendarIndex> {
        self.calendar_binding(i).map(|b| &b.index)
    }

    /// Posted transactions, in posting order.
    pub fn transactions(&self) -> &[Transaction] {
        self.transactions_read.set(true);
        &self.transactions
    }

    pub(crate) fn dated_properties_mut(
        &mut self,
        len: usize,
    ) -> &mut Vec<Option<BTreeMap<Date, Decimal>>> {
        let slots = Arc::make_mut(
            self.dated_properties
                .get_or_insert_with(|| Arc::new(Vec::new())),
        );
        if slots.len() < len {
            slots.resize(len, None);
        }
        slots
    }

    pub(crate) fn dated_dates_mut(&mut self, len: usize) -> &mut Vec<Option<BTreeMap<Date, Date>>> {
        let slots = Arc::make_mut(self.dated_dates.get_or_insert_with(|| Arc::new(Vec::new())));
        if slots.len() < len {
            slots.resize(len, None);
        }
        slots
    }

    pub(crate) fn collapse_empty_dated(&mut self) {
        if self
            .dated_properties
            .as_deref()
            .is_some_and(|slots| slots.iter().all(Option::is_none))
        {
            self.dated_properties = None;
        }
        if self
            .dated_dates
            .as_deref()
            .is_some_and(|slots| slots.iter().all(Option::is_none))
        {
            self.dated_dates = None;
        }
    }

    /// The attached object of type `T`, if any.
    pub fn extension<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.extensions
            .0
            .iter()
            .find(|(t, _)| *t == TypeId::of::<T>())
            .and_then(|(_, v)| v.downcast_ref())
    }

    /// The state of the product's [`Extension`](crate::Extension) `T`, if it has one.
    pub fn extension_state<T: Extension>(&self) -> Option<&T::State> {
        self.states.get::<T>()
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
            ..Frame::default()
        });
    }

    /// The last day whose terms the evaluation in progress can see: a term with a later value date
    /// counts from that day.
    #[inline]
    pub(crate) fn terms_until(&self) -> Date {
        self.frame.get().terms_until
    }

    /// Set the next evaluation on `value_date`, by the terms in force on `today`.
    pub(crate) fn set_frame_ahead(&self, value_date: Date, today: Date) {
        self.frame.set(Frame {
            value_date,
            terms_until: today,
            ..Frame::default()
        });
    }

    #[inline]
    pub(crate) fn rules_slice(&self) -> &[AccountRule] {
        self.rules.as_deref().map_or(&[], Vec::as_slice)
    }

    pub(crate) fn rules_mut(&mut self) -> &mut Vec<AccountRule> {
        Arc::make_mut(self.rules.get_or_insert_with(|| Arc::new(Vec::new())))
    }

    /// Lightweight clone for `pending`: shares rules and plan, keeping untaken postings so
    /// custom namespaces can inspect them during day-end evaluation.
    pub(crate) fn clone_for_pending(&self) -> Self {
        Self {
            product: self.product.clone(),
            product_shape: self.product_shape,
            start_date: self.start_date,
            positions: self.positions.clone(),
            properties: self.properties.clone(),
            dated_properties: self.dated_properties.clone(),
            dates: self.dates.clone(),
            dated_dates: self.dated_dates.clone(),
            rules: self.rules.clone(),
            schedules: self.schedules.clone(),
            supplied_schedules: Vec::new(),
            calendar_names: self.calendar_names.clone(),
            calendar_hash: self.calendar_hash,
            transactions: if self.transactions.is_empty() {
                Vec::new()
            } else {
                self.transactions.clone()
            },
            states: self.states.clone(),
            frame: self.frame.clone(),
            transactions_read: Cell::new(false),
            extensions: self.extensions.clone(),
            plan: self.plan.clone(),
            schedule_calendars: self.schedule_calendars.clone(),
        }
    }

    pub(crate) fn bind_base_schedules(&mut self, rt: &AccountTypeRuntime) -> Result<(), Error> {
        if self
            .schedules
            .iter()
            .all(|s| !s.adjustment.requires_calendar())
        {
            self.schedule_calendars = None;
            return Ok(());
        }
        let p = rt.product();
        let mut bindings = Vec::with_capacity(self.schedules.len());
        let mut any = false;
        for (st, s) in p.schedule_types.iter().zip(&self.schedules) {
            let binding = bind_schedule(rt.calendars(), &self.calendar_names, st, s)
                .map_err(Error::InvalidParams)?;
            if binding.is_some() {
                any = true;
            }
            bindings.push(binding);
        }
        self.schedule_calendars = any.then(|| Arc::new(bindings));
        Ok(())
    }

    pub(crate) fn check_start_adjustments(&self, p: &AccountType) -> Result<(), Error> {
        for (i, st) in p.schedule_types.iter().enumerate() {
            if let Some((o, _)) = self.adjusted_before_start(i)?.filter(|(_, same)| *same) {
                return Err(Error::InvalidParams(format!(
                    "schedule '{}' first occurrence on {} adjusts to {} before account start date {}",
                    st.name, o.scheduled, o.date, self.start_date
                )));
            }
        }
        if let Some(i) = self.plan.instalment_sched {
            if let Some((o, _)) = self.adjusted_before_start(i)? {
                return Err(Error::InvalidParams(format!(
                    "instalment schedule '{}' occurrence on {} adjusts to {} before account start date {}",
                    p.schedule_types[i].name, o.scheduled, o.date, self.start_date
                )));
            }
        }
        Ok(())
    }

    /// The first due date of product schedule `i` (as in force at the account start) that falls
    /// before the start but is scheduled on or after it, and whether that schedule starts where the
    /// account's own does.
    fn adjusted_before_start(&self, i: usize) -> Result<Option<(Occurrence, bool)>, Error> {
        let Some(resolved) =
            self.plan
                .resolve_schedule(self, SchedRef::Product(i), self.start_date)
        else {
            return Ok(None);
        };
        let Some(cal) = resolved.calendar_index() else {
            return Ok(None);
        };
        let Ok(before_start) = self.start_date.yesterday() else {
            return Ok(None);
        };
        let same = resolved.schedule.start_date == self.schedules[i].start_date;
        for o in resolved
            .schedule
            .occurrences(Date::MIN, before_start, Some(cal))
            .map_err(schedule_error)?
        {
            let o = o.map_err(schedule_error)?;
            if o.scheduled >= self.start_date {
                return Ok(Some((o, same)));
            }
        }
        Ok(None)
    }

    /// Check the parameters and evaluate the start-date schedules.
    pub(crate) fn open_base(rt: &AccountTypeRuntime, params: OpenParams) -> Result<Self, Error> {
        let p = rt.product();
        let b = rt.expressions();
        let start_date = params
            .start_date
            .ok_or_else(|| Error::InvalidParams("start_date is required".into()))?;
        let calendar_names = rt
            .calendars()
            .validate_and_canonicalize(&params.calendar_names, "account")
            .map_err(Error::InvalidParams)?;
        let (properties, dated_properties) = open_properties(p, params.properties)?;
        let (dates, dated_dates) = open_dates(p, params.dates, start_date)?;
        if !params.rules.is_empty() {
            check_attach(
                &CheckCtx {
                    p,
                    rt,
                    start_date: Some(start_date),
                    check_evaluated: false,
                    calendar_names: &calendar_names,
                },
                &[],
                &params.rules,
            )?;
        }
        for (name, given) in &params.schedules {
            let definition = &p.schedule_types[p.schedule_type(name)?];
            check_schedule(name, given)?;
            bind_schedule(rt.calendars(), &calendar_names, definition, given)
                .map_err(Error::InvalidParams)?;
        }
        let plan = plan_with_rules(rt, &params.rules, &calendar_names, false)?;
        let mut core = Self {
            product: p.name.clone(),
            product_shape: rt.shape_hash,
            start_date,
            positions: vec![Decimal::ZERO; p.positions.len()],
            properties,
            dated_properties: shared_if_any(dated_properties),
            dates,
            dated_dates: shared_if_any(dated_dates),
            rules: (!params.rules.is_empty()).then(|| Arc::new(params.rules)),
            schedules: Vec::new(),
            supplied_schedules: Vec::new(),
            calendar_names,
            calendar_hash: None,
            transactions: Vec::new(),
            states: ExtensionStates::default(),
            frame: Cell::new(Frame {
                value_date: start_date,
                ..Frame::default()
            }),
            transactions_read: Cell::new(false),
            extensions: Extensions::default(),
            plan,
            schedule_calendars: None,
        };

        core.evaluate_start_schedules(p, b, &params.schedules)?;
        core.bind_base_schedules(rt)?;
        evaluate_schedule_bodies(rt, &mut core, &[])?;
        core.plan = account_plan(rt, &core)?;
        core.check_start_adjustments(p)?;
        core.calendar_hash = compute_calendar_hash(&core);
        extension::open(p, b, &mut core)?;
        Ok(core)
    }

    /// Evaluate the product's schedules with the value date at the account start, or take the
    /// ones the caller supplied.
    fn evaluate_start_schedules(
        &mut self,
        p: &AccountType,
        b: &Expressions,
        supplied: &[(String, Schedule)],
    ) -> Result<(), Error> {
        for (i, s) in p.schedule_types.iter().enumerate() {
            self.set_frame(self.start_date, None);
            let schedule = if let Some((_, given)) = supplied.iter().find(|(n, _)| n == &s.name) {
                check_schedule(&s.name, given)?;
                if self.supplied_schedules.is_empty() {
                    self.supplied_schedules
                        .resize(p.schedule_types.len(), false);
                }
                self.supplied_schedules[i] = true;
                given.clone()
            } else {
                evaluate_schedule(s, b, self)?
            };
            self.schedules.push(schedule);
        }
        Ok(())
    }

    pub(crate) fn check_product(&self, p: &AccountType) -> Result<(), Error> {
        if self.product != p.name {
            return Err(Error::AccountMismatch(format!(
                "account was opened with product '{}', not '{}'",
                self.product, p.name
            )));
        }
        Ok(())
    }

    pub(crate) fn check_reopen_shape(&self, p: &AccountType, shape_hash: u64) -> Result<(), Error> {
        self.check_product(p)?;
        let shape = [
            (self.positions.len(), p.positions.len(), "positions"),
            (self.properties.len(), p.properties.len(), "properties"),
            (self.dates.len(), p.dates.len(), "dates"),
            (self.schedules.len(), p.schedule_types.len(), "schedules"),
        ];
        if let Some((has, wants, what)) = shape.into_iter().find(|(a, b, _)| a != b) {
            return Err(Error::AccountMismatch(format!(
                "account has {has} {what} but product '{}' has {wants}; it was opened with a different version of the product",
                p.name
            )));
        }
        for (has, wants, what) in [
            (
                self.dated_properties().len(),
                p.properties.len(),
                "properties",
            ),
            (self.dated_dates().len(), p.dates.len(), "dates"),
        ] {
            if has != 0 && has != wants {
                return Err(Error::AccountMismatch(format!(
                    "account has {has} {what} but product '{}' has {wants}; it was opened with a different version of the product",
                    p.name
                )));
            }
        }
        if let Some(t) = self
            .transactions
            .iter()
            .find(|t| usize::from(t.transaction_type) >= p.transaction_types.len())
        {
            return Err(Error::AccountMismatch(format!(
                "account has a transaction of type {} but product '{}' has {} transaction types; it was opened with a different version of the product",
                t.transaction_type,
                p.name,
                p.transaction_types.len()
            )));
        }
        if self.product_shape != shape_hash {
            return Err(Error::AccountMismatch(format!(
                "account's product shape differs from product '{}'; it was opened with a different version of the product",
                p.name
            )));
        }
        Ok(())
    }

    pub(crate) fn position(&self, p: &AccountType, name: &str) -> Result<Decimal, Error> {
        Ok(self.positions[index_of(&p.positions, name, "position")?])
    }

    pub(crate) fn schedule(&self, p: &AccountType, name: &str) -> Result<&Schedule, Error> {
        Ok(&self.schedules[p.schedule_type(name)?])
    }

    fn resolved_due_flags(&self, schedule: SchedRef, days: usize) -> Result<Vec<bool>, Error> {
        let mut flags = Vec::with_capacity(days);
        for offset in 0..days {
            let due = match add_offset(self.start_date, offset) {
                Some(day) => self.plan.is_due(self, schedule, day)?,
                None => false,
            };
            flags.push(due);
        }
        Ok(flags)
    }

    /// Value-dated property on `d`, or the scalar value for a plain property.
    pub(crate) fn property_at(&self, i: usize, d: Date) -> Result<Decimal, safe_expr::Error> {
        self.dated_properties()
            .get(i)
            .and_then(Option::as_ref)
            .map_or(Ok(self.properties[i]), |series| {
                series
                    .range(..=d)
                    .next_back()
                    .map(|(_, v)| *v)
                    .ok_or_else(|| {
                        safe_expr::Error::new(format!("no property value on or before {d}"))
                    })
            })
    }

    /// Date value on `d`, falling back to the start-date value when no entry applies.
    pub(crate) fn date_at(&self, i: usize, d: Date) -> Date {
        self.dated_dates()
            .get(i)
            .and_then(Option::as_ref)
            .and_then(|series| series.range(..=d).next_back())
            .map_or(self.dates[i], |(_, date)| *date)
    }

    #[inline]
    pub(crate) fn checked_offset(&self, d: Date) -> Option<usize> {
        usize::try_from(days_from(self.start_date, d)).ok()
    }

    #[inline]
    pub(crate) fn offset(&self, d: Date) -> usize {
        offset_from(self.start_date, d)
    }
}

impl ForecastAccount {
    pub(crate) const fn from_core(core: AccountCore) -> Self {
        Self {
            core,
            instalments: Vec::new(),
            adjusted_last: None,
            resume: None,
            opened: false,
            due: Vec::new(),
            solve_window: None,
        }
    }

    /// Attach an application object of type `T` (one per type; replaces an earlier one).
    /// Expose it to expressions with [`per_account`](crate::per_account).
    pub fn insert_extension<T: Any + Send + Sync>(&mut self, value: T) {
        self.core.insert_extension(value);
    }

    /// Rebuild what `open` derives (plan, due dates, instalment slots) for a loaded forecast
    /// account.
    pub(crate) fn reopen(rt: &AccountTypeRuntime, mut acc: Self) -> Result<Self, Error> {
        let p = rt.product();
        acc.core.check_reopen_shape(p, rt.shape_hash)?;
        rt.restore_plan(&mut acc.core)?;
        let extensions = &acc.core.plan.extensions;
        extensions.load(&mut acc.core.states)?;
        if let Some(r) = &mut acc.resume {
            extensions.load(&mut r.states)?;
        }
        acc.derive(p)?;
        Ok(acc)
    }

    /// The account belongs to `p`, and (with `opened`) has its derived state.
    pub(crate) fn check(&self, p: &AccountType, opened: bool) -> Result<(), Error> {
        self.core.check_product(p)?;
        if opened && !self.opened {
            return Err(Error::AccountMismatch(
                "account must be reopened with AccountTypeRuntime::reopen after loading".into(),
            ));
        }
        Ok(())
    }

    /// Due flags from the schedules, and an instalment slot on every instalment date (keeping
    /// amounts already set, e.g. by a loaded account).
    pub(crate) fn derive(&mut self, p: &AccountType) -> Result<(), Error> {
        let days = horizon_days(self.core.start_date)?;
        let start_date = self.core.start_date;
        self.due = if self.core.plan.has_account_terms {
            let mut flags = vec![Vec::new(); self.core.plan.due_index.len()];
            for (&schedule, &index) in &self.core.plan.due_index {
                flags[index] = self.core.resolved_due_flags(schedule, days)?;
            }
            flags
        } else {
            self.core
                .schedules
                .iter()
                .enumerate()
                .map(|(i, s)| due_flags(s, start_date, days, self.core.calendar_index(i)))
                .collect::<Result<Vec<_>, _>>()?
        };
        let mut instalments = vec![None; days];
        let solve_window = if let Some(i) = &p.instalment {
            let sched = self
                .core
                .plan
                .instalment_sched
                .map_or_else(|| p.product_schedule_type(&i.schedule), Ok)?;
            let slot = self
                .core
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
            let last_horizon =
                add_offset(self.core.start_date, days.saturating_sub(1)).unwrap_or(Date::MAX);
            let maturity = self
                .maturity()
                .expect("an account with an instalment has a maturity");
            if maturity < self.core.start_date || maturity > last_horizon {
                return Err(Error::InvalidParams(format!(
                    "{} {maturity} must be between the start date {} and the account horizon {last_horizon}",
                    i.solve_for_date, self.core.start_date
                )));
            }
            let cutoff = compute_payment_cutoff(&self.core, sched, maturity)?;
            if cutoff > last_horizon {
                return Err(Error::InvalidParams(format!(
                    "adjusted instalment date {cutoff} exceeds the account horizon {last_horizon}"
                )));
            }
            Some(SolveWindow { maturity, cutoff })
        } else {
            None
        };
        self.instalments = instalments;
        if self
            .adjusted_last
            .is_some_and(|o| self.instalments.get(o).copied().flatten().is_none())
        {
            self.adjusted_last = None;
        }
        self.solve_window = solve_window;
        self.opened = true;
        Ok(())
    }

    /// Set the amount of every calculated (not fixed) instalment at offset `from_off` or later.
    pub(crate) fn apply_calculated_instalment_from(
        &mut self,
        from_off: usize,
        amount: Decimal,
        skip_adjusted: bool,
    ) {
        self.apply_calculated_instalment_range(from_off, usize::MAX, amount, skip_adjusted);
    }

    /// Set the amount of every calculated (not fixed) instalment in `from_off..=to_off`.
    pub(crate) fn apply_calculated_instalment_range(
        &mut self,
        from_off: usize,
        to_off: usize,
        amount: Decimal,
        skip_adjusted: bool,
    ) {
        let adjusted = skip_adjusted.then_some(self.adjusted_last).flatten();
        set_calculated(&mut self.instalments, from_off, to_off, amount, adjusted);
    }

    pub(crate) fn fix_instalment(&mut self, date: Date, amount: Decimal) -> Result<(), Error> {
        let off = self.core.checked_offset(date);
        fix_slot(
            &mut self.instalments,
            &mut self.adjusted_last,
            off,
            date,
            amount,
        )
    }

    pub(crate) fn unfix_instalment(&mut self, date: Date) -> Result<(), Error> {
        let off = self.core.checked_offset(date);
        slot_mut(&mut self.instalments, off, date)?.is_fixed = false;
        Ok(())
    }

    /// Every instalment slot: its date and amount (R7.7).
    pub(crate) fn instalment_list(&self) -> Vec<(Date, Decimal)> {
        instalment_list(self.core.start_date, &self.instalments)
    }

    /// Put back the slots on or before `open` exactly as stored: they are history.
    pub(crate) fn keep_past_instalments(&mut self, stored: &[Option<Instalment>], open: Date) {
        let Some(open_off) = self.core.checked_offset(open) else {
            return;
        };
        // `derive` sizes the slots to the horizon, which is past the business date
        let keep = open_off.saturating_add(1);
        for (off, slot) in self.instalments.iter_mut().enumerate().take(keep) {
            *slot = stored.get(off).copied().flatten();
        }
        if self
            .adjusted_last
            .is_some_and(|o| self.instalments.get(o).copied().flatten().is_none())
        {
            self.adjusted_last = None;
        }
    }

    /// The instalment's contractual maturity: the latest value of its solve date, or `None` if
    /// the product has no instalment or the account has not been opened/reopened.
    pub fn maturity(&self) -> Option<Date> {
        let (_, _, _, date) = self.core.plan.instalment?;
        Some(self.core.date_at(date, Date::MAX))
    }

    /// Whether an instalment slot falls on `from` or later, up to `to`.
    pub(crate) fn has_instalment_between(&self, from: Date, to: Date) -> bool {
        self.instalments.iter().enumerate().any(|(off, i)| {
            i.is_some()
                && add_offset(self.core.start_date, off).is_some_and(|d| from <= d && d <= to)
        })
    }

    pub(crate) fn schedule_dates(&self, p: &AccountType, name: &str) -> Result<Vec<Date>, Error> {
        let schedule = SchedRef::Product(p.schedule_type(name)?);
        let uncached;
        let flags = if let Some(slot) = self.core.plan.due_slot(schedule) {
            &self.due[slot]
        } else {
            uncached = self
                .core
                .resolved_due_flags(schedule, horizon_days(self.core.start_date)?)?;
            &uncached
        };
        Ok(flags
            .iter()
            .enumerate()
            .filter(|(_, due)| **due)
            .filter_map(|(off, _)| add_offset(self.core.start_date, off))
            .collect())
    }

    pub(crate) fn reset(&mut self, p: &AccountType, b: &Expressions) -> Result<(), Error> {
        self.core.transactions.clear();
        if let Some(r) = &self.resume {
            self.core.positions.clone_from(&r.positions);
            self.core.states = r.states.clone();
            return Ok(());
        }
        self.core.positions.fill(Decimal::ZERO);
        extension::open(p, b, &mut self.core)
    }

    /// For a projection of a live account ([`projection`](crate::AccountTypeRuntime::projection)):
    /// the live business date its forecasts start from, with the positions the live account had then.
    /// `None` for an account opened with [`open`](crate::AccountTypeRuntime::open).
    pub fn forecast_from(&self) -> Option<Date> {
        self.resume.as_ref().map(|r| r.day)
    }

    /// The first day a forecast processes and whether its start of day has already run.
    pub(crate) const fn first_day(&self) -> (Date, bool) {
        match &self.resume {
            Some(r) => (r.day, true),
            None => (self.core.start_date, false),
        }
    }
}

impl LiveAccount {
    /// Attach an application object of type `T` (one per type; replaces an earlier one).
    /// Expose it to expressions with [`per_account`](crate::per_account).
    pub fn insert_extension<T: Any + Send + Sync>(&mut self, value: T) {
        self.core.insert_extension(value);
    }

    /// The day this live account is on, which each new posting gets as its
    /// [`action_date`](crate::Transaction::action_date). Each day-end
    /// ([`advance`](crate::AccountTypeRuntime::advance), [`roll`](crate::AccountTypeRuntime::roll))
    /// moves it forward by one day, weekends and holidays included; nothing else moves it.
    pub const fn business_date(&self) -> Date {
        self.business_date
    }

    /// Lightweight clone for `pending`: shares rules and plan, skips snapshots, issued
    /// and untaken postings that day-end evaluation never reads.
    pub(crate) fn clone_for_pending(&self) -> Self {
        Self {
            core: self.core.clone_for_pending(),
            business_date: self.business_date,
            next_sequence: self.next_sequence,
            details: Details::default(),
            snapshots: Vec::new(),
            state_snapshots: self.state_snapshots.last().cloned().into_iter().collect(),
            issued: Vec::new(),
            instalments: self.instalments.clone(),
            adjusted_last: self.adjusted_last,
            terms_hash: self.terms_hash,
        }
    }

    /// A live account from saved state (checked by `state::load`).
    pub(crate) fn from_state(
        p: &AccountType,
        shape_hash: u64,
        plan: Arc<Plan>,
        s: crate::state::AccountState,
        instalments: Vec<Option<Instalment>>,
        adjusted_last: Option<usize>,
    ) -> Self {
        Self {
            core: AccountCore {
                product: p.name.clone(),
                product_shape: shape_hash,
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
                calendar_names: s.calendar_names,
                calendar_hash: s.calendar_hash,
                transactions: Vec::new(),
                states: s.extensions,
                frame: Cell::new(Frame {
                    value_date: s.business_date,
                    ..Frame::default()
                }),
                transactions_read: Cell::new(false),
                extensions: Extensions::default(),
                plan,
                schedule_calendars: None,
            },
            business_date: s.business_date,
            next_sequence: s.next_sequence,
            details: Details::default(),
            snapshots: s.snapshots,
            state_snapshots: s.extension_snapshots,
            issued: s.issued,
            instalments,
            adjusted_last,
            terms_hash: 0,
        }
    }

    /// Rebuild runtime state for a directly deserialised live account.
    pub(crate) fn reopen_live(rt: &AccountTypeRuntime, mut acc: Self) -> Result<Self, Error> {
        let p = rt.product();
        acc.core.check_reopen_shape(p, rt.shape_hash)?;
        if acc.business_date < acc.core.start_date {
            return Err(Error::AccountMismatch(format!(
                "account's business date {} is before its start date {}",
                acc.business_date, acc.core.start_date
            )));
        }
        crate::state::check_snapshots(
            &acc.snapshots,
            &acc.issued,
            p.positions.len(),
            acc.business_date,
            "account",
        )?;
        rt.restore_plan(&mut acc.core)?;
        acc.load_states()?;
        acc.check_instalments(p)?;
        acc.core.set_frame(acc.business_date, None);
        acc.terms_hash = acc.live_terms_hash();
        Ok(acc)
    }

    /// Give states that were read from JSON their types.
    pub(crate) fn load_states(&mut self) -> Result<(), Error> {
        let extensions = &self.core.plan.extensions;
        extensions.load(&mut self.core.states)?;
        let mut snapshots = self.state_snapshots.iter_mut();
        snapshots.try_for_each(|(_, states)| extensions.load(states))
    }

    /// The terms hash a pending day-end is checked against: the account's terms and, with an
    /// instalment, its slots.
    pub(crate) fn live_terms_hash(&self) -> u64 {
        crate::state::live_terms_hash(&self.core, &self.instalments, self.adjusted_last)
    }

    /// A forecast account for this live account: its terms, its instalment slots (re-derived
    /// after the business date, kept as stored on or before it) and a forecast start at the business date's
    /// positions.
    pub(crate) fn forecast_view(&self, p: &AccountType) -> Result<ForecastAccount, Error> {
        let mut core = self.core.clone();
        core.transactions = Vec::new();
        core.transactions_read = Cell::new(false);
        let mut view = ForecastAccount {
            core,
            instalments: self.instalments.clone(),
            adjusted_last: self.adjusted_last,
            resume: Some(Resume {
                day: self.business_date,
                positions: self.core.positions.clone(),
                states: self.core.states.clone(),
            }),
            opened: false,
            due: Vec::new(),
            solve_window: None,
        };
        view.derive(p)?;
        view.keep_past_instalments(&self.instalments, self.business_date);
        Ok(view)
    }

    /// Take the instalment slots of a [`forecast_view`](Self::forecast_view) back.
    pub(crate) fn take_instalments(&mut self, view: ForecastAccount) {
        self.instalments = view.instalments;
        self.adjusted_last = view.adjusted_last;
        self.terms_hash = self.live_terms_hash();
    }

    /// Stored slots after the business date must be the product's instalment dates (R: a stored state
    /// or account matches its terms); slots on or before it are history and kept as stored.
    pub(crate) fn check_instalments(&mut self, p: &AccountType) -> Result<(), Error> {
        if p.instalment.is_none() {
            if self.instalments.iter().any(Option::is_some) || self.adjusted_last.is_some() {
                return Err(Error::AccountMismatch(format!(
                    "account has instalments but product '{}' has none",
                    p.name
                )));
            }
            self.instalments = Vec::new();
            return Ok(());
        }
        // The view keeps the stored slots up to the business date and derives the later ones, so the
        // two agree exactly when the stored dates after the business date are the product's.
        let view = self.forecast_view(p)?;
        let dates = |v: &[Option<Instalment>]| -> Vec<usize> {
            v.iter()
                .enumerate()
                .filter(|(_, i)| i.is_some())
                .map(|(o, _)| o)
                .collect()
        };
        if dates(&self.instalments) != dates(&view.instalments) {
            return Err(Error::AccountMismatch(format!(
                "account's instalment dates after its business date {} differ from product '{}' and the account's terms",
                self.business_date, p.name
            )));
        }
        if self
            .adjusted_last
            .is_some_and(|o| self.instalments.get(o).copied().flatten().is_none())
        {
            return Err(Error::AccountMismatch(
                "account's adjusted instalment has no slot".into(),
            ));
        }
        self.instalments = view.instalments;
        Ok(())
    }

    /// Refuse a change to an instalment on or before the business date.
    /// Set every calculated instalment after the business date to `amount`, except the adjusted last.
    pub(crate) fn apply_calculated_after_open(&mut self, amount: Decimal) {
        let from = self.core.offset(self.business_date).saturating_add(1);
        set_calculated(
            &mut self.instalments,
            from,
            usize::MAX,
            amount,
            self.adjusted_last,
        );
    }

    /// Fix the instalment on `date`, after the business date, at `amount`.
    pub(crate) fn fix_future(&mut self, date: Date, amount: Decimal) -> Result<(), Error> {
        self.check_future(date)?;
        let off = self.core.checked_offset(date);
        fix_slot(
            &mut self.instalments,
            &mut self.adjusted_last,
            off,
            date,
            amount,
        )
    }

    /// Clear the fixed mark on the instalment on `date`, after the business date.
    pub(crate) fn unfix_future(&mut self, date: Date) -> Result<(), Error> {
        self.check_future(date)?;
        let off = self.core.checked_offset(date);
        slot_mut(&mut self.instalments, off, date)?.is_fixed = false;
        Ok(())
    }

    pub(crate) fn check_future(&self, date: Date) -> Result<(), Error> {
        if date <= self.business_date {
            return Err(Error::InvalidParams(format!(
                "instalment on {date} is on or before the business date {}: past instalments cannot be changed",
                self.business_date
            )));
        }
        Ok(())
    }

    /// Every instalment slot: its date and amount.
    pub(crate) fn instalment_list(&self) -> Vec<(Date, Decimal)> {
        instalment_list(self.core.start_date, &self.instalments)
    }

    /// Exposed for the live-processing benchmark example; hashes terms without mutation.
    #[doc(hidden)]
    pub fn bench_terms_hash(&self) -> u64 {
        crate::state::terms_hash(&self.core)
    }
}

fn instalment_list(start: Date, instalments: &[Option<Instalment>]) -> Vec<(Date, Decimal)> {
    instalments
        .iter()
        .enumerate()
        .filter_map(|(off, i)| Some((add_offset(start, off)?, i.as_ref()?.amount)))
        .collect()
}

/// Days processed for an account opened on `start`: up to and including its horizon.
fn horizon_days(start: Date) -> Result<usize, Error> {
    horizon(start)
        .map(|h| offset_from(start, h) + 1)
        .ok_or_else(|| {
            Error::InvalidParams(format!(
                "start_date {start} is too late: accounts are processed for {} years",
                business_calendar::HORIZON_YEARS
            ))
        })
}

/// The opening values of the product's properties: a scalar, or a dated series whose slot value
/// is zero. Every property is required.
fn open_properties(
    p: &AccountType,
    given: Vec<(String, PropertyValue)>,
) -> Result<(Vec<Decimal>, DatedSlots<Decimal>), Error> {
    let mut properties = vec![Decimal::ZERO; p.properties.len()];
    let mut dated_properties = vec![None; p.properties.len()];
    let mut set = vec![false; p.properties.len()];
    for (k, v) in given {
        let i = index_of(&p.properties, &k, "property")?;
        match v {
            PropertyValue::Scalar(x) => {
                properties[i] = x;
                dated_properties[i] = None;
            }
            PropertyValue::Dated(series) => {
                properties[i] = Decimal::ZERO;
                dated_properties[i] = Some(series);
            }
        }
        set[i] = true;
    }
    if let Some(i) = set.iter().position(|s| !s) {
        return Err(Error::InvalidParams(format!(
            "property {} is required for account type {}",
            p.properties[i], p.name
        )));
    }
    Ok((properties, dated_properties))
}

/// The opening values of the product's dates: a plain date, or a dated series's value on the
/// start date. A date not given is the start date.
fn open_dates(
    p: &AccountType,
    given: Vec<(String, DateValue)>,
    start_date: Date,
) -> Result<(Vec<Date>, DatedSlots<Date>), Error> {
    let mut dates = vec![start_date; p.dates.len()];
    let mut dated_dates = vec![None; p.dates.len()];
    for (k, v) in given {
        let i = index_of(&p.dates, &k, "date")?;
        match v {
            DateValue::Plain(date) => {
                dates[i] = date;
                dated_dates[i] = None;
            }
            DateValue::Dated(series) => {
                let (_, date) = series.range(..=start_date).next_back().ok_or_else(|| {
                    Error::InvalidParams(format!(
                        "date {k} has no value on the start date {start_date}"
                    ))
                })?;
                dates[i] = *date;
                dated_dates[i] = Some(series);
            }
        }
    }
    Ok((dates, dated_dates))
}

/// The dated series, shared, if any slot has one.
fn shared_if_any<T>(slots: DatedSlots<T>) -> Option<Arc<DatedSlots<T>>> {
    slots.iter().any(Option::is_some).then(|| Arc::new(slots))
}

/// Refuse a schedule that cannot be asked for dates: its interval must be at least 1 and its day of
/// month, if any, 1 to 31.
pub fn check_schedule(name: &str, s: &Schedule) -> Result<(), Error> {
    if s.interval < 1 {
        return Err(Error::InvalidParams(format!(
            "schedule '{name}' interval must be at least 1, got {}",
            s.interval
        )));
    }
    match s.day_of_month {
        Some(day) if !(1..=31).contains(&day) => Err(day_of_month_error(name, day)),
        _ => Ok(()),
    }
}

fn day_of_month_error(schedule: &str, day: impl std::fmt::Display) -> Error {
    Error::InvalidParams(format!(
        "schedule '{schedule}' day of month must be a whole number from 1 to 31, got {day}"
    ))
}

/// Due flags of `s` by day offset from `origin`, for `days` days.
fn due_flags(
    s: &Schedule,
    origin: Date,
    days: usize,
    calendar: Option<&CalendarIndex>,
) -> Result<Vec<bool>, Error> {
    let mut flags = vec![false; days];
    let to = days
        .checked_sub(1)
        .map_or(origin, |last| add_offset(origin, last).unwrap_or(Date::MAX));
    let occurrences = s
        .occurrences(origin, to, calendar)
        .map_err(schedule_error)?;
    if days == 0 {
        return Ok(flags);
    }
    for o in occurrences {
        if let Some(f) = flags.get_mut(offset_from(origin, o.map_err(schedule_error)?.date)) {
            *f = true;
        }
    }
    Ok(flags)
}

/// Evaluate a product schedule with the account positioned at the segment boundary.
pub fn evaluate_schedule(
    s: &ScheduleType,
    b: &Expressions,
    acc: &AccountCore,
) -> Result<Schedule, Error> {
    evaluate_schedule_with(s, |src| b.eval(expr_id(b, src)?, acc))
}

pub fn evaluate_schedule_with(
    s: &ScheduleType,
    eval: impl Fn(&str) -> Result<Value, Error>,
) -> Result<Schedule, Error> {
    let in_schedule = |e: safe_expr::Error| {
        Error::Formula(safe_expr::Error::new(format!(
            "error calculating schedule '{}': {e}",
            s.name
        )))
    };
    let eval = |src: &str| {
        eval(src).map_err(|e| match e {
            Error::Formula(e) => in_schedule(e),
            e => e,
        })
    };
    let start = eval(&s.start_date_expression)?
        .as_date()
        .map_err(in_schedule)?;
    let interval = eval(&s.interval_expression)?
        .as_int()
        .map_err(in_schedule)?;
    let mut sched = Schedule::new(start, s.end_type, s.frequency, interval);
    sched.adjustment = s.business_day_adjustment;
    if let Some(e) = &s.day_of_month_expression {
        let day = eval(e)?.as_num().map_err(in_schedule)?;
        let whole = day.is_integer().then(|| day.to_i8()).flatten();
        sched.day_of_month = Some(whole.ok_or_else(|| day_of_month_error(&s.name, day))?);
    }
    check_schedule(&s.name, &sched)?;
    if let Some(e) = &s.end_date_expression {
        sched.end_date = Some(eval(e)?.as_date().map_err(in_schedule)?);
    }
    if let Some(e) = &s.number_of_repeats_expression {
        sched.number_of_repeats = eval(e)?.as_int().map_err(in_schedule)?;
    }
    Ok(sched)
}

fn compute_payment_cutoff(acc: &AccountCore, sched: usize, maturity: Date) -> Result<Date, Error> {
    fn push_cal<'a>(
        seen_fps: &mut Vec<u64>,
        cals: &mut Vec<&'a CalendarIndex>,
        binding: Option<&'a CalendarBinding>,
    ) {
        if let Some(b) = binding {
            if !seen_fps.contains(&b.index.fingerprint()) {
                seen_fps.push(b.index.fingerprint());
                cals.push(&b.index);
            }
        }
    }

    let mut cutoff = maturity;
    let mut seen_fps: Vec<u64> = Vec::new();
    let mut cals: Vec<&CalendarIndex> = Vec::new();

    push_cal(&mut seen_fps, &mut cals, acc.calendar_binding(sched));
    if acc.plan.has_account_terms {
        for v in &acc.plan.schedule_overrides[sched] {
            if let Some(bound) = &v.value {
                push_cal(&mut seen_fps, &mut cals, bound.calendar.as_deref());
            }
        }
        for (_, bound) in &acc.plan.schedule_segments[sched] {
            push_cal(&mut seen_fps, &mut cals, bound.calendar.as_deref());
        }
    }

    for cal in cals {
        let Some(cand) = cal.next_after(maturity) else {
            continue;
        };
        if cand <= cutoff {
            continue;
        }
        if let Some(resolved) = acc
            .plan
            .resolve_schedule(acc, SchedRef::Product(sched), cand)
        {
            let mut from_by_maturity = false;
            for o in resolved
                .schedule
                .occurrences(cand, cand, resolved.calendar_index())
                .map_err(schedule_error)?
            {
                from_by_maturity |= o.map_err(schedule_error)?.scheduled <= maturity;
            }
            if from_by_maturity {
                cutoff = cutoff.max(cand);
            }
        }
    }
    Ok(cutoff)
}

pub fn expr_id(b: &Expressions, src: &str) -> Result<usize, Error> {
    b.expr_id(src)
        .ok_or_else(|| Error::InvalidProduct(format!("expression not prepared: {src}")))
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
        const MAX_INSTALMENT_OFFSET: usize = business_calendar::HORIZON_YEARS as usize * 366 + 2;
        let sparse = Vec::<(usize, Decimal, bool)>::deserialize(d)?;
        let mut max_offset = None;
        for &(o, ..) in &sparse {
            if o > MAX_INSTALMENT_OFFSET {
                return Err(serde::de::Error::custom(format!(
                    "instalment offset {o} exceeds maximum account horizon ({MAX_INSTALMENT_OFFSET})"
                )));
            }
            max_offset = Some(max_offset.map_or(o, |m: usize| m.max(o)));
        }
        let len = match max_offset {
            Some(m) => m
                .checked_add(1)
                .ok_or_else(|| serde::de::Error::custom("instalment offset overflow"))?,
            None => 0,
        };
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

    #[expect(
        clippy::ref_option,
        reason = "serde's `with` attribute passes `&Option<T>`"
    )]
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

/// Set every calculated (not fixed) slot in `from..=to` to `amount`, except the `adjusted` one.
fn set_calculated(
    slots: &mut [Option<Instalment>],
    from: usize,
    to: usize,
    amount: Decimal,
    adjusted: Option<usize>,
) {
    for (off, slot) in slots
        .iter_mut()
        .enumerate()
        .take(to.saturating_add(1))
        .skip(from)
    {
        if let Some(i) = slot {
            if !i.is_fixed && adjusted != Some(off) {
                i.amount = amount;
            }
        }
    }
}

/// The instalment slot at `off`, the offset of `date`.
fn slot_mut(
    slots: &mut [Option<Instalment>],
    off: Option<usize>,
    date: Date,
) -> Result<&mut Instalment, Error> {
    off.and_then(|o| slots.get_mut(o))
        .and_then(Option::as_mut)
        .ok_or_else(|| Error::InvalidParams(format!("no instalment slot on {date}")))
}

/// Fix the slot at `off`, the offset of `date`, at `amount`; a fixed slot is no longer the
/// adjusted last one.
fn fix_slot(
    slots: &mut [Option<Instalment>],
    adjusted_last: &mut Option<usize>,
    off: Option<usize>,
    date: Date,
    amount: Decimal,
) -> Result<(), Error> {
    let slot = slot_mut(slots, off, date)?;
    slot.amount = amount;
    slot.is_fixed = true;
    if *adjusted_last == off {
        *adjusted_last = None;
    }
    Ok(())
}
