//! Compiled product rules and the activity periods used to resolve plan entries.
use crate::account::{AccountCore, evaluate_schedule, evaluate_schedule_with, expr_id};
use crate::calendars::{CalendarBinding, bind_schedule};
use crate::error::{Error, schedule_error};
use crate::expressions::Expressions;
use crate::extension::ExtensionSet;
use crate::model::{AccountType, Op, RateType, Timing, product_index_of};
use crate::rules::{
    AccountRule, Resolved, RuleAction, RuleBody, RuleKind, Source, compile_account_expr,
};
use crate::runtime::AccountTypeRuntime;
use business_calendar::CalendarIndex;
use business_calendar::Schedule;
use jiff::civil::Date;
use rust_decimal::Decimal;
use safe_expr::{Program, Type, Value};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

pub static NEXT_RUNTIME_ID: AtomicU64 = AtomicU64::new(1);

/// The dates for which a rule version is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Period {
    /// The inclusive start date.
    pub from: Date,
    /// The exclusive end date, or no end date.
    pub to: Option<Date>,
}

impl Period {
    /// Whether this period includes the given date.
    #[inline]
    #[must_use]
    pub fn contains(&self, d: Date) -> bool {
        self.from <= d && self.to.is_none_or(|to| d < to)
    }
}

#[derive(Debug, Clone)]
pub enum Activity {
    Always,
    Within(Period),
    ExceptOne(Period),
    Except(Vec<Period>),
}

impl Activity {
    #[inline]
    pub(crate) fn on(&self, d: Date) -> bool {
        match self {
            Self::Always => true,
            Self::Within(period) => period.contains(d),
            Self::ExceptOne(period) => !period.contains(d),
            Self::Except(periods) => !periods.iter().any(|period| period.contains(d)),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Expr {
    Product(usize),
    Program(Arc<Program<AccountCore>>),
    Const(Decimal),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SchedRef {
    Product(usize),
    Account(usize),
}

/// The balance an instalment brings to zero, by index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SolveTarget {
    Position(usize),
    Formula(usize),
}

#[derive(Debug, Clone)]
pub struct ScheduledEntry {
    pub(crate) sched: SchedRef,
    pub(crate) due_slot: usize,
    pub(crate) timing: Timing,
    pub(crate) tt: usize,
    pub(crate) expr: Expr,
    pub(crate) active: Activity,
    name: String,
    source: Source,
}

#[derive(Debug, Clone)]
pub struct TriggerEntry {
    pub(crate) generated: usize,
    pub(crate) expr: Expr,
    pub(crate) active: Activity,
    name: String,
    source: Source,
    on: usize,
    order: usize,
}

#[derive(Debug, Clone)]
pub struct Version<T> {
    pub(crate) period: Period,
    pub(crate) value: T,
    pub(crate) id: String,
}

#[derive(Debug, Clone)]
pub struct BoundSchedule {
    pub(crate) schedule: Schedule,
    pub(crate) calendar: Option<Arc<CalendarBinding>>,
}

pub struct ResolvedSchedule<'a> {
    pub(crate) schedule: &'a Schedule,
    pub(crate) calendar: Option<&'a CalendarBinding>,
}

impl<'a> ResolvedSchedule<'a> {
    #[inline]
    pub(crate) fn calendar_index(&self) -> Option<&'a CalendarIndex> {
        self.calendar.map(|b| &b.index)
    }
}

type ScheduleSegment = (Date, BoundSchedule);
type RateVersion = Version<Arc<RateType>>;

#[inline]
fn active_version<T>(versions: &[Version<T>], d: Date) -> Option<&Version<T>> {
    versions.iter().find(|version| version.period.contains(d))
}

/// A product's compiled plan. A serde-restored account starts with an empty plan (id zero).
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub(crate) runtime_id: u64,
    pub(crate) tx_names: Vec<String>,
    pub(crate) tx_rules: Vec<Vec<(Op, usize)>>,
    pub(crate) tx_max_precision: Vec<bool>,
    pub(crate) tx_sets_position: Vec<bool>,
    pub(crate) tx_positions: Vec<Vec<usize>>,
    pub(crate) scheduled_sod: Vec<ScheduledEntry>,
    pub(crate) scheduled_eod: Vec<ScheduledEntry>,
    pub(crate) triggers: Vec<Vec<TriggerEntry>>,
    // Timing, transaction type, what to solve for and solve date index.
    pub(crate) instalment: Option<(Timing, usize, SolveTarget, usize)>,
    pub(crate) instalment_sched: Option<usize>,
    pub(crate) validations: Vec<Vec<Expr>>,
    pub(crate) constraints: Vec<Expr>,
    pub(crate) schedule_overrides: Vec<Vec<Version<Option<BoundSchedule>>>>,
    pub(crate) schedule_segments: Vec<Vec<ScheduleSegment>>,
    pub(crate) account_schedules: Vec<(String, Vec<Version<BoundSchedule>>)>,
    rate_overrides: Vec<Vec<RateVersion>>,
    added_rates: Vec<(String, Vec<RateVersion>)>,
    pub(crate) has_account_terms: bool,
    pub(crate) due_index: HashMap<SchedRef, usize>,
    pub(crate) extensions: ExtensionSet,
}

