//! Compact account state for storage (E16).
use crate::account::{AccountCore, Instalment, LiveAccount};
use crate::calendars::adjustment_tag;
use crate::error::Error;
use crate::extension::ExtensionStates;
use crate::issued::IssuedPostings;
use crate::model::{AccountType, Timing};
use crate::plan::Plan;
use crate::rules::{AccountRule, RuleAction, RuleBody, RuleKind};
use business_calendar::Schedule;
use business_calendar::{BusinessDayCalculation, EndType, Frequency};
use jiff::civil::Date;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// What a live account stores between calls: no posting history.
///
/// It can be stored as JSON and in binary formats that do not describe themselves, such as
/// `postcard`. So can [`Transaction`](crate::Transaction), [`Details`](crate::Details) and
/// [`Pending`](crate::Pending). A product and a [`LiveAccount`](crate::LiveAccount) need JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountState {
    /// Product name.
    pub product: String,
    /// Product version it was saved under.
    pub version: u32,
    /// The product's [`shape_hash`](AccountType::shape_hash) when it was saved.
    pub shape: u64,
    /// Start date.
    pub start_date: Date,
    /// Business date: the day the saved balances belong to.
    ///
    /// To bring an account that is behind up to date, load it with this date as it was saved, then
    /// [`advance`](crate::AccountTypeRuntime::advance) it, which runs each day-end. Setting a later
    /// date here instead skips those day-ends without an error: their interest and instalments are
    /// missing until a re-run from a day before them books these as adjustments.
    pub business_date: Date,
    /// Sequence of the next returned posting.
    pub next_sequence: u64,
    /// Position balances.
    #[serde(with = "crate::text")]
    pub positions: Vec<Decimal>,
    /// Scalar property values.
    #[serde(with = "crate::text")]
    pub properties: Vec<Decimal>,
    /// Value-dated property series.
    #[serde(with = "crate::text")]
    pub dated_properties: Vec<Option<BTreeMap<Date, Decimal>>>,
    /// Date values.
    pub dates: Vec<Date>,
    /// Value-dated date series, by date index.
    pub dated_dates: Vec<Option<BTreeMap<Date, Date>>>,
    /// Account rule versions, in attach order.
    #[serde(with = "crate::text")]
    pub rules: Vec<AccountRule>,
    /// Schedule definitions.
    #[serde(with = "crate::text")]
    pub schedules: Vec<Schedule>,
    /// Whether each schedule was supplied at open, by schedule index.
    pub supplied_schedules: Vec<bool>,
    /// Account-level calendar selection.
    #[serde(default)]
    pub calendar_names: Vec<String>,
    /// Fingerprint of resolved calendar bindings.
    #[serde(default)]
    pub calendar_hash: Option<u64>,
    /// Positions before start-of-day, for the business date and up to `max_back_value_days` before it.
    #[serde(with = "crate::text")]
    pub snapshots: Vec<(Date, Vec<Decimal>)>,
    /// What was issued for each of those days that has postings, to check a history against.
    pub issued: Vec<IssuedPostings>,
    /// Instalment slots in date order: date, amount and whether the amount is fixed. Empty for a
    /// product without an instalment.
    #[serde(default, with = "crate::text")]
    pub instalments: Vec<(Date, Decimal, bool)>,
    /// The instalment last adjusted by a solve with `adjust_last_payment`.
    #[serde(default)]
    pub adjusted_last: Option<Date>,
    /// The states of the product's extensions, by name.
    #[serde(default)]
    pub extensions: ExtensionStates,
    /// The same before start-of-day, for each day before which they changed. The first one is for the
    /// oldest day that can be run again, and has that date or an earlier one.
    #[serde(default)]
    pub extension_snapshots: Vec<(Date, ExtensionStates)>,
}

/// FNV-1a, 64 bit: stable across Rust releases, unlike `DefaultHasher`.
pub struct Fnv(pub(crate) u64);

impl Fnv {
    pub(crate) const fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    pub(crate) fn byte(&mut self, b: u8) {
        self.0 ^= u64::from(b);
        self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
    }

    pub(crate) fn str(&mut self, s: &str) {
        for b in s.bytes() {
            self.byte(b);
        }
        self.byte(0xff);
    }

