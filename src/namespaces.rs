//! The built-in names product expressions can use, registered through safe-expr's public API
//! exactly like an application's own namespaces:
//!
//! | root          | provides                                                         |
//! |---------------|------------------------------------------------------------------|
//! | `value_date`  | the date being processed                                          |
//! | `transaction` | `transaction.amount` in triggered transactions                    |
//! | `account`     | positions, properties (`[date]` for value-dated), dates, `start_date`, named formulas |
//! | `accountType` | rate tables, with methods from a [`RateMethods`] registry         |
use crate::account::AccountCore;
use crate::day_count::register_functions;
use crate::error::Error;
use crate::extension::ExtensionSet;
use crate::model::{AccountType, RateType};
use crate::named::NamedFormulas;
use jiff::civil::Date;
use safe_expr::{
    Arity, Environment, IndexReader, MethodCall, MethodRegistry, Namespace, ObjectNamespace,
    Reader, Type, Value,
};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// Methods callable on rate tables: `accountType.<rate>.<method>(..)`.
#[derive(Clone, Default)]
pub struct RateMethods {
    methods: MethodRegistry<RateType>,
    types: HashMap<String, Type>,
}

impl RateMethods {
    /// Register (or replace) a method. Without a result type, uses of its result are checked
    /// when a formula runs, not when it is compiled.
    pub(crate) fn register<F>(&mut self, name: &str, arity: Arity, ty: Option<Type>, f: F)
    where
        F: Fn(&RateType, &[Value]) -> Result<Value, safe_expr::Error> + Send + Sync + 'static,
    {
        self.methods.register(name, arity, f);
        match ty {
            Some(ty) => self.types.insert(name.into(), ty),
            None => self.types.remove(name),
        };
    }
}

/// The built-in rate-table methods: `get_rate`, `get_fee`, `get_daily_fee`.
pub fn standard_rate_methods() -> RateMethods {
    let mut m = RateMethods::default();
    let number = Some(Type::Number);
    m.register("get_rate", Arity::Exact(2), number, |r, a| {
        let rate = r
            .get_rate(a[0].as_date()?, a[1].as_num()?)
            .map_err(Error::into_safe_expr)?;
        Ok(Value::Num(rate))
    });
    m.register("get_fee", Arity::Exact(3), number, |r, a| {
        let fee = r
            .get_fee(a[0].as_date()?, a[1].as_num()?, a[2].as_num()?)
            .map_err(Error::into_safe_expr)?;
        Ok(Value::Num(fee))
    });
    m.register("get_daily_fee", Arity::Exact(2), number, |r, a| {
        let fee = r
            .get_daily_fee(a[0].as_num()?, a[1].as_date()?)
            .map_err(Error::into_safe_expr)?;
        Ok(Value::Num(fee))
    });
    m
}

/// Standard functions, the interest functions and the built-in namespaces for `product`. `account` reads its named
/// formulas from `named`.
pub fn standard_environment(
    product: &AccountType,
    rate_methods: RateMethods,
    named: NamedFormulas,
    extensions: ExtensionSet,
) -> Environment<AccountCore> {
    let mut env = Environment::new();
    register_functions(&mut env);
    env.typed_variable("value_date", Type::Date, |a: &AccountCore| {
        Ok(Value::Date(a.value_date()))
    });
    env.namespace(TransactionNamespace);
    env.namespace(AccountNamespace::new(product, named, extensions));
    env.namespace(AccountTypeNamespace::new(product, rate_methods));
    env
}

/// The day whose terms count for a read on `day`.
fn terms_on(a: &AccountCore, day: Date) -> Date {
    day.min(a.terms_until())
}

/// Expose a per-account application object `T` under `root`.
///
/// Attach the object with [`LiveAccount::insert_extension`](crate::LiveAccount::insert_extension)
/// or [`ForecastAccount::insert_extension`](crate::ForecastAccount::insert_extension). Add fields and methods with [`ObjectNamespace::field`] and [`ObjectNamespace::method`];
/// evaluating against an account without a `T` is an error.
#[must_use]
pub fn per_account<T: Send + Sync + 'static>(root: &str) -> ObjectNamespace<AccountCore, T> {
    ObjectNamespace::from_context(root, |a: &AccountCore| a.extension::<T>())
}

// ---- transaction ---------------------------------------------------------------------

struct TransactionNamespace;

impl Namespace<AccountCore> for TransactionNamespace {
    fn root(&self) -> &'static str {
        "transaction"
    }
    fn field(&self, rest: &[&str]) -> Option<Reader<AccountCore>> {
        match rest {
            ["amount"] => Some(Arc::new(|a: &AccountCore| {
                a.transaction_amount().map(Value::Num).ok_or_else(|| {
                    safe_expr::Error::new(
                        "transaction.amount is only available in triggered transactions",
                    )
                })
            })),
            _ => None,
        }
    }
    fn field_type(&self, rest: &[&str]) -> Option<Type> {
        matches!(rest, ["amount"]).then_some(Type::Number)
    }
}

