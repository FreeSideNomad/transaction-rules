//! A product's expressions, compiled once with safe-expr.
use crate::account::AccountCore;
use crate::error::Error;
use crate::model::AccountType;
use crate::named::NamedFormulas;
use crate::plan::Expr;
use safe_expr::{Environment, Program, ProgramCache, Type, Value, parse_decimal_literal};
use std::collections::HashMap;

/// Every expression of a product, compiled once against an [`Environment<AccountCore>`].
///
/// Obtained from [`AccountTypeRuntime::expressions`](crate::AccountTypeRuntime::expressions).
/// Evaluation reads the value date and triggering amount from the account's frame
/// ([`AccountCore::set_frame`]).
pub struct Expressions {
    ids: HashMap<String, usize>,
    programs: Vec<Program<AccountCore>>,
    named: NamedFormulas,
    env: Environment<AccountCore>,
    adhoc: ProgramCache<AccountCore>,
}

impl std::fmt::Debug for Expressions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Expressions({} programs)", self.programs.len())
    }
}

/// Refuse a formula whose result is known to be of another type than `needs`. An unknown type is
/// left to evaluation.
fn check_result(ty: Option<Type>, needs: Type) -> Result<(), safe_expr::Error> {
    match ty {
        Some(ty) if ty != needs => Err(safe_expr::Error::new(format!(
            "the result must be a {needs}, not a {ty}"
        ))),
        _ => Ok(()),
    }
}

impl Expressions {
    /// Compile every product expression against `env` (built-ins plus application registrations),
    /// whose `account` namespace shares `named`.
    pub(crate) fn prepare_with(
        product: &AccountType,
        env: Environment<AccountCore>,
        named: NamedFormulas,
    ) -> Result<Self, Error> {
        named.compile(product, &env)?;
        let mut ids = HashMap::new();
        let mut programs = Vec::new();
        for used in product.formula_uses() {
            let src = used.source;
            let in_use = |e: safe_expr::Error| {
                Error::Formula(safe_expr::Error::new(format!(
                    "in expression `{src}` of {} '{}': {e}",
                    used.kind, used.name
                )))
            };
            // identical source compiles once
            let id = if let Some(&id) = ids.get(src) {
                id
            } else {
                programs.push(env.compile(src).map_err(in_use)?);
                ids.insert(src.to_string(), programs.len() - 1);
                programs.len() - 1
            };
            check_result(programs[id].result_type(), used.needs).map_err(in_use)?;
        }
        Ok(Self {
            ids,
            programs,
            named,
            env,
            adhoc: ProgramCache::new(),
        })
    }

    pub(crate) const fn named(&self) -> &NamedFormulas {
        &self.named
    }

    pub(crate) const fn environment(&self) -> &Environment<AccountCore> {
        &self.env
    }

    /// The id of a product expression, by its source text.
    pub fn expr_id(&self, src: &str) -> Option<usize> {
        self.ids.get(src).copied()
    }

    /// Evaluate the product expression `id` against `account`.
    ///
    /// # Errors
    ///
    /// `id` is not a product expression; the expression fails.
    #[inline]
    pub fn eval(&self, id: usize, account: &AccountCore) -> Result<Value, Error> {
        let program = self
            .programs
            .get(id)
            .ok_or_else(|| Error::InvalidParams(format!("unknown expression id {id}")))?;
        Ok(program.eval(account)?)
    }

    /// Evaluate an ad-hoc expression against the account's current frame (compiled once, cached).
    /// Public callers use [`AccountTypeRuntime::evaluate`](crate::AccountTypeRuntime::evaluate),
    /// which checks the account and sets the frame.
    pub(crate) fn evaluate(&self, src: &str, account: &AccountCore) -> Result<Value, Error> {
        Ok(self.adhoc.get_or_compile(src, &self.env)?.eval(account)?)
    }
}

/// Account-rule programs shared by every account on a runtime.
pub struct AccountExpressions {
    env: Environment<AccountCore>,
    cache: ProgramCache<AccountCore>,
}

impl AccountExpressions {
    pub(crate) const DEFAULT_CAPACITY: usize = 100_000;

    pub(crate) fn new(env: Environment<AccountCore>, capacity: usize) -> Self {
        Self {
            env,
            cache: ProgramCache::with_capacity(capacity),
        }
    }

    pub(crate) fn get(&self, src: &str) -> Result<Expr, Error> {
        if let Some(amount) = parse_decimal_literal(src) {
            return Ok(Expr::Const(amount));
        }
        let program = self.cache.get_or_compile(src, &self.env).map_err(|e| {
            Error::Formula(safe_expr::Error::new(format!("in expression `{src}`: {e}")))
        })?;
        Ok(Expr::Program(program))
    }

    /// Compile `src` (cached) and check that it gives a `needs`, as far as its type is known.
    pub(crate) fn check(&self, src: &str, needs: Type) -> Result<(), Error> {
        let ty = match self.get(src)? {
            Expr::Program(program) => program.result_type(),
            _ => Some(Type::Number),
        };
        check_result(ty, needs).map_err(|e| {
            Error::Formula(safe_expr::Error::new(format!("in expression `{src}`: {e}")))
        })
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
    use std::sync::Arc;

    #[test]
    fn account_cache_shares_programs_and_handles_literals_and_bounds() {
        let cache = AccountExpressions::new(Environment::new(), 1);
        assert!(matches!(cache.get(" 250.00 ").unwrap(), Expr::Const(x) if x == dec!(250.00)));
        assert!(cache.cache.is_empty());

        let get = |src| match cache.get(src).unwrap() {
            Expr::Program(program) => program,
            other => panic!("expected program, got {other:?}"),
        };
        let first = get("1 + 2");
        assert!(Arc::ptr_eq(&first, &get("1 + 2")));
        get("3 + 4");
        assert!(!Arc::ptr_eq(&first, &get("1 + 2")));
        assert_eq!(cache.cache.len(), 1);

        let disabled = AccountExpressions::new(Environment::new(), 0);
        disabled.get("1 + 2").unwrap();
        assert!(disabled.cache.is_empty());

        for compiled in ["1_000", "- 5"] {
            assert!(matches!(cache.get(compiled).unwrap(), Expr::Program(_)));
        }
        for bad in ["+250", ".5", "250.", "1e2", ""] {
            assert!(matches!(cache.get(bad), Err(Error::Formula(_))), "{bad:?}");
        }
    }
}
