//! Live accounts: kept on one day (the business date), posted to one transaction at a time and
//! advanced one day-end at a time. See the guide, "Live accounts".
use crate::account::{AccountCore, Instalment, LiveAccount};
use crate::dates::{add_days, days_from};
use crate::error::{Error, PendingStaleReason};
use crate::expressions::Expressions;
use crate::forecast::{apply_rules, round_for};
use crate::model::{AccountType, ExternalTransaction, Op, Timing, Transaction};
use crate::plan::eval_expr;
use jiff::civil::Date;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The result of [`post`](crate::AccountTypeRuntime::post) and
/// [`post_back_valued`](crate::AccountTypeRuntime::post_back_valued).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PostOutcome {
    /// Posted; the postings are available through [`take_postings`](crate::AccountTypeRuntime::take_postings).
    Posted,
    /// A validation or constraint is false; the account is unchanged.
    Rejected {
        /// The rule's rejection reason, e.g. `insufficient_funds`.
        reason: String,
        /// The rule's name.
        rule: String,
    },
}

/// The product and its compiled expressions.
pub struct Ctx<'a> {
    pub(crate) p: &'a AccountType,
    pub(crate) b: &'a Expressions,
    pub(crate) shape_hash: u64,
}

/// The stored postings of a back-valuation, indexed for the re-run.
pub struct History {
    /// External postings by value date, in sequence order.
    pub(crate) external: BTreeMap<Date, Vec<Transaction>>,
    /// Frozen postings that no posting triggered, by (value date, type), in sequence order.
    pub(crate) frozen: HashMap<(Date, u16), Vec<Transaction>>,
    /// Postings by the sequence of the posting that triggered them, in sequence order.
    pub(crate) children: HashMap<u64, Vec<Transaction>>,
    /// The posting being reversed and those it triggered, in sequence order.
    pub(crate) to_reverse: Vec<Transaction>,
}

/// Where postings go.
pub struct Mode {
    /// `None`: live; postings go to the account's untaken list, each with a sequence.
    /// `Some`: a back-valuation re-run; postings go to `log`.
    pub(crate) history: Option<History>,
    /// Re-run postings, with whether they are the back-dated posting or triggered by it.
    pub(crate) log: Vec<(Transaction, bool)>,
    /// Posting the back-dated transaction (or its triggers) right now.
    pub(crate) in_tx: bool,
    /// `(date, transaction_type)` keys from `history.frozen` consumed by a scheduled replay slot.
    pub(crate) consumed_frozen: HashSet<(Date, u16)>,
}

impl Mode {
    pub(crate) fn live() -> Self {
        Self {
            history: None,
            log: Vec::new(),
            in_tx: false,
            consumed_frozen: HashSet::new(),
        }
    }
    const fn takes_sequence(&self) -> bool {
        self.history.is_none() || self.in_tx
    }
    fn record(&mut self, acc: &mut LiveAccount, t: Transaction) {
        if self.history.is_none() {
            acc.core.transactions.push(t);
        } else {
            self.log.push((t, self.in_tx));
        }
    }
}

/// What a call may change, put back on rejection or error (E8).
pub struct Rollback {
    positions: Vec<Decimal>,
    snapshots: Option<Vec<(Date, Vec<Decimal>)>>,
    untaken: usize,
    next_sequence: u64,
    business_date: Date,
}

impl Rollback {
    pub(crate) fn take(acc: &LiveAccount, with_snapshots: bool) -> Self {
        Self {
            positions: acc.core.positions.clone(),
            snapshots: with_snapshots.then(|| acc.snapshots.clone()),
            untaken: acc.core.transactions.len(),
            next_sequence: acc.next_sequence,
            business_date: acc.business_date,
        }
    }
    pub(crate) fn restore(self, acc: &mut LiveAccount) {
        acc.core.positions = self.positions;
        if let Some(s) = self.snapshots {
            acc.snapshots = s;
        }
        acc.core.transactions.truncate(self.untaken);
        acc.next_sequence = self.next_sequence;
        acc.business_date = self.business_date;
    }
}

pub fn next_day(d: Date) -> Result<Date, Error> {
    d.tomorrow()
        .map_err(|_| Error::Arithmetic("date out of range".into()))
}

fn named(c: &Ctx, tt: usize, d: Date, e: &Error) -> Error {
    Error::Formula(safe_expr::Error::new(format!(
        "error calculating {} on {d}: {e}",
        c.p.transaction_types[tt].name
    )))
}