impl Plan {
    #[inline]
    pub(crate) fn scheduled_for(&self, timing: Timing) -> &[ScheduledEntry] {
        match timing {
            Timing::StartOfDay => &self.scheduled_sod,
            Timing::EndOfDay => &self.scheduled_eod,
        }
    }

    #[inline]
    pub(crate) fn resolve_schedule<'a>(
        &'a self,
        acc: &'a AccountCore,
        sched: SchedRef,
        d: Date,
    ) -> Option<ResolvedSchedule<'a>> {
        match sched {
            SchedRef::Product(i) => {
                if !self.has_account_terms {
                    return Some(ResolvedSchedule {
                        schedule: &acc.schedules[i],
                        calendar: acc.calendar_binding(i),
                    });
                }
                if let Some(replacement) = active_version(&self.schedule_overrides[i], d) {
                    return replacement.value.as_ref().map(|b| ResolvedSchedule {
                        schedule: &b.schedule,
                        calendar: b.calendar.as_deref(),
                    });
                }
                if let Some((_, b)) = self.schedule_segments[i]
                    .iter()
                    .rev()
                    .find(|(from, _)| *from <= d)
                {
                    return Some(ResolvedSchedule {
                        schedule: &b.schedule,
                        calendar: b.calendar.as_deref(),
                    });
                }
                Some(ResolvedSchedule {
                    schedule: &acc.schedules[i],
                    calendar: acc.calendar_binding(i),
                })
            }
            SchedRef::Account(i) => {
                active_version(&self.account_schedules[i].1, d).map(|version| ResolvedSchedule {
                    schedule: &version.value.schedule,
                    calendar: version.value.calendar.as_deref(),
                })
            }
        }
    }

    #[inline]
    pub(crate) fn is_due(
        &self,
        acc: &AccountCore,
        sched: SchedRef,
        d: Date,
    ) -> Result<bool, Error> {
        self.resolve_schedule(acc, sched, d).map_or(Ok(false), |r| {
            r.schedule
                .is_due(d, r.calendar_index())
                .map_err(schedule_error)
        })
    }

    #[inline]
    pub(crate) fn rate_for<'a>(
        &'a self,
        product: &'a [Arc<RateType>],
        i: usize,
        d: Date,
    ) -> &'a RateType {
        if !self.has_account_terms {
            return product[i].as_ref();
        }
        self.rate_overrides
            .get(i)
            .and_then(|versions| active_version(versions, d))
            .map_or_else(|| product[i].as_ref(), |version| version.value.as_ref())
    }

    pub(crate) fn added_rate(&self, name: &str, d: Date) -> Option<&RateType> {
        let (_, versions) = self.added_rates.iter().find(|(key, _)| key == name)?;
        active_version(versions, d).map(|version| version.value.as_ref())
    }

    pub(crate) fn due_slot(&self, schedule: SchedRef) -> Option<usize> {
        match schedule {
            SchedRef::Product(i) if !self.has_account_terms => Some(i),
            _ => self.due_index.get(&schedule).copied(),
        }
    }

    pub(crate) fn resolved_on(&self, p: &AccountType, d: Date) -> Resolved {
        let schedules = p
            .schedule_types
            .iter()
            .zip(&self.schedule_overrides)
            .filter_map(|(s, versions)| {
                let source = match active_version(versions, d) {
                    Some(v) if v.value.is_none() => return None,
                    Some(v) => Source::Replaced { id: v.id.clone() },
                    None => Source::Product,
                };
                Some((s.name.clone(), source))
            })
            .chain(resolved_adds(&self.account_schedules, d))
            .collect();
        let rates = p
            .rates
            .iter()
            .zip(&self.rate_overrides)
            .map(|(r, versions)| {
                let source = active_version(versions, d)
                    .map_or(Source::Product, |v| Source::Replaced { id: v.id.clone() });
                (r.name.clone(), source)
            })
            .chain(resolved_adds(&self.added_rates, d))
            .collect();
        let mut triggers: Vec<_> = self
            .triggers
            .iter()
            .flatten()
            .filter(|entry| entry.active.on(d))
            .collect();
        triggers.sort_unstable_by_key(|entry| entry.order);
        Resolved {
            schedules,
            scheduled_transactions: self
                .scheduled_sod
                .iter()
                .chain(&self.scheduled_eod)
                .filter(|entry| entry.active.on(d))
                .map(|entry| (entry.name.clone(), entry.source.clone()))
                .collect(),
            triggers: triggers
                .into_iter()
                .map(|entry| (entry.name.clone(), entry.source.clone()))
                .collect(),
            rates,
        }
    }
}

