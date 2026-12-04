//! `accounts`: configurable transaction accounts (savings, loans, mortgages), a Rust port of the
//! Python `transaction-accounts` library. Product expressions are compiled with `safe-expr`.
//!
//! * [`AccountType`] — product configuration; pure data, serialisable.
//! * [`AccountTypeRuntime`] — an account type plus application registrations (functions,
//!   variables, namespaces, rate methods), with every expression compiled up front.
mod calendar;
mod engine;
mod expressions;
mod namespaces;
mod runtime;
mod schedule;

pub use calendar::{BusinessDayCalculation, Calendar, HolidayDate};
pub use engine::*;
pub use expressions::Expressions;
pub use namespaces::{per_account, standard_environment, standard_rate_methods, RateMethods};
pub use runtime::{AccountTypeRuntime, RuntimeBuilder};
pub use schedule::{Schedule, HORIZON_YEARS};

/// Re-exported so applications need only this crate for registrations.
pub use safe_expr::{Arity, Environment, Error, MethodRegistry, Namespace, ObjectNamespace, Value};
