//! Interest periods: how much of a year lies between two dates, by a day-count convention or by
//! instalment periods.
use crate::Error;
use jiff::civil::Date;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use safe_expr::{Arity, Environment, Type, Value};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// The denominator of an exact Act/Act fraction: common years and leap years divide it.
const COMMON_TIMES_LEAP: i64 = 365 * 366;

/// How days are counted when interest is charged for part of a year.
///
/// Every convention here is *additive*: the fraction from `a` to `c` is the fraction from `a` to
/// `b` plus the one from `b` to `c`, whatever the dates. Interest accrued day by day therefore adds
/// up to the interest for the whole period. US 30/360 is left out because it is not additive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum DayCount {
    /// Actual days over 360.
    #[serde(rename = "ACT/360")]
    Actual360,
    /// Actual days over 365, in leap years too.
    #[serde(rename = "ACT/365F")]
    Actual365Fixed,
    /// Actual days over the length of the calendar year each day *starts* in: the night of
    /// 31 December belongs to the old year.
    #[serde(rename = "ACT/ACT ISDA")]
    ActualActualIsda,
    /// Actual days over the length of the calendar year each day *ends* in: the night of
    /// 31 December belongs to the new year. Apache Fineract counts this way by default.
    #[serde(rename = "ACT/ACT DAY-END")]
    ActualActualDayEnd,
    /// Twelve months of 30 days, with day 31 counted as day 30. February is not extended: from
    /// 31 January to 28 February is 28 days.
    #[serde(rename = "30E/360")]
    ThirtyE360,
    /// Twelve months of 30 days, with day 31 *not* counted as day 30. The last day of a month makes
    /// the month up to 30: the 28th counts 3 days, the 29th 2, the 30th 1 and the 31st none. From
    /// 31 January to 28 February is 27 days.
    #[serde(rename = "30/360 CALENDAR-MONTH")]
    Thirty360CalendarMonth,
}

/// An exact part of a year, from [`DayCount::year_fraction`] or [`instalment_fraction`].
///
/// Equality compares the two numbers, not the value: 30/360 is not equal to 1/12.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct YearFraction {
    /// The days, scaled to the denominator.
    pub numerator: i64,
    /// The length of the year, scaled so that the fraction is exact. Always positive.
    pub denominator: i64,
}

impl YearFraction {
    /// The fraction as formulas see it, to 28 digits. Interest that is exactly half a cent can
    /// then fall just beside it: see [`DayCount::year_fraction`].
    fn to_decimal(self) -> Decimal {
        Decimal::from(self.numerator) / Decimal::from(self.denominator)
    }
}

/// Register the formula functions `year_fraction` and `instalment_fraction`.
pub fn register_functions<C: 'static>(env: &mut Environment<C>) {
    env.typed_function(
        "year_fraction",
        Arity::Exact(3),
        Type::Number,
        |args| match args {
            [Value::Str(convention), Value::Date(from), Value::Date(to)] => {
                let convention: DayCount = convention.parse().map_err(Error::into_safe_expr)?;
                Ok(Value::Num(
                    convention.year_fraction(*from, *to).to_decimal(),
                ))
            }
            _ => Err(wrong_types(
                "year_fraction(convention, from, to) takes a string, a date and a date",
                args,
            )),
        },
    );
    env.typed_function(
        "instalment_fraction",
        Arity::Exact(4),
        Type::Number,
        |args| match args {
            [
                Value::Date(from),
                Value::Date(to),
                Value::Date(start),
                Value::Num(months),
            ] => {
                let whole = months.is_integer().then(|| months.to_i16()).flatten();
                let months = whole.filter(|m| *m >= 1).ok_or_else(|| {
                    safe_expr::Error::new(format!(
                        "instalment_fraction: months must be a whole number from 1 to {}, got {months}",
                        i16::MAX
                    ))
                })?;
                instalment_fraction(*from, *to, *start, months)
                    .map(|f| Value::Num(f.to_decimal()))
                    .map_err(Error::into_safe_expr)
            }
            _ => Err(wrong_types(
                "instalment_fraction(from, to, start_date, months) takes a date, a date, a date and a number",
                args,
            )),
        },
    );
}