fn resolved_adds<T>(
    groups: &[(String, Vec<Version<T>>)],
    d: Date,
) -> impl Iterator<Item = (String, Source)> + '_ {
    groups.iter().filter_map(move |(name, versions)| {
        let v = active_version(versions, d)?;
        Some((name.clone(), Source::Added { id: v.id.clone() }))
    })
}

/// Schedule boundaries are the start date and the effective dates of all dated account dates.
pub fn boundary_dates(acc: &AccountCore) -> Vec<Date> {
    let mut dates = vec![acc.start_date];
    dates.extend(
        acc.dated_dates()
            .iter()
            .flatten()
            .flat_map(|series| series.keys().copied()),
    );
    dates.sort_unstable();
    dates.dedup();
    dates
}

/// Derive product schedule segments after the start-date schedules stored on the account.
fn build_segments(
    rt: &AccountTypeRuntime,
    acc: &AccountCore,
    plan: &Arc<Plan>,
) -> Result<Vec<Vec<ScheduleSegment>>, Error> {
    let p = rt.product();
    let b = rt.expressions();
    let mut segments = vec![Vec::new(); p.schedule_types.len()];
    let boundaries = boundary_dates(acc);
    let later = boundaries.partition_point(|&date| date <= acc.start_date);
    if later == boundaries.len() {
        return Ok(segments);
    }

    let mut scratch = acc.clone();
    scratch.positions.fill(Decimal::ZERO);
    scratch.plan = plan.clone();
    for &boundary in &boundaries[later..] {
        scratch.set_frame(boundary, None);
        for (i, (schedule_type, schedule_segments)) in
            p.schedule_types.iter().zip(&mut segments).enumerate()
        {
            if acc.supplied_schedules.get(i).copied().unwrap_or_default() {
                continue;
            }
            let schedule = evaluate_schedule(schedule_type, b, &scratch)?;
            let calendar = bind_schedule(
                rt.calendars(),
                &acc.calendar_names,
                schedule_type,
                &schedule,
            )
            .map_err(Error::InvalidParams)?;
            schedule_segments.push((boundary, BoundSchedule { schedule, calendar }));
        }
    }
    Ok(segments)
}

