//! Product configuration types, rate tables, transaction data and product validation.
use crate::error::Error;
use crate::extension::ExtensionSettings;
use business_calendar::{BusinessDayCalculation, EndType, Frequency};
use jiff::civil::Date;
use rust_decimal::Decimal;
use safe_expr::Type;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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

/// A position or transaction type index as stored in a transaction. Products are checked to have
/// at most `u16::MAX` of each, so the index always fits.
#[inline]
pub fn type_index(i: usize) -> u16 {
    u16::try_from(i).unwrap_or(u16::MAX)
}

/// One band of a tiered rate table: `rate` applies to amounts in `from..=to`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateTier {
    /// Lower bound of the band.
    pub from: Decimal,
    /// Upper bound of the band.
    pub to: Decimal,
    /// The rate (e.g. `0.0525` for 5.25 %).
    pub rate: Decimal,
}

/// A value-dated, tiered rate table, available to expressions as `accountType.<name>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateType {
    /// Name used in expressions.
    pub name: String,
    /// Tiers by the date they take effect; the latest set on or before a date applies.
    pub tiers: BTreeMap<Date, Vec<RateTier>>,
}

impl RateType {
    /// An empty rate table.
    #[must_use]
    pub fn new(name: &str) -> Self {
        Self {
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
    #[must_use]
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
                Error::InvalidParams(format!(
                    "no rate tiers for {value_date} in rate table {}",
                    self.name
                ))
            })
    }

    /// The rate for `amount` on `value_date`; zero for negative amounts below every tier.
    ///
    /// # Errors
    ///
    /// The rate table has no tiers on `value_date`.
    pub fn get_rate(&self, value_date: Date, amount: Decimal) -> Result<Decimal, Error> {
        match self
            .tiers_at(value_date)?
            .iter()
            .find(|t| t.from <= amount && amount <= t.to)
        {
            Some(t) => Ok(t.rate),
            None if amount < Decimal::ZERO => Ok(Decimal::ZERO),
            None => Err(Error::InvalidParams(format!(
                "no rate tier for amount {amount} on {value_date} in {}",
                self.name
            ))),
        }
    }

    /// The fee for the band `from..to`: each part of the band is charged at the rate of the tier
    /// it falls in. Nothing is charged above the last tier.
    ///
    /// # Errors
    ///
    /// The table has no tiers on or before `value_date`, or fee arithmetic overflows.
    pub fn get_fee(&self, value_date: Date, from: Decimal, to: Decimal) -> Result<Decimal, Error> {
        if to <= from {
            return Ok(Decimal::ZERO);
        }
        let mut processed = from;
        let mut fee = Decimal::ZERO;
        let overflow = || Error::Arithmetic("fee arithmetic overflow".into());
        for t in self.tiers_at(value_date)? {
            let start = processed.max(t.from);
            if start >= to {
                break;
            }
            if start < t.to {
                let end = to.min(t.to);
                let part = end.checked_sub(start).ok_or_else(overflow)?;
                let band_fee = part.checked_mul(t.rate).ok_or_else(overflow)?;
                fee = fee.checked_add(band_fee).ok_or_else(overflow)?;
                processed = end;
                if end == to {
                    break;
                }
            }
        }
        Ok(fee)
    }

    /// Monthly tiered fee for `users`, spread over the days of the month.
    ///
    /// # Errors
    ///
    /// As [`get_fee`](Self::get_fee).
    pub fn get_daily_fee(&self, users: Decimal, value_date: Date) -> Result<Decimal, Error> {
        let monthly = self.get_fee(value_date, Decimal::ZERO, users)?;
        Ok(monthly / Decimal::from(value_date.days_in_month()))
    }
}

/// A named boolean rule with a rejection reason.
///
/// It is a transaction type's validation (checked before the posting, with `transaction.amount`
/// and `value_date`) or a product constraint (checked on the account after an external posting
/// and its triggers).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    /// Reported as the rule that failed.
    pub name: String,
    /// A safe-expr expression giving a boolean.
    pub expression: String,
    /// The rejection reason when it is false.
    pub reason: String,
}