fn wrong_types(takes: &str, args: &[Value]) -> safe_expr::Error {
    let got: Vec<_> = args.iter().map(Value::type_name).collect();
    safe_expr::Error::new(format!("{takes}, got {}", got.join(", ")))
}

impl DayCount {
    /// Every convention.
    pub const ALL: [Self; 6] = [
        Self::Actual360,
        Self::Actual365Fixed,
        Self::ActualActualIsda,
        Self::ActualActualDayEnd,
        Self::ThirtyE360,
        Self::Thirty360CalendarMonth,
    ];

    /// The code used in formulas and in saved declarations, e.g. `30E/360`.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Actual360 => "ACT/360",
            Self::Actual365Fixed => "ACT/365F",
            Self::ActualActualIsda => "ACT/ACT ISDA",
            Self::ActualActualDayEnd => "ACT/ACT DAY-END",
            Self::ThirtyE360 => "30E/360",
            Self::Thirty360CalendarMonth => "30/360 CALENDAR-MONTH",
        }
    }

    /// The exact part of a year from one date to another; negative if `to` is earlier.
    ///
    /// Multiply by the numerator before dividing by the denominator, so that the only rounding is
    /// that of the final division. The formula function `year_fraction` divides first: 1/12 is
    /// rounded to 28 digits, and an exact half cent can then fall just beside it. Round its interest with
    /// `round(round(..., 12), 2, 'half_up')`.
    #[must_use]
    pub fn year_fraction(self, from: Date, to: Date) -> YearFraction {
        let (numerator, denominator) = match self {
            Self::Actual360 => (actual_days(from, to), 360),
            Self::Actual365Fixed => (actual_days(from, to), 365),
            Self::ActualActualIsda => (
                years_since_zero(to) - years_since_zero(from),
                COMMON_TIMES_LEAP,
            ),
            Self::ActualActualDayEnd => (
                years_since_zero_by_day_end(to) - years_since_zero_by_day_end(from),
                COMMON_TIMES_LEAP,
            ),
            Self::ThirtyE360 => (
                thirty_day_months(to, to.day().min(30))
                    - thirty_day_months(from, from.day().min(30)),
                360,
            ),
            Self::Thirty360CalendarMonth => (
                thirty_day_months(to, to.day()) - thirty_day_months(from, from.day()),
                360,
            ),
        };
        YearFraction {
            numerator,
            denominator,
        }
    }
}

impl fmt::Display for DayCount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl FromStr for DayCount {
    type Err = Error;

    /// Reads a [`code`](Self::code); any other text is [`Error::InvalidParams`].
    fn from_str(code: &str) -> Result<Self, Error> {
        Self::ALL
            .into_iter()
            .find(|d| d.code() == code)
            .ok_or_else(|| {
                let known = Self::ALL.map(|d| format!("'{d}'")).join(", ");
                Error::InvalidParams(format!("unknown day count '{code}'; use one of {known}"))
            })
    }
}

