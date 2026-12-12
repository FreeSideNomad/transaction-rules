//! Compact account state for storage (E16).
use crate::engine::{Account, AccountType, err};
use crate::plan::Plan;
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
    /// Schedule definitions.
    pub schedules: Vec<Schedule>,
    /// Positions before start-of-day, for the open day and up to `max_back_value_days` before it.
    pub snapshots: Vec<(Date, Vec<Decimal>)>,
}

/// FNV-1a, 64 bit: stable across Rust releases, unlike `DefaultHasher`.
struct Fnv(u64);

impl Fnv {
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
}

impl AccountType {
    /// A hash of the product's shape: the names and order of positions, properties, dates,
    /// schedules and transaction types, and which types are frozen or internal. A saved
    /// [`AccountState`] loads only into a product with the same shape (or one that declares the
    /// state's version compatible).
    pub fn shape_hash(&self) -> u64 {
        let mut h = Fnv(0xcbf2_9ce4_8422_2325);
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
        schedules: acc.schedules.clone(),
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
