//! Configuration, accounts and the forecast engine.
//! Semantics match the original transaction-accounts library, so results compare exactly.
use crate::expressions::Expressions;
use crate::plan::{
    Plan, SchedRef, account_plan, eval_expr, evaluate_schedule_bodies, plan_with_rules,
};
use crate::rules::{AccountRule, CheckCtx, DateValue, check_attach};
use crate::runtime::AccountTypeRuntime;
use crate::schedule::{Schedule, add_days, days_from, horizon};
use jiff::civil::Date;
use rust_decimal::RoundingStrategy;
use rust_decimal::prelude::*;
use safe_expr::{Error, Value};
use serde::{Deserialize, Serialize};
use std::any::{Any, TypeId};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::Arc;

pub(crate) fn err<T>(msg: impl Into<String>) -> Result<T, Error> {
    Err(Error::new(msg.into()))
}

// ---- configuration (mirrors accounts.metadata) ----------------------------------

/// What a transaction type does to a position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Op {
    /// Add the amount to the position.
    Credit,
    /// Subtract the amount from the position.
    Debit,
    /// Replace the position with the amount.
    Set,
}

/// When in the day a scheduled transaction or instalment is posted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Timing {
    /// Before external transactions of the day.
    StartOfDay,
    /// After everything else that day (accruals, capitalisation).
    EndOfDay,
}

/// The unit of a schedule's interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Frequency {
    /// Every `interval` days.
    Daily,
    /// Every `interval` months, clamped to the month end.
    Monthly,
    /// The last day of every `interval` months, from the first month end on or after the start.
    MonthEnd,
}

/// How a schedule ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum EndType {
    /// Runs to the forecast horizon ([`HORIZON_YEARS`](crate::HORIZON_YEARS)).
    NoEnd,
    /// Runs to an end date (inclusive).
    EndDate,
    /// Runs for a number of repeats.
    EndRepeats,
}

/// How schedule dates falling on non-business days move. Not applied yet; kept so configurations
/// round-trip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[non_exhaustive]
pub enum BusinessDayAdjustment {
    /// Keep the date.
    #[default]
    NoAdjustment,
    /// Move to the next business day.
    NextWorkingDay,
    /// Move to the previous business day.
    PreviousWorkingDay,
    /// Move to the closest business day.
    ClosestWorkingDay,
}

/// One band of a tiered rate table: `rate` applies to amounts in `from..=to`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RateTier {
    /// Lower bound of the band.
    pub from: Decimal,
    /// Upper bound of the band.
    pub to: Decimal,
    /// The rate (e.g. `0.0525` for 5.25 %).
    pub rate: Decimal,
}

/// A value-dated, tiered rate table, available to expressions as `accountType.<name>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RateType {
    /// Name used in expressions.
    pub name: String,
    /// Tiers by the date they take effect; the latest set on or before a date applies.
    pub tiers: BTreeMap<Date, Vec<RateTier>>,
}

impl RateType {
    /// An empty rate table.
    pub fn new(name: &str) -> Self {
        RateType {
            name: name.into(),
            tiers: BTreeMap::new(),
        }
    }

    /// Add a tier taking effect on `value_date`, starting where the highest tier for that date
    /// ends (or at zero).
    pub fn add_tier(&mut self, value_date: Date, to: Decimal, rate: Decimal) -> &mut Self {
        let from = self.get_max_to_amount(value_date);
        self.tiers
            .entry(value_date)
            .or_default()
            .push(RateTier { from, to, rate });
        self
    }

    /// Highest `to` among the tiers keyed exactly on `value_date` (0 if none).
    pub fn get_max_to_amount(&self, value_date: Date) -> Decimal {
        self.tiers
            .get(&value_date)
            .and_then(|t| t.iter().map(|t| t.to).max())
            .unwrap_or(Decimal::ZERO)
    }

    fn tiers_at(&self, value_date: Date) -> Result<&[RateTier], Error> {
        self.tiers
            .range(..=value_date)
            .next_back()
            .map(|(_, t)| t.as_slice())
            .ok_or_else(|| {
                Error::new(format!(
                    "no rate tiers for {value_date} in rate table {}",
                    self.name
                ))
            })
    }

    /// The rate for `amount` on `value_date`; zero for negative amounts below every tier.
    pub fn get_rate(&self, value_date: Date, amount: Decimal) -> Result<Decimal, Error> {
        match self
            .tiers_at(value_date)?
            .iter()
            .find(|t| t.from <= amount && amount <= t.to)
        {
            Some(t) => Ok(t.rate),
            None if amount < Decimal::ZERO => Ok(Decimal::ZERO),
            None => err(format!(
                "no rate tier for amount {amount} on {value_date} in {}",
                self.name
            )),
        }
    }