/// Reads validations. They always apply, so a condition on one is refused and not ignored.
fn validations<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Vec<Rule>, D::Error> {
    #[derive(Deserialize)]
    struct AsWritten {
        name: String,
        expression: String,
        reason: String,
        #[serde(default)]
        active_when: Option<serde::de::IgnoredAny>,
    }
    let rules = Vec::<AsWritten>::deserialize(from)?;
    let rules = rules.into_iter().map(|rule| {
        if rule.active_when.is_some() {
            return Err(serde::de::Error::custom(format!(
                "validation '{}' cannot have 'active_when': give its transaction type two forms",
                rule.name
            )));
        }
        Ok(Rule {
            name: rule.name,
            expression: rule.expression,
            reason: rule.reason,
        })
    });
    rules.collect()
}

/// A kind of transaction and the positions it moves.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a separate field of the product's JSON"
)]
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
    /// The product does not have this type: nothing can post it. It is there only to keep its place, because
    /// stored postings name their type by it. See [`AccountTypeDefinition`](crate::AccountTypeDefinition).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inactive: bool,
    /// Checked before an external posting of this type; a false rule rejects it.
    #[serde(default, deserialize_with = "validations")]
    pub validations: Vec<Rule>,
}

impl TransactionType {
    /// A transaction type with no position rules or validations yet.
    #[must_use]
    pub fn new(name: &str, maximum_precision: bool) -> Self {
        Self {
            name: name.into(),
            maximum_precision,
            ..Default::default()
        }
    }
    /// Mark the type frozen.
    pub const fn frozen(&mut self) -> &mut Self {
        self.frozen = true;
        self
    }
    /// Mark the type internal.
    pub const fn internal(&mut self) -> &mut Self {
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleType {
    /// Name used by scheduled transactions and the instalment.
    pub name: String,
    /// Unit of the interval.
    pub frequency: Frequency,
    /// How the schedule ends.
    pub end_type: EndType,
    /// Business-day adjustment convention.
    #[serde(default)]
    pub business_day_adjustment: BusinessDayCalculation,
    /// Calendar names used when adjusting dates. Empty inherits account or runtime default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calendar_names: Vec<String>,
    /// Interval, e.g. `"1"`.
    pub interval_expression: String,
    /// First date, e.g. `"account.start_date + months(1)"`.
    pub start_date_expression: String,
    /// Day of the month, 1 to 31, that [`Frequency::Monthly`] dates fall on, e.g.
    /// `"day(account.start_date)"`: the last day of a shorter month, so `"31"` is always the month
    /// end. Without it they fall on the first date's own day.
    pub day_of_month_expression: Option<String>,
    /// Last date, for [`EndType::EndDate`].
    pub end_date_expression: Option<String>,
    /// Number of repeats, for [`EndType::EndRepeats`].
    pub number_of_repeats_expression: Option<String>,
}

impl Default for ScheduleType {
    fn default() -> Self {
        Self {
            name: String::new(),
            frequency: Frequency::Daily,
            end_type: EndType::NoEnd,
            business_day_adjustment: BusinessDayCalculation::AnyDay,
            calendar_names: Vec::new(),
            interval_expression: String::new(),
            start_date_expression: String::new(),
            day_of_month_expression: None,
            end_date_expression: None,
            number_of_repeats_expression: None,
        }
    }
}

impl ScheduleType {
    /// A schedule with interval and start-date expressions.
    #[must_use]
    pub fn new(
        name: &str,
        frequency: Frequency,
        end_type: EndType,
        interval: &str,
        start: &str,
    ) -> Self {
        Self {
            name: name.into(),
            frequency,
            end_type,
            business_day_adjustment: BusinessDayCalculation::AnyDay,
            calendar_names: Vec::new(),
            interval_expression: interval.into(),
            start_date_expression: start.into(),
            day_of_month_expression: None,
            end_date_expression: None,
            number_of_repeats_expression: None,
        }
    }
    /// Set the business-day adjustment convention.
    #[must_use]
    pub const fn with_adjustment(mut self, adjustment: BusinessDayCalculation) -> Self {
        self.business_day_adjustment = adjustment;
        self
    }
    /// Select calendars for joint business-day adjustment (replaces any prior selection).
    #[must_use]
    pub fn with_calendars<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.calendar_names = names.into_iter().map(Into::into).collect();
        self
    }
    /// Set the day-of-month expression, for [`Frequency::Monthly`].
    #[must_use]
    pub fn with_day_of_month(mut self, expression: &str) -> Self {
        self.day_of_month_expression = Some(expression.into());
        self
    }
    /// Set the end-date expression.
    #[must_use]
    pub fn with_end_date(mut self, expression: &str) -> Self {
        self.end_date_expression = Some(expression.into());
        self
    }
    /// Set the number-of-repeats expression.
    #[must_use]
    pub fn with_repeats(mut self, expression: &str) -> Self {
        self.number_of_repeats_expression = Some(expression.into());
        self
    }

    /// Refuse a day of month on a schedule that is not monthly.
    pub(crate) fn check_day_of_month(&self) -> Result<(), String> {
        if self.day_of_month_expression.is_some() && self.frequency != Frequency::Monthly {
            return Err(format!(
                "schedule '{}' has a day of month, which only a monthly schedule can have",
                self.name
            ));
        }
        Ok(())
    }

    /// The schedule's expressions, each with the type it must give.
    pub(crate) fn expressions(&self) -> impl Iterator<Item = (&str, Type)> {
        [
            (Some(&self.interval_expression), Type::Number),
            (Some(&self.start_date_expression), Type::Date),
            (self.day_of_month_expression.as_ref(), Type::Number),
            (self.end_date_expression.as_ref(), Type::Date),
            (self.number_of_repeats_expression.as_ref(), Type::Number),
        ]
        .into_iter()
        .filter_map(|(source, needs)| Some((source?.as_str(), needs)))
    }
}

/// One use of an expression in a product.
pub struct FormulaUse<'a> {
    pub(crate) source: &'a str,
    /// The type the expression must give.
    pub(crate) needs: Type,
    /// What uses it, e.g. `scheduled transaction`, and that thing's name.
    pub(crate) kind: &'static str,
    pub(crate) name: &'a str,
}

