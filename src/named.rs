//! A product's named formulas: compiled once in dependency order, read as `account.<name>`.
use crate::account::AccountCore;
use crate::error::Error;
use crate::model::AccountType;
use safe_expr::{Environment, Namespace, Program, Reader, Type, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// How many levels of named formulas a formula may read. It bounds the stack one evaluation needs:
/// this many levels of the tallest expressions safe-expr accepts take about 1 MB in an optimised
/// build.
const MAX_NESTING: usize = 8;

/// The compiled named formulas, by index in [`AccountType::named_formulas`]. The `account`
/// namespace shares them, so one formula can read another once it is compiled.
#[derive(Clone)]
pub struct NamedFormulas(Arc<Inner>);

struct Inner {
    formulas: Vec<OnceLock<Arc<Compiled>>>,
    /// Named formulas a compilation has read before they were compiled themselves.
    missing: Mutex<Vec<usize>>,
    /// The most levels of any compiled formula read since this was last set to zero.
    deepest: AtomicUsize,
}

struct Compiled {
    name: String,
    program: Program<AccountCore>,
    /// 1, plus the levels of the deepest named formula it reads.
    levels: usize,
}

impl Compiled {
    fn eval(&self, acc: &AccountCore) -> Result<Value, safe_expr::Error> {
        self.program
            .eval(acc)
            .map_err(|e| safe_expr::Error::new(format!("in named formula '{}': {e}", self.name)))
    }
}

impl NamedFormulas {
    pub(crate) fn new(product: &AccountType) -> Self {
        Self(Arc::new(Inner {
            formulas: product
                .named_formulas
                .iter()
                .map(|_| OnceLock::new())
                .collect(),
            missing: Mutex::default(),
            deepest: AtomicUsize::new(0),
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
        let Some(formula) = self.0.formulas[i].get().cloned() else {
            self.0.missing.lock().unwrap().push(i);
            return Arc::new(|_: &AccountCore| {
                Err(safe_expr::Error::new("named formula not compiled"))
            });
        };
        self.0.deepest.fetch_max(formula.levels, Ordering::Relaxed);
        Arc::new(move |acc: &AccountCore| formula.eval(acc))
    }

    /// The type formula `i` gives, if it is compiled and its type is known.
    pub(crate) fn result_type(&self, i: usize) -> Option<Type> {
        self.0.formulas[i].get()?.program.result_type()
    }

    /// Evaluate formula `i` on the account's current frame.
    pub(crate) fn eval(&self, i: usize, acc: &AccountCore) -> Result<Value, Error> {
        let formula = self.0.formulas[i]
            .get()
            .expect("compiled when the runtime was built");
        Ok(formula.eval(acc)?)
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
        if self.named.0.formulas[i].get().is_some() {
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
        if path.len() == MAX_NESTING {
            return Err(self.too_deep(path[0]));
        }
        path.push(i);
        let (mut program, mut levels) = self.program(i)?;
        let missing = self.named.take_missing();
        if !missing.is_empty() {
            for needed in missing {
                self.compile(needed, path)?;
            }
            (program, levels) = self.program(i)?;
        }
        path.pop();
        if levels > MAX_NESTING {
            return Err(self.too_deep(i));
        }
        let _ = self.named.0.formulas[i].set(Arc::new(Compiled {
            name: self.product.named_formulas[i].name.clone(),
            program,
            levels,
        }));
        Ok(())
    }

    fn too_deep(&self, i: usize) -> Error {
        Error::InvalidProduct(format!(
            "named formula '{}' reads named formulas more than {MAX_NESTING} levels deep",
            self.product.named_formulas[i].name
        ))
    }

    /// Compile formula `i`, and count its levels from the compiled formulas it reads.
    fn program(&self, i: usize) -> Result<(Program<AccountCore>, usize), Error> {
        let formula = &self.product.named_formulas[i];
        self.named.0.deepest.store(0, Ordering::Relaxed);
        let compiled = self.formula_env.compile(&formula.expression);
        let levels = self.named.0.deepest.load(Ordering::Relaxed) + 1;
        compiled.map(|program| (program, levels)).map_err(|e| {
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