    /// The fee for the band `from..to`: each part of the band is charged at the rate of the tier
    /// it falls in. Nothing is charged above the last tier.
    ///
    /// # Errors
    ///
    /// The table has no tiers on or before `value_date`.
    pub fn get_fee(&self, value_date: Date, from: Decimal, to: Decimal) -> Result<Decimal, Error> {
        let mut processed = from;
        let mut fee = Decimal::ZERO;
        for t in self.tiers_at(value_date)? {
            if t.from <= processed && processed < t.to {
                let (part, last) = if to < t.to {
                    (to - processed, true)
                } else {
                    (t.to - processed, false)
                };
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
    pub fn get_daily_fee(&self, users: Decimal, value_date: Date) -> Result<Decimal, Error> {
        let monthly = self.get_fee(value_date, Decimal::ZERO, users)?;
        Ok(monthly / Decimal::from(value_date.days_in_month()))
    }
}

/// A named boolean rule with a rejection reason: a transaction type's validation (checked before
/// the posting, with `transaction.amount` and `value_date`) or a product constraint (checked on
/// the account after an external posting and its triggers).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    /// Reported as the rule that failed.
    pub name: String,
    /// A safe-expr expression giving a boolean.
    pub expression: String,
    /// The rejection reason when it is false.
    pub reason: String,
}

/// A kind of transaction and the positions it moves.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TransactionType {
    /// Name used by schedules, triggers and external transactions.
    pub name: String,
    /// Position updates applied in order.
    pub rules: Vec<(Op, String)>,
    /// Keep full precision; otherwise every amount posted with this type (scheduled, triggered,
    /// external or instalment) is rounded to 2 decimal places (banker's rounding).
    pub maximum_precision: bool,
    /// Back-valuation never recomputes it: a re-run posts exactly the stored postings.
    #[serde(default)]
    pub frozen: bool,
    /// Moves positions only to drive formulas: never returned, stored or adjusted.
    #[serde(default)]
    pub internal: bool,
    /// Checked before an external posting of this type; a false rule rejects it.
    #[serde(default)]
    pub validations: Vec<Rule>,
}

impl TransactionType {
    /// Mark the type frozen.
    pub fn frozen(&mut self) -> &mut Self {
        self.frozen = true;
        self
    }
    /// Mark the type internal.
    pub fn internal(&mut self) -> &mut Self {
        self.internal = true;
        self
    }
    /// Add a validation; `expression` is also the rule's name.
    pub fn validate(&mut self, expression: &str, reason: &str) -> &mut Self {
        self.validations.push(Rule {
            name: expression.into(),
            expression: expression.into(),
            reason: reason.into(),
        });
        self
    }
    /// Credit `position` with the amount.
    pub fn credit(&mut self, position: &str) -> &mut Self {
        self.rules.push((Op::Credit, position.into()));
        self
    }
    /// Debit `position` with the amount.
    pub fn debit(&mut self, position: &str) -> &mut Self {
        self.rules.push((Op::Debit, position.into()));
        self
    }
    /// Set `position` to the amount.
    pub fn set(&mut self, position: &str) -> &mut Self {
        self.rules.push((Op::Set, position.into()));
        self
    }
}

/// A recurring schedule; its dates are computed from expressions when an account opens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScheduleType {
    /// Name used by scheduled transactions and the instalment.
    pub name: String,
    /// Unit of the interval.
    pub frequency: Frequency,
    /// How the schedule ends.
    pub end_type: EndType,
    /// Business-day adjustment (not applied yet).
    #[serde(default)]
    pub business_day_adjustment: BusinessDayAdjustment,
    /// Interval, e.g. `"1"`.
    pub interval_expression: String,
    /// First date, e.g. `"account.start_date + months(1)"`.
    pub start_date_expression: String,
    /// Last date, for [`EndType::EndDate`].
    pub end_date_expression: Option<String>,
    /// Number of repeats, for [`EndType::EndRepeats`].
    pub number_of_repeats_expression: Option<String>,
}

impl ScheduleType {
    /// A schedule with interval and start-date expressions.
    pub fn new(
        name: &str,
        frequency: Frequency,
        end_type: EndType,
        interval: &str,
        start: &str,
    ) -> Self {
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
    /// Set the end-date expression.
    pub fn with_end_date(mut self, expression: &str) -> Self {
        self.end_date_expression = Some(expression.into());
        self
    }
    /// Set the number-of-repeats expression.
    pub fn with_repeats(mut self, expression: &str) -> Self {
        self.number_of_repeats_expression = Some(expression.into());
        self
    }
}

/// A transaction posted on every date of a schedule, with an amount from an expression.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScheduledTransaction {
    /// Unique among the product's scheduled transactions. Account rules target it by this name.
    pub name: String,
    /// The schedule that triggers it.
    pub schedule: String,
    /// When in the day it is posted.
    pub timing: Timing,
    /// The transaction type posted.
    pub transaction_type: String,
    /// The amount, e.g. `"account.accrued"`; zero amounts are not posted.
    pub amount_expression: String,
}

