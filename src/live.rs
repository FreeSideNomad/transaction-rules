//! Live accounts: kept on one day (the business date), posted to one transaction at a time and
//! advanced one day-end at a time. See the guide, "Live accounts".
use crate::account::{AccountCore, Instalment, LiveAccount};
use crate::dates::add_days;
use crate::error::{Error, PendingStaleReason};
use crate::expressions::Expressions;
use crate::extension::{self, ExtensionEvent, ExtensionStates};
use crate::forecast::{apply_rules, round_for};
use crate::issued;
use crate::model::{
    AccountType, Details, ExternalTransaction, PostingHistory, Timing, Transaction,
};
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
    pub(crate) rule_hashes: &'a [u64],
}

/// The stored postings of a back-valuation, indexed for the re-run.
pub struct History {
    /// External postings by value date, in sequence order.
    pub(crate) external: BTreeMap<Date, Vec<Transaction>>,
    /// Frozen postings that no posting triggered, by (value date, type), in sequence order.
    pub(crate) frozen: HashMap<(Date, u16), Vec<Transaction>>,
    /// Postings by the sequence of the posting that triggered them, in sequence order.
    pub(crate) children: HashMap<u64, Vec<Transaction>>,
    /// The details of the external postings.
    pub(crate) details: Details,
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
    /// The detail of the external transaction to post next.
    pub(crate) detail: Option<Box<serde_json::Value>>,
    /// Posting for an extension: extensions do not hear it.
    pub(crate) for_extension: bool,
    /// `(date, transaction_type)` keys from `history.frozen` consumed by a scheduled replay slot.
    pub(crate) consumed_frozen: HashSet<(Date, u16)>,
}