fn next_sequence(acc: &mut LiveAccount) -> Result<u64, Error> {
    let s = acc.next_sequence;
    acc.next_sequence = s
        .checked_add(1)
        .ok_or_else(|| Error::Arithmetic("posting sequence overflow".into()))?;
    Ok(s)
}

pub fn positions_after(acc: &LiveAccount, tt: usize) -> Vec<(u16, Decimal)> {
    acc.core.plan.tx_positions[tt]
        .iter()
        .map(|&i| (crate::model::type_index(i), acc.core.positions[i]))
        .collect()
}

/// Post one transaction and, depth-first, what it triggers.
#[allow(clippy::too_many_arguments)]
pub fn post_one(
    c: &Ctx,
    acc: &mut LiveAccount,
    mode: &mut Mode,
    tt: usize,
    d: Date,
    amount: Decimal,
    system: bool,
    parent: Option<u64>,
) -> Result<(), Error> {
    let amount = round_for(&acc.core.plan, tt, amount);
    apply_rules(&mut acc.core, tt, d, amount)?;
    let internal = c.p.transaction_types[tt].internal;
    let sequence = if !internal && mode.takes_sequence() {
        Some(next_sequence(acc)?)
    } else {
        None
    };
    if !internal {
        // the business date is still the day before while the start of a day is processed
        let action_date = if mode.history.is_some() {
            acc.business_date
        } else {
            d
        };
        let t = Transaction {
            value_date: d,
            action_date,
            transaction_type: crate::model::type_index(tt),
            amount,
            system_generated: system,
            sequence: sequence.unwrap_or(0),
            parent,
            adjustment: false,
            reverses: None,
            positions_after: positions_after(acc, tt),
        };
        mode.record(acc, t);
    }
    for k in 0..acc.core.plan.triggers[tt].len() {
        let entry = &acc.core.plan.triggers[tt][k];
        if !entry.active.on(d) {
            continue;
        }
        acc.core.set_frame(d, Some(amount));
        let a = eval_expr(c.b, &entry.expr, &acc.core)
            .and_then(|v| Ok(v.as_num()?))
            .map_err(|x| named(c, entry.generated, d, &x))?;
        post_one(c, acc, mode, entry.generated, d, a, true, sequence)?;
    }
    Ok(())
}

/// Re-post a frozen posting from history and, by `parent`, what it triggered, without evaluating
/// formulas or firing triggers (E10.5).
fn repost(acc: &mut LiveAccount, mode: &Mode, o: &Transaction) -> Result<(), Error> {
    apply_rules(
        &mut acc.core,
        usize::from(o.transaction_type),
        o.value_date,
        o.amount,
    )?;
    let children = mode
        .history
        .as_ref()
        .and_then(|h| h.children.get(&o.sequence))
        .cloned()
        .unwrap_or_default();
    for ch in &children {
        repost(acc, mode, ch)?;
    }
    Ok(())
}

/// In a re-run, repost the original postings of frozen type `tt` on `d` from history.
fn repost_frozen(acc: &mut LiveAccount, mode: &mut Mode, d: Date, tt: usize) -> Result<(), Error> {
    let key = (d, crate::model::type_index(tt));
    let originals = mode
        .history
        .as_ref()
        .and_then(|h| h.frozen.get(&key))
        .cloned();
    if let Some(originals) = originals {
        mode.consumed_frozen.insert(key);
        for o in &originals {
            repost(acc, mode, o)?;
        }
    }
    Ok(())
}

pub fn run_scheduled(
    c: &Ctx,
    acc: &mut LiveAccount,
    mode: &mut Mode,
    d: Date,
    timing: Timing,
) -> Result<(), Error> {
    let len = acc.core.plan.scheduled_for(timing).len();
    let mut reposted = Vec::new();
    for k in 0..len {
        let (tt, sched) = {
            let entry = &acc.core.plan.scheduled_for(timing)[k];
            (entry.tt, entry.sched)
        };
        if mode.history.is_some() && c.p.transaction_types[tt].frozen {
            // The first entry is the slot for this type, even if no version is active or due.
            if !reposted.contains(&tt) {
                reposted.push(tt);
                repost_frozen(acc, mode, d, tt)?;
            }
            continue;
        }
        if !acc.core.plan.scheduled_for(timing)[k].active.on(d)
            || !acc.core.plan.is_due(&acc.core, sched, d)?
        {
            continue;
        }
        acc.core.set_frame(d, None);
        let amount = eval_expr(c.b, &acc.core.plan.scheduled_for(timing)[k].expr, &acc.core)
            .and_then(|v| Ok(v.as_num()?))
            .map_err(|x| named(c, tt, d, &x))?;
        let amount = round_for(&acc.core.plan, tt, amount);
        if !amount.is_zero() || acc.core.plan.tx_sets_position[tt] {
            post_one(c, acc, mode, tt, d, amount, true, None)?;
        }
    }
    run_instalment(c, acc, mode, d, timing, &reposted)
}

