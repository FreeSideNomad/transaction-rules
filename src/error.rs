//! Crate-owned error type for product validation, account operations, live processing and solving.
use jiff::civil::Date;
use std::borrow::Cow;
use std::fmt;

/// Why [`AccountTypeRuntime::roll`](crate::AccountTypeRuntime::roll) refused a
/// [`Pending`](crate::Pending) day-end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PendingStaleReason {
    /// The pending day-end is for another day than the account's business date.
    BusinessDateMismatch(Date),
    /// The account's rules, dated dates or properties changed after the pending day-end was
    /// computed.
    TermsChanged,
    /// The product version or shape changed after the pending day-end was computed.
    ProductChanged,
    /// The account's positions or sequence changed after the pending day-end was computed.
    AccountChanged,
    /// The pending day-end's position counts or sequence delta do not match the account's product.
    ShapeMismatch,
}

/// Errors returned by product building, account opening, forecasting, live processing and solving.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Error {
    /// Compiling or evaluating a [`safe_expr`] formula failed.
    Formula(safe_expr::Error),
    /// The product configuration is invalid (duplicate names, unsupported adjustment, trigger
    /// cycle, kind conflict, reserved namespace, unknown product reference, or an instalment on a
    /// live account).
    InvalidProduct(String),
    /// Caller-supplied parameters, lookup names, dates, history or stored state values are
    /// invalid.
    InvalidParams(String),
    /// An account rule or rule change is invalid (bad period, overlap, unknown target, cycle,
    /// kind conflict, bad rate tiers, uncovered `accountRate` reader or invalid close).
    InvalidRule(String),
    /// The account or saved state does not match this runtime, product, version or shape, or must
    /// be reopened before use.
    AccountMismatch(String),
    /// A [`Pending`](crate::Pending) day-end is stale and cannot be rolled; recompute it with
    /// [`AccountTypeRuntime::pending`](crate::AccountTypeRuntime::pending).
    StalePending {
        /// The account's business date that failed to roll.
        business_date: Date,
        /// Why the pending day-end was refused.
        reason: PendingStaleReason,
    },
    /// Earlier postings must be removed with
    /// [`AccountTypeRuntime::take_postings`](crate::AccountTypeRuntime::take_postings) first.
    UntakenPostings,
    /// A back-valued posting or change falls before the earliest allowed back-valuation date.
    OutsideBackValueWindow {
        /// The requested value date.
        value_date: Date,
        /// The earliest value date allowed (the later of `start_date` and
        /// `business_date - max_back_value_days`).
        earliest: Date,
    },
    /// Instalment payment solving failed.
    UnsolvablePayment(String),
    /// Checked decimal, sequence or calendar arithmetic overflowed.
    Arithmetic(String),
}

impl Error {
    /// Human-readable error message, matching [`fmt::Display`].
    #[must_use]
    pub fn message(&self) -> Cow<'_, str> {
        match self {
            Self::Formula(e) => Cow::Borrowed(e.message()),
            Self::InvalidProduct(msg)
            | Self::InvalidParams(msg)
            | Self::InvalidRule(msg)
            | Self::AccountMismatch(msg)
            | Self::UnsolvablePayment(msg)
            | Self::Arithmetic(msg) => Cow::Borrowed(msg.as_str()),
            Self::UntakenPostings => Cow::Borrowed("take the postings of earlier calls first"),
            Self::StalePending { .. } | Self::OutsideBackValueWindow { .. } => {
                Cow::Owned(self.to_string())
            }
        }
    }

    pub(crate) fn into_safe_expr(self) -> safe_expr::Error {
        match self {
            Self::Formula(e) => e,
            other => safe_expr::Error::new(other.to_string()),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Formula(e) => fmt::Display::fmt(e, f),
            Self::InvalidProduct(msg)
            | Self::InvalidParams(msg)
            | Self::InvalidRule(msg)
            | Self::AccountMismatch(msg)
            | Self::UnsolvablePayment(msg)
            | Self::Arithmetic(msg) => f.write_str(msg),
            Self::StalePending {
                business_date,
                reason,
            } => match reason {
                PendingStaleReason::BusinessDateMismatch(pending_day) => {
                    write!(
                        f,
                        "the pending day-end is for {pending_day}, the business date is {business_date}"
                    )
                }
                PendingStaleReason::TermsChanged => {
                    write!(
                        f,
                        "the pending day-end for {business_date} was computed under other account rules"
                    )
                }
                PendingStaleReason::ProductChanged => {
                    write!(
                        f,
                        "the pending day-end for {business_date} was computed under another product version"
                    )
                }
                PendingStaleReason::AccountChanged => {
                    write!(
                        f,
                        "the pending day-end for {business_date} is stale: the account changed after it was computed"
                    )
                }
                PendingStaleReason::ShapeMismatch => {
                    write!(
                        f,
                        "the pending day-end for {business_date} doesn't match the account's product"
                    )
                }
            },
            Self::UntakenPostings => f.write_str("take the postings of earlier calls first"),
            Self::OutsideBackValueWindow {
                value_date,
                earliest,
            } => write!(
                f,
                "value date {value_date} is before the earliest back-valuation date {earliest}"
            ),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Formula(e) => Some(e),
            _ => None,
        }
    }
}

impl From<safe_expr::Error> for Error {
    fn from(e: safe_expr::Error) -> Self {
        Self::Formula(e)
    }
}

/// A schedule's calendar error as an [`Error`]: a missing calendar is a parameter error, a date
/// that cannot be adjusted is an arithmetic error.
pub fn schedule_error(e: business_calendar::CalendarError) -> Error {
    match e {
        business_calendar::CalendarError::MissingCalendar(_) => Error::InvalidParams(e.to_string()),
        e => Error::Arithmetic(format!("cannot adjust a schedule date: {e}")),
    }
}