/// Reuse the product plan when the account has no rules or dated dates.
pub fn account_plan(rt: &AccountTypeRuntime, acc: &AccountCore) -> Result<Arc<Plan>, Error> {
    let mut plan = plan_with_rules(rt, acc.rules_slice(), &acc.calendar_names, true)?;
    if !acc.dated_dates().iter().any(Option::is_some) {
        return Ok(plan);
    }
    // Segment expressions see the final account rules, including its rate tables.
    let segments = build_segments(rt, acc, &plan)?;
    let plan_mut = Arc::make_mut(&mut plan);
    plan_mut.schedule_segments = segments;
    if !plan_mut.has_account_terms {
        plan_mut.has_account_terms = true;
        plan_mut.index_due_schedules();
    }
    Ok(plan)
}

/// Rule versions grouped by slot, with added slots kept in first-appearance order.
struct RuleSlots<'a> {
    product: HashMap<&'a str, Vec<&'a AccountRule>>,
    added: Vec<(&'a str, Vec<&'a AccountRule>)>,
}

impl<'a> RuleSlots<'a> {
    fn new(rules: &'a [AccountRule], kind: RuleKind) -> Self {
        let mut slots = Self {
            product: HashMap::new(),
            added: Vec::new(),
        };
        let mut indexes = HashMap::new();
        for rule in rules.iter().filter(|rule| rule.kind() == kind) {
            let name = rule.name();
            if matches!(rule.action, RuleAction::Add(_)) {
                let index = *indexes.entry(name).or_insert_with(|| {
                    slots.added.push((name, Vec::new()));
                    slots.added.len() - 1
                });
                slots.added[index].1.push(rule);
            } else {
                slots.product.entry(name).or_default().push(rule);
            }
        }
        slots
    }

    fn product_versions(&self, name: &str) -> &[&'a AccountRule] {
        self.product.get(name).map_or(&[], Vec::as_slice)
    }

    fn posting_entries<'b, T>(
        &self,
        base: impl IntoIterator<Item = (&'b str, T)>,
        activity: impl Fn(&mut T) -> &mut Activity,
        mut entry: impl FnMut(&AccountRule, &RuleBody) -> Result<T, Error>,
    ) -> Result<Vec<T>, Error> {
        let mut entries = Vec::new();
        for (name, mut original) in base {
            let versions = self.product_versions(name);
            if !versions.is_empty() {
                *activity(&mut original) = match versions {
                    [only] => Activity::ExceptOne(only.period()),
                    _ => Activity::Except(versions.iter().map(|rule| rule.period()).collect()),
                };
            }
            entries.push(original);
            for rule in versions {
                if let Some(body) = rule.body() {
                    entries.push(entry(rule, body)?);
                }
            }
        }
        for (_, versions) in &self.added {
            for rule in versions {
                if let Some(body) = rule.body() {
                    entries.push(entry(rule, body)?);
                }
            }
        }
        Ok(entries)
    }
}

impl<T> Version<T> {
    fn new(rule: &AccountRule, value: T) -> Self {
        Self {
            period: rule.period(),
            value,
            id: rule.id.clone(),
        }
    }
}

fn rule_source(rule: &AccountRule) -> Source {
    let id = rule.id.clone();
    if matches!(rule.action, RuleAction::Add(_)) {
        Source::Added { id }
    } else {
        Source::Replaced { id }
    }
}