/// A transaction posted on every date of a schedule, with an amount from an expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalmentType {
    /// When in the day it is posted.
    pub timing: Timing,
    /// The schedule of payment dates.
    pub schedule: String,
    /// The transaction type posted.
    pub transaction_type: String,
    /// What must reach zero: a position (e.g. `principal`) or a named formula that gives a number
    /// (e.g. `total_due`). It must not grow as the payment grows. For `adjust_last_payment` it must
    /// also fall by exactly what is added to the last payment, below zero too: `principal * 0.95`
    /// or `max(principal, 0)` do not.
    pub solve_for_zero: String,
    /// The account date by which it must reach zero (e.g. `end_date`).
    pub solve_for_date: String,
}

/// A formula with a name, read by other formulas as `account.<name>`.
///
/// It is evaluated each time it is read, on the account as it is then: it is never stored.
/// `value_date` is that of the formula reading it. It cannot read `transaction`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedFormula {
    /// Unique among the product's positions, properties, dates and named formulas.
    pub name: String,
    /// The formula, e.g. `"account.principal_due + account.interest_due"`.
    pub expression: String,
}

/// A product configuration: pure data, serialisable with serde (e.g. JSON).
///
/// Turn it into an [`AccountTypeRuntime`](crate::AccountTypeRuntime) to open and forecast accounts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountType {
    /// Product name.
    pub name: String,
    /// Position names (balances), e.g. `principal`, `accrued`.
    pub positions: Vec<String>,
    /// Numeric property names, supplied per account (scalar or value-dated).
    pub properties: Vec<String>,
    /// Date names, supplied per account (e.g. `end_date`).
    pub dates: Vec<String>,
    /// Formulas that others read as `account.<name>`.
    #[serde(default)]
    pub named_formulas: Vec<NamedFormula>,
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
    /// Earlier product versions whose states this version loads within the current persistence format.
    #[serde(default)]
    pub compatible_versions: Vec<u32>,
    /// How far before the business date `post_back_valued` may go, in days.
    #[serde(default)]
    pub max_back_value_days: u32,
    /// Checked after every external posting and its triggers; a false rule rejects the posting.
    #[serde(default)]
    pub constraints: Vec<Rule>,
    /// Extensions by name, with their configuration; see [`Extension`](crate::Extension).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, ExtensionSettings>,
    /// The names of the extensions in the order in which they run. A product with more than one must
    /// give it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extension_order: Vec<String>,
}

