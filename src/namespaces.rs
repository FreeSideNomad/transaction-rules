//! The built-in names product expressions can use, registered through safe-expr's public API
//! exactly like an application's own namespaces:
//!
//! | root          | provides                                                         |
//! |---------------|------------------------------------------------------------------|
//! | `value_date`  | the date being processed                                          |
//! | `transaction` | `transaction.amount` in triggered transactions                    |
//! | `account`     | positions, properties (`[date]` for value-dated), dates, `start_date` |
//! | `accountType` | rate tables, with methods from a [`RateMethods`] registry         |
use crate::account::AccountCore;
use crate::error::Error;
use crate::model::{AccountType, RateType};
use safe_expr::{
    Arity, Environment, IndexReader, MethodCall, MethodRegistry, Namespace, ObjectNamespace,
    Reader, Value,
};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

/// Methods callable on rate tables: `accountType.<rate>.<method>(..)`.
pub(crate) type RateMethods = MethodRegistry<RateType>;

/// The built-in rate-table methods: `get_rate`, `get_fee`, `get_daily_fee`.
pub(crate) fn standard_rate_methods() -> RateMethods {
    let mut m = RateMethods::new();
    m.register("get_rate", Arity::Exact(2), |r, a| {
        let rate = r
            .get_rate(a[0].as_date()?, a[1].as_num()?)
            .map_err(Error::into_safe_expr)?;
        Ok(Value::Num(rate))
    });
    m.register("get_fee", Arity::Exact(3), |r, a| {
        let fee = r
            .get_fee(a[0].as_date()?, a[1].as_num()?, a[2].as_num()?)
            .map_err(Error::into_safe_expr)?;
        Ok(Value::Num(fee))
    });
    m.register("get_daily_fee", Arity::Exact(2), |r, a| {
        let fee = r
            .get_daily_fee(a[0].as_num()?, a[1].as_date()?)
            .map_err(Error::into_safe_expr)?;
        Ok(Value::Num(fee))
    });
    m
}

/// Standard functions plus the built-in namespaces for `product`.
pub(crate) fn standard_environment(
    product: &AccountType,
    rate_methods: RateMethods,
) -> Environment<AccountCore> {
    let mut env = Environment::new();
    env.variable("value_date", |a: &AccountCore| {
        Ok(Value::Date(a.value_date()))
    });
    env.namespace(TransactionNamespace);
    env.namespace(AccountNamespace::new(product));
    env.namespace(AccountTypeNamespace::new(product, rate_methods));
    env
}

/// Expose a per-account application object `T`, attached with
/// [`LiveAccount::insert_extension`](crate::LiveAccount::insert_extension) or
/// [`ForecastAccount::insert_extension`](crate::ForecastAccount::insert_extension), under `root`.
/// Add fields and methods with [`ObjectNamespace::field`] and [`ObjectNamespace::method`];
/// evaluating against an account without a `T` is an error.
pub fn per_account<T: Send + Sync + 'static>(root: &str) -> ObjectNamespace<AccountCore, T> {
    ObjectNamespace::from_context(root, |a: &AccountCore| a.extension::<T>())
}

// ---- transaction ---------------------------------------------------------------------

struct TransactionNamespace;

impl Namespace<AccountCore> for TransactionNamespace {
    fn root(&self) -> &str {
        "transaction"
    }
    fn field(&self, rest: &[&str]) -> Option<Reader<AccountCore>> {
        match rest {
            ["amount"] => Some(Arc::new(|a: &AccountCore| match a.transaction_amount() {
                Some(x) => Ok(Value::Num(x)),
                None => Err(safe_expr::Error::new(
                    "transaction.amount is only available in triggered transactions",
                )),
            })),
            _ => None,
        }
    }
}

// ---- account ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Field {
    Position(usize),
    Property(usize),
    Date(usize),
    StartDate,
}

struct AccountNamespace {
    fields: HashMap<String, Field>,
}

