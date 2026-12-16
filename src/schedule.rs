//! Materialised schedules, nominal recurrence primitives, and business-day adjustment.
use super::{BusinessDayAdjustment, EndType, Frequency};
use crate::error::Error;
use business_calendar::{BusinessDayCalculation, CalendarError, CalendarIndex};
use jiff::Span;
use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// How far ahead schedules without an end are materialised (`start_date + 50 years`).
pub const HORIZON_YEARS: u32 = 50;

/// `d` plus `n` days, if representable.
pub(crate) fn add_days(d: Date, n: i64) -> Option<Date> {
    d.checked_add(Span::new().try_days(n).ok()?).ok()
}

/// `d` plus a day offset (an index into per-day vectors), if representable.
pub(crate) fn add_offset(d: Date, off: usize) -> Option<Date> {
    add_days(d, i64::try_from(off).ok()?)
}

/// The day offset of `to` from `from` as a per-day vector index. A date before `from` maps to
/// `usize::MAX`, past the end of any vector.
pub(crate) fn offset_from(from: Date, to: Date) -> usize {
    usize::try_from(days_from(from, to)).unwrap_or(usize::MAX)
}

/// `d` plus `n` months (clamped to the month end), if representable.
pub(crate) fn add_months(d: Date, n: i64) -> Option<Date> {
    d.checked_add(Span::new().try_months(n).ok()?).ok()
}

/// Whole days from `from` to `to` (negative if `to` is earlier).
pub(crate) fn days_from(from: Date, to: Date) -> i64 {
    i64::from((to - from).get_days())
}

/// Whole calendar months from `a`'s month to `b`'s month.
fn months_between(a: Date, b: Date) -> i64 {
    (i64::from(b.year()) - i64::from(a.year())) * 12 + (i64::from(b.month()) - i64::from(a.month()))
}

/// The last day an account opened on `start` is processed: [`HORIZON_YEARS`] later.
pub(crate) fn horizon(start: Date) -> Option<Date> {
    add_months(start, 12 * i64::from(HORIZON_YEARS))
}

/// A schedule with concrete dates, built from a [`ScheduleType`](crate::ScheduleType) when an
/// account opens, or supplied in [`OpenParams::schedules`](crate::OpenParams::schedules).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    /// First nominal date (or month anchor for [`Frequency::MonthEnd`]).
    pub start_date: Date,
    /// How it ends.
    pub end_type: EndType,
    /// Unit of the interval.
    pub frequency: Frequency,
    /// Interval in days or months.
    pub interval: i64,
    /// Business-day adjustment convention.
    #[serde(default)]
    pub adjustment: BusinessDayAdjustment,
    /// Calendar names used when `adjustment != BusinessDayAdjustment::NoAdjustment`.
    /// Empty inherits account-level or runtime default calendars.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calendar_names: Vec<String>,
    /// Last nominal date (inclusive), for [`EndType::EndDate`].
    pub end_date: Option<Date>,
    /// Number of nominal occurrences, for [`EndType::EndRepeats`].
    #[serde(default)]
    pub number_of_repeats: i64,
    /// Extra value dates that are always due (unadjusted, unless also in `exclude_dates`).
    #[serde(default)]
    pub include_dates: Vec<Date>,
    /// Value dates that are never due (takes precedence over recurring and `include_dates`).
    #[serde(default)]
    pub exclude_dates: Vec<Date>,
}

impl Schedule {
    /// A schedule with no end date, repeats, calendars, include or exclude dates yet.
    pub fn new(start_date: Date, end_type: EndType, frequency: Frequency, interval: i64) -> Self {
        Schedule {
            start_date,
            end_type,
            frequency,
            interval,
            adjustment: BusinessDayAdjustment::NoAdjustment,
            calendar_names: Vec::new(),
            end_date: None,
            number_of_repeats: 0,
            include_dates: Vec::new(),
            exclude_dates: Vec::new(),
        }
    }

    /// Set the business-day adjustment convention.
    pub fn with_adjustment(mut self, adjustment: BusinessDayAdjustment) -> Self {
        self.adjustment = adjustment;
        self
    }

    /// Select a single calendar for business-day adjustment (replaces any prior selection).
    pub fn with_calendar(mut self, name: impl Into<String>) -> Self {
        self.calendar_names = vec![name.into()];
        self
    }