pub fn index_of(names: &[String], name: &str, what: &str) -> Result<usize, Error> {
    names
        .iter()
        .position(|n| n == name)
        .ok_or_else(|| Error::InvalidParams(format!("unknown {what} '{name}'")))
}

pub fn product_index_of(names: &[String], name: &str, what: &str) -> Result<usize, Error> {
    names
        .iter()
        .position(|n| n == name)
        .ok_or_else(|| Error::InvalidProduct(format!("unknown {what} '{name}'")))
}

/// Builder methods.
impl AccountType {
    /// An empty product.
    #[must_use]
    pub fn new(name: &str) -> Self {
        Self {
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
    /// Add a named formula: other formulas read it as `account.<name>`, and the instalment can be
    /// solved for it.
    pub fn add_named_formula(&mut self, name: &str, expression: &str) {
        self.named_formulas.push(NamedFormula {
            name: name.into(),
            expression: expression.into(),
        });
    }
    /// Add a transaction type and return it for `credit`/`debit`/`set` rules.
    pub fn add_transaction_type(
        &mut self,
        name: &str,
        maximum_precision: bool,
    ) -> &mut TransactionType {
        self.transaction_types
            .push(TransactionType::new(name, maximum_precision));
        let last = self.transaction_types.len() - 1;
        &mut self.transaction_types[last]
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
        let last = self.rates.len() - 1;
        &mut self.rates[last]
    }
    /// Add a triggered transaction with a name unique among triggered transactions.
    ///
    /// Triggers on the same transaction type run one after another in the order they were added.
    /// Each runs after everything the ones before it posted and triggered, and its formula sees the
    /// balances they left. An account rule that replaces a trigger keeps its place, and triggers
    /// that rules add run after the product's, in the order the rules were attached.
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

    /// Every expression in the product except the [named formulas](Self::named_formulas). Each
    /// has an id in [`Expressions`](crate::Expressions).
    #[must_use]
    pub fn expressions(&self) -> Vec<&str> {
        self.formula_uses().into_iter().map(|u| u.source).collect()
    }

    /// [`expressions`](Self::expressions), with where each is used and the type it must give.
    pub(crate) fn formula_uses(&self) -> Vec<FormulaUse<'_>> {
        let mut v = Vec::new();
        for s in &self.schedule_types {
            v.extend(s.expressions().map(|(source, needs)| FormulaUse {
                source,
                needs,
                kind: "schedule",
                name: &s.name,
            }));
        }
        v.extend(self.scheduled_transactions.iter().map(|s| FormulaUse {
            source: &s.amount_expression,
            needs: Type::Number,
            kind: "scheduled transaction",
            name: &s.name,
        }));
        v.extend(self.triggered_transactions.iter().map(|t| FormulaUse {
            source: &t.amount_expression,
            needs: Type::Number,
            kind: "triggered transaction",
            name: &t.name,
        }));
        for t in &self.transaction_types {
            v.extend(t.validations.iter().map(|r| FormulaUse {
                source: &r.expression,
                needs: Type::Bool,
                kind: "a validation of transaction type",
                name: &t.name,
            }));
        }
        v.extend(self.constraints.iter().map(|r| FormulaUse {
            source: &r.expression,
            needs: Type::Bool,
            kind: "constraint",
            name: &r.name,
        }));
        v
    }
    /// The name of the transaction type at `index`, e.g. of a posted [`Transaction`].
    #[must_use]
    pub fn transaction_type_name(&self, index: u16) -> Option<&str> {
        self.transaction_types
            .get(usize::from(index))
            .map(|t| t.name.as_str())
    }

    pub(crate) fn transaction_type(&self, name: &str) -> Result<usize, Error> {
        self.transaction_types
            .iter()
            .position(|t| t.name == name)
            .ok_or_else(|| Error::InvalidParams(format!("unknown transaction type '{name}'")))
    }
    /// The index of a type that something posts: the product must have it.
    pub(crate) fn postable(&self, name: &str) -> Result<usize, Error> {
        let index = self.transaction_type(name)?;
        if self.transaction_types[index].inactive {
            return Err(Error::InvalidParams(format!(
                "the product does not have transaction type '{name}': it is inactive"
            )));
        }
        Ok(index)
    }
    pub(crate) fn product_transaction_type(&self, name: &str) -> Result<usize, Error> {
        self.transaction_types
            .iter()
            .position(|t| t.name == name)
            .ok_or_else(|| Error::InvalidProduct(format!("unknown transaction type '{name}'")))
    }
    pub(crate) fn schedule_type(&self, name: &str) -> Result<usize, Error> {
        self.schedule_types
            .iter()
            .position(|t| t.name == name)
            .ok_or_else(|| Error::InvalidParams(format!("unknown schedule '{name}'")))
    }
    pub(crate) fn product_schedule_type(&self, name: &str) -> Result<usize, Error> {
        self.schedule_types
            .iter()
            .position(|t| t.name == name)
            .ok_or_else(|| Error::InvalidProduct(format!("unknown schedule '{name}'")))
    }
}

/// A posted transaction.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transaction {
    /// The day from which the posting counts.
    pub value_date: Date,
    /// The day on which the posting was booked. The engine sets it and never changes it.
    ///
    /// A posting made while its value date is processed, on a live account or in a forecast, has
    /// that date. On a live account the later business date is the action date of a back-valued posting,
    /// of what it triggers, and of every adjustment and reversal. So it is never before the value
    /// date, and never goes back from one `sequence` to the next.
    pub action_date: Date,
    /// Index into [`AccountType::transaction_types`]; see [`AccountType::transaction_type_name`].
    pub transaction_type: u16,
    /// Amount as posted: rounded to the cent unless the type keeps maximum precision.
    #[serde(with = "crate::text")]
    pub amount: Decimal,
    /// Posted by the engine (schedule, trigger, instalment, adjustment) rather than supplied
    /// externally.
    pub system_generated: bool,
    /// Position in the account's posting order (live accounts; 0 in forecasts).
    #[serde(default)]
    pub sequence: u64,
    /// The sequence of the posting that triggered it; for an adjustment, that of the back-dated
    /// posting or of the first reversal.
    #[serde(default)]
    pub parent: Option<u64>,
    /// An adjustment posting from back-valuation, or a reversal from
    /// [`reverse`](crate::AccountTypeRuntime::reverse).
    #[serde(default)]
    pub adjustment: bool,
    /// On a reversal, the sequence of the posting it takes out. A later re-run leaves out both.
    #[serde(default)]
    pub reverses: Option<u64>,
    /// Each position the posting changed, by index, with its value right after it (live accounts).
    #[serde(default, with = "crate::text")]
    pub positions_after: Vec<(u16, Decimal)>,
}