    pub(crate) fn bytes(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.byte(byte);
        }
    }

    pub(crate) fn u64(&mut self, value: u64) {
        self.bytes(&value.to_le_bytes());
    }

    pub(crate) fn len(&mut self, len: usize) {
        self.u64(len as u64);
    }

    pub(crate) fn sorted_names(&mut self, names: &[String]) {
        let mut sorted = names.to_vec();
        sorted.sort();
        self.len(sorted.len());
        for name in &sorted {
            self.str(name);
        }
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
        let d = value.normalize();
        self.bytes(&d.mantissa().to_le_bytes());
        self.bytes(&d.scale().to_le_bytes());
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
        adjustment: BusinessDayCalculation,
    ) {
        self.byte(match frequency {
            Frequency::Daily => 0,
            Frequency::Monthly => 1,
            _ => u8::MAX,
        });
        self.byte(match end {
            EndType::NoEnd => 0,
            EndType::EndDate => 1,
            EndType::EndRepeats => 2,
            _ => u8::MAX,
        });
        self.byte(adjustment_tag(adjustment));
    }

    fn schedule(&mut self, schedule: &Schedule) {
        self.schedule_kind(schedule.frequency, schedule.end_type, schedule.adjustment);
        self.date(schedule.start_date);
        self.bytes(&schedule.interval.to_le_bytes());
        self.option(schedule.day_of_month, |h, day| h.bytes(&day.to_le_bytes()));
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
                self.option(definition.day_of_month_expression.as_deref(), Self::str);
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
pub fn terms_hash(acc: &AccountCore) -> u64 {
    let mut h = Fnv::new();
    h.date(acc.start_date);
    h.len(acc.dates.len());
    for &date in &acc.dates {
        h.date(date);
    }
    h.len(acc.schedules.len());
    for schedule in &acc.schedules {
        h.schedule(schedule);
    }
    let rules = acc.rules_slice();
    h.len(rules.len());
    for rule in rules {
        h.rule(rule);
    }
    h.dated(acc.dated_dates(), Fnv::date);
    h.len(acc.properties.len());
    for &value in &acc.properties {
        h.decimal(value);
    }
    h.dated(acc.dated_properties(), Fnv::decimal);
    if acc.calendar_hash.is_some() {
        h.str("cal-v2");
        h.sorted_names(&acc.calendar_names);
        h.len(rules.len());
        for rule in rules {
            if let Some(RuleBody::Schedule {
                definition,
                evaluated,
            }) = rule.body()
            {
                h.byte(1);
                h.sorted_names(&definition.calendar_names);
                h.byte(u8::from(evaluated.is_some()));
            } else {
                h.byte(0);
            }
        }
        h.option(acc.calendar_hash, |h, v| h.bytes(&v.to_le_bytes()));
        h.len(acc.supplied_schedules.len());
        for &b in &acc.supplied_schedules {
            h.byte(u8::from(b));
        }
    }
    h.0.max(1)
}

/// [`terms_hash`] and, with an instalment, its slots, so a pending day-end goes stale when an
/// instalment is solved, fixed or unfixed. Without one it is `terms_hash` unchanged.
pub fn live_terms_hash(
    acc: &AccountCore,
    instalments: &[Option<Instalment>],
    adjusted_last: Option<usize>,
) -> u64 {
    let base = terms_hash(acc);
    if instalments.is_empty() {
        return base;
    }
    let mut h = Fnv(base);
    h.str("inst-v1");
    for (off, i) in instalments.iter().enumerate() {
        if let Some(i) = i {
            h.u64(off as u64);
            h.decimal(i.amount);
            h.byte(u8::from(i.is_fixed));
        }
    }
    h.option(adjusted_last, |h, o| h.u64(o as u64));
    h.0.max(1)
}

impl AccountType {
    /// A hash of the product's shape: the names and order of positions, properties, dates,
    /// schedules and transaction types, and which types are frozen or internal. Formulas, named
    /// ones included, are not part of it: an account stores nothing for them, so changing one is
    /// a matter for [`version`](Self::version). A saved
    /// [`AccountState`] loads only into a product with the same shape (or one that declares the
    /// state's version compatible).
    #[must_use]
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

pub fn save(p: &AccountType, shape_hash: u64, acc: &LiveAccount) -> Result<AccountState, Error> {
    if !acc.core.transactions.is_empty() {
        return Err(Error::UntakenPostings);
    }
    if !acc.details.is_empty() {
        let first = "take the details of earlier calls first, with `take_details`";
        return Err(Error::InvalidParams(first.into()));
    }
    Ok(AccountState {
        product: p.name.clone(),
        version: p.version,
        shape: shape_hash,
        start_date: acc.core.start_date,
        business_date: acc.business_date,
        next_sequence: acc.next_sequence,
        positions: acc.core.positions.clone(),
        properties: acc.core.properties.clone(),
        dated_properties: acc.core.dated_properties().to_vec(),
        dates: acc.core.dates.clone(),
        dated_dates: acc.core.dated_dates().to_vec(),
        rules: acc.core.rules_slice().to_vec(),
        schedules: acc.core.schedules.clone(),
        supplied_schedules: if acc.core.supplied_schedules.iter().any(|&b| b) {
            acc.core.supplied_schedules.clone()
        } else {
            Vec::new()
        },
        calendar_names: acc.core.calendar_names.clone(),
        calendar_hash: acc.core.calendar_hash,
        snapshots: acc.snapshots.clone(),
        issued: acc.issued.clone(),
        instalments: acc
            .instalments
            .iter()
            .enumerate()
            .filter_map(|(off, i)| {
                let i = i.as_ref()?;
                Some((
                    crate::dates::add_offset(acc.core.start_date, off)?,
                    i.amount,
                    i.is_fixed,
                ))
            })
            .collect(),
        adjusted_last: acc
            .adjusted_last
            .and_then(|off| crate::dates::add_offset(acc.core.start_date, off)),
        extensions: acc.core.states.clone(),
        extension_snapshots: acc.state_snapshots.clone(),
    })
}

pub fn load(
    p: &AccountType,
    shape_hash: u64,
    plan: Arc<Plan>,
    s: AccountState,
) -> Result<LiveAccount, Error> {
    if s.product != p.name {
        return Err(Error::AccountMismatch(format!(
            "state belongs to product '{}', not '{}'",
            s.product, p.name
        )));
    }
    if !p.compatible_versions.contains(&s.version) {
        if s.version != p.version {
            return Err(Error::AccountMismatch(format!(
                "state was saved under version {} of product '{}'; version {} does not declare it compatible",
                s.version, p.name, p.version
            )));
        }
        if s.shape != shape_hash {
            return Err(Error::AccountMismatch(format!(
                "state's product shape differs from product '{}' version {}",
                p.name, p.version
            )));
        }
    }
    let lengths = [
        (s.positions.len(), p.positions.len(), "positions"),
        (s.properties.len(), p.properties.len(), "properties"),
        (s.dates.len(), p.dates.len(), "dates"),
        (s.schedules.len(), p.schedule_types.len(), "schedules"),
    ];
    if let Some((has, wants, what)) = lengths.into_iter().find(|(a, b, _)| a != b) {
        return Err(Error::AccountMismatch(format!(
            "state has {has} {what} but product '{}' has {wants}",
            p.name
        )));
    }
    if !s.dated_properties.is_empty() && s.dated_properties.len() != p.properties.len() {
        return Err(Error::AccountMismatch(format!(
            "state has {} value-dated property slots but product '{}' has {}",
            s.dated_properties.len(),
            p.name,
            p.properties.len()
        )));
    }
    if s.business_date < s.start_date {
        return Err(Error::AccountMismatch(format!(
            "state's business date {} is before its start date {}",
            s.business_date, s.start_date
        )));
    }
    check_snapshots(
        &s.snapshots,
        &s.issued,
        p.positions.len(),
        s.business_date,
        "state",
    )?;
    let (instalments, adjusted_last) = instalment_slots(&s)?;
    Ok(LiveAccount::from_state(
        p,
        shape_hash,
        plan,
        s,
        instalments,
        adjusted_last,
    ))
}

/// The stored instalments by day offset from the start date.
fn instalment_slots(s: &AccountState) -> Result<(Vec<Option<Instalment>>, Option<usize>), Error> {
    let offset = |date: Date| -> Result<usize, Error> {
        let off = crate::dates::days_from(s.start_date, date);
        let max = business_calendar::HORIZON_YEARS as usize * 366 + 2;
        match usize::try_from(off) {
            Ok(off) if off <= max => Ok(off),
            _ => Err(Error::AccountMismatch(format!(
                "state's instalment on {date} is outside the account's dates from {}",
                s.start_date
            ))),
        }
    };
    let mut slots: Vec<Option<Instalment>> = Vec::new();
    for &(date, amount, is_fixed) in &s.instalments {
        let off = offset(date)?;
        if slots.len() <= off {
            slots.resize(off + 1, None);
        }
        if slots[off].is_some() {
            return Err(Error::AccountMismatch(format!(
                "state has two instalments on {date}"
            )));
        }
        slots[off] = Some(Instalment { amount, is_fixed });
    }
    let adjusted_last = s.adjusted_last.map(offset).transpose()?;
    Ok((slots, adjusted_last))
}

pub fn check_snapshots(
    snapshots: &[(Date, Vec<Decimal>)],
    issued: &[IssuedPostings],
    positions_len: usize,
    business_date: Date,
    what: &str,
) -> Result<(), Error> {
    let mut prev: Option<Date> = None;
    for (d, v) in snapshots {
        if v.len() != positions_len {
            return Err(Error::AccountMismatch(format!(
                "{what}'s snapshot for {d} has the wrong number of positions"
            )));
        }
        if *d > business_date {
            return Err(Error::AccountMismatch(format!(
                "{what}'s snapshot for {d} is after its business date {business_date}"
            )));
        }
        if prev.is_some_and(|p| *d <= p) {
            return Err(Error::AccountMismatch(format!(
                "{what}'s snapshots are not in strictly increasing date order at {d}"
            )));
        }
        prev = Some(*d);
    }
    if !issued.is_sorted_by(|a, b| a.value_date < b.value_date) {
        return Err(Error::AccountMismatch(format!(
            "{what}'s issued postings are not in strictly increasing date order"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AccountChange, AccountType, AccountTypeRuntime, EndType, Frequency, OpenParams,
        ScheduleType, Timing,
    };
    use rust_decimal_macros::dec;

    fn d(y: i16, m: i8, day: i8) -> Date {
        Date::new(y, m, day).unwrap()
    }

    fn minimal_runtime() -> AccountTypeRuntime {
        let mut p = AccountType::new("p");
        p.add_position_type("balance");
        p.add_transaction_type("fee", false).debit("balance");
        p.add_schedule_type(ScheduleType::new(
            "monthly",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "account.start_date",
        ));
        p.add_scheduled_transaction("fee", "monthly", Timing::EndOfDay, "fee", "5");
        AccountTypeRuntime::new(p).unwrap()
    }

    /// A host stores the hash with a [`Pending`](crate::Pending), so every frequency and end type
    /// has its own byte, none of them the one for a kind this version does not know.
    #[test]
    fn a_schedule_is_hashed_with_its_frequency_and_end_type() {
        let any_day = BusinessDayCalculation::AnyDay;
        for (f, frequency) in [(0, Frequency::Daily), (1, Frequency::Monthly)] {
            for (e, end) in [
                (0, EndType::NoEnd),
                (1, EndType::EndDate),
                (2, EndType::EndRepeats),
            ] {
                let (mut hash, mut expected) = (Fnv::new(), Fnv::new());
                hash.schedule_kind(frequency, end, any_day);
                expected.bytes(&[f, e, adjustment_tag(any_day)]);
                assert_eq!(hash.0, expected.0, "{frequency:?} {end:?}");
            }
        }
    }

    #[test]
    fn terms_hash_includes_start_date_dates_and_schedules() {
        let mut p = AccountType::new("terms");
        p.add_position_type("balance");
        p.add_date_type("due");
        p.add_schedule_type(ScheduleType::new(
            "daily",
            Frequency::Daily,
            EndType::NoEnd,
            "1",
            "account.due",
        ));
        let rt = AccountTypeRuntime::new(p).unwrap();
        let a = rt
            .open_live(OpenParams::new(d(2027, 1, 1)).with_date("due", d(2027, 1, 1)))
            .unwrap();
        let b = rt
            .open_live(OpenParams::new(d(2027, 1, 1)).with_date("due", d(2027, 1, 2)))
            .unwrap();
        let c = rt
            .open_live(OpenParams::new(d(2027, 1, 2)).with_date("due", d(2027, 1, 1)))
            .unwrap();
        let supplied = rt
            .open_live(
                OpenParams::new(d(2027, 1, 1))
                    .with_date("due", d(2027, 1, 1))
                    .with_schedule(
                        "daily",
                        Schedule::new(d(2027, 1, 1), EndType::NoEnd, Frequency::Daily, 2),
                    ),
            )
            .unwrap();
        assert_ne!(a.terms_hash, b.terms_hash);
        assert_ne!(a.terms_hash, c.terms_hash);
        assert_ne!(a.terms_hash, supplied.terms_hash);
    }

    #[test]
    fn decimal_fnv_normalises_equivalent_decimals() {
        let hash = |d: Decimal| {
            let mut h = Fnv::new();
            h.decimal(d);
            h.0
        };
        assert_eq!(hash(Decimal::ZERO), hash(dec!(-0.0)));
        assert_eq!(hash(dec!(0.0730)), hash(dec!(0.073)));
        assert_eq!(hash(dec!(100.00)), hash(dec!(100)));
        assert_eq!(hash(Decimal::MAX), hash(Decimal::MAX));
        assert_eq!(hash(Decimal::MIN), hash(Decimal::MIN));
        assert_ne!(hash(dec!(0.073)), hash(dec!(0.074)));
        assert_ne!(hash(dec!(1)), hash(dec!(-1)));
    }

    #[test]
    fn cached_terms_hash_stays_in_sync_and_rules_share_storage() {
        let rt = minimal_runtime();
        let mut acc = rt
            .open_live(OpenParams {
                start_date: Some(d(2027, 1, 1)),
                ..Default::default()
            })
            .unwrap();
        assert!(acc.core.rules.is_none());
        assert_eq!(acc.core.supplied_schedules, [] as [bool; 0]);
        let initial_hash = acc.terms_hash;
        assert_eq!(acc.terms_hash, terms_hash(&acc));
        assert_eq!(acc.bench_terms_hash(), acc.terms_hash);

        let waiver = AccountRule {
            id: "w1".into(),
            effective_from: d(2027, 2, 1),
            effective_to: None,
            recorded_on: d(2027, 1, 1),
            action: RuleAction::Suppress {
                kind: RuleKind::ScheduledTransaction,
                name: "fee".into(),
            },
        };
        rt.apply_changes(&mut acc, &[AccountChange::Attach(waiver)], &[])
            .unwrap();
        assert!(acc.core.rules.is_some());
        assert_eq!(acc.terms_hash, terms_hash(&acc));
        assert_ne!(acc.terms_hash, initial_hash);

        let mut cloned = acc.clone();
        assert!(Arc::ptr_eq(
            acc.core.rules.as_ref().unwrap(),
            cloned.core.rules.as_ref().unwrap()
        ));
        let before_hash = acc.terms_hash;
        rt.apply_changes(
            &mut cloned,
            &[AccountChange::Close {
                id: "w1".into(),
                effective_to: d(2027, 3, 1),
            }],
            &[],
        )
        .unwrap();
        assert!(!Arc::ptr_eq(
            acc.core.rules.as_ref().unwrap(),
            cloned.core.rules.as_ref().unwrap()
        ));
        assert_eq!(acc.terms_hash, before_hash);
        assert_eq!(cloned.terms_hash, terms_hash(&cloned));
        assert_ne!(cloned.terms_hash, before_hash);

        let loaded = rt.load_state(rt.save_state(&cloned).unwrap()).unwrap();
        assert_eq!(loaded.terms_hash, cloned.terms_hash);
        assert_eq!(loaded.core.supplied_schedules, [] as [bool; 0]);

        let json = serde_json::to_string(&cloned).unwrap();
        let raw: LiveAccount = serde_json::from_str(&json).unwrap();
        assert_eq!(raw.terms_hash, 0);
        let reopened = rt.reopen_live(raw).unwrap();
        assert_eq!(reopened.terms_hash, cloned.terms_hash);
    }

    #[test]
    fn dated_properties_and_dated_dates_share_arc_storage_and_keep_json_wire_format() {
        let mut p = AccountType::new("dated_arc");
        p.add_position_type("balance");
        p.add_property_type("rate");
        p.add_date_type("maturity");
        let rt = AccountTypeRuntime::new(p).unwrap();

        let acc = rt
            .open_live(
                OpenParams::new(d(2027, 1, 1))
                    .with_property(
                        "rate",
                        crate::PropertyValue::dated([(d(2027, 1, 1), dec!(0.05))]),
                    )
                    .with_date(
                        "maturity",
                        crate::DateValue::Dated([(d(2027, 1, 1), d(2028, 1, 1))].into()),
                    ),
            )
            .unwrap();
        let mut cloned = acc.clone();
        assert!(Arc::ptr_eq(
            acc.core.dated_properties.as_ref().unwrap(),
            cloned.core.dated_properties.as_ref().unwrap()
        ));
        assert!(Arc::ptr_eq(
            acc.core.dated_dates.as_ref().unwrap(),
            cloned.core.dated_dates.as_ref().unwrap()
        ));

        // Copy-on-write on property change leaves dated_dates shared and acc unchanged.
        rt.apply_changes(
            &mut cloned,
            &[AccountChange::Property {
                name: "rate".into(),
                from: d(2027, 2, 1),
                value: dec!(0.06),
            }],
            &[],
        )
        .unwrap();
        assert!(!Arc::ptr_eq(
            acc.core.dated_properties.as_ref().unwrap(),
            cloned.core.dated_properties.as_ref().unwrap()
        ));
        assert!(Arc::ptr_eq(
            acc.core.dated_dates.as_ref().unwrap(),
            cloned.core.dated_dates.as_ref().unwrap()
        ));
        assert_eq!(acc.dated_properties()[0].as_ref().unwrap().len(), 1);
        assert_eq!(cloned.dated_properties()[0].as_ref().unwrap().len(), 2);

        // Copy-on-write on date change splits dated_dates too.
        rt.apply_changes(
            &mut cloned,
            &[AccountChange::Date {
                name: "maturity".into(),
                from: d(2027, 2, 1),
                value: d(2029, 1, 1),
            }],
            &[],
        )
        .unwrap();
        assert!(!Arc::ptr_eq(
            acc.core.dated_dates.as_ref().unwrap(),
            cloned.core.dated_dates.as_ref().unwrap()
        ));
        assert_eq!(acc.dated_dates()[0].as_ref().unwrap().len(), 1);
        assert_eq!(cloned.dated_dates()[0].as_ref().unwrap().len(), 2);

        // Serde wire format is plain JSON arrays for dated_properties and dated_dates.
        let value = serde_json::to_value(&cloned).unwrap();
        assert!(value["dated_properties"].is_array());
        assert!(value["dated_dates"].is_array());
        assert_eq!(value["dated_properties"][0]["2027-02-01"], "0.06");
        assert_eq!(value["dated_dates"][0]["2027-02-01"], "2029-01-01");

        // Empty properties/dates stay None (no Arc allocation) and serialise as [].
        let empty_rt = minimal_runtime();
        let empty = empty_rt.open_live(OpenParams::new(d(2027, 1, 1))).unwrap();
        assert!(empty.core.dated_properties.is_none());
        assert!(empty.core.dated_dates.is_none());
        let empty_json = serde_json::to_value(&empty).unwrap();
        assert_eq!(empty_json["dated_properties"], serde_json::json!([]));
        assert_eq!(empty_json["dated_dates"], serde_json::json!([]));
    }

    #[test]
    fn fnv_sorted_names_is_order_invariant_and_sensitive() {
        let hash = |names: &[&str]| {
            let mut h = Fnv::new();
            let owned: Vec<String> = names.iter().map(|s| (*s).to_string()).collect();
            h.sorted_names(&owned);
            h.0
        };
        assert_eq!(hash(&["US", "CA"]), hash(&["CA", "US"]));
        assert_ne!(hash(&["US", "CA"]), hash(&["US"]));
        assert_ne!(hash(&["US", "CA"]), hash(&[]));

        let hash_pair = |a: &[&str], b: &[&str]| {
            let mut h = Fnv::new();
            let va: Vec<String> = a.iter().map(|s| (*s).to_string()).collect();
            let vb: Vec<String> = b.iter().map(|s| (*s).to_string()).collect();
            h.sorted_names(&va);
            h.sorted_names(&vb);
            h.0
        };
        assert_ne!(hash_pair(&["A"], &["B"]), hash_pair(&["A", "B"], &[]));
    }
}