// ---- account ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Field {
    Position(usize),
    Property(usize),
    Date(usize),
    StartDate,
    Formula(usize),
}

struct AccountNamespace {
    fields: HashMap<String, Field>,
    named: NamedFormulas,
    extensions: ExtensionSet,
}

impl AccountNamespace {
    fn new(p: &AccountType, named: NamedFormulas, extensions: ExtensionSet) -> Self {
        // precedence when names clash: positions, then properties, then dates; a named formula
        // that clashes is refused by `check_names`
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
        for (i, f) in p.named_formulas.iter().enumerate() {
            fields.insert(f.name.clone(), Field::Formula(i));
        }
        Self {
            fields,
            named,
            extensions,
        }
    }
}

impl Namespace<AccountCore> for AccountNamespace {
    fn root(&self) -> &'static str {
        "account"
    }

    fn field(&self, rest: &[&str]) -> Option<Reader<AccountCore>> {
        if let [extension, number] = rest {
            let field = self.extensions.reads(extension, number)?;
            self.named
                .reads_balance(|| format!("account.{extension}.{number}"));
            return Some(Arc::new(move |a: &AccountCore| {
                field.read(a, a.value_date())
            }));
        }
        let [name] = rest else { return None };
        Some(match *self.fields.get(*name)? {
            Field::Position(i) => {
                self.named.reads_balance(|| format!("account.{name}"));
                Arc::new(move |a: &AccountCore| Ok(Value::Num(a.positions[i])))
            }
            Field::Date(i) => Arc::new(move |a: &AccountCore| {
                Ok(Value::Date(a.date_at(i, terms_on(a, a.value_date()))))
            }),
            Field::StartDate => Arc::new(|a: &AccountCore| Ok(Value::Date(a.start_date))),
            Field::Formula(i) => self.named.reader(i),
            Field::Property(i) => Arc::new(move |a: &AccountCore| {
                let day = terms_on(a, a.value_date());
                Ok(Value::Num(a.property_at(i, day)?))
            }),
        })
    }

    fn indexed(&self, rest: &[&str]) -> Option<IndexReader<AccountCore>> {
        let [name] = rest else { return None };
        match *self.fields.get(*name)? {
            Field::Property(i) => Some(Arc::new(move |a: &AccountCore, key: &Value| {
                Ok(Value::Num(a.property_at(i, terms_on(a, key.as_date()?))?))
            })),
            Field::Date(i) => Some(Arc::new(move |a: &AccountCore, key: &Value| {
                Ok(Value::Date(a.date_at(i, terms_on(a, key.as_date()?))))
            })),
            _ => None,
        }
    }

    fn field_type(&self, rest: &[&str]) -> Option<Type> {
        if let [extension, number] = rest {
            let field = self.extensions.reads(extension, number)?;
            return Some(if field.is_date {
                Type::Date
            } else {
                Type::Number
            });
        }
        let [name] = rest else { return None };
        Some(match self.fields.get(*name)? {
            Field::Position(_) | Field::Property(_) => Type::Number,
            Field::Date(_) | Field::StartDate => Type::Date,
            Field::Formula(i) => return self.named.result_type(*i),
        })
    }

    /// A value read for a given date has the type of the value read for the value date.
    fn indexed_type(&self, rest: &[&str]) -> Option<Type> {
        self.field_type(rest)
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
        Self {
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
    fn root(&self) -> &'static str {
        "accountType"
    }

    fn method(&self, rest: &[&str], name: &str) -> Option<(Arity, MethodCall<AccountCore>)> {
        let [rate] = rest else { return None };
        let i = *self.index.get(*rate)?;
        let product = self.rates.clone();
        let (arity, f) = self.methods.methods.get(name)?;
        Some((
            arity,
            Arc::new(move |acc: &AccountCore, args: &[Value]| {
                let day = terms_on(acc, acc.value_date());
                f(acc.plan.rate_for(&product, i, day), args)
            }),
        ))
    }

    fn method_type(&self, _rest: &[&str], name: &str) -> Option<Type> {
        self.methods.types.get(name).copied()
    }
}

// ---- accountRate -----------------------------------------------------------------------

pub const ACCOUNT_RATE_ROOT: &str = "accountRate";

pub struct AccountRateNamespace {
    methods: RateMethods,
    strict: Option<StrictRateNames>,
}

#[derive(Clone, Default)]
pub struct RateReferences(Arc<Mutex<Vec<String>>>);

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
    pub(crate) const fn permissive(methods: RateMethods) -> Self {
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
        let (arity, f) = self.methods.methods.get(name)?;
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

    fn method_type(&self, _rest: &[&str], name: &str) -> Option<Type> {
        self.methods.types.get(name).copied()
    }
}

pub fn reserved_rate_root_error() -> Error {
    Error::InvalidProduct(
        "the namespace root 'accountRate' is reserved for account rate tables".into(),
    )
}
