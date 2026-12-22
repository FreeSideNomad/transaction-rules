//! A product's named formulas: compiled once in dependency order, read as `account.<name>`.
use crate::account::AccountCore;
use crate::error::Error;
use crate::model::AccountType;
use safe_expr::{Environment, Namespace, Program, Reader, Type, Value};
use std::sync::{Arc, Mutex, OnceLock};

/// The compiled named formulas, by index in [`AccountType::named_formulas`]. The `account`
/// namespace shares them, so one formula can read another once it is compiled.
#[derive(Clone)]
pub struct NamedFormulas(Arc<Inner>);

struct Inner {
    programs: Vec<OnceLock<Arc<Program<AccountCore>>>>,
    /// Named formulas a compilation has read before they were compiled themselves.
    missing: Mutex<Vec<usize>>,
}

impl NamedFormulas {
    pub(crate) fn new(product: &AccountType) -> Self {
        Self(Arc::new(Inner {
            programs: product
                .named_formulas
                .iter()
                .map(|_| OnceLock::new())
                .collect(),
            missing: Mutex::default(),
        }))
    }

    /// Compile every named formula against `env`, whose `account` namespace shares `self`.
    pub(crate) fn compile(
        &self,
        product: &AccountType,
        env: &Environment<AccountCore>,
    ) -> Result<(), Error> {
        let mut formula_env = env.clone();
        formula_env.namespace(NoTransaction);
        let compiler = Compiler {
            product,
            named: self,
            env,
            formula_env,
        };
        (0..product.named_formulas.len()).try_for_each(|i| compiler.compile(i, &mut Vec::new()))
    }

    /// A reader for formula `i`. Before `i` is compiled, notes that it is needed and returns a
    /// stand-in, so that one compilation finds every formula it depends on.
    pub(crate) fn reader(&self, i: usize) -> Reader<AccountCore> {
        let Some(program) = self.0.programs[i].get().cloned() else {
            self.0.missing.lock().unwrap().push(i);
            return Arc::new(|_: &AccountCore| {
                Err(safe_expr::Error::new("named formula not compiled"))
            });
        };
        Arc::new(move |acc: &AccountCore| program.eval(acc))
    }

    /// The type formula `i` gives, if it is compiled and its type is known.
    pub(crate) fn result_type(&self, i: usize) -> Option<Type> {
        self.0.programs[i].get()?.result_type()
    }

    /// Evaluate formula `i` on the account's current frame.
    pub(crate) fn eval(&self, i: usize, acc: &AccountCore) -> Result<Value, Error> {
        let program = self.0.programs[i]
            .get()
            .expect("compiled when the runtime was built");
        Ok(program.eval(acc)?)
    }

    fn take_missing(&self) -> Vec<usize> {
        std::mem::take(&mut *self.0.missing.lock().unwrap())
    }
}

struct Compiler<'a> {
    product: &'a AccountType,
    named: &'a NamedFormulas,
    env: &'a Environment<AccountCore>,
    /// `env` without `transaction`.
    formula_env: Environment<AccountCore>,
}

impl Compiler<'_> {
    /// Compile formula `i` after the formulas it reads. `path` holds the formulas being compiled.
    fn compile(&self, i: usize, path: &mut Vec<usize>) -> Result<(), Error> {
        if self.named.0.programs[i].get().is_some() {
            return Ok(());
        }
        if let Some(first) = path.iter().position(|&p| p == i) {
            let cycle: Vec<_> = path[first..]
                .iter()
                .chain([&i])
                .map(|&p| self.product.named_formulas[p].name.as_str())
                .collect();
            return Err(Error::InvalidProduct(format!(
                "named formulas form a cycle: {}",
                cycle.join(" -> ")
            )));
        }
        path.push(i);
        let mut program = self.program(i)?;
        let missing = self.named.take_missing();
        if !missing.is_empty() {
            for needed in missing {
                self.compile(needed, path)?;
            }
            program = self.program(i)?;
        }
        path.pop();
        let _ = self.named.0.programs[i].set(Arc::new(program));
        Ok(())
    }

    fn program(&self, i: usize) -> Result<Program<AccountCore>, Error> {
        let formula = &self.product.named_formulas[i];
        self.formula_env.compile(&formula.expression).map_err(|e| {
            let reason = if self.env.compile(&formula.expression).is_ok() {
                "a named formula cannot read `transaction`".to_string()
            } else {
                e.to_string()
            };
            Error::Formula(safe_expr::Error::new(format!(
                "in named formula '{}' `{}`: {reason}",
                formula.name, formula.expression
            )))
        })
    }
}

/// Hides `transaction` from named formulas: they describe the account on a date, and are read
/// where there is no transaction.
struct NoTransaction;

impl Namespace<AccountCore> for NoTransaction {
    fn root(&self) -> &'static str {
        "transaction"
    }
}
