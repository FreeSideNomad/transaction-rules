//! `AccountTypeRuntime`: an [`AccountType`] (pure, serialisable data) plus the code it needs,
//! compiled and ready to open and value accounts.
//!
//! ```text
//! let product = AccountTypeRuntime::builder(account_type)          // e.g. loaded from JSON
//!     .function("pmt", Arity::Exact(3), pmt)
//!     .namespace(per_account::<Customer>("customer").field("discount", |c| Ok(Value::Num(c.discount))))
//!     .build()?;                                                   // unknown names fail here
//! let mut acc = product.open(params)?;
//! let solved = product.calculate_payment(&mut acc, true)?;
//! ```
use crate::account::{
    AccountCore, ForecastAccount, LiveAccount, OpenParams, SolveWindow, check_interval,
};
use crate::calendars::{CalendarRegistration, CalendarRegistry, compute_calendar_hash};
use crate::error::Error;
use crate::expressions::{AccountExpressions, Expressions};
use crate::forecast;
use crate::live::{self, Pending, PostOutcome};
use crate::model::{self, AccountType, ExternalTransaction, RateType, Transaction};
use crate::namespaces::{
    ACCOUNT_RATE_ROOT, AccountRateNamespace, RateMethods, reserved_rate_root_error,
    standard_environment, standard_rate_methods,
};
use crate::plan::{NEXT_RUNTIME_ID, Plan, SchedRef, account_plan, build_product_plan};
use crate::rules::{AccountChange, AccountRule, CheckCtx, Resolved, apply_to_clone, check_load};
use crate::schedule::Schedule;
use crate::solver::{self, Solved};
use crate::state::{self, AccountState};
use business_calendar::{BusinessDayCalculator, Calendar, CalendarIndex};
use jiff::civil::Date;
use rust_decimal::Decimal;
use safe_expr::{Arity, Environment, Namespace, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

type Registration = Box<dyn FnOnce(&mut Environment<AccountCore>)>;

mod sealed {
    use super::*;

    pub trait Sealed {
        fn apply_changes(
            &mut self,
            rt: &AccountTypeRuntime,
            changes: &[AccountChange],
            history: &[Transaction],
        ) -> Result<Applied, Error>;
    }
}

/// An account that accepts [`AccountChange`] batches via [`AccountTypeRuntime::apply_changes`].
///
/// Implemented for [`LiveAccount`] and [`ForecastAccount`]. Sealed: cannot be implemented outside
/// this crate.
pub trait ChangeableAccount: sealed::Sealed {}

impl sealed::Sealed for LiveAccount {
    fn apply_changes(
        &mut self,
        rt: &AccountTypeRuntime,
        changes: &[AccountChange],
        history: &[Transaction],
    ) -> Result<Applied, Error> {
        rt.apply_changes_live(self, changes, history)
    }
}

impl ChangeableAccount for LiveAccount {}

impl sealed::Sealed for ForecastAccount {
    fn apply_changes(
        &mut self,
        rt: &AccountTypeRuntime,
        changes: &[AccountChange],
        _history: &[Transaction],
    ) -> Result<Applied, Error> {
        rt.apply_changes_forecast(self, changes)
    }
}

impl ChangeableAccount for ForecastAccount {}

/// The result of applying an account change batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Applied {
    /// The instalment solve result, when the batch re-solves payments.
    pub solved: Option<Solved>,
}

/// An [`AccountType`] with every expression compiled, ready to open, forecast and solve accounts.
///
/// Build one with [`AccountTypeRuntime::new`] (built-in names only) or
/// [`AccountTypeRuntime::builder`] to register application functions, variables and objects.
pub struct AccountTypeRuntime {
    product: AccountType,
    pub(crate) shape_hash: u64,
    expressions: Expressions,
    pub(crate) account_expressions: AccountExpressions,
    pub(crate) rate_methods: RateMethods,
    calendars: CalendarRegistry,
    /// Compiled product plan.
    plan: Arc<Plan>,
}

impl std::fmt::Debug for AccountTypeRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "AccountTypeRuntime({}, {:?})",
            self.product.name, self.expressions
        )
    }
}

/// Collects application registrations; [`build`](RuntimeBuilder::build) compiles every expression.
pub struct RuntimeBuilder {
    product: AccountType,
    rate_methods: RateMethods,
    registrations: Vec<Registration>,
    calendars: Vec<CalendarRegistration>,
    default_calendars: Option<Vec<String>>,
    expression_cache_capacity: usize,
}

impl RuntimeBuilder {
    /// Register a concrete [`Calendar`] for business-day schedule adjustment.
    pub fn calendar(mut self, calendar: Calendar) -> Self {
        self.calendars
            .push(CalendarRegistration::Concrete(calendar));
        self
    }

    /// Register a custom [`BusinessDayCalculator`] under `name`, referenced directly without
    /// scanning the date range (implementations must be pure and deterministic).
    pub fn calendar_calculator(
        mut self,
        name: impl Into<String>,
        calculator: Arc<dyn BusinessDayCalculator>,
    ) -> Self {
        self.calendars.push(CalendarRegistration::Custom {
            name: name.into(),
            calculator,
        });
        self
    }

    /// Set a single default calendar by registered name (replaces any prior default selection).
    pub fn default_calendar(mut self, name: impl Into<String>) -> Self {
        self.default_calendars = Some(vec![name.into()]);
        self
    }