fn rate_versions(rules: &[&AccountRule]) -> Vec<RateVersion> {
    let mut versions: Vec<_> = rules
        .iter()
        .filter_map(|rule| {
            let Some(RuleBody::Rate { name, tiers }) = rule.body() else {
                return None;
            };
            let rate = RateType {
                name: name.clone(),
                tiers: BTreeMap::from([(Date::MIN, tiers.clone())]),
            };
            Some(Version::new(rule, Arc::new(rate)))
        })
        .collect();
    versions.sort_unstable_by_key(|v| v.period.from);
    versions
}

impl Plan {
    fn index_due_schedules(&mut self) {
        for entry in self.scheduled_sod.iter_mut().chain(&mut self.scheduled_eod) {
            let next = self.due_index.len();
            entry.due_slot = *self.due_index.entry(entry.sched).or_insert(next);
        }
        if let Some(schedule) = self.instalment_sched {
            let next = self.due_index.len();
            self.due_index
                .entry(SchedRef::Product(schedule))
                .or_insert(next);
        }
    }
}

/// Assemble an account rule plan. Schedule expressions use the plan before bodies are materialised.
pub fn plan_with_rules(
    rt: &AccountTypeRuntime,
    rules: &[AccountRule],
    account_calendars: &[String],
    include_schedules: bool,
) -> Result<Arc<Plan>, Error> {
    let mut base = rt.plan();
    if rules.is_empty() {
        return Ok(base);
    }
    let plan = Arc::make_mut(&mut base);
    plan.has_account_terms = true;
    add_schedule_rules(plan, rt, rules, account_calendars, include_schedules)?;
    add_rate_rules(plan, rt, rules);
    add_scheduled_transaction_rules(plan, rt, rules)?;
    add_trigger_rules(plan, rt, rules)?;
    plan.index_due_schedules();
    Ok(base)
}

/// Schedule rules: versions of product schedules, and the account's own schedules. Their
/// evaluated schedules are bound only when `include_schedules` is set.
fn add_schedule_rules(
    plan: &mut Plan,
    rt: &AccountTypeRuntime,
    rules: &[AccountRule],
    account_calendars: &[String],
    include_schedules: bool,
) -> Result<(), Error> {
    let p = rt.product();
    let schedules = RuleSlots::new(rules, RuleKind::Schedule);
    if include_schedules {
        for (schedule, overrides) in p.schedule_types.iter().zip(&mut plan.schedule_overrides) {
            for rule in schedules.product_versions(&schedule.name) {
                match rule.body() {
                    None => overrides.push(Version::new(rule, None)),
                    Some(RuleBody::Schedule {
                        definition,
                        evaluated: Some(s),
                    }) => {
                        let calendar =
                            bind_schedule(rt.calendars(), account_calendars, definition, s)
                                .map_err(|e| rule.error(e))?;
                        overrides.push(Version::new(
                            rule,
                            Some(BoundSchedule {
                                schedule: s.clone(),
                                calendar,
                            }),
                        ));
                    }
                    _ => {}
                }
            }
        }
    }
    let mut account_schedules = Vec::with_capacity(schedules.added.len());
    for (name, versions) in &schedules.added {
        let mut bound_versions = Vec::new();
        if include_schedules {
            for rule in versions {
                if let Some(RuleBody::Schedule {
                    definition,
                    evaluated: Some(s),
                }) = rule.body()
                {
                    let calendar = bind_schedule(rt.calendars(), account_calendars, definition, s)
                        .map_err(|e| rule.error(e))?;
                    bound_versions.push(Version::new(
                        rule,
                        BoundSchedule {
                            schedule: s.clone(),
                            calendar,
                        },
                    ));
                }
            }
        }
        account_schedules.push(((*name).into(), bound_versions));
    }
    plan.account_schedules = account_schedules;
    Ok(())
}