    /// Select calendars for joint business-day adjustment (replaces any prior selection).
    pub fn with_calendars<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.calendar_names = names.into_iter().map(Into::into).collect();
        self
    }

    /// Every day from the start, with no adjustment or include/exclude dates: due dates are
    /// computed directly instead of enumerated.
    fn is_simple_daily(&self) -> bool {
        self.frequency == Frequency::Daily
            && self.interval == 1
            && self.adjustment == BusinessDayAdjustment::NoAdjustment
            && self.include_dates.is_empty()
            && self.exclude_dates.is_empty()
    }

    /// The inclusive nominal end date, if the schedule uses [`EndType::EndDate`].
    fn end(&self) -> Option<Date> {
        match self.end_type {
            EndType::EndDate => self.end_date,
            _ => None,
        }
    }

    fn last_date(&self) -> Date {
        horizon(self.start_date).unwrap_or(Date::MAX)
    }

    fn missing_calendar_error(&self) -> Error {
        Error::InvalidParams(format!(
            "schedule uses {:?} adjustment but no calendar was provided",
            self.adjustment
        ))
    }

    pub(crate) fn arithmetic_error(&self, date: Date, err: &CalendarError) -> Error {
        Error::Arithmetic(format!(
            "cannot adjust {:?} occurrence on {date}: {err}",
            self.adjustment
        ))
    }

    // ---- nominal recurrence primitives -----------------------------------------

    /// First nominal occurrence: `start_date`, or `start_date.last_of_month()` for `MonthEnd`.
    pub(crate) fn first_nominal(&self) -> Date {
        match self.frequency {
            Frequency::MonthEnd => self.start_date.last_of_month(),
            _ => self.start_date,
        }
    }

    /// Nominal occurrence at zero-based index `index`, or `None` if unrepresentable or out of range.
    pub(crate) fn nominal_at(&self, index: i64) -> Option<Date> {
        if index < 0 {
            return None;
        }
        if index == 0 {
            return Some(self.first_nominal());
        }
        if self.interval < 1 {
            return None;
        }
        let delta = self.interval.checked_mul(index)?;
        match self.frequency {
            Frequency::Daily => add_days(self.start_date, delta),
            // Always offset from the original anchor so month-end clamping never drifts.
            Frequency::Monthly => add_months(self.start_date, delta),
            Frequency::MonthEnd => add_months(self.start_date.first_of_month(), delta)
                .map(business_calendar::Date::last_of_month),
        }
    }

    /// Zero-based index of `d` in the nominal sequence, ignoring end bounds and exceptions.
    #[inline]
    pub(crate) fn nominal_index(&self, d: Date) -> Option<i64> {
        match self.frequency {
            Frequency::Daily => {
                if d < self.start_date {
                    return None;
                }
                if self.interval < 1 {
                    return (d == self.start_date).then_some(0);
                }
                if self.interval == 1 {
                    return Some(if self.end_type == EndType::EndRepeats {
                        days_from(self.start_date, d)
                    } else {
                        0
                    });
                }
                let k = days_from(self.start_date, d);
                (k % self.interval == 0).then_some(k / self.interval)
            }
            Frequency::Monthly => {
                if d < self.start_date {
                    return None;
                }
                if self.interval < 1 {
                    return (d == self.start_date).then_some(0);
                }
                if d.day() != self.start_date.day().min(d.days_in_month()) {
                    return None;
                }
                let m = months_between(self.start_date, d);
                (m % self.interval == 0).then_some(m / self.interval)
            }
            Frequency::MonthEnd => {
                if d.day() != d.days_in_month() {
                    return None;
                }
                let first = self.start_date.last_of_month();
                if d < first {
                    return None;
                }
                if self.interval < 1 {
                    return (d == first).then_some(0);
                }
                let m = months_between(first, d);
                (m % self.interval == 0).then_some(m / self.interval)
            }
        }
    }

    /// Whether `d` is an eligible nominal occurrence, respecting `EndDate`, `EndRepeats`, and `limit`.
    #[inline]
    pub(crate) fn nominal_is_due(&self, d: Date, limit: Option<Date>) -> bool {
        let Some(n) = self.nominal_index(d) else {
            return false;
        };
        self.end().is_none_or(|e| d <= e)
            && limit.is_none_or(|l| d <= l)
            && (self.end_type != EndType::EndRepeats || n < self.number_of_repeats)
    }

    /// Earliest nominal occurrence `>= lower` (index, date), ignoring end bounds and repeats.
    pub(crate) fn first_nominal_on_or_after(&self, lower: Date) -> Option<(i64, Date)> {
        let first = self.first_nominal();
        if lower <= first {
            return Some((0, first));
        }
        if self.interval < 1 {
            return None;
        }
        match self.frequency {
            Frequency::Daily => {
                let diff = days_from(self.start_date, lower);
                let q = diff / self.interval;
                let k = if diff % self.interval == 0 { q } else { q + 1 };
                self.nominal_at(k).map(|d| (k, d))
            }
            Frequency::Monthly => {
                let m = months_between(self.start_date, lower);
                let mut k = m / self.interval;
                let candidate = self.nominal_at(k)?;
                if candidate < lower {
                    k = k.checked_add(1)?;
                    let next = self.nominal_at(k)?;
                    Some((k, next))
                } else {
                    Some((k, candidate))
                }
            }
            Frequency::MonthEnd => {
                let m = months_between(first, lower);
                let q = m / self.interval;
                let k = if m % self.interval == 0 { q } else { q + 1 };
                self.nominal_at(k).map(|d| (k, d))
            }
        }
    }

    /// Whether any eligible nominal occurrence lies in `lower..=upper` (and `<= limit`).
    pub(crate) fn has_nominal_in(&self, lower: Date, upper: Date, limit: Option<Date>) -> bool {
        if lower > upper {
            return false;
        }
        let mut eff_upper = upper;
        if let Some(e) = self.end() {
            eff_upper = eff_upper.min(e);
        }
        if let Some(l) = limit {
            eff_upper = eff_upper.min(l);
        }
        if lower > eff_upper {
            return false;
        }
        let Some((k, candidate)) = self.first_nominal_on_or_after(lower) else {
            return false;
        };
        candidate <= eff_upper
            && (self.end_type != EndType::EndRepeats || k < self.number_of_repeats)
    }

    // ---- public and engine due queries -----------------------------------------

    fn recurring_due_in(
        &self,
        date: Date,
        calendar: Option<&CalendarIndex>,
        nominal_limit: Option<Date>,
    ) -> Result<bool, Error> {
        if self.adjustment == BusinessDayAdjustment::NoAdjustment {
            return Ok(self.nominal_is_due(date, nominal_limit));
        }
        let cal = calendar.ok_or_else(|| self.missing_calendar_error())?;
        let calc: BusinessDayCalculation = self.adjustment.into();
        if !cal.is_business_day(date) {
            // Detect impossible calendar adjustment if `date` itself is an eligible nominal date.
            if self.nominal_is_due(date, nominal_limit) {
                cal.try_get_calculated_business_day(date, calc)
                    .map_err(|e| self.arithmetic_error(date, &e))?;
            }
            return Ok(false);
        }
        let Some(range) = cal.nominal_range(date, calc) else {
            return Ok(false);
        };
        Ok(self.has_nominal_in(*range.start(), *range.end(), nominal_limit))
    }

    /// Whether `date` is a recurring due date (excluding explicit `include_dates`, honouring
    /// `exclude_dates`) originating from an eligible nominal occurrence `<= nominal_limit`.
    pub(crate) fn recurring_due_with_nominal_limit(
        &self,
        date: Date,
        calendar: Option<&CalendarIndex>,
        nominal_limit: Date,
    ) -> Result<bool, Error> {
        let recurring = self.recurring_due_in(date, calendar, Some(nominal_limit))?;
        Ok(recurring && !self.exclude_dates.contains(&date))
    }

    /// Whether `date` is a due date, horizon-free, using `calendar` when adjusted.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidParams`] if `adjustment != BusinessDayAdjustment::NoAdjustment` and
    /// `calendar` is `None`, or [`Error::Arithmetic`] if business-day adjustment fails on a
    /// representable boundary or fully closed month.
    #[inline]
    pub fn is_due_on_with(
        &self,
        date: Date,
        calendar: Option<&CalendarIndex>,
    ) -> Result<bool, Error> {
        if self.adjustment == BusinessDayAdjustment::NoAdjustment {
            if self.exclude_dates.contains(&date) {
                return Ok(false);
            }
            if self.include_dates.contains(&date) {
                return Ok(true);
            }
            return Ok(self.nominal_is_due(date, None));
        }
        self.is_due_on_adjusted(date, calendar)
    }

    #[inline(never)]
    fn is_due_on_adjusted(
        &self,
        date: Date,
        calendar: Option<&CalendarIndex>,
    ) -> Result<bool, Error> {
        let recurring = self.recurring_due_in(date, calendar, None)?;
        if self.exclude_dates.contains(&date) {
            return Ok(false);
        }
        if self.include_dates.contains(&date) {
            return Ok(true);
        }
        Ok(recurring)
    }

    /// Whether `date` is a due date under forecast horizon rules, using `calendar` when adjusted.
    ///
    /// Applies the schedule's 50-year nominal horizon (`start_date + 50 years`) before adjustment,
    /// except for unadjusted simple daily schedules (`interval == 1`, no exceptions, not
    /// `EndRepeats`). Explicit `include_dates` remain independent of the recurrence horizon.
    ///
    /// # Errors
    ///
    /// As [`is_due_on_with`](Self::is_due_on_with).
    #[inline]
    pub fn is_due_with(&self, date: Date, calendar: Option<&CalendarIndex>) -> Result<bool, Error> {
        if self.adjustment == BusinessDayAdjustment::NoAdjustment {
            if self.exclude_dates.contains(&date) {
                return Ok(false);
            }
            if self.include_dates.contains(&date) {
                return Ok(true);
            }
            let limit = if self.is_simple_daily() && self.end_type != EndType::EndRepeats {
                None
            } else {
                Some(self.last_date())
            };
            return Ok(self.nominal_is_due(date, limit));
        }
        let recurring = self.recurring_due_in(date, calendar, Some(self.last_date()))?;
        if self.exclude_dates.contains(&date) {
            return Ok(false);
        }
        if self.include_dates.contains(&date) {
            return Ok(true);
        }
        Ok(recurring)
    }

    /// All due value dates up to `to` (inclusive), using `calendar` when adjusted.
    ///
    /// Emits distinct recurring value dates in ascending order, then distinct explicit inclusions
    /// `<= to` in insertion order, minus `exclude_dates`.
    ///
    /// # Errors
    ///
    /// As [`is_due_on_with`](Self::is_due_on_with).
    #[expect(
        clippy::cognitive_complexity,
        reason = "baseline when the complexity limits were set in 0.3.2; split it up to remove this"
    )]
    pub fn get_all_dates_with(
        &self,
        to: Date,
        calendar: Option<&CalendarIndex>,
    ) -> Result<Vec<Date>, Error> {
        if self.adjustment == BusinessDayAdjustment::NoAdjustment {
            let mut dates = Vec::new();
            let eff_upper = self.end().map_or(to, |e| e.min(to));
            if let Some((mut k, mut d)) = self.first_nominal_on_or_after(self.first_nominal()) {
                while d <= eff_upper
                    && (self.end_type != EndType::EndRepeats || k < self.number_of_repeats)
                {
                    dates.push(d);
                    if self.interval < 1 {
                        break;
                    }
                    k += 1;
                    match self.nominal_at(k) {
                        Some(next) => d = next,
                        None => break,
                    }
                }
            }
            for &inc in &self.include_dates {
                if inc <= to && !dates.contains(&inc) {
                    dates.push(inc);
                }
            }
            if !self.exclude_dates.is_empty() {
                dates.retain(|d| !self.exclude_dates.contains(d));
            }
            return Ok(dates);
        }

        let cal = calendar.ok_or_else(|| self.missing_calendar_error())?;
        let calc: BusinessDayCalculation = self.adjustment.into();
        let mut raw_limit = match self.adjustment {
            BusinessDayAdjustment::NoAdjustment | BusinessDayAdjustment::NextWorkingDay => to,
            BusinessDayAdjustment::PreviousWorkingDay
            | BusinessDayAdjustment::ClosestWorkingDay => match cal.next_after(to) {
                Some(n) => n.yesterday().unwrap_or(Date::MAX),
                None => Date::MAX,
            },
            BusinessDayAdjustment::NextWorkingDayThisMonthOrPrevious => {
                let strict_bound = match cal.next_after(to) {
                    Some(n) => n.yesterday().unwrap_or(Date::MAX),
                    None => Date::MAX,
                };
                strict_bound.min(to.last_of_month())
            }
        };
        if let Some(e) = self.end() {
            raw_limit = raw_limit.min(e);
        }

        let mut dates = Vec::new();
        let mut seen = HashSet::new();
        let mut k = 0i64;
        let mut u = self.first_nominal();
        while u <= raw_limit && (self.end_type != EndType::EndRepeats || k < self.number_of_repeats)
        {
            let adj = cal
                .try_get_calculated_business_day(u, calc)
                .map_err(|e| self.arithmetic_error(u, &e))?;
            if adj <= to && seen.insert(adj) {
                dates.push(adj);
            }
            if self.interval < 1 {
                break;
            }
            k += 1;
            match self.nominal_at(k) {
                Some(next) => u = next,
                None => break,
            }
        }
        for &inc in &self.include_dates {
            if inc <= to && seen.insert(inc) {
                dates.push(inc);
            }
        }
        if !self.exclude_dates.is_empty() {
            dates.retain(|d| !self.exclude_dates.contains(d));
        }
        Ok(dates)
    }

    /// Whether `date` is a due date, horizon-free (fails for adjusted schedules without a calendar).
    pub fn is_due_on(&self, date: Date) -> Result<bool, Error> {
        self.is_due_on_with(date, None)
    }

    /// Whether `date` is a due date under forecast horizon rules (fails for adjusted schedules
    /// without a calendar).
    pub fn is_due(&self, date: Date) -> Result<bool, Error> {
        self.is_due_with(date, None)
    }

    /// All due dates up to `to` (fails for adjusted schedules without a calendar).
    pub fn get_all_dates(&self, to: Date) -> Result<Vec<Date>, Error> {
        self.get_all_dates_with(to, None)
    }

    /// Due flags by day offset from `origin`, for `days` days, matching [`is_due_with`](Self::is_due_with).
    #[expect(
        clippy::cognitive_complexity,
        clippy::too_many_lines,
        reason = "baseline when the complexity limits were set in 0.3.2; split it up to remove this"
    )]
    pub(crate) fn due_flags_with(
        &self,
        origin: Date,
        days: usize,
        calendar: Option<&CalendarIndex>,
    ) -> Result<Vec<bool>, Error> {
        let mut flags = vec![false; days];
        if days == 0 {
            if self.adjustment.requires_calendar() && calendar.is_none() {
                return Err(self.missing_calendar_error());
            }
            return Ok(flags);
        }
        let window_end = add_offset(origin, days - 1).unwrap_or(Date::MAX);

        if self.adjustment == BusinessDayAdjustment::NoAdjustment {
            if self.is_simple_daily() && self.end_type != EndType::EndRepeats {
                let end = self.end().unwrap_or(window_end).min(window_end);
                let mut d = self.start_date.max(origin);
                while d <= end {
                    let off = offset_from(origin, d);
                    if let Some(f) = flags.get_mut(off) {
                        *f = true;
                    }
                    match d.tomorrow() {
                        Ok(next) => d = next,
                        Err(_) => break,
                    }
                }
                return Ok(flags);
            }

            let mut eff_upper = window_end.min(self.last_date());
            if let Some(e) = self.end() {
                eff_upper = eff_upper.min(e);
            }
            if let Some((mut k, mut d)) = self.first_nominal_on_or_after(origin) {
                while d <= eff_upper
                    && (self.end_type != EndType::EndRepeats || k < self.number_of_repeats)
                {
                    if let Ok(off) = usize::try_from(days_from(origin, d)) {
                        if let Some(f) = flags.get_mut(off) {
                            *f = true;
                        }
                    }
                    if self.interval < 1 {
                        break;
                    }
                    k += 1;
                    match self.nominal_at(k) {
                        Some(next) => d = next,
                        None => break,
                    }
                }
            }
        } else {
            let cal = calendar.ok_or_else(|| self.missing_calendar_error())?;
            let calc: BusinessDayCalculation = self.adjustment.into();
            let raw_lower = match self.adjustment {
                BusinessDayAdjustment::NoAdjustment | BusinessDayAdjustment::PreviousWorkingDay => {
                    origin
                }
                BusinessDayAdjustment::NextWorkingDay
                | BusinessDayAdjustment::ClosestWorkingDay => match cal.previous_before(origin) {
                    Some(p) => p.tomorrow().unwrap_or(Date::MIN),
                    None => Date::MIN,
                },
                BusinessDayAdjustment::NextWorkingDayThisMonthOrPrevious => origin.first_of_month(),
            };
            let mut raw_upper = match self.adjustment {
                BusinessDayAdjustment::NoAdjustment | BusinessDayAdjustment::NextWorkingDay => {
                    window_end
                }
                BusinessDayAdjustment::PreviousWorkingDay
                | BusinessDayAdjustment::ClosestWorkingDay => match cal.next_after(window_end) {
                    Some(n) => n.yesterday().unwrap_or(Date::MAX),
                    None => Date::MAX,
                },
                BusinessDayAdjustment::NextWorkingDayThisMonthOrPrevious => {
                    let strict_bound = match cal.next_after(window_end) {
                        Some(n) => n.yesterday().unwrap_or(Date::MAX),
                        None => Date::MAX,
                    };
                    strict_bound.min(window_end.last_of_month())
                }
            };
            raw_upper = raw_upper.min(self.last_date());
            if let Some(e) = self.end() {
                raw_upper = raw_upper.min(e);
            }

            if let Some((mut k, mut u)) = self.first_nominal_on_or_after(raw_lower) {
                while u <= raw_upper
                    && (self.end_type != EndType::EndRepeats || k < self.number_of_repeats)
                {
                    let adj = cal
                        .try_get_calculated_business_day(u, calc)
                        .map_err(|e| self.arithmetic_error(u, &e))?;
                    if let Ok(off) = usize::try_from(days_from(origin, adj)) {
                        if let Some(f) = flags.get_mut(off) {
                            *f = true;
                        }
                    }
                    if self.interval < 1 {
                        break;
                    }
                    k += 1;
                    match self.nominal_at(k) {
                        Some(next) => u = next,
                        None => break,
                    }
                }
            }
        }

        for &inc in &self.include_dates {
            if let Ok(off) = usize::try_from(days_from(origin, inc)) {
                if let Some(f) = flags.get_mut(off) {
                    *f = true;
                }
            }
        }
        for &exc in &self.exclude_dates {
            if let Ok(off) = usize::try_from(days_from(origin, exc)) {
                if let Some(f) = flags.get_mut(off) {
                    *f = false;
                }
            }
        }
        Ok(flags)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use business_calendar::{Calendar, WeekendMask};
    use jiff::civil::Weekday;
    use proptest::prelude::*;
    use std::collections::BTreeSet;

    fn d(y: i16, m: i8, day: i8) -> Date {
        Date::new(y, m, day).unwrap()
    }

    /// Simple unoptimised reference enumerator over nominal occurrences `k = 0..` used to
    /// independently verify `is_due_on_with`, `is_due_with`, `get_all_dates_with`, and `due_flags_with`.
    fn reference_dates(
        s: &Schedule,
        to: Date,
        cal: Option<&CalendarIndex>,
        nominal_limit: Option<Date>,
    ) -> Result<Vec<Date>, Error> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut k = 0i64;
        while let Some(u) = s.nominal_at(k) {
            if s.end_type == EndType::EndRepeats && k >= s.number_of_repeats {
                break;
            }
            if s.end().is_some_and(|e| u > e) {
                break;
            }
            if nominal_limit.is_some_and(|l| u > l) {
                break;
            }
            // Conservative nominal stop well past `to` for backward adjustments.
            if days_from(to, u) > 366 {
                break;
            }
            let adj = if s.adjustment == BusinessDayAdjustment::NoAdjustment {
                u
            } else {
                let cal = cal.ok_or_else(|| s.missing_calendar_error())?;
                cal.try_get_calculated_business_day(u, s.adjustment.into())
                    .map_err(|e| s.arithmetic_error(u, &e))?
            };
            if adj <= to && seen.insert(adj) {
                out.push(adj);
            }
            if s.interval < 1 {
                break;
            }
            k += 1;
        }
        for &inc in &s.include_dates {
            if inc <= to && seen.insert(inc) {
                out.push(inc);
            }
        }
        out.retain(|dt| !s.exclude_dates.contains(dt));
        Ok(out)
    }

    proptest! {
        #[test]
        fn prop_schedule_equivalence_with_reference(
            start_off in 0i64..60,
            freq_idx in 0usize..3,
            end_idx in 0usize..3,
            interval in -1i64..=15,
            adj_idx in 0usize..5,
            end_off in 0i64..180,
            repeats in -1i64..=20,
            weekend_bits in 0u8..127,
            holiday_offs in prop::collection::vec(0i64..220, 0..25),
            inc_offs in prop::collection::vec(0i64..220, 0..6),
            exc_offs in prop::collection::vec(0i64..220, 0..6),
        ) {
            let base = d(2027, 1, 1);
            let start = add_days(base, start_off).unwrap();
            let freq = [Frequency::Daily, Frequency::Monthly, Frequency::MonthEnd][freq_idx];
            let end_type = [EndType::NoEnd, EndType::EndDate, EndType::EndRepeats][end_idx];
            let adj = [
                BusinessDayAdjustment::NoAdjustment,
                BusinessDayAdjustment::NextWorkingDay,
                BusinessDayAdjustment::PreviousWorkingDay,
                BusinessDayAdjustment::ClosestWorkingDay,
                BusinessDayAdjustment::NextWorkingDayThisMonthOrPrevious,
            ][adj_idx];

            let mut cal = Calendar::new("PROP", false)
                .with_weekends(WeekendMask::from_bits(weekend_bits).unwrap());
            for h in holiday_offs {
                cal.add("H", add_days(base, h).unwrap());
            }
            let cal_idx = cal.to_index();

            let mut s = Schedule::new(start, end_type, freq, interval).with_adjustment(adj);
            s.end_date = Some(add_days(base, end_off).unwrap());
            s.number_of_repeats = repeats;
            s.include_dates = inc_offs.iter().map(|&o| add_days(base, o).unwrap()).collect();
            s.exclude_dates = exc_offs.iter().map(|&o| add_days(base, o).unwrap()).collect();

            let to = add_days(base, 200).unwrap();
            let cal_opt = adj.requires_calendar().then_some(&cal_idx);

            let ref_res = reference_dates(&s, to, cal_opt, None);
            let got_res = s.get_all_dates_with(to, cal_opt);

            match (ref_res, got_res) {
                (Ok(ref_dates), Ok(got_dates)) => {
                    prop_assert_eq!(&got_dates, &ref_dates);
                    let set: BTreeSet<Date> = got_dates.into_iter().collect();
                    let flags = s.due_flags_with(base, 201, cal_opt).unwrap();
                    for off in 0..=200i64 {
                        let cur = add_days(base, off).unwrap();
                        let due_on = s.is_due_on_with(cur, cal_opt).unwrap();
                        let due_fc = s.is_due_with(cur, cal_opt).unwrap();
                        prop_assert_eq!(due_on, set.contains(&cur), "is_due_on_with mismatch on {}", cur);
                        prop_assert_eq!(due_fc, flags[usize::try_from(off).unwrap()], "due_flags_with mismatch on {}", cur);
                        prop_assert_eq!(due_fc, due_on, "within 200 days horizon agrees with live");
                    }
                }
                (Err(_), Err(_)) => {}
                (r, g) => prop_assert!(false, "error mismatch: ref={r:?}, got={g:?}"),
            }
        }
    }

    #[test]
    fn simple_daily_with_horizon_and_include_dates() {
        let mut s = Schedule::new(d(2020, 1, 1), EndType::NoEnd, Frequency::Daily, 2)
            .with_adjustment(BusinessDayAdjustment::NoAdjustment);
        let inc = d(2072, 6, 15);
        s.include_dates.push(inc);

        let origin = d(2025, 1, 1);
        let days = offset_from(origin, d(2075, 1, 1)) + 1;
        let flags = s.due_flags_with(origin, days, None).unwrap();
        let off = offset_from(origin, inc);
        assert!(flags[off]);
        assert!(s.is_due_with(inc, None).unwrap());
        // Nominal date after schedule's 50-year horizon (2070-01-01) is not due in forecast.
        assert!(!flags[offset_from(origin, d(2070, 1, 3))]);
        assert!(!s.is_due_with(d(2070, 1, 3), None).unwrap());

        let _ = Weekday::Monday;
    }

    #[test]
    fn due_flags_zero_days_and_nominal_at_bounds() {
        let cal = Calendar::new("W", false).to_index();
        let s = Schedule::new(d(2026, 1, 15), EndType::NoEnd, Frequency::Monthly, 1)
            .with_adjustment(BusinessDayAdjustment::NextWorkingDay);
        assert!(
            s.due_flags_with(d(2026, 1, 1), 0, Some(&cal))
                .unwrap()
                .is_empty()
        );
        assert!(s.due_flags_with(d(2026, 1, 1), 0, None).is_err());
        assert_eq!(s.nominal_at(-1), None);
        assert_eq!(s.nominal_at(0), Some(d(2026, 1, 15)));
        assert_eq!(s.nominal_at(1), Some(d(2026, 2, 15)));
    }
}