/// A transaction generated whenever another one is posted (e.g. withholding tax on interest).
/// `transaction.amount` is the triggering amount.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriggeredTransaction {
    /// Unique among the product's triggered transactions. Account rules target it by this name.
    pub name: String,
    /// The transaction type that triggers it.
    pub trigger: String,
    /// The transaction type generated.
    pub generated: String,
    /// The amount, e.g. `"transaction.amount * account.withholdingTax[value_date]"`.
    pub amount_expression: String,
}

/// A calculated instalment (loan or mortgage payment), solved by
/// [`AccountTypeRuntime::calculate_payment`](crate::AccountTypeRuntime::calculate_payment).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstalmentType {
    /// When in the day it is posted.
    pub timing: Timing,
    /// The schedule of payment dates.
    pub schedule: String,
    /// The transaction type posted.
    pub transaction_type: String,
    /// The position that must reach zero (e.g. `principal`).
    pub solve_for_zero_position: String,
    /// The account date by which it must reach zero (e.g. `end_date`).
    pub solve_for_date: String,
}

/// A product configuration: pure data, serialisable with serde (e.g. JSON).
///
/// Turn it into an [`AccountTypeRuntime`](crate::AccountTypeRuntime) to open and forecast accounts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AccountType {
    /// Product name.
    pub name: String,
    /// Position names (balances), e.g. `principal`, `accrued`.
    pub positions: Vec<String>,
    /// Numeric property names, supplied per account (scalar or value-dated).
    pub properties: Vec<String>,
    /// Date names, supplied per account (e.g. `end_date`).
    pub dates: Vec<String>,
    /// Rate tables.
    pub rates: Vec<RateType>,
    /// Transaction types.
    pub transaction_types: Vec<TransactionType>,
    /// Schedules.
    pub schedule_types: Vec<ScheduleType>,
    /// Transactions posted on schedule dates.
    pub scheduled_transactions: Vec<ScheduledTransaction>,
    /// Transactions generated by other transactions.
    pub triggered_transactions: Vec<TriggeredTransaction>,
    /// The calculated instalment, if any.
    pub instalment: Option<InstalmentType>,
    /// Product version, saved in every [`AccountState`](crate::AccountState).
    #[serde(default)]
    pub version: u32,
    /// Earlier versions whose saved states this version loads.
    #[serde(default)]
    pub compatible_versions: Vec<u32>,
    /// How far before the open day `post_back_valued` may go, in days.
    #[serde(default)]
    pub max_back_value_days: u32,
    /// Checked after every external posting and its triggers; a false rule rejects the posting.
    #[serde(default)]
    pub constraints: Vec<Rule>,
}

pub(crate) fn index_of(names: &[String], name: &str, what: &str) -> Result<usize, Error> {
    names
        .iter()
        .position(|n| n == name)
        .ok_or_else(|| Error::new(format!("unknown {what} '{name}'")))
}