/// Rate rules: versions of product rate tables, and the account's own tables.
fn add_rate_rules(plan: &mut Plan, rt: &AccountTypeRuntime, rules: &[AccountRule]) {
    let p = rt.product();
    let rates = RuleSlots::new(rules, RuleKind::Rate);
    for (table, overrides) in p.rates.iter().zip(&mut plan.rate_overrides) {
        *overrides = rate_versions(rates.product_versions(&table.name));
    }
    plan.added_rates = rates
        .added
        .iter()
        .map(|(name, versions)| ((*name).into(), rate_versions(versions)))
        .collect();
}

/// Scheduled-transaction rules: versions of the product's scheduled transactions, and the
/// account's own, each in its timing's list.
fn add_scheduled_transaction_rules(
    plan: &mut Plan,
    rt: &AccountTypeRuntime,
    rules: &[AccountRule],
) -> Result<(), Error> {
    let p = rt.product();
    let scheduled_rules = RuleSlots::new(rules, RuleKind::ScheduledTransaction);
    let mut start_of_day_base = std::mem::take(&mut plan.scheduled_sod).into_iter();
    let mut end_of_day_base = std::mem::take(&mut plan.scheduled_eod).into_iter();
    let base_scheduled = p.scheduled_transactions.iter().map(|s| {
        let entry = match s.timing {
            Timing::StartOfDay => start_of_day_base
                .next()
                .expect("matching start-of-day entry"),
            Timing::EndOfDay => end_of_day_base.next().expect("matching end-of-day entry"),
        };
        (s.name.as_str(), entry)
    });
    let all_scheduled = scheduled_rules.posting_entries(
        base_scheduled,
        |entry| &mut entry.active,
        |rule, body| {
            let RuleBody::ScheduledTransaction(s) = body else {
                unreachable!()
            };
            let sched = if let Some(name) = s.schedule.strip_prefix("account:") {
                SchedRef::Account(
                    plan.account_schedules
                        .iter()
                        .position(|(key, _)| key == name)
                        .ok_or_else(|| rule.error(format!("no account schedule '{name}'")))?,
                )
            } else {
                SchedRef::Product(p.schedule_type(&s.schedule).map_err(|e| rule.error(e))?)
            };
            Ok(ScheduledEntry {
                sched,
                due_slot: 0,
                timing: s.timing,
                tt: p
                    .transaction_type(&s.transaction_type)
                    .map_err(|e| rule.error(e))?,
                expr: compile_account_expr(rt, &s.amount_expression).map_err(|e| rule.error(e))?,
                active: Activity::Within(rule.period()),
                name: s.name.clone(),
                source: rule_source(rule),
            })
        },
    )?;
    for entry in all_scheduled {
        match entry.timing {
            Timing::StartOfDay => plan.scheduled_sod.push(entry),
            Timing::EndOfDay => plan.scheduled_eod.push(entry),
        }
    }
    Ok(())
}

/// Trigger rules: versions of the product's triggers, and the account's own, in their order.
fn add_trigger_rules(
    plan: &mut Plan,
    rt: &AccountTypeRuntime,
    rules: &[AccountRule],
) -> Result<(), Error> {
    let p = rt.product();
    let triggers = RuleSlots::new(rules, RuleKind::Trigger);
    let mut product_triggers: Vec<_> = plan
        .triggers
        .iter_mut()
        .flat_map(|bucket| bucket.drain(..))
        .collect();
    product_triggers.sort_unstable_by_key(|entry| entry.order);
    let resolved = triggers.posting_entries(
        p.triggered_transactions
            .iter()
            .map(|t| t.name.as_str())
            .zip(product_triggers),
        |entry| &mut entry.active,
        |rule, body| {
            let RuleBody::Trigger(t) = body else {
                unreachable!()
            };
            Ok(TriggerEntry {
                generated: p
                    .transaction_type(&t.generated)
                    .map_err(|e| rule.error(e))?,
                expr: compile_account_expr(rt, &t.amount_expression).map_err(|e| rule.error(e))?,
                active: Activity::Within(rule.period()),
                name: t.name.clone(),
                source: rule_source(rule),
                on: p.transaction_type(&t.trigger).map_err(|e| rule.error(e))?,
                order: 0,
            })
        },
    )?;
    for (order, mut entry) in resolved.into_iter().enumerate() {
        entry.order = order;
        plan.triggers[entry.on].push(entry);
    }
    Ok(())
}