impl Mode {
    pub(crate) fn live() -> Self {
        Self {
            history: None,
            log: Vec::new(),
            in_tx: false,
            detail: None,
            for_extension: false,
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

type Snapshots = (Vec<(Date, Vec<Decimal>)>, Vec<(Date, ExtensionStates)>);

/// What a call may change, put back on rejection or error (E8).
pub struct Rollback {
    positions: Vec<Decimal>,
    states: ExtensionStates,
    snapshots: Option<Snapshots>,
    untaken: usize,
    next_sequence: u64,
    business_date: Date,
}

impl Rollback {
    pub(crate) fn take(acc: &LiveAccount, with_snapshots: bool) -> Self {
        Self {
            positions: acc.core.positions.clone(),
            states: acc.core.states.clone(),
            snapshots: with_snapshots.then(|| (acc.snapshots.clone(), acc.state_snapshots.clone())),
            untaken: acc.core.transactions.len(),
            next_sequence: acc.next_sequence,
            business_date: acc.business_date,
        }
    }
    pub(crate) fn restore(self, acc: &mut LiveAccount) {
        acc.core.positions = self.positions;
        acc.core.states = self.states;
        if let Some(s) = self.snapshots {
            (acc.snapshots, acc.state_snapshots) = s;
        }
        acc.core.transactions.truncate(self.untaken);
        acc.next_sequence = self.next_sequence;
        drop(acc.details.0.split_off(&self.next_sequence));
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

/// Tell the extensions of an event on `d` and post what they answer. `parent` is the sequence of the
/// posting they hear of.
#[cold]
fn tell_extensions(
    c: &Ctx,
    acc: &mut LiveAccount,
    mode: &mut Mode,
    d: Date,
    event: &ExtensionEvent,
    parent: Option<u64>,
) -> Result<(), Error> {
    for i in 0..acc.core.plan.extensions.iter().len() {
        let postings = extension::hear(c.p, c.b, &mut acc.core, i, d, event)?;
        mode.for_extension = true;
        for (tt, amount) in postings {
            post_one(c, acc, mode, tt, d, amount, true, parent)?;
        }
        mode.for_extension = false;
    }
    Ok(())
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
    let detail = mode.detail.take();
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
    if let (Some(sequence), Some(detail)) = (sequence, &detail) {
        acc.details.0.insert(sequence, detail.as_ref().clone());
    }
    if !mode.for_extension && !acc.core.plan.extensions.is_empty() {
        let event = ExtensionEvent::Transaction {
            transaction_type: &c.p.transaction_types[tt].name,
            amount,
            external: !system,
            detail: detail.as_deref(),
        };
        tell_extensions(c, acc, mode, d, &event, sequence)?;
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
    run_instalment(c, acc, mode, d, timing, &reposted)?;
    if timing == Timing::EndOfDay {
        tell_extensions(c, acc, mode, d, &ExtensionEvent::EndOfDay, None)?;
    }
    Ok(())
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
    if !acc.core.states.is_empty() {
        match acc.state_snapshots.last() {
            // the days on which nothing changes share one copy, in memory too
            Some((_, last)) if *last == acc.core.states => acc.core.states = last.clone(),
            _ => acc.state_snapshots.push((d, acc.core.states.clone())),
        }
    }
    tell_extensions(c, acc, mode, d, &ExtensionEvent::StartOfDay, None)?;
    run_scheduled(c, acc, mode, d, Timing::StartOfDay)
}

/// Remember the untaken postings from index `first` on, just issued. Called once nothing can fail
/// any more, so a rollback need not undo it.
fn record_issued(c: &Ctx, acc: &mut LiveAccount, first: usize) {
    for t in &acc.core.transactions[first..] {
        let detail = acc.details.0.get(&t.sequence);
        issued::record(&mut acc.issued, t, detail, c.rule_hashes);
    }
}

/// Keep the snapshots and the issued postings of the business date and the `n` days before it. Not
/// before the call has succeeded: a rollback does not bring back issued postings.
pub fn trim_snapshots(acc: &mut LiveAccount, open: Date, n: u32) {
    let from = trim_copies(acc, open, n);
    let old = acc.issued.partition_point(|day| day.value_date < from);
    acc.issued.drain(..old);
}

/// Keep the snapshots of these days. Returns the first of them.
fn trim_copies(acc: &mut LiveAccount, open: Date, n: u32) -> Date {
    let from = add_days(open, -i64::from(n)).unwrap_or(Date::MIN);
    // the last copy before that day is the one for it, if the state did not change on it
    let later = acc.state_snapshots.partition_point(|(d, _)| *d <= from);
    acc.state_snapshots.drain(..later.saturating_sub(1));
    let old = acc.snapshots.partition_point(|(d, _)| *d < from);
    acc.snapshots.drain(..old);
    from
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
        details: Details::default(),
        snapshots: Vec::new(),
        state_snapshots: Vec::new(),
        issued: Vec::new(),
        instalments,
        adjusted_last: None,
        terms_hash: 0,
    };
    acc.terms_hash = acc.live_terms_hash();
    start_day(c, &mut acc, &mut Mode::live(), start)?;
    record_issued(c, &mut acc, 0);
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
        Ok(()) => {
            record_issued(c, acc, rollback.untaken);
            trim_snapshots(acc, to, c.p.max_back_value_days);
            Ok(())
        }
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
        trim_copies(acc, d, c.p.max_back_value_days);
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
    let mut mode = Mode::live();
    mode.detail = tx.given_detail().cloned().map(Box::new);
    let result = post_one(c, acc, &mut mode, tt, open, tx.amount, false, None)
        .and_then(|()| check_constraints(c, acc, open));
    match result {
        Ok(None) => {
            record_issued(c, acc, rollback.untaken);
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

impl History {
    /// Check `history` against what was issued, and index it for a re-run from `v` to `open` (E10.2).
    fn new(
        c: &Ctx,
        acc: &LiveAccount,
        history: PostingHistory,
        v: Date,
        open: Date,
    ) -> Result<Self, Error> {
        issued::check(c.p, c.rule_hashes, &acc.issued, history, v, open)?;
        let PostingHistory {
            postings: history,
            details,
        } = history;
        let mut h = Self {
            external: BTreeMap::new(),
            frozen: HashMap::new(),
            children: HashMap::new(),
            details: Details::default(),
            to_reverse: Vec::new(),
        };
        let mut sorted: Vec<&Transaction> = history.iter().collect();
        sorted.sort_by_key(|t| t.sequence);
        let reversed: HashSet<u64> = history.iter().filter_map(|t| t.reverses).collect();
        for t in sorted {
            let ty = &c.p.transaction_types[usize::from(t.transaction_type)];
            if t.adjustment || reversed.contains(&t.sequence) {
                continue; // these count in the totals only
            }
            if let Some(parent) = t.parent {
                h.children.entry(parent).or_default().push(t.clone());
            }
            if !t.system_generated {
                if let Some(detail) = details.0.get(&t.sequence) {
                    h.details.0.insert(t.sequence, detail.clone());
                }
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

/// Reverse the external posting `sequence` and what it triggered.
pub fn reverse(
    c: &Ctx,
    acc: &mut LiveAccount,
    sequence: u64,
    history: PostingHistory,
) -> Result<(), Error> {
    let untaken = &acc.core.transactions;
    if !untaken.is_empty() && !untaken.iter().any(|t| t.sequence == sequence) {
        return Err(Error::UntakenPostings);
    }
    let mut all: Vec<Transaction> = history.postings.iter().chain(untaken).cloned().collect();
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
    let mut details = history.details.clone();
    details.0.extend(acc.details.0.clone());
    let known = PostingHistory {
        postings: &all,
        details: &details,
    };
    let mut index = History::new(c, acc, known, from, open)?;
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
    history: PostingHistory,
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
    let index = History::new(c, acc, history, v, open)?;
    let rollback = Rollback::take(acc, true);
    let postings = history.postings;
    match rerun(
        c,
        acc,
        v,
        Some((tx, tt)),
        postings,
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

/// The positions and the states of the extensions before the start-of-day of `v`.
type Before = (Vec<Decimal>, ExtensionStates);

fn replay_snapshot(acc: &LiveAccount, v: Date) -> Result<Before, Error> {
    let missing = || Error::InvalidParams(format!("no snapshot for {v}"));
    let mut positions = acc.snapshots.iter();
    let (_, positions) = positions.find(|(d, _)| *d == v).ok_or_else(missing)?;
    if acc.core.states.is_empty() {
        return Ok((positions.clone(), ExtensionStates::default()));
    }
    let mut states = acc.state_snapshots.iter().rev();
    let (_, states) = states.find(|(d, _)| *d <= v).ok_or_else(missing)?;
    Ok((positions.clone(), states.clone()))
}

/// Run the days again on a copy, with nothing changed, and compare.
pub fn check_run_again(
    c: &Ctx,
    acc: &LiveAccount,
    from: Date,
    history: PostingHistory,
) -> Result<(), Error> {
    if !acc.core.transactions.is_empty() {
        return Err(Error::UntakenPostings);
    }
    let open = acc.business_date;
    let mut again = acc.clone();
    check_replay_window(acc, from, open, c.p.max_back_value_days)?;
    let snapshot = replay_snapshot(acc, from)?;
    let index = History::new(c, acc, history, from, open)?;
    let postings = history.postings;
    rerun(
        c, &mut again, from, None, postings, index, snapshot, open, false,
    )?;
    let differs = |what: &str| {
        let what = format!("running again gives {what}");
        Err(Error::AccountMismatch(what))
    };
    if let Some(t) = again.core.transactions.first() {
        let name = &c.p.transaction_types[usize::from(t.transaction_type)].name;
        let (amount, day) = (t.amount, t.value_date);
        return differs(&format!("{amount} more of '{name}' on {day}"));
    }
    if again.core.positions != acc.core.positions || again.snapshots != acc.snapshots {
        return differs("other balances");
    }
    if again.core.states != acc.core.states || again.state_snapshots != acc.state_snapshots {
        return differs("another extension state");
    }
    let copies = acc.state_snapshots.iter().map(|(_, states)| states);
    for states in copies.chain([&acc.core.states]) {
        acc.core.plan.extensions.check_saved(states)?;
    }
    Ok(())
}

/// Recompute the changed clone when its effective date precedes the business date.
pub fn apply_changes_live(
    c: &Ctx,
    next: &mut LiveAccount,
    from: Date,
    open: Date,
    history: PostingHistory,
) -> Result<(), Error> {
    if from < open {
        let n = c.p.max_back_value_days;
        check_replay_window(next, from, open, n)?;
        let snapshot = replay_snapshot(next, from)?;
        let index = History::new(c, next, history, from, open)?;
        let postings = history.postings;
        rerun(c, next, from, None, postings, index, snapshot, open, false)?;
        trim_snapshots(next, open, n);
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
    snapshot: Before,
    open: Date,
    check: bool,
) -> Result<Option<PostOutcome>, Error> {
    (acc.core.positions, acc.core.states) = snapshot;
    if from == acc.core.start_date {
        extension::open(c.p, c.b, &mut acc.core)?; // the terms can have changed since
    }
    acc.snapshots.retain(|(d, _)| *d < from);
    acc.state_snapshots.retain(|(d, _)| *d < from);
    let mut mode = Mode {
        history: Some(index),
        log: Vec::new(),
        in_tx: false,
        detail: None,
        for_extension: false,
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
    record_issued(c, acc, 0);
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
                let history = mode.history.as_ref();
                let detail = history.and_then(|h| h.details.0.get(&t.sequence));
                mode.detail = detail.cloned().map(Box::new);
                post_one(c, acc, mode, tt, d, t.amount, false, None)?;
            }
        }
        if let Some((tx, tt)) = new_tx.filter(|_| d == from) {
            if let Some(rejected) = validate(c, acc, tt, tx)? {
                return Ok(Some(rejected));
            }
            mode.in_tx = true;
            mode.detail = tx.given_detail().cloned().map(Box::new);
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
    // in the order they were issued, because the last digit of a sum can depend on it
    let mut issued: Vec<&Transaction> = history.iter().collect();
    issued.sort_by_key(|t| t.sequence);
    for h in issued {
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
    #[serde(with = "crate::text")]
    pub base_positions: Vec<Decimal>,
    /// The account's next sequence when the figures were computed.
    pub base_sequence: u64,
    /// Count of untaken postings observed by custom namespaces when the figures were computed.
    #[serde(default)]
    pub base_untaken: Option<usize>,
    /// With extensions: a digest of the postings issued until then, with their details. The states
    /// follow from these.
    #[serde(default)]
    pub base_issued: Option<u64>,
    /// The day-end's postings, internal types excluded, with their sequences.
    pub postings: Vec<Transaction>,
    /// The positions before the next day's start-of-day processing: its snapshot.
    #[serde(with = "crate::text")]
    pub snapshot: Vec<Decimal>,
    /// The positions after the next day's start-of-day processing.
    #[serde(with = "crate::text")]
    pub positions: Vec<Decimal>,
    /// The states of the extensions then.
    #[serde(default)]
    pub extensions: ExtensionStates,
    /// Their snapshot, if they are not the same as in the last one.
    #[serde(default)]
    pub extension_snapshot: Option<ExtensionStates>,
    /// The next sequence after the day-end's postings.
    pub next_sequence: u64,
}

fn heard(acc: &LiveAccount) -> Option<u64> {
    let has_extensions = !acc.core.states.is_empty();
    has_extensions.then(|| issued::digest(&acc.issued))
}

pub fn pending(c: &Ctx, acc: &LiveAccount) -> Result<Pending, Error> {
    let day = acc.business_date;
    let next = next_day(day)?;
    let mut probe = acc.clone_for_pending();
    probe.core.transactions_read.set(false);
    let untaken = probe.core.transactions.len();
    advance_days(c, &mut probe, day, next)?;
    let copy = probe.state_snapshots.pop().filter(|(d, _)| *d == next);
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
        base_issued: heard(acc),
        base_untaken: probe.core.transactions_read.get().then_some(untaken),
        postings: probe.core.transactions.split_off(untaken),
        snapshot,
        positions: probe.core.positions,
        extensions: probe.core.states,
        extension_snapshot: copy.map(|(_, states)| states),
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
        || p.base_issued != heard(acc)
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
    let mut states = p.extensions.clone();
    let mut copy = p.extension_snapshot.clone();
    acc.core.plan.extensions.load(&mut states)?;
    if let Some(copy) = &mut copy {
        acc.core.plan.extensions.load(copy)?;
    }
    acc.state_snapshots
        .extend(copy.map(|states| (next, states)));
    acc.core.states = states;
    acc.snapshots.push((next, p.snapshot.clone()));
    acc.core.positions.clone_from(&p.positions);
    acc.next_sequence = p.next_sequence;
    let first = acc.core.transactions.len();
    acc.core.transactions.extend(p.postings.iter().cloned());
    record_issued(c, acc, first);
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