/// Builder methods.
impl AccountType {
    /// An empty product.
    pub fn new(name: &str) -> Self {
        AccountType {
            name: name.into(),
            ..Default::default()
        }
    }
    /// Add a position.
    pub fn add_position_type(&mut self, name: &str) {
        self.positions.push(name.into());
    }
    /// Add a property.
    pub fn add_property_type(&mut self, name: &str) {
        self.properties.push(name.into());
    }
    /// Add a date.
    pub fn add_date_type(&mut self, name: &str) {
        self.dates.push(name.into());
    }
    /// Add a transaction type and return it for `credit`/`debit`/`set` rules.
    pub fn add_transaction_type(
        &mut self,
        name: &str,
        maximum_precision: bool,
    ) -> &mut TransactionType {
        self.transaction_types.push(TransactionType {
            name: name.into(),
            rules: Vec::new(),
            maximum_precision,
            frozen: false,
            internal: false,
            validations: Vec::new(),
        });
        self.transaction_types.last_mut().unwrap()
    }
    /// Add a schedule.
    pub fn add_schedule_type(&mut self, s: ScheduleType) {
        self.schedule_types.push(s);
    }
    /// Add a scheduled transaction with a name unique among scheduled transactions.
    pub fn add_scheduled_transaction(
        &mut self,
        name: &str,
        schedule: &str,
        timing: Timing,
        transaction_type: &str,
        amount_expression: &str,
    ) {
        self.scheduled_transactions.push(ScheduledTransaction {
            name: name.into(),
            schedule: schedule.into(),
            timing,
            transaction_type: transaction_type.into(),
            amount_expression: amount_expression.into(),
        });
    }
    /// Add a rate table and return it for `add_tier`.
    pub fn add_rate_type(&mut self, name: &str) -> &mut RateType {
        self.rates.push(RateType::new(name));
        self.rates.last_mut().unwrap()
    }
    /// Add a triggered transaction with a name unique among triggered transactions.
    pub fn add_trigger_transaction(
        &mut self,
        name: &str,
        trigger: &str,
        generated: &str,
        amount_expression: &str,
    ) {
        self.triggered_transactions.push(TriggeredTransaction {
            name: name.into(),
            trigger: trigger.into(),
            generated: generated.into(),
            amount_expression: amount_expression.into(),
        });
    }
    /// Set the calculated instalment.
    pub fn add_instalment_type(&mut self, i: InstalmentType) {
        self.instalment = Some(i);
    }
    /// Add a product constraint.
    pub fn add_constraint(&mut self, name: &str, expression: &str, reason: &str) {
        self.constraints.push(Rule {
            name: name.into(),
            expression: expression.into(),
            reason: reason.into(),
        });
    }
    /// The name of the position at `index`, e.g. in [`Transaction::positions_after`].
    pub fn position_name(&self, index: u16) -> Option<&str> {
        self.positions.get(usize::from(index)).map(String::as_str)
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
        v.extend(
            self.scheduled_transactions
                .iter()
                .map(|s| s.amount_expression.as_str()),
        );
        v.extend(
            self.triggered_transactions
                .iter()
                .map(|s| s.amount_expression.as_str()),
        );
        for t in &self.transaction_types {
            v.extend(t.validations.iter().map(|r| r.expression.as_str()));
        }
        v.extend(self.constraints.iter().map(|r| r.expression.as_str()));
        v
    }
    /// The name of the transaction type at `index`, e.g. of a posted [`Transaction`].
    pub fn transaction_type_name(&self, index: u16) -> Option<&str> {
        self.transaction_types
            .get(usize::from(index))
            .map(|t| t.name.as_str())
    }

    pub(crate) fn transaction_type(&self, name: &str) -> Result<usize, Error> {
        self.transaction_types
            .iter()
            .position(|t| t.name == name)
            .ok_or_else(|| Error::new(format!("unknown transaction type '{name}'")))
    }
    pub(crate) fn schedule_type(&self, name: &str) -> Result<usize, Error> {
        self.schedule_types
            .iter()
            .position(|t| t.name == name)
            .ok_or_else(|| Error::new(format!("unknown schedule '{name}'")))
    }
}

// ---- runtime --------------------------------------------------------------------

/// A posted transaction.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Transaction {
    /// Value date.
    pub value_date: Date,
    /// Index into [`AccountType::transaction_types`]; see [`AccountType::transaction_type_name`].
    pub transaction_type: u16,
    /// Amount as posted: rounded to the cent unless the type keeps maximum precision.
    pub amount: Decimal,
    /// Posted by the engine (schedule, trigger, instalment, adjustment) rather than supplied
    /// externally.
    pub system_generated: bool,
    /// Position in the account's posting order (live accounts; 0 in forecasts).
    #[serde(default)]
    pub sequence: u64,
    /// The sequence of the posting that triggered it; for an adjustment, the back-dated posting's.
    #[serde(default)]
    pub parent: Option<u64>,
    /// An adjustment posting from back-valuation.
    #[serde(default)]
    pub adjustment: bool,
    /// Each position the posting changed, by index, with its value right after it (live accounts).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub positions_after: Vec<(u16, Decimal)>,
}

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

/// A transaction supplied from outside the product rules (deposit, withdrawal, ...).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalTransaction {
    /// Transaction type name.
    pub transaction_type: String,
    /// Amount.
    pub amount: Decimal,
    /// Value date.
    pub value_date: Date,
}