/// Evaluate only newly attached schedule bodies against the final rule set.
pub fn evaluate_schedule_bodies(
    rt: &AccountTypeRuntime,
    acc: &mut AccountCore,
    before: &[AccountRule],
) -> Result<(), Error> {
    let existing: HashSet<_> = before.iter().map(|rule| rule.id.as_str()).collect();
    let has_new_schedule = |rule: &AccountRule| {
        !rule.is_empty()
            && matches!(rule.body(), Some(RuleBody::Schedule { .. }))
            && !existing.contains(rule.id.as_str())
    };
    if !acc.rules_slice().iter().any(has_new_schedule) {
        return Ok(());
    }
    let mut scratch = acc.clone();
    scratch.positions.fill(Decimal::ZERO);
    scratch.plan = plan_with_rules(rt, acc.rules_slice(), &acc.calendar_names, false)?;
    for rule in acc
        .rules_mut()
        .iter_mut()
        .filter(|rule| has_new_schedule(rule))
    {
        let (RuleAction::Add(RuleBody::Schedule {
            definition,
            evaluated,
        })
        | RuleAction::Replace(RuleBody::Schedule {
            definition,
            evaluated,
        })) = &mut rule.action
        else {
            unreachable!()
        };
        scratch.set_frame(rule.effective_from, None);
        let eval =
            |src: &str| eval_expr(rt.expressions(), &compile_account_expr(rt, src)?, &scratch);
        let schedule = evaluate_schedule_with(definition, eval)
            .map_err(|e| Error::InvalidRule(format!("rule {}: {e}", rule.id)))?;
        *evaluated = Some(schedule);
    }
    Ok(())
}

#[inline]
pub fn eval_expr(b: &Expressions, expr: &Expr, acc: &AccountCore) -> Result<Value, Error> {
    match expr {
        Expr::Product(id) => b.eval(*id, acc),
        Expr::Program(program) => Ok(program.eval(acc)?),
        Expr::Const(amount) => Ok(Value::Num(*amount)),
    }
}

/// Each transaction type's posting rules, with positions as indexes.
fn product_posting_rules(p: &AccountType) -> Result<Vec<Vec<(Op, usize)>>, Error> {
    let mut tx_rules = Vec::new();
    for t in &p.transaction_types {
        tx_rules.push(
            t.rules
                .iter()
                .map(|(op, pos)| Ok((*op, product_index_of(&p.positions, pos, "position")?)))
                .collect::<Result<Vec<_>, Error>>()?,
        );
    }
    Ok(tx_rules)
}

/// The positions each transaction type's posting rules touch, in first-use order.
fn touched_positions(tx_rules: &[Vec<(Op, usize)>]) -> Vec<Vec<usize>> {
    tx_rules
        .iter()
        .map(|rules| {
            let mut v: Vec<usize> = Vec::new();
            for &(_, pos) in rules {
                if !v.contains(&pos) {
                    v.push(pos);
                }
            }
            v
        })
        .collect()
}

/// The product's triggers, bucketed by the transaction type that fires them.
fn product_triggers(p: &AccountType, b: &Expressions) -> Result<Vec<Vec<TriggerEntry>>, Error> {
    let mut triggers = vec![Vec::new(); p.transaction_types.len()];
    for (order, t) in p.triggered_transactions.iter().enumerate() {
        let on = p.product_transaction_type(&t.trigger)?;
        triggers[on].push(TriggerEntry {
            generated: p.product_transaction_type(&t.generated)?,
            expr: expr_id(b, &t.amount_expression).map(Expr::Product)?,
            active: Activity::Always,
            name: t.name.clone(),
            source: Source::Product,
            on,
            order,
        });
    }
    Ok(triggers)
}