impl AccountNamespace {
    fn new(p: &AccountType) -> Self {
        // precedence when names clash: positions, then properties, then dates
        let mut fields = HashMap::new();
        fields.insert("start_date".to_string(), Field::StartDate);
        for (i, n) in p.dates.iter().enumerate() {
            fields.insert(n.clone(), Field::Date(i));
        }
        for (i, n) in p.properties.iter().enumerate() {
            fields.insert(n.clone(), Field::Property(i));
        }
        for (i, n) in p.positions.iter().enumerate() {
            fields.insert(n.clone(), Field::Position(i));
        }
        AccountNamespace { fields }
    }
}

impl Namespace<AccountCore> for AccountNamespace {
    fn root(&self) -> &str {
        "account"
    }

    fn field(&self, rest: &[&str]) -> Option<Reader<AccountCore>> {
        let [name] = rest else { return None };
        Some(match *self.fields.get(*name)? {
            Field::Position(i) => Arc::new(move |a: &AccountCore| Ok(Value::Num(a.positions[i]))),
            Field::Date(i) => {
                Arc::new(move |a: &AccountCore| Ok(Value::Date(a.date_at(i, a.value_date()))))
            }
            Field::StartDate => Arc::new(|a: &AccountCore| Ok(Value::Date(a.start_date))),
            Field::Property(i) => {
                Arc::new(move |a: &AccountCore| Ok(Value::Num(a.property_at(i, a.value_date())?)))
            }
        })
    }

    fn indexed(&self, rest: &[&str]) -> Option<IndexReader<AccountCore>> {
        let [name] = rest else { return None };
        match *self.fields.get(*name)? {
            Field::Property(i) => Some(Arc::new(move |a: &AccountCore, key: &Value| {
                Ok(Value::Num(a.property_at(i, key.as_date()?)?))
            })),
            Field::Date(i) => Some(Arc::new(move |a: &AccountCore, key: &Value| {
                Ok(Value::Date(a.date_at(i, key.as_date()?)))
            })),
            _ => None,
        }
    }
}

// ---- accountType -----------------------------------------------------------------------

struct AccountTypeNamespace {
    rates: Arc<[Arc<RateType>]>,
    index: HashMap<String, usize>,
    methods: RateMethods,
}

impl AccountTypeNamespace {
    fn new(p: &AccountType, methods: RateMethods) -> Self {
        AccountTypeNamespace {
            rates: p.rates.iter().cloned().map(Arc::new).collect(),
            index: p
                .rates
                .iter()
                .enumerate()
                .map(|(i, r)| (r.name.clone(), i))
                .collect(),
            methods,
        }
    }
}

impl Namespace<AccountCore> for AccountTypeNamespace {
    fn root(&self) -> &str {
        "accountType"
    }

    fn method(&self, rest: &[&str], name: &str) -> Option<(Arity, MethodCall<AccountCore>)> {
        let [rate] = rest else { return None };
        let i = *self.index.get(*rate)?;
        let product = self.rates.clone();
        let (arity, f) = self.methods.get(name)?;
        Some((
            arity,
            Arc::new(move |acc: &AccountCore, args: &[Value]| {
                f(acc.plan.rate_for(&product, i, acc.value_date()), args)
            }),
        ))
    }
}

// ---- accountRate -----------------------------------------------------------------------

pub(crate) const ACCOUNT_RATE_ROOT: &str = "accountRate";

pub(crate) struct AccountRateNamespace {
    methods: RateMethods,
    strict: Option<StrictRateNames>,
}

#[derive(Clone, Default)]
pub(crate) struct RateReferences(Arc<Mutex<Vec<String>>>);

impl RateReferences {
    pub(crate) fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

struct StrictRateNames {
    names: HashSet<String>,
    references: RateReferences,
}

impl AccountRateNamespace {
    pub(crate) fn permissive(methods: RateMethods) -> Self {
        Self {
            methods,
            strict: None,
        }
    }