/// Post the instalment due on `d`, if any, at `timing`: its stored amount, as a forecast does.
/// A re-run reposts a frozen instalment type from history instead.
fn run_instalment(
    c: &Ctx,
    acc: &mut LiveAccount,
    mode: &mut Mode,
    d: Date,
    timing: Timing,
    reposted: &[usize],
) -> Result<(), Error> {
    let Some((it, tt, _, _)) = acc.core.plan.instalment else {
        return Ok(());
    };
    if it != timing {
        return Ok(());
    }
    let Some(inst) = acc
        .core
        .checked_offset(d)
        .and_then(|off| acc.instalments.get(off).copied().flatten())
    else {
        return Ok(());
    };
    if mode.history.is_some() && c.p.transaction_types[tt].frozen {
        if reposted.contains(&tt) {
            return Ok(()); // the scheduled slot for this type reposted the day's originals
        }
        return repost_frozen(acc, mode, d, tt);
    }
    post_one(c, acc, mode, tt, d, inst.amount, true, None)
}

/// Record `d`'s snapshot (positions before start-of-day) and run its start-of-day processing.
pub fn start_day(c: &Ctx, acc: &mut LiveAccount, mode: &mut Mode, d: Date) -> Result<(), Error> {
    acc.snapshots.push((d, acc.core.positions.clone()));
    run_scheduled(c, acc, mode, d, Timing::StartOfDay)
}

/// Keep the snapshots of the business date and the `n` days before it.
pub fn trim_snapshots(acc: &mut LiveAccount, open: Date, n: u32) {
    acc.snapshots
        .retain(|(d, _)| days_from(*d, open) <= i64::from(n));
}

/// A rejection if a validation of type `tt` is false for `tx` (E5).
pub fn validate(
    c: &Ctx,
    acc: &LiveAccount,
    tt: usize,
    tx: &ExternalTransaction,
) -> Result<Option<PostOutcome>, Error> {
    let ty = &c.p.transaction_types[tt];
    for (i, rule) in ty.validations.iter().enumerate() {
        acc.core.set_frame(tx.value_date, Some(tx.amount));
        let ok = eval_expr(c.b, &acc.core.plan.validations[tt][i], &acc.core)
            .and_then(|v| Ok(v.as_bool()?))
            .map_err(|x| {
                Error::Formula(safe_expr::Error::new(format!(
                    "error validating {} on {}: `{}`: {x}",
                    ty.name, tx.value_date, rule.expression
                )))
            })?;
        if !ok {
            return Ok(Some(PostOutcome::Rejected {
                reason: rule.reason.clone(),
                rule: rule.name.clone(),
            }));
        }
    }
    Ok(None)
}

/// A rejection if a product constraint is false on the account (E6).
pub fn check_constraints(
    c: &Ctx,
    acc: &LiveAccount,
    d: Date,
) -> Result<Option<PostOutcome>, Error> {
    for (i, rule) in c.p.constraints.iter().enumerate() {
        acc.core.set_frame(d, None);
        let ok = eval_expr(c.b, &acc.core.plan.constraints[i], &acc.core)
            .and_then(|v| Ok(v.as_bool()?))
            .map_err(|x| {
                Error::Formula(safe_expr::Error::new(format!(
                    "error checking constraint {} on {d}: `{}`: {x}",
                    rule.name, rule.expression
                )))
            })?;
        if !ok {
            return Ok(Some(PostOutcome::Rejected {
                reason: rule.reason.clone(),
                rule: rule.name.clone(),
            }));
        }
    }
    Ok(None)
}

pub fn open_live(
    c: &Ctx,
    core: AccountCore,
    instalments: Vec<Option<Instalment>>,
) -> Result<LiveAccount, Error> {
    let start = core.start_date;
    let mut acc = LiveAccount {
        core,
        business_date: start,
        next_sequence: 0,
        snapshots: Vec::new(),
        instalments,
        adjusted_last: None,
        terms_hash: 0,
    };
    acc.terms_hash = acc.live_terms_hash();
    start_day(c, &mut acc, &mut Mode::live(), start)?;
    Ok(acc)
}

pub fn advance(c: &Ctx, acc: &mut LiveAccount, to: Date) -> Result<(), Error> {
    let open = acc.business_date;
    if to < open {
        return Err(Error::InvalidParams(format!(
            "cannot advance to {to}: the business date is already {open}"
        )));
    }
    let rollback = Rollback::take(acc, true);
    match advance_days(c, acc, open, to) {
        Ok(()) => Ok(()),
        Err(e) => {
            rollback.restore(acc);
            Err(e)
        }
    }
}

