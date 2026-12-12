//! Compact account state for storage (E16).
use crate::engine::{Account, AccountType, BusinessDayAdjustment, EndType, Frequency, Timing, err};
use crate::plan::Plan;
use crate::rules::{AccountRule, RuleAction, RuleBody, RuleKind};
use crate::schedule::Schedule;
use jiff::civil::Date;
use rust_decimal::Decimal;
use safe_expr::Error;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// What a live account stores between calls: no posting history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountState {
    /// Product name.
    pub product: String,
    /// Product version it was saved under.
    pub version: u32,
    /// The product's [`shape_hash`](AccountType::shape_hash) when it was saved.
    pub shape: u64,
    /// Start date.
    pub start_date: Date,
    /// Open day.
    pub open_day: Date,
    /// Sequence of the next returned posting.
    pub next_sequence: u64,
    /// Position balances.
    pub positions: Vec<Decimal>,
    /// Scalar property values.
    pub properties: Vec<Decimal>,
    /// Value-dated property series.
    pub dated_properties: Vec<Option<BTreeMap<Date, Decimal>>>,
    /// Date values.
    pub dates: Vec<Date>,
    /// Value-dated date series, by date index.
    #[serde(default)]
    pub dated_dates: Vec<Option<BTreeMap<Date, Date>>>,
    /// Account rule versions, in attach order.
    #[serde(default)]
    pub rules: Vec<AccountRule>,
    /// Schedule definitions.
    pub schedules: Vec<Schedule>,
    /// Whether each schedule was supplied at open, by schedule index.
    #[serde(default)]
    pub supplied_schedules: Vec<bool>,
    /// Positions before start-of-day, for the open day and up to `max_back_value_days` before it.
    pub snapshots: Vec<(Date, Vec<Decimal>)>,
}

/// FNV-1a, 64 bit: stable across Rust releases, unlike `DefaultHasher`.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn byte(&mut self, b: u8) {
        self.0 ^= u64::from(b);
        self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
    }
    fn str(&mut self, s: &str) {
        for b in s.bytes() {
            self.byte(b);
        }
        self.byte(0xff);
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.byte(byte);
        }
    }

    fn len(&mut self, len: usize) {
        self.bytes(&(len as u64).to_le_bytes());
    }

    fn option<T>(&mut self, value: Option<T>, encode: impl FnOnce(&mut Self, T)) {
        self.byte(u8::from(value.is_some()));
        if let Some(value) = value {
            encode(self, value);
        }
    }

    fn date(&mut self, date: Date) {
        self.bytes(&date.year().to_le_bytes());
        self.bytes(&date.month().to_le_bytes());
        self.bytes(&date.day().to_le_bytes());
    }

    fn decimal(&mut self, value: Decimal) {
        self.str(&value.normalize().to_string());
    }

    fn dated<T: Copy>(&mut self, slots: &[Option<BTreeMap<Date, T>>], encode: fn(&mut Self, T)) {
        self.len(slots.len());
        for slot in slots {
            self.option(slot.as_ref(), |h, values| {
                h.len(values.len());
                for (&date, &value) in values {
                    h.date(date);
                    encode(h, value);
                }
            });
        }
    }

    fn schedule_kind(
        &mut self,
        frequency: Frequency,
        end: EndType,
        adjustment: BusinessDayAdjustment,
    ) {
        self.byte(match frequency {
            Frequency::Daily => 0,
            Frequency::Monthly => 1,
            Frequency::MonthEnd => 2,
        });
        self.byte(match end {
            EndType::NoEnd => 0,
            EndType::EndDate => 1,
            EndType::EndRepeats => 2,
        });
        self.byte(match adjustment {
            BusinessDayAdjustment::NoAdjustment => 0,
            BusinessDayAdjustment::NextWorkingDay => 1,
            BusinessDayAdjustment::PreviousWorkingDay => 2,
            BusinessDayAdjustment::ClosestWorkingDay => 3,
        });
    }

    fn schedule(&mut self, schedule: &Schedule) {
        self.schedule_kind(schedule.frequency, schedule.end_type, schedule.adjustment);
        self.date(schedule.start_date);
        self.bytes(&schedule.interval.to_le_bytes());
        self.option(schedule.end_date, Self::date);
        self.bytes(&schedule.number_of_repeats.to_le_bytes());
        for dates in [&schedule.include_dates, &schedule.exclude_dates] {
            self.len(dates.len());
            for &date in dates {
                self.date(date);
            }
        }
    }

    fn rule(&mut self, rule: &AccountRule) {
        self.str(&rule.id);
        self.date(rule.effective_from);
        self.option(rule.effective_to, Self::date);
        self.byte(match rule.action {
            RuleAction::Add(_) => 0,
            RuleAction::Replace(_) => 1,
            RuleAction::Suppress { .. } => 2,
        });
        self.byte(match rule.kind() {
            RuleKind::Schedule => 0,
            RuleKind::ScheduledTransaction => 1,
            RuleKind::Trigger => 2,
            RuleKind::Rate => 3,
        });
        self.str(rule.name());
        match rule.body() {
            Some(RuleBody::Schedule {
                definition,
                evaluated,
            }) => {
                self.schedule_kind(
                    definition.frequency,
                    definition.end_type,
                    definition.business_day_adjustment,
                );
                self.str(&definition.interval_expression);
                self.str(&definition.start_date_expression);
                self.option(definition.end_date_expression.as_deref(), Self::str);
                self.option(
                    definition.number_of_repeats_expression.as_deref(),
                    Self::str,
                );
                self.option(evaluated.as_ref(), Self::schedule);
            }
            Some(RuleBody::ScheduledTransaction(tx)) => {
                self.str(&tx.schedule);
                self.byte(match tx.timing {
                    Timing::StartOfDay => 0,
                    Timing::EndOfDay => 1,
                });
                self.str(&tx.transaction_type);
                self.str(&tx.amount_expression);
            }
            Some(RuleBody::Trigger(tx)) => {
                self.str(&tx.trigger);
                self.str(&tx.generated);
                self.str(&tx.amount_expression);
            }
            Some(RuleBody::Rate { tiers, .. }) => {
                self.len(tiers.len());
                for tier in tiers {
                    self.decimal(tier.from);
                    self.decimal(tier.to);
                    self.decimal(tier.rate);
                }
            }
            None => {}
        }
    }
}

