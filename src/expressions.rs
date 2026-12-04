//! A product's expressions, compiled once with safe-expr.
use crate::engine::{Account, AccountType};
use crate::namespaces::{standard_environment, standard_rate_methods};
use safe_expr::{Environment, Error, Program, ProgramCache, Value};
use std::collections::HashMap;

/// Every expression of a product, compiled once against an [`Environment<Account>`].
///
/// Obtained from [`AccountTypeRuntime::expressions`](crate::AccountTypeRuntime::expressions).
/// Evaluation reads the value date and triggering amount from the account's frame
/// ([`Account::set_frame`]).
pub struct Expressions {
    ids: HashMap<String, usize>,
    programs: Vec<Program<Account>>,
    env: Environment<Account>,
    adhoc: ProgramCache<Account>,
}

impl std::fmt::Debug for Expressions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Expressions({} programs)", self.programs.len())
    }
}

impl Expressions {
    /// Compile with the standard environment (built-in namespaces and functions only).
    #[allow(dead_code)]
    pub(crate) fn prepare(product: &AccountType) -> Result<Self, Error> {
        Self::prepare_with(
            product,
            standard_environment(product, standard_rate_methods()),
        )
    }

    /// Compile every product expression against `env` (built-ins plus application registrations).
    pub(crate) fn prepare_with(
        product: &AccountType,
        env: Environment<Account>,
    ) -> Result<Self, Error> {
        let mut ids = HashMap::new();
        let mut programs = Vec::new();
        for src in product.expressions() {
            if ids.contains_key(src) {
                continue; // identical source compiles once
            }
            let p = env
                .compile(src)
                .map_err(|e| Error::new(format!("in expression `{src}`: {e}")))?;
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

    /// The id of a product expression, by its source text.
    pub fn expr_id(&self, src: &str) -> Option<usize> {
        self.ids.get(src).copied()
    }

    /// Evaluate the product expression `id` against `account`.
    #[inline]
    pub fn eval(&self, id: usize, account: &Account) -> Result<Value, Error> {
        self.programs[id].eval(account)
    }

    /// Evaluate an ad-hoc expression against the account's current frame (compiled once, cached).
    pub fn evaluate(&self, src: &str, account: &Account) -> Result<Value, Error> {
        self.adhoc.get_or_compile(src, &self.env)?.eval(account)
    }
}
