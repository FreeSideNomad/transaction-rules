//! `AccountTypeRuntime`: an [`AccountType`] (pure, serialisable data) plus the code it needs,
//! compiled and ready to open and value accounts.
//!
//! ```ignore
//! let product = AccountTypeRuntime::builder(account_type)          // e.g. loaded from JSON
//!     .function("pmt", Arity::Exact(3), pmt)
//!     .namespace(per_account::<Customer>("customer").field("discount", |c| Ok(Value::Num(c.discount))))
//!     .build()?;                                                   // unknown names fail here
//! let mut acc = product.open(params)?;
//! let solved = product.calculate_payment(&mut acc, true)?;
//! ```
use crate::engine::{self, Account, AccountType, ExternalTransaction, OpenParams, RateType, Solved};
use crate::expressions::Expressions;
use crate::namespaces::{standard_environment, standard_rate_methods, RateMethods};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use safe_expr::{Arity, Environment, Error, Namespace, Value};
use std::collections::BTreeMap;

type Registration = Box<dyn FnOnce(&mut Environment<Account>)>;

pub struct AccountTypeRuntime {
    product: AccountType,
    expressions: Expressions,
}

impl std::fmt::Debug for AccountTypeRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AccountTypeRuntime({}, {:?})", self.product.name, self.expressions)
    }
}

/// Collects application registrations; [`build`](RuntimeBuilder::build) compiles every expression.
pub struct RuntimeBuilder {
    product: AccountType,
    rate_methods: RateMethods,
    registrations: Vec<Registration>,
}

impl RuntimeBuilder {
    /// A standalone function, e.g. `pmt(rate, n, pv)`.
    pub fn function<F>(mut self, name: &str, arity: Arity, f: F) -> Self
    where
        F: Fn(&[Value]) -> Result<Value, Error> + Send + Sync + 'static,
    {
        let name = name.to_string();
        self.registrations.push(Box::new(move |env| {
            env.function(&name, arity, f);
        }));
        self
    }

    /// A top-level variable computed from the account, e.g. `basis`.
    pub fn variable<F>(mut self, name: &str, f: F) -> Self
    where
        F: Fn(&Account) -> Result<Value, Error> + Send + Sync + 'static,
    {
        let name = name.to_string();
        self.registrations.push(Box::new(move |env| {
            env.variable(&name, f);
        }));
        self
    }

    /// An object namespace, e.g. `calendar.is_business_day(d)` or a per-account `customer`.
    /// Registering a built-in root (`account`, ...) replaces it.
    pub fn namespace<N: Namespace<Account> + 'static>(mut self, ns: N) -> Self {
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
        self.rate_methods.register(name, arity, f);
        self
    }

    /// Full control over the environment, for anything not covered above.
    pub fn environment<F: FnOnce(&mut Environment<Account>) + 'static>(mut self, f: F) -> Self {
        self.registrations.push(Box::new(f));
        self
    }

    pub fn build(self) -> Result<AccountTypeRuntime, Error> {
        let mut env = standard_environment(&self.product, self.rate_methods);
        for r in self.registrations {
            r(&mut env);
        }
        let expressions = Expressions::prepare_with(&self.product, env)?;
        Ok(AccountTypeRuntime { product: self.product, expressions })
    }
}

impl AccountTypeRuntime {
    pub fn builder(product: AccountType) -> RuntimeBuilder {
        RuntimeBuilder { product, rate_methods: standard_rate_methods(), registrations: Vec::new() }
    }

    /// Built-ins only.
    pub fn new(product: AccountType) -> Result<Self, Error> {
        Self::builder(product).build()
    }

    pub fn product(&self) -> &AccountType {
        &self.product
    }

    pub fn expressions(&self) -> &Expressions {
        &self.expressions
    }

    pub fn open(&self, params: OpenParams) -> Result<Account, Error> {
        Account::open(&self.product, &self.expressions, params)
    }

    pub fn forecast(&self, acc: &mut Account, to: NaiveDate) -> Result<(), Error> {
        engine::forecast(&self.product, &self.expressions, acc, to)
    }

    pub fn forecast_with_external(
        &self,
        acc: &mut Account,
        to: NaiveDate,
        external: &BTreeMap<NaiveDate, Vec<ExternalTransaction>>,
    ) -> Result<(), Error> {
        engine::forecast_with_external(&self.product, &self.expressions, acc, to, external)
    }

    /// Solve the regular payment; see [`engine::calculate_payment`].
    pub fn calculate_payment(&self, acc: &mut Account, adjust_last_payment: bool) -> Result<Solved, Error> {
        engine::calculate_payment(&self.product, &self.expressions, acc, adjust_last_payment)
    }

    /// Evaluate an ad-hoc expression for `acc` on `value_date`.
    pub fn evaluate(&self, acc: &Account, src: &str, value_date: NaiveDate) -> Result<Value, Error> {
        acc.set_frame(value_date, None);
        self.expressions.evaluate(src, acc)
    }

    pub fn position(&self, acc: &Account, name: &str) -> Decimal {
        acc.position(&self.product, name)
    }

    pub fn schedule_dates(&self, acc: &Account, name: &str) -> Vec<NaiveDate> {
        acc.schedule_dates(&self.product, name)
    }
}