fn advance_days(c: &Ctx, acc: &mut LiveAccount, open: Date, to: Date) -> Result<(), Error> {
    let mut mode = Mode::live();
    let mut d = open;
    while d < to {
        run_scheduled(c, acc, &mut mode, d, Timing::EndOfDay)?;
        d = next_day(d)?;
        start_day(c, acc, &mut mode, d)?;
        acc.business_date = d;
        trim_snapshots(acc, d, c.p.max_back_value_days);
    }
    Ok(())
}

pub fn post(
    c: &Ctx,
    acc: &mut LiveAccount,
    tx: &ExternalTransaction,
) -> Result<PostOutcome, Error> {
    let open = acc.business_date;
    if tx.value_date != open {
        return Err(Error::InvalidParams(format!(
            "value date {} is not the business date {open}: advance first, or use post_back_valued for an earlier date",
            tx.value_date
        )));
    }
    let tt = c.p.transaction_type(&tx.transaction_type)?;
    if let Some(r) = validate(c, acc, tt, tx)? {
        return Ok(r);
    }
    let rollback = Rollback::take(acc, false);
    let result = post_one(c, acc, &mut Mode::live(), tt, open, tx.amount, false, None)
        .and_then(|()| check_constraints(c, acc, open));
    match result {
        Ok(None) => Ok(PostOutcome::Posted),
        Ok(Some(rejected)) => {
            rollback.restore(acc);
            Ok(rejected)
        }
        Err(e) => {
            rollback.restore(acc);
            Err(e)
        }
    }
}

impl History {
    /// Index `history` for a re-run from `v` to `open` (E10.2).
    fn new(p: &AccountType, history: &[Transaction], v: Date, open: Date) -> Result<Self, Error> {
        let mut h = Self {
            external: BTreeMap::new(),
            frozen: HashMap::new(),
            children: HashMap::new(),
            to_reverse: Vec::new(),
        };
        let mut sorted: Vec<&Transaction> = history.iter().collect();
        sorted.sort_by_key(|t| t.sequence);
        let reversed = reversed_postings(&sorted)?;
        let mut seen_sequences = HashSet::with_capacity(sorted.len());
        let mut last_action = Date::MIN;
        for t in sorted {
            if !seen_sequences.insert(t.sequence) {
                return Err(Error::InvalidParams(format!(
                    "history contains duplicate posting sequence {}",
                    t.sequence
                )));
            }
            if t.parent.is_some_and(|parent| parent >= t.sequence) {
                return Err(Error::InvalidParams(format!(
                    "history posting {} has invalid parent sequence {:?}",
                    t.sequence, t.parent
                )));
            }
            if t.value_date < v || t.value_date > open {
                return Err(Error::InvalidParams(format!(
                    "history posting {} has value date {}, outside {v}..={open}",
                    t.sequence, t.value_date
                )));
            }
            if t.action_date < t.value_date.max(last_action) || t.action_date > open {
                return Err(Error::InvalidParams(format!(
                    "history posting {} has action date {}; it cannot be before its value date {}, \
                     before the action date of an earlier posting or after the business date {open}",
                    t.sequence, t.action_date, t.value_date
                )));
            }
            last_action = t.action_date;
            let ty = p
                .transaction_types
                .get(usize::from(t.transaction_type))
                .ok_or_else(|| {
                    Error::InvalidParams(format!(
                        "history posting {} has unknown transaction type {}",
                        t.sequence, t.transaction_type
                    ))
                })?;
            if t.adjustment || reversed.contains(&t.sequence) {
                continue; // these count in the totals only
            }
            if let Some(parent) = t.parent {
                h.children.entry(parent).or_default().push(t.clone());
            }
            if !t.system_generated {
                h.external.entry(t.value_date).or_default().push(t.clone());
            } else if ty.frozen && t.parent.is_none() {
                h.frozen
                    .entry((t.value_date, t.transaction_type))
                    .or_default()
                    .push(t.clone());
            }
        }
        Ok(h)
    }
}

