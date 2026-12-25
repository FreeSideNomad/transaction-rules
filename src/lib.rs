//! Configurable transaction accounts — savings, loans, mortgages — driven by product configuration.
//!
//! A product ([`AccountType`]) is plain data: positions, properties, rate tables, transaction
//! types, schedules and formulas. The engine opens accounts, forecasts them day by day (scheduled,
//! triggered, external and instalment transactions) and solves instalments such as a mortgage
//! payment. Formulas are [`safe_expr`] expressions, compiled once when the product is loaded.
//! It can also run an account live: post one transaction at a time, advance a day at a time,
//! back-value within a window and save compact state ([`AccountTypeRuntime::open_live`]).
//!
//! Products that share most of their rules can be one [`AccountTypeDefinition`] with strategies and a small
//! [`Product`] each. What positions and formulas cannot hold, such as a list of invoices, goes into an
//! [`Extension`]: application code with its own state per account.
//!
//! The [`guide`] explains the daily processing order, rounding, schedules, payment solving,
//! live accounts, account rules, strategies, extensions, the JSON format and saving accounts. The [`products`] catalog
//! provides 21 complete financial-product blueprints with runnable examples (retail & term deposits,
//! mortgages, consumer loans & leases, credit cards & revolving credit, and treasury bonds, escrow
//! & brokerage margin).
//!
//! ```
//! use transaction_rules::*;
//! use rust_decimal::Decimal;
//!
//! let date = |y, m, d| Date::new(y, m, d).unwrap();
//!
//! // a 30-year mortgage: daily accrual, monthly capitalisation, monthly payment
//! let mut product = AccountType::new("mortgage");
//! for p in ["principal", "accrued", "interest_capitalized"] {
//!     product.add_position_type(p);
//! }
//! product.add_property_type("advance");
//! product.add_date_type("end_date");
//! product.add_rate_type("interest").add_tier(date(2000, 1, 1), Decimal::MAX, Decimal::new(525, 4));
//! product.add_transaction_type("advance", false).credit("principal");
//! product.add_transaction_type("interestAccrued", true).credit("accrued");
//! product.add_transaction_type("interestCapitalized", false)
//!     .credit("interest_capitalized").debit("accrued").credit("principal");
//! product.add_transaction_type("redemption", false).debit("principal");
//! product.add_schedule_type(ScheduleType::new("advance", Frequency::Daily, EndType::EndDate, "1", "account.start_date")
//!     .with_end_date("account.start_date"));
//! product.add_schedule_type(ScheduleType::new("accrual", Frequency::Daily, EndType::NoEnd, "1", "account.start_date"));
//! for name in ["interest", "redemption"] {
//!     product.add_schedule_type(ScheduleType::new(name, Frequency::Monthly, EndType::EndDate, "1",
//!         "account.start_date + months(1)")
//!         .with_day_of_month("day(account.start_date)") // the 31st, or the last day of a shorter month
//!         .with_end_date("account.end_date"));
//! }
//! product.add_scheduled_transaction("advance", "advance", Timing::StartOfDay, "advance", "account.advance");
//! product.add_scheduled_transaction("interestAccrued", "accrual", Timing::EndOfDay, "interestAccrued",
//!     "account.principal * accountType.interest.get_rate(value_date, account.principal) / 365");
//! product.add_scheduled_transaction("interestCapitalized", "interest", Timing::EndOfDay, "interestCapitalized", "account.accrued");
//! product.add_instalment_type(InstalmentType {
//!     timing: Timing::StartOfDay,
//!     schedule: "redemption".into(),
//!     transaction_type: "redemption".into(),
//!     solve_for_zero: "principal".into(),
//!     solve_for_date: "end_date".into(),
//! });
//!
//! let runtime = AccountTypeRuntime::new(product)?; // every formula is compiled here
//! let mut account = runtime.open(
//!     OpenParams::new(date(2025, 1, 15))
//!         .with_property("advance", Decimal::from(500_000))
//!         .with_date("end_date", date(2055, 1, 15)),
//! )?;
//!
//! let solved = runtime.calculate_payment(&mut account, true)?;
//! assert_eq!(solved.payment, Decimal::new(276169, 2)); // 2761.69 a month
//! assert_eq!(solved.last_payment, Decimal::new(276029, 2)); // final instalment absorbs the overpayment
//!
//! runtime.forecast(&mut account, date(2055, 1, 15))?;
//! assert_eq!(runtime.position(&account, "principal")?, Decimal::ZERO);
//! # Ok::<(), transaction_rules::Error>(())
//! ```
//!
//! # Expressions
//!
//! Product formulas can use `value_date`, `transaction.amount` (in triggered transactions),
//! `account.<position | property | date>`, `account.<property | date>[date]` for explicit lookups,
//! `account.start_date`, the product's named formulas as `account.<name>`
//! ([`AccountType::add_named_formula`]), and rate-table methods `accountType.<rate>.get_rate(date, amount)`,
//! `get_fee(date, from, to)` and `get_daily_fee(users, date)`, the interest functions
//! `year_fraction(convention, from, to)` and
//! `instalment_fraction(from, to, start_date, months)`, plus the [`safe_expr`] built-ins.
//!
//! Applications add their own names with [`AccountTypeRuntime::builder`]: functions, variables,
//! shared objects (e.g. a holiday [`Calendar`]), per-account objects ([`per_account`]) and extra
//! rate-table methods. `AccountType` itself stays serialisable data.
//!
//! Accounts come in two distinct types over a shared [`AccountCore`] expression context:
//! [`ForecastAccount`] (opened with [`AccountTypeRuntime::open`], serialisable and reopened with
//! [`AccountTypeRuntime::reopen`]) for forecasts, payment solving and explicit slot fixing
//! ([`AccountTypeRuntime::fix_instalment`] / [`AccountTypeRuntime::unfix_instalment`]), and
//! [`LiveAccount`] (opened with [`AccountTypeRuntime::open_live`] or loaded via
//! [`AccountTypeRuntime::load_state`]) for day-by-day live processing. Both dereference to
//! [`AccountCore`] for read-only getters (`start_date()`, `positions()`, `transactions()`, ...) and
//! shared runtime queries (`position`, `rules`, `resolved_on`, `evaluate`, `schedule`,
//! `take_postings`); every runtime method checks account ownership by product name and runtime id.
//! Fallible operations — including [`valuation_difference`] on arithmetic overflow — return the
//! crate-owned [`Error`] enum (with [`PendingStaleReason`] for stale [`Pending`] day-ends), so
//! callers can match retryable or structured failures such as [`Error::StalePending`],
//! [`Error::UntakenPostings`], [`Error::OutsideBackValueWindow`] and [`Error::Arithmetic`] without
//! parsing strings.
#![warn(missing_docs)]
// Quality gates for library code (CI denies warnings): clippy's whole `pedantic` and `nursery`
// groups. Complexity limits are in clippy.toml; functions above them today carry an `#[expect]`
// with a reason, so the baseline can only shrink. Test code may be long and branchy.
#![warn(clippy::pedantic, clippy::nursery)]
// Visibility convention: items inside private modules are `pub`, and the public API is exactly
// what this file re-exports. Clippy's `redundant_pub_crate` enforces it; rustc's
// `unreachable_pub` enforces the opposite convention (`pub(crate)`), so it is switched off.
#![warn(clippy::redundant_pub_crate)]
#![allow(unreachable_pub)]
#![cfg_attr(
    test,
    allow(
        clippy::cognitive_complexity,
        clippy::too_many_lines,
        clippy::suboptimal_flops,
        clippy::many_single_char_names
    )
)]

