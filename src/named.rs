//! A product's named formulas: compiled once in dependency order, read as `account.<name>`.
use crate::account::AccountCore;
use crate::error::Error;
use crate::model::AccountType;
use safe_expr::{Environment, Namespace, Program, Reader, Type, Value};
use std::sync::{Arc, Mutex, OnceLock};

/// The greatest height of a named formula together with the formulas it reads. In a debug build
/// evaluation takes about 5 KB of stack per unit. The tallest formula `safe-expr` accepts, 256,
/// reading the tallest named formula, takes up to 1,760 KB of a thread of 2 MB, Rust's default.
/// (Compiling a formula that tall takes up to 1,984 KB in `safe-expr`, with or without named ones.)
const MAX_HEIGHT: usize = 90;

/// The greatest size of a named formula, counting each formula it reads once per read. It bounds
/// the time of one evaluation.
const MAX_SIZE: usize = 1_000;

/// The compiled named formulas, by index in [`AccountType::named_formulas`]. The `account`
/// namespace shares them, so one formula can read another once it is compiled.
#[derive(Clone)]
pub struct NamedFormulas(Arc<Inner>);

struct Inner {
    formulas: Vec<OnceLock<Arc<Compiled>>>,
    /// What the named formula being compiled reads, if one is.
    reads: Mutex<Option<Reads>>,
}

#[derive(Default)]
struct Reads {
    /// Other named formulas.
    formulas: Vec<usize>,
    /// The first position or number of an extension.
    balance: Option<String>,
}

struct Compiled {
    name: String,
    program: Program<AccountCore>,
    /// At least the height of its tree and of the tallest formula it reads, together.
    height: usize,
    /// At least the parts evaluated for one read of it.
    size: usize,
    /// A position or a number of an extension that it reads, itself or through another formula.
    balance: Option<String>,
}

/// Levels at which operators bind, loosest first: `?` and `->`, `||`, `&&`, `==`, `<`, `+`, and one
/// for all that bind tighter.
const LEVELS: usize = 7;

/// The part of an expression inside one pair of brackets, or up to a comma there.
#[derive(Default)]
struct Group {
    /// For each level, the operators of the chain being read.
    chain: [usize; LEVELS],
    /// For each level, the greatest height of that chain's operands.
    operand: [usize; LEVELS],
    /// The greatest height of the arguments before this one.
    arguments: usize,
}

impl Group {
    /// End the chains that bind tighter than `level`: each is an operand of the next looser one.
    fn end_above(&mut self, level: usize) {
        for l in (level + 1..LEVELS).rev() {
            let height = std::mem::take(&mut self.chain[l]) + std::mem::take(&mut self.operand[l]);
            self.operand[l - 1] = self.operand[l - 1].max(height);
        }
    }

    fn operator(&mut self, level: usize) {
        self.end_above(level);
        self.chain[level] += 1;
    }

    fn end_argument(&mut self) {
        self.end_above(0);
        let height = std::mem::take(&mut self.chain[0]) + std::mem::take(&mut self.operand[0]);
        self.arguments = self.arguments.max(height);
    }
}