    pub(crate) fn strict(methods: RateMethods, names: HashSet<String>) -> (Self, RateReferences) {
        let references = RateReferences::default();
        let namespace = Self {
            methods,
            strict: Some(StrictRateNames {
                names,
                references: references.clone(),
            }),
        };
        (namespace, references)
    }
}

impl Namespace<AccountCore> for AccountRateNamespace {
    fn root(&self) -> &str {
        ACCOUNT_RATE_ROOT
    }

    fn method(&self, rest: &[&str], name: &str) -> Option<(Arity, MethodCall<AccountCore>)> {
        let [rate] = rest else { return None };
        let (arity, f) = self.methods.get(name)?;
        if let Some(strict) = &self.strict {
            if !strict.names.contains(*rate) {
                return None;
            }
            strict.references.0.lock().unwrap().push((*rate).to_owned());
        }
        let rate = (*rate).to_owned();
        Some((
            arity,
            Arc::new(move |acc: &AccountCore, args: &[Value]| {
                let date = acc.value_date();
                let table = acc.plan.added_rate(&rate, date).ok_or_else(|| {
                    safe_expr::Error::new(format!("no account rate table '{rate}' on {date}"))
                })?;
                f(table, args)
            }),
        ))
    }
}

/// A temporary namespace probe for registrations made through the raw environment callback.
pub(crate) struct ReservedRateRoot {
    rate: Probe,
    sentinel: Probe,
}

struct Probe {
    root: &'static str,
    state: Arc<AtomicU8>,
}

impl Probe {
    const INACTIVE: u8 = 0;
    const PROBING: u8 = 1;
    const FOUND: u8 = 2;

    fn register(env: &mut Environment<AccountCore>, root: &'static str) -> Self {
        let state = Arc::new(AtomicU8::new(Self::INACTIVE));
        env.namespace(ProbeNamespace {
            root,
            state: state.clone(),
        });
        Self { root, state }
    }

    fn is_present(&self, env: &Environment<AccountCore>) -> bool {
        self.state.store(Self::PROBING, Ordering::Relaxed);
        let _ = env.compile(self.root);
        self.state.swap(Self::INACTIVE, Ordering::Relaxed) == Self::FOUND
    }
}

struct ProbeNamespace {
    root: &'static str,
    state: Arc<AtomicU8>,
}

impl Namespace<AccountCore> for ProbeNamespace {
    fn root(&self) -> &str {
        if self.state.load(Ordering::Relaxed) == Probe::PROBING {
            self.root
        } else {
            ""
        }
    }

    fn field(&self, _: &[&str]) -> Option<Reader<AccountCore>> {
        self.state.store(Probe::FOUND, Ordering::Relaxed);
        None
    }
}

impl ReservedRateRoot {
    const SENTINEL_ROOT: &'static str = "tx_rules_reserved_probe_sentinel";

    pub(crate) fn register(env: &mut Environment<AccountCore>) -> Self {
        Self {
            rate: Probe::register(env, ACCOUNT_RATE_ROOT),
            sentinel: Probe::register(env, Self::SENTINEL_ROOT),
        }
    }

    pub(crate) fn check_after_callback(
        &mut self,
        env: &mut Environment<AccountCore>,
    ) -> Result<(), Error> {
        // safe-expr resolves the last registration for a root and has no public root lookup.
        // Our probe retires on lookup. If it is shadowed without replacing `*env`, the
        // application registered `accountRate`. If `*env` was replaced cleanly, re-register.
        if self.rate.is_present(env) {
            return Ok(());
        }
        if self.sentinel.is_present(env) || env.compile(ACCOUNT_RATE_ROOT).is_ok() {
            return Err(Self::error());
        }
        *self = Self::register(env);
        Ok(())
    }

    pub(crate) fn error() -> Error {
        Error::InvalidProduct(
            "the namespace root 'accountRate' is reserved for account rate tables".into(),
        )
    }
}