#[doc = include_str!("../GUIDE.md")]
pub mod guide {}

#[doc = include_str!("../PRODUCTS.md")]
pub mod products {}

mod account;
mod calendars;
mod dates;
mod day_count;
mod diff;
mod error;
mod expressions;
mod extension;
mod forecast;
mod issued;
mod live;
mod model;
mod named;
mod namespaces;
mod plan;
mod rules;
mod runtime;
mod solver;
mod state;
mod strategies;
mod text;

pub use account::{AccountCore, ForecastAccount, LiveAccount, OpenParams, PropertyValue};
pub use business_calendar::{
    self, BusinessDayCalculation, BusinessDayCalculator, Calendar, CalendarError, CalendarIndex,
    EndType, Frequency, HORIZON_YEARS, HolidayDate, Occurrence, Schedule, WeekendMask, horizon,
};
pub use calendars::calendar_namespace;
pub use day_count::{DayCount, YearFraction, instalment_fraction};
pub use diff::{TransactionDifference, valuation_difference};
pub use error::{Error, PendingStaleReason};
pub use expressions::Expressions;
pub use extension::{
    Extension, ExtensionContext, ExtensionEvent, ExtensionSettings, ExtensionStates, NumberChange,
    StateMut,
};
pub use forecast::group_by_date;
pub use issued::IssuedPostings;
pub use live::{Pending, PostOutcome};
pub use model::{
    AccountType, Details, ExternalTransaction, InstalmentType, NamedFormula, Op, PostingHistory,
    RateTier, RateType, Rule, ScheduleType, ScheduledTransaction, Timing, Transaction,
    TransactionType, TriggeredTransaction,
};
pub use namespaces::per_account;
pub use plan::Period;
pub use rules::{
    AccountChange, AccountRule, DateValue, Resolved, RuleAction, RuleBody, RuleKind, Source,
};
pub use runtime::{AccountTypeRuntime, Applied, ChangeableAccount, RuntimeBuilder};
pub use solver::Solved;
pub use state::AccountState;
pub use strategies::{
    AccountTypeDefinition, Choices, Conditional, ExtensionOfType, Product, Setting,
};

/// Re-exported so applications need only this crate for registrations.
pub use safe_expr::{
    self, Arity, Date, Environment, MethodRegistry, Namespace, ObjectNamespace, Value, jiff,
};