/// The exact part of a year from one date to another, by Apache Fineract's 30/360.
///
/// Every instalment period counts as 30 days a month of a 360-day year, spread evenly over the
/// period's actual days.
///
/// Periods run from `start` in steps of `months`: each begins on the day of `start`, or on the last
/// day of a shorter month. They run backwards from `start` in the same way, so `from` and `to` may
/// be before it. With monthly periods from 31 January 2024, a night in the period to 29 February is
/// worth 30/29 of a day, and one in the period to 31 March 30/31.
///
/// In formulas the fraction has at most 28 digits: round interest as
/// [`DayCount::year_fraction`] says.
///
/// The result is additive, as for [`DayCount`], and negative if `to` is earlier than `from`. It is
/// in lowest terms: a whole month is 1/12.
///
/// # Errors
/// [`Error::InvalidParams`] if `months` is below 1.
pub fn instalment_fraction(
    from: Date,
    to: Date,
    start: Date,
    months: i16,
) -> Result<YearFraction, Error> {
    if months < 1 {
        return Err(Error::InvalidParams(format!(
            "an instalment period must be at least 1 month, not {months}"
        )));
    }
    // A period has under 1,000,000 days (`months` is an i16) and dates are under 240,000 months
    // apart, so these products stay below 10^18.
    let (from_months, from_length) = instalment_months(from, start, i64::from(months));
    let (to_months, to_length) = instalment_months(to, start, i64::from(months));
    let numerator = to_months * from_length - from_months * to_length;
    let denominator = 12 * from_length * to_length;
    let divisor = greatest_common_divisor(denominator, numerator.abs());
    Ok(YearFraction {
        numerator: numerator / divisor,
        denominator: denominator / divisor,
    })
}

/// The months from `start` to `date`, as a fraction over the length in days of the instalment
/// period `date` is in: `(numerator, length)`.
fn instalment_months(date: Date, start: Date, months: i64) -> (i64, i64) {
    let (month, first_month) = (month_number(date), month_number(start));
    let boundary = |period: i64| day_number(first_month + period * months, start.day());
    let day = day_number(month, date.day());
    // The last period to begin in or before the month of `date`, unless it begins after `date`.
    let mut period = (month - first_month).div_euclid(months);
    if boundary(period) > day {
        period -= 1;
    }
    let begins = boundary(period);
    let length = boundary(period + 1) - begins;
    (months * (period * length + day - begins), length)
}

/// The months from January of year 0 to the month of `date`.
fn month_number(date: Date) -> i64 {
    i64::from(date.year()) * 12 + i64::from(date.month()) - 1
}

/// Numbers the days consecutively. The day is `day` of a month given by its [`month_number`], or
/// the month's last day if it is shorter. A period can begin before or end after the range of
/// [`Date`], so this does not use one.
fn day_number(month: i64, day: i8) -> i64 {
    // Years from March end with February, so the days before a month need no leap-year case: March
    // to July have 153 days, and so do August to December.
    let first_of = |month: i64| {
        let (year, month) = ((month - 2).div_euclid(12), (month - 2).rem_euclid(12));
        365 * year + year.div_euclid(4) - year.div_euclid(100)
            + year.div_euclid(400)
            + (153 * month + 2) / 5
    };
    (first_of(month) + i64::from(day) - 1).min(first_of(month + 1) - 1)
}

const fn greatest_common_divisor(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn actual_days(from: Date, to: Date) -> i64 {
    i64::from((to - from).get_days())
}

/// One day of the year of `date`, over [`COMMON_TIMES_LEAP`].
fn day_weight(date: Date) -> i64 {
    COMMON_TIMES_LEAP / i64::from(date.days_in_year())
}

/// The start of `date` in years from the start of year 0.
fn years_since_zero(date: Date) -> i64 {
    i64::from(date.year()) * COMMON_TIMES_LEAP
        + (i64::from(date.day_of_year()) - 1) * day_weight(date)
}

/// As [`years_since_zero`], with each year starting on the 31 December before it.
fn years_since_zero_by_day_end(date: Date) -> i64 {
    let days = i64::from(date.day_of_year());
    if days == i64::from(date.days_in_year()) {
        (i64::from(date.year()) + 1) * COMMON_TIMES_LEAP
    } else {
        i64::from(date.year()) * COMMON_TIMES_LEAP + days * day_weight(date)
    }
}

/// A count of days in months of 30 days, with `date`'s day of month taken as `day`.
fn thirty_day_months(date: Date, day: i8) -> i64 {
    i64::from(date.year()) * 360 + i64::from(date.month()) * 30 + i64::from(day)
}
