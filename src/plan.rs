//! Compiled product rules and the activity periods used to resolve plan entries.
use crate::engine::{
    Account, AccountType, Op, RateType, Timing, evaluate_schedule, expr_id, index_of,
};
use crate::expressions::Expressions;
use crate::runtime::AccountTypeRuntime;
use crate::schedule::Schedule;
use jiff::civil::Date;
use rust_decimal::Decimal;
use safe_expr::{Error, Program, Value};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

pub(crate) static NEXT_RUNTIME_ID: AtomicU64 = AtomicU64::new(1);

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
    pub fn contains(&self, d: Date) -> bool {
        self.from <= d && self.to.is_none_or(|to| d < to)
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Activity {
    Always,
    #[allow(dead_code, reason = "constructed when account rules are attached")]
    Within(Vec<Period>),
    #[allow(dead_code, reason = "constructed when account rules are attached")]
    Except(Vec<Period>),
}

impl Activity {
    pub(crate) fn on(&self, d: Date) -> bool {
        match self {
            Self::Always => true,
            Self::Within(periods) => periods.iter().any(|period| period.contains(d)),
            Self::Except(periods) => !periods.iter().any(|period| period.contains(d)),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Expr {
    Product(usize),
    #[allow(
        dead_code,
        reason = "constructed when account expressions are compiled"
    )]
    Program(Arc<Program<Account>>),
    #[allow(dead_code, reason = "constructed for account expression literals")]
    Const(Decimal),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum SchedRef {
    Product(usize),
    #[allow(dead_code, reason = "constructed when account schedules are attached")]
    Account(usize),
}

#[derive(Debug, Clone)]
pub(crate) struct ScheduledEntry {
    pub(crate) sched: SchedRef,
    pub(crate) timing: Timing,
    pub(crate) tt: usize,
    pub(crate) expr: Expr,
    pub(crate) active: Activity,
}

#[derive(Debug, Clone)]
pub(crate) struct TriggerEntry {
    pub(crate) generated: usize,
    pub(crate) expr: Expr,
    pub(crate) active: Activity,
}

type ScheduleVersion = (Period, Schedule);
type ScheduleSegment = (Date, Schedule);
type RateVersion = (Period, Arc<RateType>);

/// A product's compiled plan. A serde-restored account starts with an empty plan (id zero).
#[derive(Debug, Clone, Default)]
pub(crate) struct Plan {
    pub(crate) runtime_id: u64,
    pub(crate) tx_names: Vec<String>,
    pub(crate) tx_rules: Vec<Vec<(Op, usize)>>,
    pub(crate) tx_max_precision: Vec<bool>,
    pub(crate) tx_positions: Vec<Vec<usize>>,
    pub(crate) scheduled: Vec<ScheduledEntry>,
    pub(crate) triggers: Vec<Vec<TriggerEntry>>,
    // Timing, transaction type, position and solve date index.
    pub(crate) instalment: Option<(Timing, usize, usize, usize)>,
    pub(crate) instalment_sched: Option<usize>,
    pub(crate) validations: Vec<Vec<Expr>>,
    pub(crate) constraints: Vec<Expr>,
    pub(crate) schedule_overrides: Vec<Vec<(Period, Option<Schedule>)>>,
    pub(crate) schedule_segments: Vec<Vec<ScheduleSegment>>,
    pub(crate) account_schedules: Vec<(String, Vec<ScheduleVersion>)>,
    pub(crate) rate_overrides: Vec<Vec<RateVersion>>,
    #[allow(dead_code, reason = "read by the account rate namespace")]
    pub(crate) added_rates: Vec<(String, Vec<RateVersion>)>,
    pub(crate) has_account_terms: bool,
}

impl Plan {
    pub(crate) fn is_due(&self, acc: &Account, sched: SchedRef, d: Date) -> bool {
        match sched {
            SchedRef::Product(i) => {
                if let Some((_, replacement)) = self.schedule_overrides[i]
                    .iter()
                    .find(|(period, _)| period.contains(d))
                {
                    return replacement.as_ref().is_some_and(|s| s.is_due_on(d));
                }
                let schedule = self.schedule_segments[i]
                    .iter()
                    .rev()
                    .find(|(from, _)| *from <= d)
                    .map_or(&acc.schedules[i], |(_, schedule)| schedule);
                schedule.is_due_on(d)
            }
            SchedRef::Account(i) => self.account_schedules[i]
                .1
                .iter()
                .find(|(period, _)| period.contains(d))
                .is_some_and(|(_, schedule)| schedule.is_due_on(d)),
        }
    }

    pub(crate) fn rate_for<'a>(
        &'a self,
        product: &'a [Arc<RateType>],
        i: usize,
        d: Date,
    ) -> &'a RateType {
        self.rate_overrides
            .get(i)
            .and_then(|versions| versions.iter().find(|(period, _)| period.contains(d)))
            .map_or(product[i].as_ref(), |(_, rate)| rate.as_ref())
    }

    #[allow(dead_code, reason = "called by the account rate namespace")]
    pub(crate) fn added_rate(&self, name: &str, d: Date) -> Option<&RateType> {
        let (_, versions) = self.added_rates.iter().find(|(key, _)| key == name)?;
        versions
            .iter()
            .find(|(period, _)| period.contains(d))
            .map(|(_, rate)| rate.as_ref())
    }
}

/// Schedule boundaries are the start date and the effective dates of all dated account dates.
pub(crate) fn boundary_dates(acc: &Account) -> Vec<Date> {
    let mut dates = vec![acc.start_date];
    dates.extend(
        acc.dated_dates
            .iter()
            .flatten()
            .flat_map(|series| series.keys().copied()),
    );
    dates.sort_unstable();
    dates.dedup();
    dates
}

/// Derive product schedule segments after the start-date schedules stored on the account.
pub(crate) fn build_segments(
    p: &AccountType,
    b: &Expressions,
    acc: &Account,
    supplied: &[bool],
) -> Result<Vec<Vec<ScheduleSegment>>, Error> {
    let mut segments = vec![Vec::new(); p.schedule_types.len()];
    let boundaries = boundary_dates(acc);
    let later = boundaries.partition_point(|&date| date <= acc.start_date);
    if later == boundaries.len() {
        return Ok(segments);
    }

    let mut scratch = acc.clone();
    scratch.positions.fill(Decimal::ZERO);
    for &boundary in &boundaries[later..] {
        for (i, (schedule_type, schedule_segments)) in
            p.schedule_types.iter().zip(&mut segments).enumerate()
        {
            if supplied.get(i).copied().unwrap_or_default() {
                continue;
            }
            scratch.set_frame(boundary, None);
            schedule_segments.push((boundary, evaluate_schedule(schedule_type, b, &scratch)?));
        }
    }
    Ok(segments)
}

/// Reuse the product plan unless dated account dates require separate schedule segments.
pub(crate) fn account_plan(rt: &AccountTypeRuntime, acc: &Account) -> Result<Arc<Plan>, Error> {
    let mut plan = rt.plan()?;
    if acc.dated_dates.iter().any(Option::is_some) {
        let segments =
            build_segments(rt.product(), rt.expressions(), acc, &acc.supplied_schedules)?;
        let plan = Arc::make_mut(&mut plan);
        plan.schedule_segments = segments;
        plan.has_account_terms = true;
    }
    Ok(plan)
}

pub(crate) fn eval_expr(b: &Expressions, expr: &Expr, acc: &Account) -> Result<Value, Error> {
    match expr {
        Expr::Product(id) => b.eval(*id, acc),
        Expr::Program(program) => program.eval(acc),
        Expr::Const(amount) => Ok(Value::Num(*amount)),
    }
}

pub(crate) fn build_product_plan(
    p: &AccountType,
    b: &Expressions,
    runtime_id: u64,
) -> Result<Plan, Error> {
    let expr = |src: &str| expr_id(b, src).map(Expr::Product);
    let mut tx_rules = Vec::new();
    for t in &p.transaction_types {
        tx_rules.push(
            t.rules
                .iter()
                .map(|(op, pos)| Ok((*op, index_of(&p.positions, pos, "position")?)))
                .collect::<Result<Vec<_>, Error>>()?,
        );
    }
    let tx_positions = tx_rules
        .iter()
        .map(|rules: &Vec<(Op, usize)>| {
            let mut v: Vec<usize> = Vec::new();
            for &(_, pos) in rules {
                if !v.contains(&pos) {
                    v.push(pos);
                }
            }
            v
        })
        .collect();
    let mut triggers = vec![Vec::new(); p.transaction_types.len()];
    for t in &p.triggered_transactions {
        triggers[p.transaction_type(&t.trigger)?].push(TriggerEntry {
            generated: p.transaction_type(&t.generated)?,
            expr: expr(&t.amount_expression)?,
            active: Activity::Always,
        });
    }
    Ok(Plan {
        runtime_id,
        tx_names: p.transaction_types.iter().map(|t| t.name.clone()).collect(),
        tx_rules,
        tx_max_precision: p
            .transaction_types
            .iter()
            .map(|t| t.maximum_precision)
            .collect(),
        scheduled: p
            .scheduled_transactions
            .iter()
            .map(|s| {
                Ok(ScheduledEntry {
                    sched: SchedRef::Product(p.schedule_type(&s.schedule)?),
                    timing: s.timing,
                    tt: p.transaction_type(&s.transaction_type)?,
                    expr: expr(&s.amount_expression)?,
                    active: Activity::Always,
                })
            })
            .collect::<Result<_, Error>>()?,
        triggers,
        instalment: match &p.instalment {
            None => None,
            Some(i) => Some((
                i.timing,
                p.transaction_type(&i.transaction_type)?,
                index_of(&p.positions, &i.solve_for_zero_position, "position")?,
                index_of(&p.dates, &i.solve_for_date, "date")?,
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
        // An unknown instalment schedule is reported during forecast derivation, as before.
        instalment_sched: p
            .instalment
            .as_ref()
            .and_then(|i| p.schedule_type(&i.schedule).ok()),
        schedule_overrides: vec![Vec::new(); p.schedule_types.len()],
        schedule_segments: vec![Vec::new(); p.schedule_types.len()],
        rate_overrides: vec![Vec::new(); p.rates.len()],
        ..Plan::default()
    })
}