// The order and tags define the persisted encoding. Slot order encodes property and date
// indexes; BTreeMap entries are in date order. Rule audit timestamps are excluded.
pub(crate) fn terms_hash(acc: &Account) -> u64 {
    let mut h = Fnv::new();
    h.len(acc.rules.len());
    for rule in &acc.rules {
        h.rule(rule);
    }
    h.dated(&acc.dated_dates, Fnv::date);
    h.len(acc.properties.len());
    for &value in &acc.properties {
        h.decimal(value);
    }
    h.dated(&acc.dated_properties, Fnv::decimal);
    h.0.max(1)
}

impl AccountType {
    /// A hash of the product's shape: the names and order of positions, properties, dates,
    /// schedules and transaction types, and which types are frozen or internal. A saved
    /// [`AccountState`] loads only into a product with the same shape (or one that declares the
    /// state's version compatible).
    pub fn shape_hash(&self) -> u64 {
        let mut h = Fnv::new();
        for (tag, names) in [
            ("positions", &self.positions),
            ("properties", &self.properties),
            ("dates", &self.dates),
        ] {
            h.str(tag);
            for n in names {
                h.str(n);
            }
        }
        h.str("schedules");
        for s in &self.schedule_types {
            h.str(&s.name);
        }
        h.str("transaction_types");
        for t in &self.transaction_types {
            h.str(&t.name);
            if t.frozen || t.internal {
                h.byte(u8::from(t.frozen) | (u8::from(t.internal) << 1));
            }
        }
        h.0
    }
}

pub(crate) fn save(p: &AccountType, acc: &Account) -> Result<AccountState, Error> {
    let open_day = crate::live::open_day(acc)?;
    if !acc.transactions.is_empty() {
        return err("take the untaken postings before saving the state");
    }
    Ok(AccountState {
        product: p.name.clone(),
        version: p.version,
        shape: p.shape_hash(),
        start_date: acc.start_date,
        open_day,
        next_sequence: acc.next_sequence,
        positions: acc.positions.clone(),
        properties: acc.properties.clone(),
        dated_properties: acc.dated_properties.clone(),
        dates: acc.dates.clone(),
        dated_dates: acc.dated_dates.clone(),
        rules: acc.rules.clone(),
        schedules: acc.schedules.clone(),
        supplied_schedules: acc.supplied_schedules.clone(),
        snapshots: acc.snapshots.clone(),
    })
}

pub(crate) fn load(p: &AccountType, plan: Arc<Plan>, s: AccountState) -> Result<Account, Error> {
    if p.instalment.is_some() {
        return err("live accounts do not support instalments");
    }
    if s.product != p.name {
        return err(format!(
            "state belongs to product '{}', not '{}'",
            s.product, p.name
        ));
    }
    if !p.compatible_versions.contains(&s.version) {
        if s.version != p.version {
            return err(format!(
                "state was saved under version {} of product '{}'; version {} does not declare it compatible",
                s.version, p.name, p.version
            ));
        }
        if s.shape != p.shape_hash() {
            return err(format!(
                "state's product shape differs from product '{}' version {}",
                p.name, p.version
            ));
        }
    }
    let lengths = [
        (s.positions.len(), p.positions.len(), "positions"),
        (s.properties.len(), p.properties.len(), "properties"),
        (
            s.dated_properties.len(),
            p.properties.len(),
            "value-dated property slots",
        ),
        (s.dates.len(), p.dates.len(), "dates"),
        (s.schedules.len(), p.schedule_types.len(), "schedules"),
    ];
    if let Some((has, wants, what)) = lengths.into_iter().find(|(a, b, _)| a != b) {
        return err(format!(
            "state has {has} {what} but product '{}' has {wants}",
            p.name
        ));
    }
    if let Some((d, _)) = s
        .snapshots
        .iter()
        .find(|(_, v)| v.len() != p.positions.len())
    {
        return err(format!(
            "state's snapshot for {d} has the wrong number of positions"
        ));
    }
    if s.open_day < s.start_date {
        return err(format!(
            "state's open day {} is before its start date {}",
            s.open_day, s.start_date
        ));
    }
    Ok(Account::live(p, plan, s))
}