/// A transaction supplied from outside the product rules (deposit, withdrawal, ...).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalTransaction {
    /// Transaction type name.
    pub transaction_type: String,
    /// Amount.
    #[serde(with = "crate::text")]
    pub amount: Decimal,
    /// Value date.
    pub value_date: Date,
    /// What the product's [extensions](crate::Extension) need to know besides the amount, such as
    /// which invoice it is for. The engine does not read it. On a live account
    /// [`take_details`](crate::AccountTypeRuntime::take_details) returns it, to be stored with the
    /// postings. `null` is the same as none.
    #[serde(default, with = "crate::text")]
    pub detail: Option<Box<serde_json::Value>>,
}

/// The [details](ExternalTransaction::detail) of a live account's external postings, by their
/// [`sequence`](Transaction::sequence).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Details(#[serde(with = "crate::text")] pub BTreeMap<u64, serde_json::Value>);

impl Details {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

static NO_DETAILS: Details = Details(BTreeMap::new());

/// The stored postings that a live account needs to run days again, exactly as
/// [`take_postings`](crate::AccountTypeRuntime::take_postings) returned them.
///
/// A list of postings converts to it. If some of them came with a detail, it also takes what
/// [`take_details`](crate::AccountTypeRuntime::take_details) returned: all of it, or at least the
/// details of these postings.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct PostingHistory<'a> {
    /// The postings.
    pub postings: &'a [Transaction],
    /// The details.
    pub details: &'a Details,
}