/// Group external transactions by value date, as `forecast_with_external` expects.
pub fn group_by_date(v: Vec<ExternalTransaction>) -> BTreeMap<Date, Vec<ExternalTransaction>> {
    let mut m: BTreeMap<Date, Vec<ExternalTransaction>> = BTreeMap::new();
    for t in v {
        m.entry(t.value_date).or_default().push(t);
    }
    m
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
    pub start_date: Date,
    /// Position balances, in [`AccountType::positions`] order.
    pub positions: Vec<Decimal>,
    /// Scalar property values (value-dated ones hold zero here).
    pub properties: Vec<Decimal>,
    /// Value-dated property series, by property index.
    pub dated_properties: Vec<Option<BTreeMap<Date, Decimal>>>,
    /// Date values in effect on the start date, in [`AccountType::dates`] order.
    pub dates: Vec<Date>,
    /// Value-dated date series, by date index.
    #[serde(default)]
    pub dated_dates: Vec<Option<BTreeMap<Date, Date>>>,
    /// Account rule versions, in attach order.
    #[serde(default, with = "opt_arc_vec")]
    pub(crate) rules: Option<Arc<Vec<AccountRule>>>,
    /// Schedules in effect on the start date, in [`AccountType::schedule_types`] order.
    pub schedules: Vec<Schedule>,
    /// Whether each schedule was supplied at open, by schedule index.
    #[serde(default)]
    pub(crate) supplied_schedules: Vec<bool>,
    /// Posted transactions, in posting order.
    pub transactions: Vec<Transaction>,
    /// Instalment amounts, by day offset from the start date.
    #[serde(with = "sparse_instalments")]
    instalments: Vec<Option<Instalment>>,
    /// Offset of a last instalment fixed by `calculate_payment(.., adjust_last_payment = true)`.
    adjusted_last: Option<usize>,
    // ---- derived at open (not serialised; reopen an account to rebuild) ----
    #[serde(skip)]
    opened: bool,
    #[serde(skip)]
    frame: Cell<Frame>,
    #[serde(skip)]
    extensions: Extensions,
    #[serde(skip)]
    due: Vec<Vec<bool>>,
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

/// Require unique names within each kind of product rule.
pub(crate) fn check_names(p: &AccountType) -> Result<(), Error> {
    fn unique<'a>(kind: &str, names: impl Iterator<Item = &'a str>) -> Result<(), Error> {
        let mut seen = std::collections::HashSet::new();
        for name in names {
            if !seen.insert(name) {
                return err(format!("two {kind} are named '{name}'"));
            }
        }
        Ok(())
    }

    unique(
        "schedules",
        p.schedule_types.iter().map(|s| s.name.as_str()),
    )?;
    unique(
        "scheduled transactions",
        p.scheduled_transactions.iter().map(|s| s.name.as_str()),
    )?;
    unique(
        "triggered transactions",
        p.triggered_transactions.iter().map(|t| t.name.as_str()),
    )?;
    unique("rate tables", p.rates.iter().map(|r| r.name.as_str()))
}

/// Reject triggered transactions that would trigger themselves, directly or through others.
pub(crate) fn check_trigger_cycles(p: &AccountType) -> Result<(), Error> {
    fn visit<'a>(p: &'a AccountType, t: &'a str, path: &mut Vec<&'a str>) -> Result<(), Error> {
        if let Some(i) = path.iter().position(|x| *x == t) {
            let mut cycle = path[i..].to_vec();
            cycle.push(t);
            return err(format!(
                "triggered transactions form a cycle: {}",
                cycle.join(" -> ")
            ));
        }
        path.push(t);
        for g in p.triggered_transactions.iter().filter(|g| g.trigger == t) {
            visit(p, &g.generated, path)?;
        }
        path.pop();
        Ok(())
    }
    for t in &p.triggered_transactions {
        visit(p, &t.trigger, &mut Vec::new())?;
    }
    Ok(())
}