/// How many operators, calls, lookups and lambdas are nested in `src` at most (at least the true
/// number), and how many there are. `src` has compiled.
fn measure(src: &str) -> (usize, usize) {
    const TIGHT: usize = LEVELS - 1;
    let mut groups = vec![Group::default()];
    let mut count = 0;
    let mut after_operand = false;
    let mut bytes = src.bytes().filter(|b| !b.is_ascii_whitespace()).peekable();
    while let Some(b) = bytes.next() {
        let group = groups.last_mut().expect("brackets match");
        let operand_before = std::mem::replace(&mut after_operand, false);
        let level = match b {
            b'\'' | b'"' => {
                bytes.by_ref().find(|&c| c == b);
                after_operand = true;
                continue;
            }
            b'(' | b'[' => {
                // a bracket that does not follow an operand only groups
                if operand_before {
                    group.chain[TIGHT] += 1;
                    count += 1;
                }
                groups.push(Group::default());
                continue;
            }
            b')' | b']' => {
                group.end_argument();
                let height = group.arguments;
                groups.pop();
                let outer = groups.last_mut().expect("brackets match");
                outer.operand[TIGHT] = outer.operand[TIGHT].max(height);
                after_operand = true;
                continue;
            }
            b',' => {
                group.end_argument();
                continue;
            }
            b':' => {
                group.end_above(0);
                continue;
            }
            b'-' if bytes.next_if_eq(&b'>').is_some() => 0,
            b'?' => 0,
            b'|' => 1,
            b'&' => 2,
            b'!' if bytes.peek() != Some(&b'=') => TIGHT,
            b'=' | b'!' => 3,
            b'<' | b'>' => 4,
            b'+' | b'-' if operand_before => 5,
            b'+' | b'-' | b'*' | b'/' | b'%' | b'^' => TIGHT,
            _ => {
                after_operand = true;
                continue;
            }
        };
        // the second character of `||`, `&&`, `==`, `!=`, `<=` and `>=`
        if matches!(b, b'|' | b'&' | b'=' | b'!' | b'<' | b'>') {
            bytes.next_if(|&c| c == b'=' || (c == b && matches!(b, b'|' | b'&')));
        }
        group.operator(level);
        count += 1;
    }
    let mut whole = groups.pop().expect("brackets match");
    whole.end_argument();
    (whole.arguments, count)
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

/// Whether `src` has `account.<name>`, where `name` can go on after a point: `invoices.overdue`.
pub fn reads_of_account(name: &str, src: &str) -> bool {
    let src: String = src.split_ascii_whitespace().collect();
    let in_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let read = format!("account.{name}");
    src.match_indices(&read).any(|(at, _)| {
        let goes_on = !read.ends_with('.') && src[at + read.len()..].starts_with(in_name);
        !src[..at].ends_with(in_name) && !goes_on
    })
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
            reads.formulas.push(i);
        }
        let Some(formula) = self.0.formulas[i].get().cloned() else {
            return Arc::new(|_: &AccountCore| {
                Err(safe_expr::Error::new("named formula not compiled"))
            });
        };
        Arc::new(move |acc: &AccountCore| formula.eval(acc))
    }

    /// Notes that the formula being compiled reads what only the days before can tell.
    pub(crate) fn reads_balance(&self, name: impl FnOnce() -> String) {
        if let Some(reads) = self.0.reads.lock().unwrap().as_mut() {
            reads.balance.get_or_insert_with(name);
        }
    }

    /// The index of the formula `name`, which must be one that can be read for a day to come.
    pub(crate) fn to_come(&self, name: &str) -> Result<usize, String> {
        let formulas = self.0.formulas.iter().map(|f| f.get());
        let mut formulas = formulas.map(|f| f.expect("compiled when the runtime was built"));
        let i = formulas.position(|f| f.name == name);
        let i = i.ok_or_else(|| format!("there is no named formula '{name}'"))?;
        let balance = self.0.formulas[i].get().and_then(|f| f.balance.as_ref());
        balance.map_or(Ok(i), |balance| {
            Err(format!(
                "'{name}' reads '{balance}', which is not known for a day to come"
            ))
        })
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
        if reads.formulas.iter().any(|&read| compiled(read).is_none()) {
            for &read in &reads.formulas {
                self.compile(read, path)?;
            }
            program = self.program(i)?.0;
        }
        path.pop();
        let formula = &self.product.named_formulas[i];
        let (nested, operators) = measure(&formula.expression);
        let (mut tallest, mut size) = (0, operators + 1);
        let mut balance = reads.balance;
        for read in reads.formulas.iter().filter_map(|&read| compiled(read)) {
            tallest = tallest.max(read.height);
            size += read.size * times_read(&read.name, &formula.expression);
            balance = balance.or_else(|| read.balance.clone());
        }
        // a formula without operators is 1 high, and reading it takes about as much stack again
        let height = tallest + nested + 2;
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
            balance,
        }));
        Ok(())
    }

    fn too_tall(&self, i: usize) -> Error {
        Error::InvalidProduct(format!(
            "named formula '{}' is too deep: with the named formulas it reads it has more than \
             {MAX_HEIGHT} levels (each operator in a row is one, and each named formula two). Split \
             a long sum or a long row of conditions into several named formulas that do not read \
             each other, and combine those in one more",
            self.product.named_formulas[i].name
        ))
    }

    /// Compile formula `i`, and list what it reads.
    fn program(&self, i: usize) -> Result<(Program<AccountCore>, Reads), Error> {
        let formula = &self.product.named_formulas[i];
        *self.named.0.reads.lock().unwrap() = Some(Reads::default());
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

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn expression() -> impl Strategy<Value = String> {
        let leaf = prop_oneof![Just("a"), Just("1.5"), Just("'(,?'"), Just("true")];
        leaf.prop_map(String::from).prop_recursive(8, 60, 3, |e| {
            let op = prop::sample::select(vec![
                "||", "&&", "==", "!=", "<", "<=", ">", ">=", "+", "-", " * ", "/", "%", "^",
            ]);
            prop_oneof![
                4 => (e.clone(), op, e.clone()).prop_map(|(a, op, b)| format!("{a}{op}{b}")),
                1 => e.clone().prop_map(|a| format!("({a})")),
                1 => e.clone().prop_map(|a| format!("-{a}")),
                1 => e.clone().prop_map(|a| format!("!{a}")),
                1 => (e.clone(), e.clone()).prop_map(|(a, b)| format!("max({a}, {b})")),
                1 => (e.clone(), e.clone(), e).prop_map(|(a, b, c)| format!("{a} ? {b} : {c}")),
            ]
        })
    }

    /// The height `safe-expr` gives `src`: what is left of the greatest it accepts, 256.
    fn true_height(env: &Environment<()>, src: &str) -> usize {
        let compiles = |more: usize| {
            env.compile(&format!("({src}){}", "+0".repeat(more)))
                .is_ok()
        };
        let (mut fits, mut too_many) = (0, safe_expr::MAX_HEIGHT);
        while too_many - fits > 1 {
            let middle = usize::midpoint(fits, too_many);
            if compiles(middle) {
                fits = middle;
            } else {
                too_many = middle;
            }
        }
        safe_expr::MAX_HEIGHT - fits
    }

    proptest! {
        #[test]
        fn the_measured_height_is_never_too_low(src in expression()) {
            let mut env = Environment::new();
            env.type_check(safe_expr::TypeCheck::Off);
            env.variable("a", |()| Ok(Value::Bool(true)));
            prop_assume!(env.compile(&src).is_ok());
            let (nested, count) = measure(&src);
            prop_assert!(nested + 1 >= true_height(&env, &src), "{src}: {nested}");
            prop_assert!(nested <= count);
        }
    }

    #[test]
    fn heights_and_counts_of_known_expressions() {
        for (src, expected) in [
            ("account.a", (0, 0)),
            ("a + b + c", (2, 2)),
            ("a * b + c * d + e * f", (3, 5)),
            ("a * -b * c", (3, 3)),
            ("a >= 0 && b != 1 || !c", (3, 5)),
            ("a < 0 ? b + 1 : c ? d : e", (3, 4)),
            // the branches of a condition are operands of their own
            ("a ? b + 1 + 1 : c + 1 + 1", (3, 5)),
            ("a ? b : -c + 1", (3, 3)),
            ("max(a + b, c, (d))", (2, 2)),
            ("items.sum(x -> x.v * 2)", (3, 3)),
            ("a + 1 != b + 1", (2, 3)),
            ("!a == !b", (2, 3)),
            ("a[b + 1] - round(a / 2, 2, '?-(')", (3, 5)),
        ] {
            assert_eq!(measure(src), expected, "{src}");
        }
    }

    #[test]
    fn a_read_is_the_whole_name_after_account() {
        for (name, formula, reads) in [
            ("due", "account.due", true),
            ("due", "1 + account . due * 2", true),
            ("due", "account.due_total", false),
            ("due", "account.due2", false),
            ("due", "account.overdue", false),
            ("due", "my_account.due", false),
            ("due", "2account.due", false),
            ("due", "my_account.due_total", false),
            ("due", "account.due_total + account.due", true),
            ("due", "account.due.total", true),
            ("due.", "account.due.total", true),
            ("due.", "account.due", false),
            ("due.", "my_account.due.total", false),
        ] {
            assert_eq!(
                reads_of_account(name, formula),
                reads,
                "{name} in {formula}"
            );
        }
    }
}