    /// Set the default calendars by registered name (joint intersection; replaces any prior
    /// default selection).
    pub fn default_calendars<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.default_calendars = Some(names.into_iter().map(Into::into).collect());
        self
    }
    /// A standalone function, e.g. `pmt(rate, n, pv)`.
    pub fn function<F>(mut self, name: &str, arity: Arity, f: F) -> Self
    where
        F: Fn(&[Value]) -> Result<Value, Error> + Send + Sync + 'static,
    {
        let name = name.to_string();
        self.registrations.push(Box::new(move |env| {
            env.function(&name, arity, move |args| {
                f(args).map_err(Error::into_safe_expr)
            });
        }));
        self
    }

    /// A top-level variable computed from the account, e.g. `basis`.
    pub fn variable<F>(mut self, name: &str, f: F) -> Self
    where
        F: Fn(&AccountCore) -> Result<Value, Error> + Send + Sync + 'static,
    {
        let name = name.to_string();
        self.registrations.push(Box::new(move |env| {
            env.variable(&name, move |acc| f(acc).map_err(Error::into_safe_expr));
        }));
        self
    }

    /// An object namespace, e.g. `calendar.is_business_day(d)` or a per-account `customer`.
    /// Registering a built-in root (`account`, ...) replaces it.
    /// The root `accountRate` is reserved for account rate tables.
    pub fn namespace<N: Namespace<AccountCore> + 'static>(mut self, ns: N) -> Self {
        self.registrations.push(Box::new(move |env| {
            env.namespace(ns);
        }));
        self
    }

    /// An extra method on every rate table: `accountType.<rate>.<name>(..)`.
    pub fn rate_method<F>(mut self, name: &str, arity: Arity, f: F) -> Self
    where
        F: Fn(&RateType, &[Value]) -> Result<Value, Error> + Send + Sync + 'static,
    {
        self.rate_methods.register(name, arity, move |rate, args| {
            f(rate, args).map_err(Error::into_safe_expr)
        });
        self
    }

    /// Full control over the environment, for anything not covered above.
    pub fn environment<F: FnOnce(&mut Environment<AccountCore>) + 'static>(mut self, f: F) -> Self {
        self.registrations.push(Box::new(f));
        self
    }

    /// Limit the number of cached account-rule expressions. The default is 100,000.
    ///
    /// When the cache fills it is cleared on the next miss. Zero disables caching.
    pub fn expression_cache_capacity(mut self, n: usize) -> Self {
        self.expression_cache_capacity = n;
        self
    }

    /// Compile every product expression and validate calendar registrations.
    ///
    /// # Errors
    ///
    /// A formula does not parse, uses an unknown name or calls something with the wrong number
    /// of arguments. Duplicate names within a kind of rule, invalid or unresolved calendar
    /// registrations, trigger cycles and registration of the reserved `accountRate` namespace also
    /// cause errors.
    pub fn build(self) -> Result<AccountTypeRuntime, Error> {
        model::check_names(&self.product)?;
        let calendars =
            CalendarRegistry::build(self.calendars, self.default_calendars, &self.product)?;
        model::check_trigger_cycles(&self.product)?;
        model::check_kinds(&self.product)?;
        let mut product_env = standard_environment(&self.product, self.rate_methods.clone());
        for r in self.registrations {
            r(&mut product_env);
        }
        if product_env.has_namespace(ACCOUNT_RATE_ROOT) {
            return Err(reserved_rate_root_error());
        }
        let mut account_env = product_env.clone();
        account_env.namespace(AccountRateNamespace::permissive(self.rate_methods.clone()));
        let expressions = Expressions::prepare_with(&self.product, product_env)?;
        let runtime_id = NEXT_RUNTIME_ID.fetch_add(1, Ordering::Relaxed);
        let plan = Arc::new(build_product_plan(&self.product, &expressions, runtime_id)?);
        let shape_hash = self.product.shape_hash();
        Ok(AccountTypeRuntime {
            product: self.product,
            shape_hash,
            expressions,
            account_expressions: AccountExpressions::new(
                account_env,
                self.expression_cache_capacity,
            ),
            rate_methods: self.rate_methods,
            calendars,
            plan,
        })
    }
}

impl AccountTypeRuntime {
    /// Start registering application names for `product`.
    pub fn builder(product: AccountType) -> RuntimeBuilder {
        RuntimeBuilder {
            product,
            rate_methods: standard_rate_methods(),
            registrations: Vec::new(),
            calendars: Vec::new(),
            default_calendars: None,
            expression_cache_capacity: AccountExpressions::DEFAULT_CAPACITY,
        }
    }

    /// A runtime with the built-in names only.
    ///
    /// # Errors
    ///
    /// As [`RuntimeBuilder::build`].
    pub fn new(product: AccountType) -> Result<Self, Error> {
        Self::builder(product).build()
    }

    pub(crate) fn calendars(&self) -> &CalendarRegistry {
        &self.calendars
    }

    /// Look up a compiled calendar index registered on this runtime by name.
    pub fn calendar(&self, name: &str) -> Option<&CalendarIndex> {
        self.calendars.get(name)
    }

    /// The runtime's canonical default calendar names (empty if no default was configured).
    pub fn default_calendar_names(&self) -> &[String] {
        self.calendars.defaults()
    }

