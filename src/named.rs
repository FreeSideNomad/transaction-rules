//! A product's named formulas: compiled once in dependency order, read as `account.<name>`.
use crate::account::AccountCore;
use crate::error::Error;
use crate::model::AccountType;
use safe_expr::{Environment, Namespace, Program, Reader, Type, Value};
use std::sync::{Arc, Mutex, OnceLock};

/// The greatest height of a named formula together with the formulas it reads. Evaluation takes
/// about 5 KB of stack per unit in a debug build, so a formula of the greatest height `safe-expr`
/// accepts can read any named formula on a thread of 2 MB, Rust's default.
const MAX_HEIGHT: usize = 100;

/// The greatest size of a named formula, counting each formula it reads once per read. It bounds
/// the time of one evaluation.
const MAX_SIZE: usize = 1_000;

/// The compiled named formulas, by index in [`AccountType::named_formulas`]. The `account`
/// namespace shares them, so one formula can read another once it is compiled.
#[derive(Clone)]
pub struct NamedFormulas(Arc<Inner>);

struct Inner {
    formulas: Vec<OnceLock<Arc<Compiled>>>,
    /// The formulas read by the named formula being compiled, if one is.
    reads: Mutex<Option<Vec<usize>>>,
}

struct Compiled {
    name: String,
    program: Program<AccountCore>,
    /// At least the height of its tree and of the tallest formula it reads, together.
    height: usize,
    /// At least the parts evaluated for one read of it.
    size: usize,
}

/// At least the number of operators, calls, lookups and lambdas in `src`: characters inside a
/// string count too.
fn operators(src: &str) -> usize {
    let (mut n, mut previous) = (0, b' ');
    let mut bytes = src.bytes().filter(|b| !b.is_ascii_whitespace()).peekable();
    while let Some(b) = bytes.next() {
        let next = bytes.peek().copied().unwrap_or(b' ');
        match b {
            // a bracket after anything but a name only groups
            b'(' => {
                n += usize::from(previous.is_ascii_alphanumeric() || b"_)]".contains(&previous));
            }
            b'+' | b'-' | b'*' | b'/' | b'%' | b'^' | b'<' | b'>' | b'=' | b'!' | b'&' | b'|'
            | b'?' | b'[' => {
                n += 1;
                if matches!(
                    (b, next),
                    (b'=' | b'!' | b'<' | b'>', b'=') | (b'&', b'&') | (b'|', b'|') | (b'-', b'>')
                ) {
                    bytes.next();
                }
            }
            _ => {}
        }
        previous = b;
    }
    n
}

/// At least how often `src` reads the named formula `name`; `safe-expr` reports a name once.
fn times_read(name: &str, src: &str) -> usize {
    let src: String = src.split_ascii_whitespace().collect();
    let name_goes_on = |c: char| c.is_ascii_alphanumeric() || c == '_';
    src.split('.')
        .skip(1)
        .filter(|rest| rest.split(|c| !name_goes_on(c)).next() == Some(name))
        .count()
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
            reads: Mutex::default(),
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
    /// stand-in, so that one compilation finds every formula it reads.
    pub(crate) fn reader(&self, i: usize) -> Reader<AccountCore> {
        if let Some(reads) = self.0.reads.lock().unwrap().as_mut() {
            reads.push(i);
        }
        let Some(formula) = self.0.formulas[i].get().cloned() else {
            return Arc::new(|_: &AccountCore| {
                Err(safe_expr::Error::new("named formula not compiled"))
            });
        };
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
        // each formula adds at least 2 to the height
        if path.len() == MAX_HEIGHT / 2 {
            return Err(self.too_tall(path[0]));
        }
        path.push(i);
        let (mut program, reads) = self.program(i)?;
        let compiled = |i: usize| self.named.0.formulas[i].get();
        if reads.iter().any(|&read| compiled(read).is_none()) {
            for &read in &reads {
                self.compile(read, path)?;
            }
            program = self.program(i)?.0;
        }
        path.pop();
        let formula = &self.product.named_formulas[i];
        let operators = operators(&formula.expression);
        let (mut tallest, mut size) = (0, operators + 1);
        for read in reads.iter().filter_map(|&read| compiled(read)) {
            tallest = tallest.max(read.height);
            size += read.size * times_read(&read.name, &formula.expression);
        }
        // a formula without operators is 1 high, and reading it takes about as much stack again
        let height = tallest + operators + 2;
        if height > MAX_HEIGHT {
            return Err(self.too_tall(i));
        }
        if size > MAX_SIZE {
            return Err(Error::InvalidProduct(format!(
                "named formula '{}' is too large: with every read of another named formula written \
                 out, it has more than {MAX_SIZE} parts",
                formula.name
            )));
        }
        let _ = self.named.0.formulas[i].set(Arc::new(Compiled {
            name: formula.name.clone(),
            program,
            height,
            size,
        }));
        Ok(())
    }

    fn too_tall(&self, i: usize) -> Error {
        Error::InvalidProduct(format!(
            "named formula '{}' is too deep: along the named formulas it reads, the operators and \
             twice the formulas come to more than {MAX_HEIGHT}",
            self.product.named_formulas[i].name
        ))
    }

    /// Compile formula `i`, and list what it reads.
    fn program(&self, i: usize) -> Result<(Program<AccountCore>, Vec<usize>), Error> {
        let formula = &self.product.named_formulas[i];
        *self.named.0.reads.lock().unwrap() = Some(Vec::new());
        let compiled = self.formula_env.compile(&formula.expression);
        let reads = self
            .named
            .0
            .reads
            .lock()
            .unwrap()
            .take()
            .unwrap_or_default();
        compiled.map(|program| (program, reads)).map_err(|e| {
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
