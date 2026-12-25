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
    AccountCore, ForecastAccount, LiveAccount, OpenParams, SolveWindow, check_schedule,
};
use crate::calendars::{CalendarRegistration, CalendarRegistry, compute_calendar_hash};
use crate::error::Error;
use crate::expressions::{AccountExpressions, Expressions};
use crate::extension::{Extension, ExtensionSet, NumberChange, Registered, registered};
use crate::forecast;
use crate::live::{self, Pending, PostOutcome};
use crate::model::{
    self, AccountType, Details, ExternalTransaction, PostingHistory, RateType, Transaction,
};
use crate::named::NamedFormulas;
use crate::namespaces::{
    ACCOUNT_RATE_ROOT, AccountRateNamespace, RateMethods, reserved_rate_root_error,
    standard_environment, standard_rate_methods,
};
use crate::plan::{NEXT_RUNTIME_ID, Plan, SchedRef, account_plan, build_product_plan};
use crate::rules::{AccountChange, AccountRule, CheckCtx, Resolved, apply_to_clone, check_load};
use crate::solver::{self, Solved};
use crate::state::{self, AccountState};
use business_calendar::Schedule;
use business_calendar::{BusinessDayCalculator, Calendar, CalendarIndex};
use jiff::civil::Date;
use rust_decimal::Decimal;
use safe_expr::{Arity, Environment, Namespace, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

type Registration = Box<dyn FnOnce(&mut Environment<AccountCore>)>;

mod sealed {
    use super::{
        AccountChange, AccountTypeRuntime, Applied, Date, Decimal, Error, PostingHistory, Solved,
    };

    pub trait Sealed {
        fn apply_changes(
            &mut self,
            rt: &AccountTypeRuntime,
            changes: &[AccountChange],
            history: PostingHistory,
        ) -> Result<Applied, Error>;
        /// The first day a solve may change: the start date, or the day after a live business date.
        fn first_solvable(&self) -> Result<Date, Error>;
        fn solve_from(
            &mut self,
            rt: &AccountTypeRuntime,
            from: Date,
            adjust_last_payment: bool,
        ) -> Result<Solved, Error>;
        fn set_calculated(&mut self, rt: &AccountTypeRuntime, amount: Decimal)
        -> Result<(), Error>;
        fn fix(
            &mut self,
            rt: &AccountTypeRuntime,
            date: Date,
            amount: Decimal,
        ) -> Result<(), Error>;
        fn unfix(&mut self, rt: &AccountTypeRuntime, date: Date) -> Result<(), Error>;
        fn slots(&self) -> Vec<(Date, Decimal)>;
        fn cutoff(&self, rt: &AccountTypeRuntime) -> Result<Option<Date>, Error>;
    }
}

/// A [`LiveAccount`] or a [`ForecastAccount`].
///
/// These accounts take [`AccountChange`] batches ([`AccountTypeRuntime::apply_changes`]), and
/// their instalments can be solved, fixed and unfixed ([`AccountTypeRuntime::calculate_payment`]
/// and the calls next to it).
///
/// On a live account, instalments on or before the business date are history: only later ones change,
/// and solves start from the live positions on the business date.
///
/// Sealed: cannot be implemented outside this crate.
pub trait ChangeableAccount: sealed::Sealed {}

impl sealed::Sealed for LiveAccount {
    fn apply_changes(
        &mut self,
        rt: &AccountTypeRuntime,
        changes: &[AccountChange],
        history: PostingHistory,
    ) -> Result<Applied, Error> {
        rt.apply_changes_live(self, changes, history)
    }

    fn first_solvable(&self) -> Result<Date, Error> {
        live::next_day(self.business_date)
    }

    fn solve_from(
        &mut self,
        rt: &AccountTypeRuntime,
        from: Date,
        adjust_last_payment: bool,
    ) -> Result<Solved, Error> {
        rt.check_live(self)?;
        self.check_future(from)?;
        let mut view = self.forecast_view(&rt.product)?;
        let solved = solver::calculate_payment_from(
            &rt.product,
            &rt.expressions,
            &mut view,
            from,
            adjust_last_payment,
        )?;
        self.take_instalments(view);
        Ok(solved)
    }

    fn set_calculated(&mut self, rt: &AccountTypeRuntime, amount: Decimal) -> Result<(), Error> {
        rt.check_live(self)?;
        self.apply_calculated_after_open(amount);
        self.terms_hash = self.live_terms_hash();
        Ok(())
    }

    fn fix(&mut self, rt: &AccountTypeRuntime, date: Date, amount: Decimal) -> Result<(), Error> {
        rt.check_live(self)?;
        self.fix_future(date, amount)?;
        self.terms_hash = self.live_terms_hash();
        Ok(())
    }

    fn unfix(&mut self, rt: &AccountTypeRuntime, date: Date) -> Result<(), Error> {
        rt.check_live(self)?;
        self.unfix_future(date)?;
        self.terms_hash = self.live_terms_hash();
        Ok(())
    }

    fn slots(&self) -> Vec<(Date, Decimal)> {
        self.instalment_list()
    }

    fn cutoff(&self, rt: &AccountTypeRuntime) -> Result<Option<Date>, Error> {
        rt.check_live(self)?;
        if rt.product.instalment.is_none() {
            return Ok(None);
        }
        Ok(self
            .forecast_view(&rt.product)?
            .solve_window
            .map(|w| w.cutoff))
    }
}

impl ChangeableAccount for LiveAccount {}

impl sealed::Sealed for ForecastAccount {
    fn apply_changes(
        &mut self,
        rt: &AccountTypeRuntime,
        changes: &[AccountChange],
        _history: PostingHistory,
    ) -> Result<Applied, Error> {
        rt.apply_changes_forecast(self, changes)
    }

    fn first_solvable(&self) -> Result<Date, Error> {
        Ok(self.core.start_date)
    }

    fn solve_from(
        &mut self,
        rt: &AccountTypeRuntime,
        from: Date,
        adjust_last_payment: bool,
    ) -> Result<Solved, Error> {
        rt.check_forecast(self)?;
        solver::calculate_payment_from(
            &rt.product,
            &rt.expressions,
            self,
            from,
            adjust_last_payment,
        )
    }

    fn set_calculated(&mut self, rt: &AccountTypeRuntime, amount: Decimal) -> Result<(), Error> {
        rt.check_forecast(self)?;
        let from = match self.forecast_from() {
            Some(open) => self.core.offset(open).saturating_add(1),
            None => 0,
        };
        self.apply_calculated_instalment_from(from, amount, true);
        Ok(())
    }

    fn fix(&mut self, rt: &AccountTypeRuntime, date: Date, amount: Decimal) -> Result<(), Error> {
        rt.check_forecast(self)?;
        self.fix_instalment(date, amount)
    }

    fn unfix(&mut self, rt: &AccountTypeRuntime, date: Date) -> Result<(), Error> {
        rt.check_forecast(self)?;
        self.unfix_instalment(date)
    }

    fn slots(&self) -> Vec<(Date, Decimal)> {
        self.instalment_list()
    }

    fn cutoff(&self, rt: &AccountTypeRuntime) -> Result<Option<Date>, Error> {
        rt.check_forecast(self)?;
        Ok(self.solve_window.map(|w| w.cutoff))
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
    pub(crate) rule_hashes: Vec<u64>,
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
    extensions: Vec<Registered>,
}

impl RuntimeBuilder {
    /// Register the code of an [`Extension`], for a product that sets it up in
    /// [`AccountType::extensions`].
    #[must_use]
    pub fn extension<T: Extension>(mut self) -> Self {
        self.extensions.push(registered::<T>());
        self
    }

    /// Register a concrete [`Calendar`] for business-day schedule adjustment.
    #[must_use]
    pub fn calendar(mut self, calendar: Calendar) -> Self {
        self.calendars
            .push(CalendarRegistration::Concrete(calendar));
        self
    }

    /// Register a custom [`BusinessDayCalculator`] under `name`, referenced directly without
    /// scanning the date range (implementations must be pure and deterministic).
    #[must_use]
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

    /// Set the default calendars by registered name (joint intersection; replaces any prior
    /// default selection).
    #[must_use]
    pub fn default_calendars<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.default_calendars = Some(names.into_iter().map(Into::into).collect());
        self
    }
    /// A standalone function, e.g. `pmt(rate, n, pv)`. It replaces a built-in one of the same name,
    /// `year_fraction` included.
    #[must_use]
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
    #[must_use]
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
    #[must_use]
    pub fn namespace<N: Namespace<AccountCore> + 'static>(mut self, ns: N) -> Self {
        self.registrations.push(Box::new(move |env| {
            env.namespace(ns);
        }));
        self
    }

    /// An extra method on every rate table: `accountType.<rate>.<name>(..)`.
    #[must_use]
    pub fn rate_method<F>(mut self, name: &str, arity: Arity, f: F) -> Self
    where
        F: Fn(&RateType, &[Value]) -> Result<Value, Error> + Send + Sync + 'static,
    {
        self.rate_methods
            .register(name, arity, None, move |rate, args| {
                f(rate, args).map_err(Error::into_safe_expr)
            });
        self
    }

    /// Full control over the environment, for anything not covered above.
    #[must_use]
    pub fn environment<F: FnOnce(&mut Environment<AccountCore>) + 'static>(mut self, f: F) -> Self {
        self.registrations.push(Box::new(f));
        self
    }

    /// Limit the number of cached account-rule expressions. The default is 100,000.
    ///
    /// When the cache fills it is cleared on the next miss. Zero disables caching.
    #[must_use]
    pub const fn expression_cache_capacity(mut self, n: usize) -> Self {
        self.expression_cache_capacity = n;
        self
    }

    /// Compile every product expression and validate calendar registrations.
    ///
    /// # Errors
    ///
    /// A formula does not parse, uses an unknown name, calls something with the wrong number of
    /// arguments, or has a type error: it misuses a value (`account.start_date + 1`), or gives
    /// something other than what its place needs (a number for an amount, interval or number of
    /// repeats, a date for a schedule date, a bool for a validation or constraint). Duplicate names within a kind of rule, a day of month on a
    /// schedule that is not monthly, a named formula that
    /// shares a name with another `account.*` name, reads `transaction` or depends on itself, an
    /// instalment solved for something that is not a number, invalid or unresolved calendar
    /// registrations, trigger cycles and registration of the reserved `accountRate` namespace also
    /// cause errors, and so does an extension that is not registered, has another version, refuses its
    /// configuration, reads one that does not run before it, lacks a number that the product publishes or is
    /// used together with a frozen transaction type, and an [`extension_order`](AccountType::extension_order) without each of them once.
    pub fn build(self) -> Result<AccountTypeRuntime, Error> {
        model::check_names(&self.product)?;
        for s in &self.product.schedule_types {
            s.check_day_of_month().map_err(Error::InvalidProduct)?;
        }
        let calendars =
            CalendarRegistry::build(self.calendars, self.default_calendars, &self.product)?;
        model::check_trigger_cycles(&self.product)?;
        model::check_kinds(&self.product)?;
        model::check_posts(&self.product)?;
        let extensions = ExtensionSet::build(&self.product, &self.extensions)?;
        let named = NamedFormulas::new(&self.product);
        let mut product_env = standard_environment(
            &self.product,
            self.rate_methods.clone(),
            named.clone(),
            extensions.clone(),
        );
        for r in self.registrations {
            r(&mut product_env);
        }
        if product_env.has_namespace(ACCOUNT_RATE_ROOT) {
            return Err(reserved_rate_root_error());
        }
        let mut account_env = product_env.clone();
        account_env.namespace(AccountRateNamespace::permissive(self.rate_methods.clone()));
        let expressions = Expressions::prepare_with(&self.product, product_env, named)?;
        extensions.check_reads_on(expressions.named())?;
        let runtime_id = NEXT_RUNTIME_ID.fetch_add(1, Ordering::Relaxed);
        let mut plan = build_product_plan(&self.product, &expressions, runtime_id)?;
        plan.extensions = extensions;
        let plan = Arc::new(plan);
        let shape_hash = self.product.shape_hash();
        let rule_hashes = crate::issued::rule_hashes(&self.product);
        Ok(AccountTypeRuntime {
            product: self.product,
            shape_hash,
            rule_hashes,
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
    #[must_use]
    pub fn builder(product: AccountType) -> RuntimeBuilder {
        RuntimeBuilder {
            product,
            rate_methods: standard_rate_methods(),
            registrations: Vec::new(),
            calendars: Vec::new(),
            default_calendars: None,
            expression_cache_capacity: AccountExpressions::DEFAULT_CAPACITY,
            extensions: Vec::new(),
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

    pub(crate) const fn calendars(&self) -> &CalendarRegistry {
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

    /// Check stored account rules against this runtime's product before loading or deploying
    /// them. `account_calendars` is the account-level calendar selection; pass `&[]` for none.
    ///
    /// # Errors
    ///
    /// `account_calendars` references an unknown or invalid calendar, or a rule has an invalid
    /// period, name, expression, identity, overlap, transaction kind, trigger cycle, calendar
    /// binding, or rate tier shape.
    pub fn check_rules(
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
            Some(t) => self.product.postable(&t.name).map(drop),
            None => Ok(()),
        }
    }

    fn ctx(&self) -> live::Ctx<'_> {
        live::Ctx {
            p: &self.product,
            b: &self.expressions,
            shape_hash: self.shape_hash,
            rule_hashes: &self.rule_hashes,
        }
    }

    fn open_base(&self, params: OpenParams) -> Result<AccountCore, Error> {
        AccountCore::open_base(self, params)
    }

    /// Open a live account: its business date is its start date, and start-of-day processing for it
    /// has run.
    ///
    /// With an instalment, the account stores its instalment slots, as [`open`](Self::open)
    /// derives them, all at zero until solved with
    /// [`calculate_payment`](Self::calculate_payment) or set with
    /// [`fix_instalment`](Self::fix_instalment). Day-end processing posts each slot on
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

    /// Run end-of-day for the business date, then each following day, until `to` is the business date.
    /// `advance(acc, business date + 1)` is one day-end; `to` equal to the business date does nothing.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; `to` is before the business date; a formula fails (the
    /// account is then unchanged).
    pub fn advance(&self, acc: &mut LiveAccount, to: Date) -> Result<(), Error> {
        self.check_live(acc)?;
        live::advance(&self.ctx(), acc, to)
    }

    /// Post one external transaction on the business date: validations, the posting, its triggers,
    /// then the product's constraints. A rejection or an error leaves the account unchanged.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; the value date isn't the business date; an unknown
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

    /// Compact state for storage. Take the postings and details first: untaken ones aren't part of it.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; postings or details not taken yet.
    pub fn save_state(&self, acc: &LiveAccount) -> Result<AccountState, Error> {
        self.check_live(acc)?;
        state::save(&self.product, self.shape_hash, acc)
    }

    /// A live account from saved state. Attach per-account objects again with
    /// [`LiveAccount::insert_extension`].
    ///
    /// The account is on the state's [`business_date`](AccountState::business_date), which must be
    /// the day the saved balances belong to. If that is in the past, load the state as it was saved
    /// and [`advance`](Self::advance) the account to today. Changing the date before loading skips the
    /// day-ends between without an error, and their interest and instalments are missing. A later
    /// back-valued posting to a day before the gap runs the skipped days and books what they should
    /// have posted as adjustments; back-valuing to a skipped day is refused.
    ///
    /// # Errors
    ///
    /// Another product; another version that this one doesn't declare compatible; a different
    /// shape under the same version; lengths that don't match the product; a stored schedule uses
    /// an unsupported business-day adjustment; a stored rule is invalid under this product or a
    /// schedule segment fails to evaluate; the stored instalment dates after the business date are not
    /// the product's.
    pub fn load_state(&self, state: AccountState) -> Result<LiveAccount, Error> {
        let mut acc = state::load(&self.product, self.shape_hash, self.plan(), state)?;
        self.restore_plan(&mut acc.core)?;
        acc.load_states()?;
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
    /// its instalment dates after the business date are not the product's; a snapshot has the wrong number of positions; the business date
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
            check_schedule(&st.name, s)?;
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

    /// Post one external transaction with a value date before the business date (at most
    /// `max_back_value_days` back): re-run the days from its value date with it included.
    /// `history` is every stored posting with a value date on or after `tx.value_date` (adjustments
    /// included), as returned earlier by `take_postings`. Returns `tx`, its triggered postings and an adjustment per (value date, recomputed type) that changed. A
    /// rejection or an error leaves the account unchanged.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; postings of an earlier call not taken yet; the value
    /// date is not before the business date, is before the start date or is too far back; the
    /// history is not exactly what was issued for the days run again; one of those days was posted
    /// under a product version with other position rules; a formula fails.
    pub fn post_back_valued<'a>(
        &self,
        acc: &mut LiveAccount,
        tx: &ExternalTransaction,
        history: impl Into<PostingHistory<'a>>,
    ) -> Result<PostOutcome, Error> {
        self.check_live(acc)?;
        self.check_external(tx)?;
        live::post_back_valued(&self.ctx(), acc, tx, history.into())
    }

    /// The numbers of extensions that the product [publishes](crate::ExtensionSettings::publish), as they
    /// are on the business date. Keep them before a call, for
    /// [`number_changes`](Self::number_changes) after it. Empty if the product publishes none.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime.
    pub fn published_numbers(&self, acc: &LiveAccount) -> Result<Vec<Decimal>, Error> {
        self.check_live(acc)?;
        let numbers = self
            .plan
            .extensions
            .published(&acc.states, acc.business_date);
        Ok(numbers.map(|(_, _, value)| value).collect())
    }

    /// Which published numbers a call to this runtime changed. `before` is what
    /// [`published_numbers`](Self::published_numbers) gave before the call.
    ///
    /// Only the values on the business date are compared, before and now. When a late entry makes days
    /// run again, that is one change, not one for each day; and an advance over several days does not
    /// tell of a number that changed and changed back.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; `before` is not of this product.
    pub fn number_changes(
        &self,
        before: &[Decimal],
        acc: &LiveAccount,
    ) -> Result<Vec<NumberChange>, Error> {
        self.check_live(acc)?;
        let numbers = self
            .plan
            .extensions
            .published(&acc.states, acc.business_date);
        let now: Vec<_> = numbers.collect();
        if now.len() != before.len() {
            return Err(Error::InvalidParams(format!(
                "{} published numbers to compare, but the product has {}",
                before.len(),
                now.len()
            )));
        }
        let mut changes = Vec::new();
        for (&before, (extension, number, after)) in before.iter().zip(now) {
            if before != after {
                let name = format!("{extension}.{number}");
                changes.push(NumberChange {
                    name,
                    before,
                    after,
                });
            }
        }
        Ok(changes)
    }

    /// Test that an account's days give the same again: run them from `from` on a copy, and compare
    /// the total of each transaction type on each day, every balance and every extension state. It also
    /// checks that the states are the same after they were saved as JSON. For tests of an [`Extension`].
    ///
    /// # Errors
    ///
    /// Something differs; or as [`post_back_valued`](Self::post_back_valued).
    pub fn check_run_again<'a>(
        &self,
        acc: &LiveAccount,
        from: Date,
        history: impl Into<PostingHistory<'a>>,
    ) -> Result<(), Error> {
        self.check_live(acc)?;
        live::check_run_again(&self.ctx(), acc, from, history.into())
    }

    /// Reverse one external posting, such as a returned cheque, a bounced payment or a keying error, and everything it triggered: run the days from its value date again without it.
    /// That date is the business date or at most `max_back_value_days` before it. `history` is every
    /// stored posting from that date on, the posting itself included, as for
    /// [`post_back_valued`](Self::post_back_valued).
    ///
    /// The next [`take_postings`](Self::take_postings) returns
    /// - a reversal of the posting and of each one it triggered: the same date and type, the
    ///   opposite amount, and [`reverses`](Transaction::reverses) set to the sequence it takes out;
    /// - an adjustment per (value date, recomputed type) that changed otherwise.
    ///
    /// **Store these too, and delete nothing.** Pass a posting and its reversal in later histories
    /// like all others: a re-run leaves out both.
    ///
    /// The account is then as if the posting had never been made, except that:
    /// - frozen postings that it did not trigger stay as they were, and frozen postings *not* made
    ///   because it counted stay unmade. A frozen late fee on the 5th, which a payment on the 1st
    ///   stopped, does not come back when that payment bounces on the 10th. Post the fee yourself,
    ///   back-valued if it should count from the 5th, or do not freeze its type;
    /// - instalment amounts solved while it counted stay: solve again if they should change;
    /// - the days run again use today's terms, as in every re-run;
    /// - a reversal is never rejected, so a product constraint can be false afterwards.
    ///
    /// A posting that has not been taken yet can be reversed. Untaken postings then count as history
    /// without being passed; they stay untaken, and the reversals follow them.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; there are untaken postings and `sequence` is not one of
    /// them; `sequence` is not in the history, is already reversed, or is a scheduled, triggered or
    /// adjustment posting; its value date is too far back; the history is not exactly what was
    /// issued for the days run again; one of those days was posted under a product version with other
    /// position rules; a formula fails. An error leaves the account
    /// unchanged.
    pub fn reverse<'a>(
        &self,
        acc: &mut LiveAccount,
        sequence: u64,
        history: impl Into<PostingHistory<'a>>,
    ) -> Result<(), Error> {
        self.check_live(acc)?;
        live::reverse(&self.ctx(), acc, sequence, history.into())
    }

    /// Apply a batch of changes atomically to a [`LiveAccount`] or [`ForecastAccount`].
    ///
    /// On a [`ForecastAccount`] the batch is recorded (`history` is ignored); with an instalment,
    /// the payments on or after the batch's earliest affected date are re-solved (returned in
    /// [`Applied::solved`]), unless that date is after the maturity and the last instalment.
    ///
    /// A [`projection`](Self::projection) of a live account cannot be changed. To see the effect
    /// of a change, apply it to a clone of the live account and take a projection of that.
    ///
    /// On a [`LiveAccount`], a batch effective before the business date recomputes from its earliest
    /// affected date through the business date, excluding that day's end-of-day processing. Supply
    /// every stored posting from the earliest affected date through the business date, including
    /// adjustments. Resulting adjustments are available through
    /// [`take_postings`](Self::take_postings). A batch effective on or after the business date applies
    /// to subsequent processing and ignores `history`. An empty batch leaves the account as it
    /// was.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or runtime or must be reopened, earlier postings
    /// have not been taken on a live account, the history of a
    /// back-dated batch is incomplete, the account is a projection and the batch is not
    /// empty, the batch is invalid, or recomputation fails or
    /// requires a missing snapshot; on a forecast account, the loan cannot be repaid by its
    /// maturity with the instalments on or after the affected date, or the re-solve fails. Any
    /// error leaves the account unchanged.
    pub fn apply_changes<'a, A: ChangeableAccount>(
        &self,
        acc: &mut A,
        changes: &[AccountChange],
        history: impl Into<PostingHistory<'a>>,
    ) -> Result<Applied, Error> {
        acc.apply_changes(self, changes, history.into())
    }

    fn apply_changes_live(
        &self,
        acc: &mut LiveAccount,
        changes: &[AccountChange],
        history: PostingHistory,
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
                business_date: acc.business_date,
                next_sequence: acc.next_sequence,
                details: acc.details.clone(),
                snapshots: acc.snapshots.clone(),
                state_snapshots: acc.state_snapshots.clone(),
                issued: acc.issued.clone(),
                instalments: acc.instalments.clone(),
                adjusted_last: acc.adjusted_last,
            };
            live::apply_changes_live(&self.ctx(), &mut next, from, acc.business_date, history)?;
            let mut solved = None;
            if self.product.instalment.is_some() {
                // Re-derive the slots after the business date under the new terms and re-solve them
                // from the recomputed business-date positions; the slots before stay as they are.
                let old_window = acc.forecast_view(&self.product)?.solve_window;
                let mut view = next.forecast_view(&self.product)?;
                let a = from.max(live::next_day(acc.business_date)?);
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
        if acc.resume.is_some() {
            return Err(Error::InvalidParams(
                "a projection of a live account cannot be changed: apply the changes to a clone of \
                 the live account and take a new projection of it"
                    .into(),
            ));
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
                    let (timing, _, target, _) = next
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
                        target,
                    )?;
                    if balance.abs() >= Decimal::new(1, 2) {
                        return Err(unsolvable());
                    }
                    next.reset(&self.product, &self.expressions)?;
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
                let (timing, _, target, _) = next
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
                    target,
                )?;
                if balance.abs() >= Decimal::new(1, 2) {
                    return Err(unsolvable());
                }
                next.reset(&self.product, &self.expressions)?;
            }
        }
        Ok(solved)
    }

    /// The business date's day-end, computed now as if nothing else is posted on the business date: its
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

    /// Close the business date with a day-end from [`pending`](Self::pending), evaluating nothing.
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

    /// Remove and return the [details](ExternalTransaction::detail) of the external postings since
    /// the last call. Store them with the postings, and pass both in a [`PostingHistory`]. If the
    /// application enters no details, there is nothing to take.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime.
    pub fn take_details(&self, acc: &mut LiveAccount) -> Result<Details, Error> {
        self.check_live(acc)?;
        Ok(std::mem::take(&mut acc.details))
    }

    /// The account type.
    pub const fn product(&self) -> &AccountType {
        &self.product
    }

    /// The compiled product expressions.
    pub const fn expressions(&self) -> &Expressions {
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
    /// `to` is more than [`HORIZON_YEARS`](crate::HORIZON_YEARS) after the account's start date, for
    /// a projection too; the account belongs to another product or must be reopened. The account is
    /// then unchanged. A formula fails on some date (the message names the transaction type and
    /// date). The account is then left part-way.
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

    /// Solve the regular instalment so the instalment's position or named formula reaches zero on
    /// its date.
    ///
    /// Brent's method (scipy's algorithm) finds the payment; a whole-cent search then picks the
    /// smallest payment that repays in full (position `<= 0`). With `adjust_last_payment` the
    /// final instalment is reduced by the overpayment so the position ends at exactly zero.
    ///
    /// A forecast account is solved from its start date and left with the solved instalments
    /// applied and its positions reset. A live account (or a [`projection`](Self::projection) of
    /// one) is solved from the day after its business date, starting from the live positions on the
    /// business date: earlier instalments are history and keep their amounts, and a live account's
    /// positions and postings are unchanged.
    ///
    /// # Errors
    ///
    /// The product has no instalment; the account belongs to another product or must be
    /// reopened; a forecast fails; Brent's method finds no payment between −100,000,000 and
    /// 100,000,000 that changes the sign of the position.
    pub fn calculate_payment<A: ChangeableAccount>(
        &self,
        acc: &mut A,
        adjust_last_payment: bool,
    ) -> Result<Solved, Error> {
        let from = acc.first_solvable()?;
        acc.solve_from(self, from, adjust_last_payment)
    }

    /// Solve one level payment for every instalment slot on or after `from`, keeping every
    /// earlier slot at its current amount, so what the instalment is solved for reaches zero on the
    /// maturity (the latest value of the instalment's date). The account is changed only on
    /// success: on failure it keeps its instalments and positions.
    ///
    /// # Errors
    ///
    /// As [`calculate_payment`](Self::calculate_payment); there is no calculated instalment on or
    /// after `from` and on or before the maturity; on a live account, `from` is on or before the
    /// business date.
    pub fn calculate_payment_from<A: ChangeableAccount>(
        &self,
        acc: &mut A,
        from: Date,
        adjust_last_payment: bool,
    ) -> Result<Solved, Error> {
        acc.solve_from(self, from, adjust_last_payment)
    }

    /// Set the amount of every calculated (not fixed or adjusted-last) instalment, e.g. a known
    /// payment. On a live account or a projection, only the instalments after the business date.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or runtime, or must be reopened.
    pub fn apply_calculated_instalment<A: ChangeableAccount>(
        &self,
        acc: &mut A,
        amount: Decimal,
    ) -> Result<(), Error> {
        acc.set_calculated(self, amount)
    }

    /// Fix the instalment on `date` at `amount`. Solves, re-solves and
    /// [`apply_calculated_instalment`](Self::apply_calculated_instalment) leave fixed slots
    /// unchanged.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or runtime, or must be reopened; `date` has no
    /// instalment slot; on a live account, `date` is on or before the business date.
    pub fn fix_instalment<A: ChangeableAccount>(
        &self,
        acc: &mut A,
        date: Date,
        amount: Decimal,
    ) -> Result<(), Error> {
        acc.fix(self, date, amount)
    }

    /// Clear the fixed mark on `date`'s instalment, keeping its amount until the next solve.
    ///
    /// # Errors
    ///
    /// As [`fix_instalment`](Self::fix_instalment).
    pub fn unfix_instalment<A: ChangeableAccount>(
        &self,
        acc: &mut A,
        date: Date,
    ) -> Result<(), Error> {
        acc.unfix(self, date)
    }

    /// The account's instalment slots, posted and to come: each date and amount, in date order.
    /// Empty for a product without an instalment or a forecast account that was not opened or
    /// reopened.
    pub fn instalments<A: ChangeableAccount>(&self, acc: &A) -> Vec<(Date, Decimal)> {
        acc.slots()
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
    /// instalment)`) under the account's current terms, or `None` if the product has no
    /// instalment.
    ///
    /// # Errors
    ///
    /// The account belongs to another product or runtime, or must be reopened; a live account's
    /// schedules cannot be derived.
    pub fn payment_cutoff<A: ChangeableAccount>(&self, acc: &A) -> Result<Option<Date>, Error> {
        acc.cutoff(self)
    }

    /// A forecast account that continues a live account from its business date: its positions are the
    /// live positions on the business date (after the postings so far) and it holds no postings. The
    /// live account is not changed.
    ///
    /// Use it like any forecast account: [`forecast`](Self::forecast) or
    /// [`forecast_with_external`](Self::forecast_with_external) runs the business date's end-of-day
    /// processing and each following day, and solves leave the instalments on or before the business
    /// date alone. [`ForecastAccount::forecast_from`] is the business date. It can be forecast to
    /// [`HORIZON_YEARS`](crate::HORIZON_YEARS) after the account's start date, not after the business date.
    ///
    /// [`apply_changes`](Self::apply_changes) refuses a projection: change a clone of the live
    /// account, and take a projection of that.
    ///
    /// # Errors
    ///
    /// Not a live account of this runtime; the account's schedules cannot be derived.
    pub fn projection(&self, acc: &LiveAccount) -> Result<ForecastAccount, Error> {
        self.check_live(acc)?;
        acc.forecast_view(&self.product)
    }
}