/// The sequences of the postings that reversals in `history` take out.
fn reversed_postings(history: &[&Transaction]) -> Result<HashSet<u64>, Error> {
    let invalid = |t: &Transaction, what: String| {
        Err(Error::InvalidParams(format!(
            "history posting {} {what}",
            t.sequence
        )))
    };
    let mut reversed = HashSet::new();
    for r in history {
        let Some(sequence) = r.reverses else { continue };
        let Some(t) = history.iter().find(|t| t.sequence == sequence) else {
            return invalid(
                r,
                format!("reverses posting {sequence}, which is missing: pass both"),
            );
        };
        let key = |t: &Transaction| (t.value_date, t.transaction_type);
        if t.adjustment || key(t) != key(r) || t.amount != -r.amount {
            return invalid(
                r,
                format!("reverses posting {sequence}, which it does not match"),
            );
        }
        if !reversed.insert(sequence) {
            return invalid(
                r,
                format!("reverses posting {sequence}, which is reversed twice"),
            );
        }
    }
    for t in history.iter().filter(|t| !t.adjustment) {
        if let Some(parent) = t.parent.filter(|parent| reversed.contains(parent)) {
            if !reversed.contains(&t.sequence) {
                return invalid(
                    t,
                    format!(
                        "was triggered by posting {parent}, which is reversed, but its own reversal is missing"
                    ),
                );
            }
        }
    }
    Ok(reversed)
}

/// Reverse the external posting `sequence` and what it triggered.
pub fn reverse(
    c: &Ctx,
    acc: &mut LiveAccount,
    sequence: u64,
    history: &[Transaction],
) -> Result<(), Error> {
    let untaken = &acc.core.transactions;
    if !untaken.is_empty() && !untaken.iter().any(|t| t.sequence == sequence) {
        return Err(Error::UntakenPostings);
    }
    let mut all: Vec<Transaction> = history.iter().chain(untaken).cloned().collect();
    all.sort_by_key(|t| t.sequence);
    let invalid = |what: String| Err(Error::InvalidParams(format!("posting {sequence} {what}")));
    let Some(target) = all.iter().find(|t| t.sequence == sequence) else {
        return invalid("is not in the history".into());
    };
    if let Some(r) = all.iter().find(|t| t.reverses == Some(sequence)) {
        return invalid(format!("is already reversed, by posting {}", r.sequence));
    }
    if target.adjustment {
        return invalid("is an adjustment: only an external posting can be reversed".into());
    }
    if let Some(parent) = target.parent {
        return invalid(format!(
            "was triggered by posting {parent}: reverse that one"
        ));
    }
    if target.system_generated {
        return invalid(
            "was posted by the product: only an external posting can be reversed".into(),
        );
    }
    let (open, from, n) = (
        acc.business_date,
        target.value_date,
        c.p.max_back_value_days,
    );
    check_replay_window(acc, from, open, n)?;
    let snapshot = replay_snapshot(acc, from)?;
    // The caller cannot leave out untaken postings of earlier days, such as an adjustment.
    let first_untaken = untaken.first().map_or(u64::MAX, |t| t.sequence);
    all.retain(|t| t.sequence < first_untaken || t.value_date >= from);
    let mut index = History::new(c.p, &all, from, open)?;
    for day in index.external.values_mut() {
        day.retain(|t| t.sequence != sequence);
    }
    for t in all.iter().filter(|t| !t.adjustment) {
        let triggered = |by: &Transaction| t.parent == Some(by.sequence);
        if t.sequence == sequence || index.to_reverse.iter().any(triggered) {
            index.to_reverse.push(t.clone());
        }
    }
    let rollback = Rollback::take(acc, true);
    let untaken = std::mem::take(&mut acc.core.transactions);
    let result = rerun(c, acc, from, None, &all, index, snapshot, open, false);
    let returned = std::mem::replace(&mut acc.core.transactions, untaken);
    if let Err(e) = result {
        rollback.restore(acc);
        return Err(e);
    }
    acc.core.transactions.extend(returned);
    trim_snapshots(acc, open, n);
    Ok(())
}

pub fn post_back_valued(
    c: &Ctx,
    acc: &mut LiveAccount,
    tx: &ExternalTransaction,
    history: &[Transaction],
) -> Result<PostOutcome, Error> {
    let open = acc.business_date;
    let v = tx.value_date;
    if !acc.core.transactions.is_empty() {
        return Err(Error::UntakenPostings);
    }
    if v >= open {
        return Err(Error::InvalidParams(format!(
            "value date {v} is not before the business date {open}: use post"
        )));
    }
    let n = c.p.max_back_value_days;
    check_replay_window(acc, v, open, n)?;
    let tt = c.p.transaction_type(&tx.transaction_type)?;
    let snapshot = replay_snapshot(acc, v)?;
    let index = History::new(c.p, history, v, open)?;
    let rollback = Rollback::take(acc, true);
    match rerun(
        c,
        acc,
        v,
        Some((tx, tt)),
        history,
        index,
        snapshot,
        open,
        true,
    ) {
        Ok(None) => {
            trim_snapshots(acc, open, n);
            Ok(PostOutcome::Posted)
        }
        Ok(Some(rejected)) => {
            rollback.restore(acc);
            Ok(rejected)
        }
        Err(e) => {
            rollback.restore(acc);
            Err(e)
        }
    }
}