/// The product's scheduled transactions: start-of-day, then end-of-day.
fn product_scheduled(
    p: &AccountType,
    b: &Expressions,
) -> Result<(Vec<ScheduledEntry>, Vec<ScheduledEntry>), Error> {
    let mut start_of_day = Vec::new();
    let mut end_of_day = Vec::new();
    for s in &p.scheduled_transactions {
        let schedule = p.product_schedule_type(&s.schedule)?;
        let entry = ScheduledEntry {
            sched: SchedRef::Product(schedule),
            due_slot: schedule,
            timing: s.timing,
            tt: p.product_transaction_type(&s.transaction_type)?,
            expr: expr_id(b, &s.amount_expression).map(Expr::Product)?,
            active: Activity::Always,
            name: s.name.clone(),
            source: Source::Product,
        };
        match s.timing {
            Timing::StartOfDay => start_of_day.push(entry),
            Timing::EndOfDay => end_of_day.push(entry),
        }
    }
    Ok((start_of_day, end_of_day))
}

/// The position or named formula called `name`. A named formula must give a number, as far as its
/// type is known.
fn solve_target(p: &AccountType, b: &Expressions, name: &str) -> Result<SolveTarget, Error> {
    if let Some(i) = p.positions.iter().position(|n| n == name) {
        return Ok(SolveTarget::Position(i));
    }
    let i = p
        .named_formulas
        .iter()
        .position(|f| f.name == name)
        .ok_or_else(|| {
            Error::InvalidProduct(format!("unknown position or named formula '{name}'"))
        })?;
    match b.named().result_type(i) {
        Some(ty) if ty != Type::Number => Err(Error::InvalidProduct(format!(
            "the instalment is solved for named formula '{name}', which must be a number, not a {ty}"
        ))),
        _ => Ok(SolveTarget::Formula(i)),
    }
}

pub fn build_product_plan(
    p: &AccountType,
    b: &Expressions,
    runtime_id: u64,
) -> Result<Plan, Error> {
    let expr = |src: &str| expr_id(b, src).map(Expr::Product);
    let tx_rules = product_posting_rules(p)?;
    let tx_positions = touched_positions(&tx_rules);
    let triggers = product_triggers(p, b)?;
    let (start_of_day, end_of_day) = product_scheduled(p, b)?;
    Ok(Plan {
        runtime_id,
        tx_names: p.transaction_types.iter().map(|t| t.name.clone()).collect(),
        tx_rules,
        tx_max_precision: p
            .transaction_types
            .iter()
            .map(|t| t.maximum_precision)
            .collect(),
        tx_sets_position: p
            .transaction_types
            .iter()
            .map(|t| t.rules.iter().any(|(op, _)| matches!(op, Op::Set)))
            .collect(),
        scheduled_sod: start_of_day,
        scheduled_eod: end_of_day,
        triggers,
        instalment: match &p.instalment {
            None => None,
            Some(i) => Some((
                i.timing,
                p.product_transaction_type(&i.transaction_type)?,
                solve_target(p, b, &i.solve_for_zero)?,
                product_index_of(&p.dates, &i.solve_for_date, "date")?,
            )),
        },
        tx_positions,
        validations: p
            .transaction_types
            .iter()
            .map(|t| t.validations.iter().map(|r| expr(&r.expression)).collect())
            .collect::<Result<_, Error>>()?,
        constraints: p
            .constraints
            .iter()
            .map(|r| expr(&r.expression))
            .collect::<Result<_, Error>>()?,
        instalment_sched: p
            .instalment
            .as_ref()
            .map(|i| p.product_schedule_type(&i.schedule))
            .transpose()?,
        schedule_overrides: vec![Vec::new(); p.schedule_types.len()],
        schedule_segments: vec![Vec::new(); p.schedule_types.len()],
        rate_overrides: vec![Vec::new(); p.rates.len()],
        ..Plan::default()
    })
}
