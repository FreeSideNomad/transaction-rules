//! A product's expressions, compiled once with safe-expr.
use crate::account::AccountCore;
use crate::error::Error;
use crate::model::AccountType;
use crate::plan::Expr;
use rust_decimal::Decimal;
use safe_expr::{Environment, Program, ProgramCache, Value};
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::{Arc, RwLock};

/// Every expression of a product, compiled once against an [`Environment<AccountCore>`].
///
/// Obtained from [`AccountTypeRuntime::expressions`](crate::AccountTypeRuntime::expressions).
/// Evaluation reads the value date and triggering amount from the account's frame
/// ([`AccountCore::set_frame`]).
pub struct Expressions {
    ids: HashMap<String, usize>,
    programs: Vec<Program<AccountCore>>,
    env: Environment<AccountCore>,
    adhoc: ProgramCache<AccountCore>,
}

impl std::fmt::Debug for Expressions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Expressions({} programs)", self.programs.len())
    }
}

impl Expressions {
    /// Compile every product expression against `env` (built-ins plus application registrations).
    pub(crate) fn prepare_with(
        product: &AccountType,
        env: Environment<AccountCore>,
    ) -> Result<Self, Error> {
        let mut ids = HashMap::new();
        let mut programs = Vec::new();
        for src in product.expressions() {
            if ids.contains_key(src) {
                continue; // identical source compiles once
            }
            let p = env.compile(src).map_err(|e| {
                Error::Formula(safe_expr::Error::new(format!("in expression `{src}`: {e}")))
            })?;
            ids.insert(src.to_string(), programs.len());
            programs.push(p);
        }
        Ok(Expressions {
            ids,
            programs,
            env,
            adhoc: ProgramCache::new(),
        })
    }

    pub(crate) fn environment(&self) -> &Environment<AccountCore> {
        &self.env
    }

    /// The id of a product expression, by its source text.
    pub fn expr_id(&self, src: &str) -> Option<usize> {
        self.ids.get(src).copied()
    }

    /// Evaluate the product expression `id` against `account`.
    #[inline]
    pub fn eval(&self, id: usize, account: &AccountCore) -> Result<Value, Error> {
        let program = self
            .programs
            .get(id)
            .ok_or_else(|| Error::InvalidParams(format!("unknown expression id {id}")))?;
        Ok(program.eval(account)?)
    }

    /// Evaluate an ad-hoc expression against the account's current frame (compiled once, cached).
    pub fn evaluate(&self, src: &str, account: &AccountCore) -> Result<Value, Error> {
        Ok(self.adhoc.get_or_compile(src, &self.env)?.eval(account)?)
    }
}

type AccountPrograms = HashMap<Arc<str>, Arc<Program<AccountCore>>>;

/// Account-rule programs shared by every account on a runtime.
pub(crate) struct AccountExpressions {
    env: Environment<AccountCore>,
    map: RwLock<AccountPrograms>,
    capacity: usize,
}

impl AccountExpressions {
    pub(crate) const DEFAULT_CAPACITY: usize = 100_000;

    pub(crate) fn new(env: Environment<AccountCore>, capacity: usize) -> Self {
        Self {
            env,
            map: RwLock::new(HashMap::new()),
            capacity,
        }
    }

    pub(crate) fn literal(src: &str) -> Option<Decimal> {
        Decimal::from_str(src.trim()).ok()
    }

    pub(crate) fn get(&self, src: &str) -> Result<Expr, Error> {
        if let Some(amount) = Self::literal(src) {
            return Ok(Expr::Const(amount));
        }
        if self.capacity == 0 {
            return Ok(Expr::Program(Arc::new(Self::compile(&self.env, src)?)));
        }
        if let Some(p) = self.map.read().unwrap().get(src) {
            return Ok(Expr::Program(p.clone()));
        }
        let mut map = self.map.write().unwrap();
        if let Some(p) = map.get(src) {
            return Ok(Expr::Program(p.clone()));
        }
        let p = Arc::new(Self::compile(&self.env, src)?);
        if map.len() == self.capacity {
            map.clear();
        }
        map.insert(Arc::from(src), p.clone());
        Ok(Expr::Program(p))
    }

    pub(crate) fn compile(
        env: &Environment<AccountCore>,
        src: &str,
    ) -> Result<Program<AccountCore>, Error> {
        env.compile(src).map_err(|e| {
            Error::Formula(safe_expr::Error::new(format!("in expression `{src}`: {e}")))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn account_cache_shares_programs_and_clears_when_full() {
        let cache = AccountExpressions::new(Environment::new(), 1);
        assert!(matches!(cache.get(" 250.00 ").unwrap(), Expr::Const(x) if x == dec!(250.00)));
        assert!(cache.map.read().unwrap().is_empty());
        let get = |src| match cache.get(src).unwrap() {
            Expr::Program(program) => program,
            other => panic!("expected program, got {other:?}"),
        };
        let first = get("1 + 2");
        assert!(Arc::ptr_eq(&first, &get("1 + 2")));
        get("3 + 4");
        assert!(!Arc::ptr_eq(&first, &get("1 + 2")));
        assert_eq!(cache.map.read().unwrap().len(), 1);

        let disabled = AccountExpressions::new(Environment::new(), 0);
        disabled.get("1 + 2").unwrap();
        assert!(disabled.map.read().unwrap().is_empty());
    }
}