impl<'a> PostingHistory<'a> {
    /// Stored postings with their stored details.
    #[must_use]
    pub const fn new(postings: &'a [Transaction], details: &'a Details) -> Self {
        Self { postings, details }
    }
}

impl ExternalTransaction {
    /// A transaction without a [`detail`](Self::detail).
    #[must_use]
    pub fn new(transaction_type: &str, amount: Decimal, value_date: Date) -> Self {
        Self {
            transaction_type: transaction_type.into(),
            amount,
            value_date,
            detail: None,
        }
    }

    /// The same with a [`detail`](Self::detail) for the extensions.
    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<serde_json::Value>) -> Self {
        self.detail = Some(detail.into()).filter(|d| !d.is_null()).map(Box::new);
        self
    }

    /// The detail, if it says something.
    pub(crate) fn given_detail(&self) -> Option<&serde_json::Value> {
        self.detail.as_deref().filter(|d| !d.is_null())
    }
}

impl<'a> From<&'a [Transaction]> for PostingHistory<'a> {
    fn from(postings: &'a [Transaction]) -> Self {
        let details = &NO_DETAILS;
        Self { postings, details }
    }
}

impl<'a> From<&'a Vec<Transaction>> for PostingHistory<'a> {
    fn from(postings: &'a Vec<Transaction>) -> Self {
        postings.as_slice().into()
    }
}

impl<'a, const N: usize> From<&'a [Transaction; N]> for PostingHistory<'a> {
    fn from(postings: &'a [Transaction; N]) -> Self {
        postings.as_slice().into()
    }
}

// ---- product validation ---------------------------------------------------------

/// Whether a formula can have `name` after `account.`.
pub fn can_be_read(name: &str) -> bool {
    let letter = |c: char| c.is_ascii_alphabetic() || c == '_';
    let mut chars = name.chars();
    chars.next().is_some_and(letter) && chars.all(|c| letter(c) || c.is_ascii_digit())
}

/// Nothing in the product posts a type that it does not have.
pub fn check_posts(p: &AccountType) -> Result<(), Error> {
    let scheduled = p.scheduled_transactions.iter();
    let scheduled = scheduled.map(|s| (&s.name, &s.transaction_type));
    let triggered = p.triggered_transactions.iter();
    let triggered = triggered.map(|t| (&t.name, &t.generated));
    let instalment = p.instalment.iter();
    let instalment = instalment.map(|i| (&i.transaction_type, &i.transaction_type));
    for (name, posts) in scheduled.chain(triggered).chain(instalment) {
        let mut types = p.transaction_types.iter();
        if types.any(|t| t.name == *posts && t.inactive) {
            return Err(Error::InvalidProduct(format!(
                "'{name}' posts '{posts}', which is not active in this product"
            )));
        }
    }
    Ok(())
}