fn check_replay_window(acc: &LiveAccount, v: Date, open: Date, n: u32) -> Result<(), Error> {
    let window_start = add_days(open, -i64::from(n)).unwrap_or(Date::MIN);
    let earliest = acc.core.start_date.max(window_start);
    if v < earliest {
        return Err(Error::OutsideBackValueWindow {
            value_date: v,
            earliest,
        });
    }
    Ok(())
}

fn replay_snapshot(acc: &LiveAccount, v: Date) -> Result<Vec<Decimal>, Error> {
    acc.snapshots
        .iter()
        .find(|(d, _)| *d == v)
        .map(|(_, s)| s.clone())
        .ok_or_else(|| Error::InvalidParams(format!("no snapshot for {v}")))
}

/// Recompute the changed clone when its effective date precedes the business date.
pub fn apply_changes_live(
    c: &Ctx,
    next: &mut LiveAccount,
    from: Date,
    open: Date,
    history: &[Transaction],
) -> Result<(), Error> {
    if from < open {
        let n = c.p.max_back_value_days;
        check_replay_window(next, from, open, n)?;
        let snapshot = replay_snapshot(next, from)?;
        let index = History::new(c.p, history, from, open)?;
        rerun(c, next, from, None, history, index, snapshot, open, false)?;
        trim_snapshots(next, open, n);
    }
    Ok(())
}

/// Check that `history` accounts for every position's change since `snapshot`. It cannot for a
/// position that a type sets or an internal type changes, so those are not checked.
fn check_complete(
    c: &Ctx,
    acc: &LiveAccount,
    history: &[Transaction],
    snapshot: &[Decimal],
) -> Result<(), Error> {
    let overflow = || Error::Arithmetic("overflow summing the history".into());
    let rules = &acc.core.plan.tx_rules;
    let mut expected: Vec<Option<Decimal>> = snapshot.iter().copied().map(Some).collect();
    for (ty, rules) in c.p.transaction_types.iter().zip(rules) {
        for &(op, position) in rules {
            if ty.internal || op == Op::Set {
                expected[position] = None;
            }
        }
    }
    for t in history {
        for &(op, position) in &rules[usize::from(t.transaction_type)] {
            if let Some(sum) = &mut expected[position] {
                *sum = match op {
                    Op::Debit => sum.checked_sub(t.amount),
                    _ => sum.checked_add(t.amount),
                }
                .ok_or_else(overflow)?;
            }
        }
    }
    for (i, (expected, now)) in expected.iter().zip(&acc.core.positions).enumerate() {
        let Some(expected) = expected else { continue };
        // the order of adding can change the last of 28 digits
        let missing = now
            .checked_sub(*expected)
            .ok_or_else(overflow)?
            .round_dp(6)
            .normalize();
        if !missing.is_zero() {
            return Err(Error::InvalidParams(format!(
                "the history does not add up to the account's '{}': {missing} is missing. Pass \
                 every stored posting from the first day on, with adjustments and reversals",
                c.p.positions[i]
            )));
        }
    }
    Ok(())
}

/// Re-run the days from `from`. Return reversals, adjustments and any new transaction and its
/// triggers through the account's untaken postings.
#[allow(clippy::too_many_arguments)]
pub fn rerun(
    c: &Ctx,
    acc: &mut LiveAccount,
    from: Date,
    new_tx: Option<(&ExternalTransaction, usize)>,
    history: &[Transaction],
    index: History,
    snapshot: Vec<Decimal>,
    open: Date,
    check: bool,
) -> Result<Option<PostOutcome>, Error> {
    check_complete(c, acc, history, &snapshot)?;
    acc.core.positions = snapshot;
    acc.snapshots.retain(|(d, _)| *d < from);
    let mut mode = Mode {
        history: Some(index),
        log: Vec::new(),
        in_tx: false,
        consumed_frozen: HashSet::new(),
    };
    if let Some(rejected) = replay_days(c, acc, &mut mode, from, new_tx, open)? {
        return Ok(Some(rejected));
    }
    check_frozen_consumed(c, &mode)?;
    if check {
        let rejected = check_constraints(c, acc, open)?;
        if rejected.is_some() {
            return Ok(rejected);
        }
    }
    acc.core.transactions = adjustments(c, acc, mode, history)?;
    Ok(None)
}