    /// Resolve the effective canonical calendar names for `schedule` on `value_date`, or `None` if
    /// the schedule is unadjusted or inactive on `value_date`.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or runtime, or `schedule` is unknown.
    pub fn effective_calendar_names<'a>(
        &'a self,
        account: &'a AccountCore,
        schedule: &str,
        value_date: Date,
    ) -> Result<Option<&'a [String]>, Error> {
        self.check_core(account)?;
        let sched = self.resolve_schedule_ref(account, schedule)?;
        Ok(account
            .plan
            .resolve_schedule(account, sched, value_date)
            .and_then(|r| r.calendar.map(|b| b.names.as_ref())))
    }

    /// Check stored account rules against this runtime's product (using no account-level calendar
    /// override) before loading or deploying them.
    ///
    /// # Errors
    ///
    /// A rule has an invalid period, name, expression, identity, overlap, transaction kind,
    /// trigger cycle, calendar binding, or rate tier shape.
    pub fn check_rules(&self, rules: &[AccountRule]) -> Result<(), Error> {
        self.check_rules_with_calendars(rules, &[])
    }

    /// Check stored account rules against this runtime's product with explicit account-level
    /// calendar selection.
    ///
    /// # Errors
    ///
    /// `account_calendars` references an unknown or invalid calendar, or a rule has an invalid
    /// period, name, expression, identity, overlap, transaction kind, trigger cycle, calendar
    /// binding, or rate tier shape.
    pub fn check_rules_with_calendars(
        &self,
        rules: &[AccountRule],
        account_calendars: &[String],
    ) -> Result<(), Error> {
        let canonical = self
            .calendars
            .validate_and_canonicalize(account_calendars, "account")
            .map_err(Error::InvalidParams)?;
        check_load(
            &CheckCtx {
                p: &self.product,
                rt: self,
                start_date: None,
                check_evaluated: true,
                calendar_names: &canonical,
            },
            rules,
        )
    }

    fn resolve_schedule_ref(&self, acc: &AccountCore, name: &str) -> Result<SchedRef, Error> {
        if let Some(i) = self
            .product
            .schedule_types
            .iter()
            .position(|s| s.name == name)
        {
            return Ok(SchedRef::Product(i));
        }
        let acct_name = name.strip_prefix("account:").unwrap_or(name);
        if let Some(i) = acc
            .plan
            .account_schedules
            .iter()
            .position(|(k, _)| k == acct_name)
        {
            return Ok(SchedRef::Account(i));
        }
        Err(Error::InvalidParams(format!("unknown schedule '{name}'")))
    }

    /// The account's stored rule versions, in attach order.
    pub fn rules<'a>(&self, acc: &'a AccountCore) -> &'a [AccountRule] {
        acc.rules_slice()
    }

    /// Resolve the rules active on the given value date for an account opened by this runtime.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or runtime, or must be reopened after loading.
    pub fn resolved_on(&self, acc: &AccountCore, d: Date) -> Result<Resolved, Error> {
        self.check_core(acc)?;
        Ok(acc.plan.resolved_on(&self.product, d))
    }

    pub(crate) fn plan(&self) -> Arc<Plan> {
        self.plan.clone()
    }

    fn check_core(&self, core: &AccountCore) -> Result<(), Error> {
        if self.plan.runtime_id != 0 && self.plan.runtime_id == core.plan.runtime_id {
            return Ok(());
        }
        core.check_product(&self.product)?;
        Err(Error::AccountMismatch(
            "account was not opened or reopened by this runtime".into(),
        ))
    }

    /// A live account opened or loaded by this runtime (not one restored with serde, whose
    /// compiled plan is empty, nor one from another runtime).
    fn check_live(&self, acc: &LiveAccount) -> Result<(), Error> {
        if self.plan.runtime_id != 0 && self.plan.runtime_id == acc.core.plan.runtime_id {
            return Ok(());
        }
        acc.core.check_product(&self.product)?;
        Err(Error::AccountMismatch(
            "account was not opened or loaded by this runtime: use open_live or load_state".into(),
        ))
    }

    fn check_forecast(&self, acc: &ForecastAccount) -> Result<(), Error> {
        acc.check(&self.product, true)?;
        if self.plan.runtime_id != 0 && self.plan.runtime_id == acc.core.plan.runtime_id {
            return Ok(());
        }
        Err(Error::AccountMismatch(
            "account was not opened or reopened by this runtime".into(),
        ))
    }

    /// External postings may not be of an internal type (never stored, so a re-run would lose
    /// them).
    fn check_external(&self, tx: &ExternalTransaction) -> Result<(), Error> {
        match self
            .product
            .transaction_types
            .iter()
            .find(|t| t.name == tx.transaction_type)
        {
            Some(t) if t.internal => Err(Error::InvalidParams(format!(
                "transaction type '{}' is internal and cannot be posted externally",
                t.name
            ))),
            _ => Ok(()),
        }
    }

    fn ctx(&self) -> live::Ctx<'_> {
        live::Ctx {
            p: &self.product,
            b: &self.expressions,
            shape_hash: self.shape_hash,
        }
    }

    fn open_base(&self, params: OpenParams) -> Result<AccountCore, Error> {
        AccountCore::open_base(self, params)
    }

    /// Open a live account: its open day is its start date, and start-of-day processing for it
    /// has run.
    ///
    /// With an instalment, the account stores its instalment slots, as [`open`](Self::open)
    /// derives them, all at zero until solved with
    /// [`calculate_payment_live`](Self::calculate_payment_live) or set with
    /// [`fix_instalment_live`](Self::fix_instalment_live). Day-end processing posts each slot on
    /// its date. A start-of-day slot on the start date itself posts as part of opening, so it is
    /// history at once.
    ///
    /// # Errors
    ///
    /// As [`open`](Self::open).
    pub fn open_live(&self, params: OpenParams) -> Result<LiveAccount, Error> {
        let core = self.open_base(params)?;
        let instalments = if self.product.instalment.is_some() {
            let mut f = ForecastAccount::from_core(core.clone());
            f.derive(&self.product)?;
            f.instalments
        } else {
            Vec::new()
        };
        live::open_live(&self.ctx(), core, instalments)
    }

    /// Run end-of-day for the open day, then each following day, until `to` is the open day.
    /// `advance(acc, open day + 1)` is one day-end; `to` equal to the open day does nothing.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; `to` is before the open day; a formula fails (the
    /// account is then unchanged).
    pub fn advance(&self, acc: &mut LiveAccount, to: Date) -> Result<(), Error> {
        self.check_live(acc)?;
        live::advance(&self.ctx(), acc, to)
    }

    /// Post one external transaction on the open day: validations, the posting, its triggers,
    /// then the product's constraints. A rejection or an error leaves the account unchanged.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; the value date isn't the open day; an unknown
    /// transaction type; a formula fails.
    pub fn post(
        &self,
        acc: &mut LiveAccount,
        tx: &ExternalTransaction,
    ) -> Result<PostOutcome, Error> {
        self.check_live(acc)?;
        self.check_external(tx)?;
        live::post(&self.ctx(), acc, tx)
    }

    /// Compact state for storage. Take the postings first: untaken postings aren't part of it.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; postings not taken yet.
    pub fn save_state(&self, acc: &LiveAccount) -> Result<AccountState, Error> {
        self.check_live(acc)?;
        state::save(&self.product, self.shape_hash, acc)
    }

    /// A live account from saved state. Attach per-account objects again with
    /// [`LiveAccount::insert_extension`].
    ///
    /// # Errors
    ///
    /// Another product; another version that this one doesn't declare compatible; a different
    /// shape under the same version; lengths that don't match the product; a stored schedule uses
    /// an unsupported business-day adjustment; a stored rule is invalid under this product or a
    /// schedule segment fails to evaluate; the stored instalment dates after the open day are not
    /// the product's.
    pub fn load_state(&self, state: AccountState) -> Result<LiveAccount, Error> {
        let mut acc = state::load(&self.product, self.shape_hash, self.plan(), state)?;
        self.restore_plan(&mut acc.core)?;
        acc.check_instalments(&self.product)?;
        acc.terms_hash = acc.live_terms_hash();
        Ok(acc)
    }

    /// Rebuild the runtime plan and terms hash of a directly deserialised [`LiveAccount`]. Prefer
    /// [`save_state`](Self::save_state) and [`load_state`](Self::load_state) for new persistence.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or a version of this product with a different shape;
    /// its instalment dates after the open day are not the product's; a snapshot has the wrong number of positions; the open day
    /// is before the start date; a stored schedule uses an unsupported business-day adjustment; a
    /// stored rule is invalid; a schedule segment fails to evaluate.
    pub fn reopen_live(&self, acc: LiveAccount) -> Result<LiveAccount, Error> {
        LiveAccount::reopen_live(self, acc)
    }

    pub(crate) fn restore_plan(&self, acc: &mut AccountCore) -> Result<(), Error> {
        let p = &self.product;
        if !acc.dated_dates().is_empty() && acc.dated_dates().len() != p.dates.len() {
            return Err(Error::AccountMismatch(format!(
                "account has {} value-dated date slots but product '{}' has {}",
                acc.dated_dates().len(),
                p.name,
                p.dates.len()
            )));
        }
        if !acc.supplied_schedules.is_empty()
            && acc.supplied_schedules.len() != p.schedule_types.len()
        {
            return Err(Error::AccountMismatch(format!(
                "account has {} supplied schedule slots but product '{}' has {}",
                acc.supplied_schedules.len(),
                p.name,
                p.schedule_types.len()
            )));
        }
        acc.calendar_names = self
            .calendars
            .validate_and_canonicalize(&acc.calendar_names, "account")
            .map_err(Error::InvalidParams)?;
        for (st, s) in p.schedule_types.iter().zip(&acc.schedules) {
            check_interval(&st.name, s.interval)?;
            self.calendars
                .validate_schedule_names(&s.calendar_names, &st.name)
                .map_err(Error::InvalidParams)?;
        }
        acc.bind_base_schedules(self)?;
        acc.collapse_empty_dated();
        if acc.rules.is_none() && acc.dated_dates.is_none() {
            if acc.plan.runtime_id != self.plan.runtime_id {
                acc.plan = self.plan.clone();
            }
        } else {
            check_load(
                &CheckCtx {
                    p,
                    rt: self,
                    start_date: Some(acc.start_date),
                    check_evaluated: true,
                    calendar_names: &acc.calendar_names,
                },
                acc.rules_slice(),
            )?;
            acc.plan = account_plan(self, acc)?;
        }
        let expected_hash = compute_calendar_hash(acc);
        if acc.calendar_hash != expected_hash {
            return Err(Error::AccountMismatch(
                "account calendar bindings differ from the saved account; restore the original calendar definitions or migrate the account".into(),
            ));
        }
        Ok(())
    }

    /// Post one external transaction with a value date before the open day (at most
    /// `max_back_value_days` back): re-run the days from its value date with it included.
    /// `history` is every stored posting with a value date on or after `tx.value_date`
    /// (adjustments included), as returned earlier by `take_postings`. Returns `tx`, its
    /// triggered postings and an adjustment per (value date, recomputed type) that changed. A
    /// rejection or an error leaves the account unchanged.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; postings of an earlier call not taken yet; the value
    /// date is not before the open day, is before the start date or is too far back; a `history`
    /// posting is outside the re-run or of an unknown type; a formula fails.
    pub fn post_back_valued(
        &self,
        acc: &mut LiveAccount,
        tx: &ExternalTransaction,
        history: &[Transaction],
    ) -> Result<PostOutcome, Error> {
        self.check_live(acc)?;
        self.check_external(tx)?;
        live::post_back_valued(&self.ctx(), acc, tx, history)
    }

    /// Apply a batch of changes atomically to a [`LiveAccount`] or [`ForecastAccount`].
    ///
    /// On a [`ForecastAccount`] the batch is recorded (`history` is ignored); with an instalment,
    /// the payments on or after the batch's earliest affected date are re-solved (returned in
    /// [`Applied::solved`]), unless that date is after the maturity and the last instalment.
    ///
    /// On a [`LiveAccount`], a batch effective before the open day recomputes from its earliest
    /// affected date through the open day, excluding that day's end-of-day processing. Supply
    /// every stored posting from the earliest affected date through the open day, including
    /// adjustments. Resulting adjustments are available through
    /// [`take_postings`](Self::take_postings). A batch effective on or after the open day applies
    /// to subsequent processing and ignores `history`. An empty batch leaves the account as it
    /// was.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or runtime or must be reopened, earlier postings
    /// have not been taken on a live account, the batch is invalid, or recomputation fails or
    /// requires a missing snapshot; on a forecast account, the loan cannot be repaid by its
    /// maturity with the instalments on or after the affected date, or the re-solve fails. Any
    /// error leaves the account unchanged.
    pub fn apply_changes<A: ChangeableAccount>(
        &self,
        acc: &mut A,
        changes: &[AccountChange],
        history: &[Transaction],
    ) -> Result<Applied, Error> {
        acc.apply_changes(self, changes, history)
    }

    fn apply_changes_live(
        &self,
        acc: &mut LiveAccount,
        changes: &[AccountChange],
        history: &[Transaction],
    ) -> Result<Applied, Error> {
        self.check_live(acc)?;
        if !acc.core.transactions.is_empty() {
            return Err(Error::UntakenPostings);
        }
        if !changes.is_empty() {
            let (next_core, from) = apply_to_clone(self, &acc.core, changes)?;
            let mut next = LiveAccount {
                terms_hash: 0,
                core: next_core,
                open_day: acc.open_day,
                next_sequence: acc.next_sequence,
                snapshots: acc.snapshots.clone(),
                instalments: acc.instalments.clone(),
                adjusted_last: acc.adjusted_last,
            };
            live::apply_changes_live(&self.ctx(), &mut next, from, acc.open_day, history)?;
            let mut solved = None;
            if self.product.instalment.is_some() {
                // Re-derive the slots after the open day under the new terms and re-solve them
                // from the recomputed open-day positions; the slots before stay as they are.
                let old_window = acc.forecast_view(&self.product)?.solve_window;
                let mut view = next.forecast_view(&self.product)?;
                let a = from.max(live::next_day(acc.open_day)?);
                solved = self.resolve_after_change(&mut view, old_window, a)?;
                next.take_instalments(view);
            }
            next.terms_hash = next.live_terms_hash();
            *acc = next;
            return Ok(Applied { solved });
        }
        Ok(Applied { solved: None })
    }

    /// R7.3–R7.6: record the batch on a clone, re-derive the due dates and instalment slots,
    /// then re-solve the instalments from the batch's earliest affected date.
    fn apply_changes_forecast(
        &self,
        acc: &mut ForecastAccount,
        changes: &[AccountChange],
    ) -> Result<Applied, Error> {
        self.check_forecast(acc)?;
        if changes.is_empty() {
            return Ok(Applied { solved: None });
        }
        let old_window = acc.solve_window;
        let (next_core, a) = apply_to_clone(self, &acc.core, changes)?;
        let mut next = ForecastAccount {
            core: next_core,
            instalments: acc.instalments.clone(),
            adjusted_last: acc.adjusted_last,
            resume: None,
            opened: acc.opened,
            due: Vec::new(),
            solve_window: None,
        };
        next.derive(&self.product)?;
        let solved = self.resolve_after_change(&mut next, old_window, a)?;
        *acc = next;
        Ok(Applied { solved })
    }

    /// After a change batch whose earliest affected date is `a`: re-solve the instalments on or
    /// after `a` (R7.3–R7.6), or check that the loan is still repaid when none is left to solve.
    fn resolve_after_change(
        &self,
        next: &mut ForecastAccount,
        old_window: Option<SolveWindow>,
        a: Date,
    ) -> Result<Option<Solved>, Error> {
        let mut solved = None;
        if let Some(new_window) = next.solve_window {
            let maturity = new_window.maturity;
            let cutoff = new_window.cutoff;
            let old_maturity = old_window.map(|w| w.maturity);
            let old_cutoff = old_window.map_or(cutoff, |w| w.cutoff);
            let moved = old_maturity != Some(maturity);
            let unsolvable = || {
                if cutoff == maturity {
                    Error::UnsolvablePayment(format!(
                        "the loan cannot be repaid by its maturity {maturity}: no instalment on or after {a}"
                    ))
                } else {
                    Error::UnsolvablePayment(format!(
                        "the loan cannot be repaid by its cutoff {cutoff} (maturity {maturity}): no instalment on or after {a}"
                    ))
                }
            };
            if cutoff < a {
                // R7.5: moving maturity before A fails; otherwise if A is also past the old
                // settlement cutoff the batch is wholly after the loan (R7.3). If a shifted
                // post-maturity slot was removed/suppressed, verify the closing balance at cutoff.
                if moved {
                    return Err(unsolvable());
                } else if old_cutoff >= a {
                    let (timing, _, pos, _) = next
                        .core
                        .plan
                        .instalment
                        .expect("maturity exists only with an instalment");
                    let balance = solver::closing_balance(
                        &self.product,
                        &self.expressions,
                        next,
                        cutoff,
                        timing,
                        pos,
                    )?;
                    if balance.abs() >= Decimal::new(1, 2) {
                        return Err(unsolvable());
                    }
                    next.reset();
                }
            } else if next.has_instalment_between(a, cutoff) {
                solved = Some(solver::calculate_payment_from(
                    &self.product,
                    &self.expressions,
                    next,
                    a,
                    false,
                )?);
            } else {
                let (timing, _, pos, _) = next
                    .core
                    .plan
                    .instalment
                    .expect("maturity exists only with an instalment");
                let balance = solver::closing_balance(
                    &self.product,
                    &self.expressions,
                    next,
                    cutoff,
                    timing,
                    pos,
                )?;
                if balance.abs() >= Decimal::new(1, 2) {
                    return Err(unsolvable());
                }
                next.reset();
            }
        }
        Ok(solved)
    }

    /// The open day's day-end, computed now as if nothing else is posted on the open day: its
    /// postings, the positions after them and the next day's snapshot. The account is unchanged.
    /// Store the result with the account and close the day later with [`roll`](Self::roll).
    /// Compute the figures again after changing per-account extensions.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; a formula fails.
    pub fn pending(&self, acc: &LiveAccount) -> Result<Pending, Error> {
        self.check_live(acc)?;
        live::pending(&self.ctx(), acc)
    }

    /// Close the open day with a day-end from [`pending`](Self::pending), evaluating nothing.
    /// The account ends as [`advance`](Self::advance) to the next day would leave it, and the
    /// day-end's postings are returned by the next [`take_postings`](Self::take_postings).
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; `pending` is for another day, was computed under
    /// other account rules or another product version or shape, is stale (the account's positions
    /// or sequence changed), or doesn't match the product. The account is then unchanged.
    pub fn roll(&self, acc: &mut LiveAccount, pending: &Pending) -> Result<(), Error> {
        self.check_live(acc)?;
        live::roll(&self.ctx(), acc, pending)
    }

    /// Remove and return the postings produced since the last call (internal types excluded).
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime.
    pub fn take_postings(&self, acc: &mut LiveAccount) -> Result<Vec<Transaction>, Error> {
        self.check_live(acc)?;
        Ok(std::mem::take(&mut acc.core.transactions))
    }

    /// The account type.
    pub fn product(&self) -> &AccountType {
        &self.product
    }

    /// The compiled product expressions.
    pub fn expressions(&self) -> &Expressions {
        &self.expressions
    }

    /// Open a forecast account: check parameters, materialise schedules and instalments.
    ///
    /// # Errors
    ///
    /// `start_date` is missing; a property is missing or unknown; a date is unknown or has no
    /// value on the start date; a supplied schedule uses an unsupported business-day adjustment;
    /// a rule is invalid; a schedule expression fails or gives an interval below 1.
    pub fn open(&self, params: OpenParams) -> Result<ForecastAccount, Error> {
        let mut acc = ForecastAccount::from_core(self.open_base(params)?);
        acc.derive(&self.product)?;
        Ok(acc)
    }

    /// Make a loaded (deserialised) forecast account usable again: rebuild the state that is not
    /// serialised. Instalment amounts, including a solved payment, are kept.
    ///
    /// # Errors
    ///
    /// The account was opened with another product, or with a version of this product with a
    /// different number of positions, properties, dates, schedules or transaction types; a stored
    /// schedule uses an unsupported business-day adjustment; a stored rule is invalid; a schedule
    /// expression fails or gives an interval below 1 when rebuilding a segment.
    pub fn reopen(&self, acc: ForecastAccount) -> Result<ForecastAccount, Error> {
        ForecastAccount::reopen(self, acc)
    }

    /// Run the account forward day by day up to `to`, posting scheduled, triggered and
    /// instalment transactions. The account starts over from its start date with zero balances.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or must be reopened; a formula fails on some date
    /// (the message names the transaction type and date). The account is then left part-way.
    pub fn forecast(&self, acc: &mut ForecastAccount, to: Date) -> Result<(), Error> {
        self.check_forecast(acc)?;
        forecast::forecast(&self.product, &self.expressions, acc, to)
    }

    /// Like [`forecast`](Self::forecast), also posting external transactions grouped by date
    /// ([`group_by_date`](crate::group_by_date)).
    ///
    /// # Errors
    ///
    /// As [`forecast`](Self::forecast), and an external transaction names an unknown type.
    pub fn forecast_with_external(
        &self,
        acc: &mut ForecastAccount,
        to: Date,
        external: &BTreeMap<Date, Vec<ExternalTransaction>>,
    ) -> Result<(), Error> {
        self.check_forecast(acc)?;
        forecast::forecast_with_external(&self.product, &self.expressions, acc, to, external)
    }

    /// Solve the regular instalment so the instalment's position reaches zero on its date.
    ///
    /// Brent's method (scipy's algorithm) finds the payment; a whole-cent search then picks the
    /// smallest payment that repays in full (position `<= 0`). With `adjust_last_payment` the
    /// final instalment is reduced by the overpayment so the position ends at exactly zero.
    /// The account is left with the solved instalments applied and its positions reset.
    ///
    /// # Errors
    ///
    /// The product has no instalment; the account belongs to another product or must be
    /// reopened; a forecast fails; Brent's method finds no payment between −100,000,000 and
    /// 100,000,000 that changes the sign of the position.
    pub fn calculate_payment(
        &self,
        acc: &mut ForecastAccount,
        adjust_last_payment: bool,
    ) -> Result<Solved, Error> {
        self.check_forecast(acc)?;
        solver::calculate_payment(&self.product, &self.expressions, acc, adjust_last_payment)
    }

    /// Solve one level payment for every instalment slot on or after `from`, keeping every
    /// earlier slot at its current amount, so the instalment's position reaches zero on the
    /// maturity (the latest value of the instalment's date). `calculate_payment` is this from
    /// the start date. The account is changed only on success: on failure it keeps its
    /// instalments and positions.
    ///
    /// # Errors
    ///
    /// As [`calculate_payment`](Self::calculate_payment), and there is no calculated instalment
    /// on or after `from` and on or before the maturity.
    pub fn calculate_payment_from(
        &self,
        acc: &mut ForecastAccount,
        from: Date,
        adjust_last_payment: bool,
    ) -> Result<Solved, Error> {
        self.check_forecast(acc)?;
        solver::calculate_payment_from(
            &self.product,
            &self.expressions,
            acc,
            from,
            adjust_last_payment,
        )
    }

    /// Set the amount of every calculated (not fixed or adjusted-last) instalment, e.g. a known
    /// payment.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or runtime, or must be reopened.
    pub fn apply_calculated_instalment(
        &self,
        acc: &mut ForecastAccount,
        amount: Decimal,
    ) -> Result<(), Error> {
        self.check_forecast(acc)?;
        acc.apply_calculated_instalment_from(0, amount, true);
        Ok(())
    }

    /// Fix the instalment on `date` at `amount`. Solves, re-solves and
    /// [`apply_calculated_instalment`](Self::apply_calculated_instalment) leave fixed slots
    /// unchanged.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or runtime, or must be reopened; `date` has no
    /// instalment slot.
    pub fn fix_instalment(
        &self,
        acc: &mut ForecastAccount,
        date: Date,
        amount: Decimal,
    ) -> Result<(), Error> {
        self.check_forecast(acc)?;
        acc.fix_instalment(date, amount)
    }

    /// Clear the fixed mark on `date`'s instalment, keeping its amount until the next solve.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or runtime, or must be reopened; `date` has no
    /// instalment slot.
    pub fn unfix_instalment(&self, acc: &mut ForecastAccount, date: Date) -> Result<(), Error> {
        self.check_forecast(acc)?;
        acc.unfix_instalment(date)
    }

    /// The account's instalment slots: each date and amount, in date order. Empty for a product
    /// without an instalment or an account that was not opened or reopened.
    pub fn instalments(&self, acc: &ForecastAccount) -> Vec<(Date, Decimal)> {
        acc.instalment_list()
    }

    /// Evaluate an ad-hoc expression for `acc` on `value_date`. Compiled expressions are cached.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or runtime, or must be reopened; the expression does
    /// not compile or fails.
    pub fn evaluate(&self, acc: &AccountCore, src: &str, value_date: Date) -> Result<Value, Error> {
        self.check_core(acc)?;
        acc.set_frame(value_date, None);
        self.expressions.evaluate(src, acc)
    }

    /// The balance of a position by name.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or runtime, or must be reopened; the product has no
    /// such position.
    pub fn position(&self, acc: &AccountCore, name: &str) -> Result<Decimal, Error> {
        self.check_core(acc)?;
        acc.position(&self.product, name)
    }

    /// The start-date schedule of the account by name. Use [`schedule_dates`](Self::schedule_dates)
    /// to get the due dates across all schedule segments of a forecast account.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or runtime, or must be reopened; the product has no
    /// such schedule.
    pub fn schedule<'a>(&self, acc: &'a AccountCore, name: &str) -> Result<&'a Schedule, Error> {
        self.check_core(acc)?;
        acc.schedule(&self.product, name)
    }

    /// The due dates of a schedule by name, up to the engine's horizon.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or runtime, or must be reopened; the product has no
    /// such schedule; or calendar adjustment fails.
    pub fn schedule_dates(&self, acc: &ForecastAccount, name: &str) -> Result<Vec<Date>, Error> {
        self.check_forecast(acc)?;
        acc.schedule_dates(&self.product, name)
    }

    /// Whether `name` (a product schedule or account-added schedule) is due on `date`, using the
    /// active rule version, derived date segment, and bound calendar.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or runtime, or must be reopened; `name` is unknown;
    /// or calendar adjustment fails.
    pub fn is_schedule_due(
        &self,
        acc: &AccountCore,
        name: &str,
        date: Date,
    ) -> Result<bool, Error> {
        self.check_core(acc)?;
        let sched = self.resolve_schedule_ref(acc, name)?;
        if date < acc.start_date {
            return Ok(false);
        }
        acc.plan.is_due(acc, sched, date)
    }

    /// Effective instalment payment cutoff (`max(maturity, latest eligible shifted maturity
    /// instalment)`), or `None` if the product has no instalment.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or runtime, or must be reopened.
    pub fn payment_cutoff(&self, acc: &ForecastAccount) -> Result<Option<Date>, Error> {
        self.check_forecast(acc)?;
        Ok(acc.solve_window.map(|w| w.cutoff))
    }

    /// A forecast of a live account on a copy: from its positions on the open day (after the
    /// postings so far), the open day's end-of-day processing, then each following day up to
    /// `to`, posting scheduled, triggered and instalment transactions. The live account is not
    /// changed. The returned [`ForecastAccount`] holds only the projected postings, and its
    /// [`forecast_from`](ForecastAccount::forecast_from) is the open day: forecasting it again
    /// starts from the same live positions.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; `to` is before the open day; a formula fails.
    pub fn forecast_live(&self, acc: &LiveAccount, to: Date) -> Result<ForecastAccount, Error> {
        self.forecast_live_with_external(acc, to, &BTreeMap::new())
    }

    /// Like [`forecast_live`](Self::forecast_live), also posting external transactions grouped by
    /// date ([`group_by_date`](crate::group_by_date)) on or after the open day.
    ///
    /// # Errors
    ///
    /// As [`forecast_live`](Self::forecast_live), and an external transaction is dated before the
    /// open day or names an unknown type.
    pub fn forecast_live_with_external(
        &self,
        acc: &LiveAccount,
        to: Date,
        external: &BTreeMap<Date, Vec<ExternalTransaction>>,
    ) -> Result<ForecastAccount, Error> {
        self.check_live(acc)?;
        if to < acc.open_day {
            return Err(Error::InvalidParams(format!(
                "cannot forecast to {to}: the open day is already {}",
                acc.open_day
            )));
        }
        let mut view = acc.forecast_view(&self.product)?;
        forecast::forecast_with_external(
            &self.product,
            &self.expressions,
            &mut view,
            to,
            external,
        )?;
        Ok(view)
    }

    /// [`calculate_payment`](Self::calculate_payment) for a live account: solve the calculated
    /// instalments after the open day, starting from the live positions on the open day. The
    /// instalments on or before the open day are history and keep their amounts. The positions
    /// and postings of the account are unchanged; on failure, so are its instalments.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; the product has no instalment; as
    /// [`calculate_payment`](Self::calculate_payment).
    pub fn calculate_payment_live(
        &self,
        acc: &mut LiveAccount,
        adjust_last_payment: bool,
    ) -> Result<Solved, Error> {
        let from = live::next_day(acc.open_day)?;
        self.calculate_payment_from_live(acc, from, adjust_last_payment)
    }

    /// [`calculate_payment_from`](Self::calculate_payment_from) for a live account: solve the
    /// calculated instalments on or after `from`, which must be after the open day, starting from
    /// the live positions on the open day.
    ///
    /// # Errors
    ///
    /// As [`calculate_payment_live`](Self::calculate_payment_live); `from` is on or before the
    /// open day.
    pub fn calculate_payment_from_live(
        &self,
        acc: &mut LiveAccount,
        from: Date,
        adjust_last_payment: bool,
    ) -> Result<Solved, Error> {
        self.check_live(acc)?;
        acc.check_future(from)?;
        let mut view = acc.forecast_view(&self.product)?;
        let solved = solver::calculate_payment_from(
            &self.product,
            &self.expressions,
            &mut view,
            from,
            adjust_last_payment,
        )?;
        acc.take_instalments(view);
        Ok(solved)
    }

    /// Set the amount of every calculated (not fixed or adjusted-last) instalment after the open
    /// day of a live account.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime.
    pub fn apply_calculated_instalment_live(
        &self,
        acc: &mut LiveAccount,
        amount: Decimal,
    ) -> Result<(), Error> {
        self.check_live(acc)?;
        let from = acc.core.offset(acc.open_day) + 1;
        let adjusted = acc.adjusted_last;
        for (off, slot) in acc.instalments.iter_mut().enumerate().skip(from) {
            if let Some(i) = slot {
                if !i.is_fixed && adjusted != Some(off) {
                    i.amount = amount;
                }
            }
        }
        acc.terms_hash = acc.live_terms_hash();
        Ok(())
    }

    /// Fix the instalment on `date`, after the open day, at `amount` on a live account. Solves
    /// and re-solves leave fixed slots unchanged.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; `date` is on or before the open day; `date` has no
    /// instalment slot.
    pub fn fix_instalment_live(
        &self,
        acc: &mut LiveAccount,
        date: Date,
        amount: Decimal,
    ) -> Result<(), Error> {
        self.check_live(acc)?;
        acc.check_future(date)?;
        let off = acc.core.offset(date);
        let slot = live_slot(acc, date)?;
        slot.amount = amount;
        slot.is_fixed = true;
        if acc.adjusted_last == Some(off) {
            acc.adjusted_last = None;
        }
        acc.terms_hash = acc.live_terms_hash();
        Ok(())
    }

    /// Clear the fixed mark on the instalment on `date`, after the open day, of a live account,
    /// keeping its amount until the next solve.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; `date` is on or before the open day; `date` has no
    /// instalment slot.
    pub fn unfix_instalment_live(&self, acc: &mut LiveAccount, date: Date) -> Result<(), Error> {
        self.check_live(acc)?;
        acc.check_future(date)?;
        live_slot(acc, date)?.is_fixed = false;
        acc.terms_hash = acc.live_terms_hash();
        Ok(())
    }

    /// A live account's instalment slots, posted and to come: each date and amount, in date
    /// order. Empty for a product without an instalment.
    pub fn instalments_live(&self, acc: &LiveAccount) -> Vec<(Date, Decimal)> {
        acc.instalment_list()
    }

    /// [`payment_cutoff`](Self::payment_cutoff) for a live account under its current terms.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; the account's schedules cannot be derived.
    pub fn payment_cutoff_live(&self, acc: &LiveAccount) -> Result<Option<Date>, Error> {
        self.check_live(acc)?;
        if self.product.instalment.is_none() {
            return Ok(None);
        }
        Ok(acc
            .forecast_view(&self.product)?
            .solve_window
            .map(|w| w.cutoff))
    }
}

fn live_slot(acc: &mut LiveAccount, date: Date) -> Result<&mut crate::account::Instalment, Error> {
    acc.core
        .checked_offset(date)
        .and_then(|off| acc.instalments.get_mut(off))
        .and_then(Option::as_mut)
        .ok_or_else(|| Error::InvalidParams(format!("no instalment slot on {date}")))
}