/// Require unique names within each kind of product item and check index limits.
pub fn check_names(p: &AccountType) -> Result<(), Error> {
    fn unique<'a>(kind: &str, names: impl Iterator<Item = &'a str>) -> Result<(), Error> {
        let mut seen = std::collections::HashSet::new();
        for name in names {
            if !seen.insert(name) {
                return Err(Error::InvalidProduct(format!(
                    "two {kind} are named '{name}'"
                )));
            }
        }
        Ok(())
    }

    if p.positions.len() > usize::from(u16::MAX) {
        return Err(Error::InvalidProduct(format!(
            "product has {} positions, at most {} are supported",
            p.positions.len(),
            u16::MAX
        )));
    }
    if p.transaction_types.len() > usize::from(u16::MAX) {
        return Err(Error::InvalidProduct(format!(
            "product has {} transaction types, at most {} are supported",
            p.transaction_types.len(),
            u16::MAX
        )));
    }
    let kinds = [
        ("position", &p.positions),
        ("property", &p.properties),
        ("date", &p.dates),
    ];
    let reserved = |kind: &str| {
        Err(Error::InvalidProduct(format!(
            "{kind} name 'start_date' is reserved for the account's opening date"
        )))
    };
    for (kind, names) in kinds {
        if names.iter().any(|n| n == "start_date") {
            return reserved(kind);
        }
    }
    unique("positions", p.positions.iter().map(String::as_str))?;
    unique("properties", p.properties.iter().map(String::as_str))?;
    unique("dates", p.dates.iter().map(String::as_str))?;
    unique(
        "named formulas",
        p.named_formulas.iter().map(|f| f.name.as_str()),
    )?;
    for f in &p.named_formulas {
        if f.name == "start_date" {
            return reserved("named formula");
        }
        if !can_be_read(&f.name) {
            return Err(Error::InvalidProduct(format!(
                "named formula name '{}' cannot be read in a formula: use letters, digits and _, \
                 not starting with a digit",
                f.name
            )));
        }
        for (kind, names) in kinds {
            if names.contains(&f.name) {
                return Err(Error::InvalidProduct(format!(
                    "named formula '{}' has the same name as a {kind}",
                    f.name
                )));
            }
        }
    }
    unique(
        "transaction types",
        p.transaction_types.iter().map(|t| t.name.as_str()),
    )?;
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
pub fn check_trigger_cycles(p: &AccountType) -> Result<(), Error> {
    fn visit<'a>(p: &'a AccountType, t: &'a str, path: &mut Vec<&'a str>) -> Result<(), Error> {
        if let Some(i) = path.iter().position(|x| *x == t) {
            let mut cycle = path[i..].to_vec();
            cycle.push(t);
            return Err(Error::InvalidProduct(format!(
                "triggered transactions form a cycle: {}",
                cycle.join(" -> ")
            )));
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
/// re-run re-posts the stored postings of a day once per scheduled entry); a frozen type that the
/// instalment posts is scheduled, if at all, only at the instalment's timing (a re-run re-posts a
/// day's stored postings of the type in each phase that posts it, so two phases would post them
/// twice); a frozen type triggers and is triggered only by frozen types; an internal type triggers
/// only internal types.
pub fn check_kinds(p: &AccountType) -> Result<(), Error> {
    for t in &p.transaction_types {
        if t.frozen && t.internal {
            return Err(Error::InvalidProduct(format!(
                "transaction type '{}' cannot be both frozen and internal",
                t.name
            )));
        }
    }
    for t in p.transaction_types.iter().filter(|t| t.frozen) {
        let n = p
            .scheduled_transactions
            .iter()
            .filter(|s| s.transaction_type == t.name)
            .count();
        if n > 1 {
            return Err(Error::InvalidProduct(format!(
                "frozen type '{}' is scheduled {n} times; a frozen type may be scheduled at most once",
                t.name
            )));
        }
        let Some(inst) = p
            .instalment
            .as_ref()
            .filter(|i| i.transaction_type == t.name)
        else {
            continue;
        };
        if let Some(s) = p
            .scheduled_transactions
            .iter()
            .filter(|s| s.transaction_type == t.name)
            .find(|s| s.timing != inst.timing)
        {
            return Err(Error::InvalidProduct(format!(
                "frozen type '{}' is posted by scheduled transaction '{}' at {:?} and by the \
                 instalment at {:?}; a frozen type shared with the instalment must use the \
                 instalment's timing",
                t.name, s.name, s.timing, inst.timing
            )));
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
            return Err(Error::InvalidProduct(format!(
                "frozen type '{}' may trigger only frozen types; it triggers '{}'",
                g.trigger, g.generated
            )));
        }
        if gf && !tf {
            return Err(Error::InvalidProduct(format!(
                "frozen type '{}' may be triggered only by frozen types; '{}' triggers it",
                g.generated, g.trigger
            )));
        }
        if ti && !gi {
            return Err(Error::InvalidProduct(format!(
                "internal type '{}' may trigger only internal types; it triggers '{}'",
                g.trigger, g.generated
            )));
        }
    }
    Ok(())
}