/// Replay each day from `from` through the business date: history's external postings, the new
/// transaction on `from`, and the scheduled day-ends before the business date. Returns the new
/// transaction's rejection, if it is rejected.
fn replay_days(
    c: &Ctx,
    acc: &mut LiveAccount,
    mode: &mut Mode,
    from: Date,
    new_tx: Option<(&ExternalTransaction, usize)>,
    open: Date,
) -> Result<Option<PostOutcome>, Error> {
    let mut d = from;
    loop {
        start_day(c, acc, mode, d)?;
        let externals = mode
            .history
            .as_ref()
            .and_then(|h| h.external.get(&d))
            .cloned()
            .unwrap_or_default();
        for t in &externals {
            let tt = usize::from(t.transaction_type);
            if c.p.transaction_types[tt].frozen {
                repost(acc, mode, t)?;
            } else {
                post_one(c, acc, mode, tt, d, t.amount, false, None)?;
            }
        }
        if let Some((tx, tt)) = new_tx.filter(|_| d == from) {
            if let Some(rejected) = validate(c, acc, tt, tx)? {
                return Ok(Some(rejected));
            }
            mode.in_tx = true;
            post_one(c, acc, mode, tt, d, tx.amount, false, None)?;
            mode.in_tx = false;
        }
        if d == open {
            return Ok(None);
        }
        run_scheduled(c, acc, mode, d, Timing::EndOfDay)?;
        d = next_day(d)?;
    }
}

/// Every frozen posting in the replayed history was replayed by a scheduled slot.
fn check_frozen_consumed(c: &Ctx, mode: &Mode) -> Result<(), Error> {
    let Some(h) = &mode.history else {
        return Ok(());
    };
    if let Some(&(fd, ft)) = h
        .frozen
        .keys()
        .filter(|k| !mode.consumed_frozen.contains(*k))
        .min()
    {
        return Err(Error::AccountMismatch(format!(
            "cannot replay frozen postings of '{}' on {fd}: product '{}' has no scheduled slot for it",
            c.p.transaction_types[usize::from(ft)].name,
            c.p.name
        )));
    }
    Ok(())
}

/// The postings to return from a re-run: the back-dated transaction and its triggers, or a reversal
/// of each posting in [`History::to_reverse`]; then one adjustment per day and transaction type
/// where the re-run differs from `history`. Frozen types are never adjusted; internal types are not
/// in `history`.
fn adjustments(
    c: &Ctx,
    acc: &mut LiveAccount,
    mode: Mode,
    history: &[Transaction],
) -> Result<Vec<Transaction>, Error> {
    let kind = |ty: u16| &c.p.transaction_types[usize::from(ty)];
    let mut totals: BTreeMap<(Date, u16), Decimal> = BTreeMap::new();
    let mut add = |key: (Date, u16), amount: Decimal| -> Result<(), Error> {
        let e = totals.entry(key).or_default();
        *e = e
            .checked_add(amount)
            .ok_or_else(|| Error::Arithmetic("overflow summing adjustments".into()))?;
        Ok(())
    };
    let mut returned: Vec<Transaction> = Vec::new();
    for (t, from_tx) in mode.log {
        if from_tx {
            returned.push(t);
        } else if !kind(t.transaction_type).frozen {
            add((t.value_date, t.transaction_type), t.amount)?;
        }
    }
    for h in history {
        let ty = kind(h.transaction_type);
        if !ty.frozen && !ty.internal {
            add((h.value_date, h.transaction_type), -h.amount)?;
        }
    }
    for t in mode.history.into_iter().flat_map(|h| h.to_reverse) {
        let ty = usize::from(t.transaction_type);
        let amount = Decimal::ZERO - t.amount;
        if !kind(t.transaction_type).frozen {
            add((t.value_date, t.transaction_type), -amount)?;
        }
        returned.push(Transaction {
            action_date: acc.business_date,
            amount,
            system_generated: true,
            sequence: next_sequence(acc)?,
            parent: returned.first().map(|t| t.sequence),
            adjustment: true,
            reverses: Some(t.sequence),
            positions_after: positions_after(acc, ty),
            ..t
        });
    }
    let parent = returned.first().map(|t| t.sequence);
    for ((date, ty), amount) in totals {
        if amount.is_zero() {
            continue;
        }
        let sequence = next_sequence(acc)?;
        returned.push(Transaction {
            value_date: date,
            action_date: acc.business_date,
            transaction_type: ty,
            amount,
            system_generated: true,
            sequence,
            parent,
            adjustment: true,
            reverses: None,
            positions_after: positions_after(acc, usize::from(ty)),
        });
    }
    Ok(returned)
}