/// Frozen and internal types: a type can't be both; a frozen type is scheduled at most once (a
/// re-run re-posts the stored postings of a day once per scheduled entry); a frozen type triggers
/// and is triggered only by frozen types; an internal type triggers only internal types.
pub(crate) fn check_kinds(p: &AccountType) -> Result<(), Error> {
    for t in &p.transaction_types {
        if t.frozen && t.internal {
            return err(format!(
                "transaction type '{}' cannot be both frozen and internal",
                t.name
            ));
        }
    }
    for t in p.transaction_types.iter().filter(|t| t.frozen) {
        let n = p
            .scheduled_transactions
            .iter()
            .filter(|s| s.transaction_type == t.name)
            .count();
        if n > 1 {
            return err(format!(
                "frozen type '{}' is scheduled {n} times; a frozen type may be scheduled at most once",
                t.name
            ));
        }
    }
    let kind = |name: &str| {
        p.transaction_types
            .iter()
            .find(|t| t.name == name)
            .map(|t| (t.frozen, t.internal))
    };
    for g in &p.triggered_transactions {
        let (Some((tf, ti)), Some((gf, gi))) = (kind(&g.trigger), kind(&g.generated)) else {
            continue; // unknown names are reported when the plan is built
        };
        if tf && !gf {
            return err(format!(
                "frozen type '{}' may trigger only frozen types; it triggers '{}'",
                g.trigger, g.generated
            ));
        }
        if gf && !tf {
            return err(format!(
                "frozen type '{}' may be triggered only by frozen types; '{}' triggers it",
                g.generated, g.trigger
            ));
        }
        if ti && !gi {
            return err(format!(
                "internal type '{}' may trigger only internal types; it triggers '{}'",
                g.trigger, g.generated
            ));
        }
    }
    Ok(())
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

impl Account {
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
                },
                &[],
                &params.rules,
            )?;
        }
        let plan = plan_with_rules(rt, &params.rules, false)?;
        let mut acc = Account {
            product: p.name.clone(),
            start_date,
            positions: vec![Decimal::ZERO; p.positions.len()],
            properties,
            dated_properties,
            dates,
            dated_dates,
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
            dated_properties: s.dated_properties,
            dates: s.dates,
            dated_dates: s.dated_dates,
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
            (acc.dated_properties.len(), p.properties.len(), "properties"),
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
        match &self.dated_properties[i] {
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
        self.dated_dates
            .get(i)
            .and_then(Option::as_ref)
            .and_then(|series| series.range(..=d).next_back())
            .map_or(self.dates[i], |(_, date)| *date)
    }

    fn reset(&mut self) {
        self.positions.iter_mut().for_each(|p| *p = Decimal::ZERO);
        self.transactions.clear();
    }

    #[inline]
    fn offset(&self, d: Date) -> usize {
        days_from(self.start_date, d) as usize
    }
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

/// The result of [`AccountTypeRuntime::calculate_payment`](crate::AccountTypeRuntime::calculate_payment).
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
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

/// Solve the instalment, then a whole-cent search: Brent's method finds the instalment that
/// brings the configured position to zero on the configured date; the payment is then the smallest
/// cent that repays in full (position `<= 0`). With `adjust_last_payment` the final instalment is
/// reduced by the overpayment so the position ends at exactly zero.
///
/// The account is left with the solved instalments applied (and positions reset).
pub(crate) fn calculate_payment(
    p: &AccountType,
    b: &Expressions,
    acc: &mut Account,
    adjust_last_payment: bool,
) -> Result<Solved, Error> {
    let from = acc.start_date;
    calculate_payment_from(p, b, acc, from, adjust_last_payment)
}

/// [`calculate_payment`] for the instalment slots on or after `from` only; earlier slots keep
/// their amounts (R7.2). The target date is the maturity: the latest value of the solve date
/// (R7.1). The solve runs on a clone: on failure `acc` is unchanged.
pub(crate) fn calculate_payment_from(
    p: &AccountType,
    b: &Expressions,
    acc: &mut Account,
    from: Date,
    adjust_last_payment: bool,
) -> Result<Solved, Error> {
    let mut work = acc.clone();
    let solved = solve_from(p, b, &mut work, from, adjust_last_payment)?;
    *acc = work;
    Ok(solved)
}

fn solve_from(
    p: &AccountType,
    b: &Expressions,
    acc: &mut Account,
    from: Date,
    adjust_last_payment: bool,
) -> Result<Solved, Error> {
    let (_, _, pos, date_idx) = acc
        .plan
        .instalment
        .ok_or_else(|| Error::new("account type has no instalment"))?;
    let to = acc
        .maturity()
        .expect("an account with an instalment has a maturity");
    let from_off = if from <= acc.start_date {
        0
    } else {
        acc.offset(from)
    };
    if let Some(off) = acc.adjusted_last {
        if off >= from_off {
            acc.adjusted_last = None;
            if let Some(i) = acc.instalments[off].as_mut() {
                i.is_fixed = false; // undo an earlier adjustment; it is recomputed below
            }
        }
    }
    let has_slot = to >= acc.start_date
        && (from_off..=acc.offset(to))
            .any(|o| matches!(acc.instalments.get(o), Some(Some(i)) if !i.is_fixed));
    if !has_slot {
        return err(format!(
            "no instalment to solve on or after {from} and on or before the maturity {to} ({})",
            p.dates[date_idx]
        ));
    }
    let mut forecasts = 0;
    let mut run = |acc: &mut Account| -> Result<Decimal, Error> {
        forecasts += 1;
        forecast(p, b, acc, to)?;
        Ok(acc.positions[pos])
    };

    let mut failure = None;
    let root = brentq(
        &mut |x: f64| {
            // pydantic v1 converts the float via str(), so do the same
            acc.apply_calculated_instalment_from(
                from_off,
                Decimal::from_str(&format!("{x}")).unwrap_or_default(),
            );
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

    let rounded =
        Decimal::from_str(&format!("{root:.2}")).map_err(|e| Error::new(e.to_string()))?;
    let (payment, mut balance) = smallest_repaying_cent(rounded, &mut |payment| {
        acc.apply_calculated_instalment_from(from_off, payment);
        run(acc)
    })?;
    acc.apply_calculated_instalment_from(from_off, payment);

    let mut last_payment = payment;
    if adjust_last_payment && !balance.is_zero() {
        let to_off = acc.offset(to);
        let off = (from_off..=to_off)
            .rev()
            .find(|&o| matches!(acc.instalments[o], Some(i) if !i.is_fixed))
            .ok_or_else(|| Error::new("no instalment on or before the solve date to adjust"))?;
        acc.adjusted_last = Some(off);
        // the overpayment is taken off the last instalment; interest on it between that instalment
        // and the solve date can leave a cent, so repeat until the balance is zero
        for _ in 0..5 {
            last_payment += balance; // balance < 0: overpaid
            acc.instalments[off] = Some(Instalment {
                amount: last_payment,
                is_fixed: true,
            });
            balance = run(acc)?;
            if balance.is_zero() {
                break;
            }
        }
    }
    acc.reset();
    Ok(Solved {
        payment,
        last_payment,
        balance,
        rounded,
        forecasts,
    })
}

/// The smallest whole-cent payment, searching from `start`, for which `balance(payment) <= 0`,
/// and that balance. `balance` must not increase as the payment grows.
///
/// Brent's root rounded to the cent lands on the answer or next to it: usually one cent below,
/// rarely one above (its tolerance is a cent). The search steps up or down from there.
fn smallest_repaying_cent(
    start: Decimal,
    balance: &mut dyn FnMut(Decimal) -> Result<Decimal, Error>,
) -> Result<(Decimal, Decimal), Error> {
    const MAX_STEPS: usize = 10_000;
    let cent = Decimal::new(1, 2);
    let mut payment = start;
    let mut at = balance(payment)?;
    if at > Decimal::ZERO {
        // does not repay: step up to the first payment that does
        for _ in 0..MAX_STEPS {
            payment += cent;
            at = balance(payment)?;
            if at <= Decimal::ZERO {
                return Ok((payment, at));
            }
        }
    } else {
        // repays: step down while a cent less still repays
        for _ in 0..MAX_STEPS {
            let less = balance(payment - cent)?;
            if less > Decimal::ZERO {
                return Ok((payment, at));
            }
            payment -= cent;
            at = less;
        }
    }
    err(format!(
        "the cent search found no answer within {MAX_STEPS} cents of {start}"
    ))
}

/// Port of scipy's `brentq` (scipy/optimize/Zeros/brentq.c), rtol = 4*eps, maxiter = 100.
pub(crate) fn brentq(
    f: &mut dyn FnMut(f64) -> f64,
    xa: f64,
    xb: f64,
    xtol: f64,
) -> Result<f64, Error> {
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
        return err("the position has the same sign at both ends of the search range");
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
        xcur += if scur.abs() > delta {
            scur
        } else if sbis > 0.0 {
            delta
        } else {
            -delta
        };
        fcur = f(xcur);
        if fcur.is_nan() {
            return err("objective returned NaN");
        }
    }
    err("brentq did not converge")
}

// ---- valuation difference -----------------------------------------------------------

/// Where two transaction lists differ for one date and transaction type.
#[derive(Debug, Clone)]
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

#[cfg(test)]
mod solver_tests {
    use super::*;
    use rust_decimal_macros::dec;

    /// Root and number of evaluations. The port follows scipy's algorithm step for step (on the
    /// mortgage it takes scipy's 13 steps); these pin its results on standard functions.
    fn solve(f: impl Fn(f64) -> f64, a: f64, b: f64, xtol: f64) -> (Result<f64, Error>, usize) {
        let mut n = 0;
        let r = brentq(
            &mut |x| {
                n += 1;
                f(x)
            },
            a,
            b,
            xtol,
        );
        (r, n)
    }

    fn root(f: impl Fn(f64) -> f64, a: f64, b: f64, xtol: f64) -> (f64, usize) {
        let (r, n) = solve(f, a, b, xtol);
        (r.unwrap(), n)
    }

    #[test]
    fn brent_finds_roots_in_few_steps() {
        assert_eq!(
            root(|x| x * x * x - 2.0 * x - 5.0, 2.0, 3.0, 1e-12),
            (2.094551481542327, 8)
        );
        assert_eq!(
            root(|x| x.cos() - x, 0.0, 1.0, 1e-12),
            (0.7390851332151559, 8)
        );
        assert_eq!(
            root(|x| x.exp() - 10.0, 0.0, 5.0, 0.01),
            (2.301215091833089, 8)
        );
        assert_eq!(root(|x| 1000.0 - 2.0 * x, -1e8, 1e8, 0.01), (500.0, 3));
    }

    #[test]
    fn brent_takes_scipys_path_on_harder_functions() {
        assert_eq!(root(|x| (x - 0.3).atan(), -1e3, 1e3, 1e-10), (0.3, 11));
        assert_eq!(
            root(|x| x.powi(9) - 0.5, 0.0, 2.0, 1e-12),
            (0.9258747122872903, 14)
        );
        assert_eq!(
            root(|x| x.ln() - 1.0, 0.1, 100.0, 1e-12),
            (std::f64::consts::E, 13)
        );
        assert_eq!(
            root(|x| x + (10.0 * x).sin(), -1.0, 2.0, 1e-12),
            (0.5679207796313859, 14)
        );
        let g = 1.003f64.powi(300);
        assert_eq!(
            root(|x| 624000.0 * g - x * (g - 1.0) / 0.003, -1e8, 1e8, 0.01),
            (3157.4569256305695, 4)
        );
        // a triple root at 1/3 is too flat to resolve to 1e-12 in 100 iterations
        let third = 1.0 / 3.0;
        let (r, n) = solve(|x| (x - third).powi(3), 0.0, 1.0, 1e-12);
        assert_eq!(
            (r.unwrap_err().message(), n),
            ("brentq did not converge", 102)
        );
    }

    #[test]
    fn brent_handles_step_functions_like_rounded_payments() {
        let steps = |x: f64| 500.0 - (x * 100.0).round() / 100.0 * 3.0;
        assert_eq!(root(steps, -1e8, 1e8, 0.01), (166.66666667163372, 4));
        let jump = |x: f64| if x < 0.3 { -1.0 } else { 1.0 };
        assert_eq!(root(jump, 0.0, 1.0, 1e-9), (0.2999999998137355, 32));
    }

    #[test]
    fn brent_returns_an_endpoint_that_is_a_root() {
        assert_eq!(root(|x| x - 1.0, 1.0, 5.0, 0.01), (1.0, 2));
        assert_eq!(root(|x| x - 5.0, 1.0, 5.0, 0.01), (5.0, 2));
    }

    #[test]
    fn brent_reports_bad_objectives() {
        let msg = |r: (Result<f64, Error>, usize)| r.0.unwrap_err().message().to_string();
        assert_eq!(
            msg(solve(
                |x| if x < 0.0 { f64::NAN } else { x },
                -1.0,
                1.0,
                0.01
            )),
            "objective returned NaN"
        );
        assert_eq!(
            msg(solve(
                |x| if x > 0.0 { f64::NAN } else { x },
                -1.0,
                1.0,
                0.01
            )),
            "objective returned NaN"
        );
        assert_eq!(
            msg(solve(
                |x| if x.abs() < 0.9 { f64::NAN } else { x },
                -1.0,
                1.0,
                0.01
            )),
            "objective returned NaN"
        );
        assert_eq!(
            msg(solve(|x| x * x + 1.0, -1.0, 1.0, 0.01)),
            "the position has the same sign at both ends of the search range"
        );
        let jump = |x: f64| if x < 0.3 { -1.0 } else { 1.0 };
        assert_eq!(
            msg(solve(jump, -1e300, 1e300, 0.0)),
            "brentq did not converge"
        );
    }

    /// Balance after paying `p`: `owed - p`, counting evaluations.
    fn cents(owed: Decimal, start: Decimal) -> (Decimal, Decimal, usize) {
        let mut n = 0;
        let (p, b) = smallest_repaying_cent(start, &mut |p| {
            n += 1;
            Ok(owed - p)
        })
        .unwrap();
        (p, b, n)
    }

    #[test]
    fn the_cent_search_steps_up_from_a_payment_that_does_not_repay() {
        assert_eq!(
            cents(dec!(100.005), dec!(99.98)),
            (dec!(100.01), dec!(-0.005), 4)
        );
        assert_eq!(
            cents(dec!(100.005), dec!(100.00)),
            (dec!(100.01), dec!(-0.005), 2)
        );
    }

    #[test]
    fn the_cent_search_steps_down_while_a_cent_less_still_repays() {
        assert_eq!(
            cents(dec!(100.005), dec!(100.03)),
            (dec!(100.01), dec!(-0.005), 4)
        );
        assert_eq!(
            cents(dec!(100.005), dec!(100.01)),
            (dec!(100.01), dec!(-0.005), 2)
        );
        // a balance of exactly zero repays
        assert_eq!(cents(dec!(100), dec!(100.02)), (dec!(100.00), dec!(0), 4));
        assert_eq!(cents(dec!(100), dec!(99.99)), (dec!(100.00), dec!(0), 2));
        assert_eq!(cents(dec!(100), dec!(100.00)), (dec!(100.00), dec!(0), 2));
    }

    #[test]
    fn the_cent_search_gives_up_and_passes_errors_on() {
        let never = smallest_repaying_cent(dec!(5), &mut |_| Ok(dec!(1)));
        assert_eq!(
            never.unwrap_err().message(),
            "the cent search found no answer within 10000 cents of 5"
        );
        let always = smallest_repaying_cent(dec!(5), &mut |_| Ok(dec!(-1)));
        assert_eq!(
            always.unwrap_err().message(),
            "the cent search found no answer within 10000 cents of 5"
        );
        let failing = smallest_repaying_cent(dec!(5), &mut |_| Err(Error::new("forecast failed")));
        assert_eq!(failing.unwrap_err().message(), "forecast failed");
    }
}