/// The day-end of the business date, computed in advance by
/// [`pending`](crate::AccountTypeRuntime::pending) and applied by
/// [`roll`](crate::AccountTypeRuntime::roll) without evaluating anything.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Pending {
    /// The business date whose day-end these figures are.
    pub business_date: Date,
    /// The product's `version` when the figures were computed.
    pub product_version: u32,
    /// The product's [`shape_hash`](crate::AccountType::shape_hash) when the figures were computed.
    pub product_shape: u64,
    /// Hash of the account's start date, dates, schedules, rules, dated terms and properties.
    pub terms_hash: u64,
    /// The account's positions when the figures were computed.
    pub base_positions: Vec<Decimal>,
    /// The account's next sequence when the figures were computed.
    pub base_sequence: u64,
    /// Count of untaken postings observed by custom namespaces when the figures were computed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_untaken: Option<usize>,
    /// The day-end's postings, internal types excluded, with their sequences.
    pub postings: Vec<Transaction>,
    /// The positions before the next day's start-of-day processing: its snapshot.
    pub snapshot: Vec<Decimal>,
    /// The positions after the next day's start-of-day processing.
    pub positions: Vec<Decimal>,
    /// The next sequence after the day-end's postings.
    pub next_sequence: u64,
}

pub fn pending(c: &Ctx, acc: &LiveAccount) -> Result<Pending, Error> {
    let day = acc.business_date;
    let next = next_day(day)?;
    let mut probe = acc.clone_for_pending();
    probe.core.transactions_read.set(false);
    let untaken = probe.core.transactions.len();
    advance_days(c, &mut probe, day, next)?;
    let snapshot = probe
        .snapshots
        .into_iter()
        .rev()
        .find(|(d, _)| *d == next)
        .map(|(_, p)| p)
        .ok_or_else(|| Error::InvalidParams("no snapshot for the next day".into()))?;
    Ok(Pending {
        business_date: day,
        product_version: c.p.version,
        product_shape: c.shape_hash,
        terms_hash: acc.terms_hash,
        base_positions: acc.core.positions.clone(),
        base_sequence: acc.next_sequence,
        base_untaken: probe.core.transactions_read.get().then_some(untaken),
        postings: probe.core.transactions.split_off(untaken),
        snapshot,
        positions: probe.core.positions,
        next_sequence: probe.next_sequence,
    })
}

pub fn roll(c: &Ctx, acc: &mut LiveAccount, p: &Pending) -> Result<(), Error> {
    let business_date = acc.business_date;
    if p.business_date != business_date {
        return Err(Error::StalePending {
            business_date,
            reason: PendingStaleReason::BusinessDateMismatch(p.business_date),
        });
    }
    if p.terms_hash != acc.terms_hash {
        return Err(Error::StalePending {
            business_date,
            reason: PendingStaleReason::TermsChanged,
        });
    }
    if p.product_version != c.p.version || p.product_shape != c.shape_hash {
        return Err(Error::StalePending {
            business_date,
            reason: PendingStaleReason::ProductChanged,
        });
    }
    if p.base_sequence != acc.next_sequence
        || p.base_positions != acc.core.positions
        || p.base_untaken
            .is_some_and(|untaken| untaken != acc.core.transactions.len())
    {
        return Err(Error::StalePending {
            business_date,
            reason: PendingStaleReason::AccountChanged,
        });
    }
    let n = acc.core.positions.len();
    let counted = p.next_sequence.checked_sub(p.base_sequence);
    if p.snapshot.len() != n || p.positions.len() != n || counted != Some(p.postings.len() as u64) {
        return Err(Error::StalePending {
            business_date,
            reason: PendingStaleReason::ShapeMismatch,
        });
    }
    let next = next_day(business_date)?;
    acc.snapshots.push((next, p.snapshot.clone()));
    acc.core.positions.clone_from(&p.positions);
    acc.next_sequence = p.next_sequence;
    acc.core.transactions.extend(p.postings.iter().cloned());
    acc.business_date = next;
    trim_snapshots(acc, next, c.p.max_back_value_days);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::next_day;
    use crate::Error;
    use jiff::civil::Date;

    #[test]
    fn next_day_advances_and_rejects_overflow() {
        assert_eq!(
            next_day(Date::new(2027, 1, 1).unwrap()),
            Ok(Date::new(2027, 1, 2).unwrap())
        );
        assert!(matches!(next_day(Date::MAX), Err(Error::Arithmetic(_))));
    }
}
