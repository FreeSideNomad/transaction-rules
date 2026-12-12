//! Materialised schedules.
use super::{BusinessDayAdjustment, EndType, Frequency};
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
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Schedule {
    /// First date.
    pub start_date: Date,
    /// How it ends.
    pub end_type: EndType,
    /// Unit of the interval.
    pub frequency: Frequency,
    /// Interval in days or months.
    pub interval: i64,
    /// Business-day adjustment. Only [`BusinessDayAdjustment::NoAdjustment`] is currently
    /// supported.
    #[serde(default)]
    pub adjustment: BusinessDayAdjustment,
    /// Last date (inclusive), for [`EndType::EndDate`].
    pub end_date: Option<Date>,
    /// Number of dates, for [`EndType::EndRepeats`].
    #[serde(default)]
    pub number_of_repeats: i64,
    /// Extra dates that are always due.
    #[serde(default)]
    pub include_dates: Vec<Date>,
    /// Dates that are never due.
    #[serde(default)]
    pub exclude_dates: Vec<Date>,
    #[serde(skip)]
    cached: Option<HashSet<Date>>,
}

/// Equal definitions; the cache of computed dates is ignored.
impl PartialEq for Schedule {
    fn eq(&self, o: &Self) -> bool {
        self.start_date == o.start_date
            && self.end_type == o.end_type
            && self.frequency == o.frequency
            && self.interval == o.interval
            && self.adjustment == o.adjustment
            && self.end_date == o.end_date
            && self.number_of_repeats == o.number_of_repeats
            && self.include_dates == o.include_dates
            && self.exclude_dates == o.exclude_dates
    }
}

impl Schedule {
    /// A schedule with no end date, repeats, include or exclude dates yet.
    pub fn new(start_date: Date, end_type: EndType, frequency: Frequency, interval: i64) -> Self {
        Schedule {
            start_date,
            end_type,
            frequency,
            interval,
            adjustment: BusinessDayAdjustment::NoAdjustment,
            end_date: None,
            number_of_repeats: 0,
            include_dates: Vec::new(),
            exclude_dates: Vec::new(),
            cached: None,
        }
    }

    /// Every day from the start, with no include or exclude dates: due dates are computed
    /// directly instead of enumerated.
    fn is_simple_daily(&self) -> bool {
        self.frequency == Frequency::Daily
            && self.interval == 1
            && self.adjustment == BusinessDayAdjustment::NoAdjustment
            && self.include_dates.is_empty()
            && self.exclude_dates.is_empty()
    }

    /// The inclusive end date, if the schedule ends on one. `EndDate` without a date never ends.
    fn end(&self) -> Option<Date> {
        match self.end_type {
            EndType::EndDate => self.end_date,
            _ => None,
        }
    }

    fn last_date(&self) -> Date {
        horizon(self.start_date).unwrap_or(Date::MAX)
    }

    /// Whether `d` is a due date.
    pub fn is_due(&mut self, d: Date) -> bool {
        if self.is_simple_daily() && self.end_type != EndType::EndRepeats {
            return self.start_date <= d && self.end().is_none_or(|e| d <= e);
        }
        if self.cached.is_none() {
            let last = self.last_date();
            self.get_all_dates(last);
        }
        self.cached.as_ref().is_some_and(|c| c.contains(&d))
    }

    /// The date after `repeats` intervals, or `None` past the last representable date.
    fn next(&self, repeats: i64) -> Option<Date> {
        match self.frequency {
            Frequency::Daily => add_days(self.start_date, self.interval.saturating_mul(repeats)),
            // from the anchor each time, so month-end clamping does not drift
            Frequency::Monthly => {
                add_months(self.start_date, self.interval.saturating_mul(repeats))
            }
            Frequency::MonthEnd => add_months(
                self.start_date.first_of_month(),
                self.interval.saturating_mul(repeats),
            )
            .map(|d| d.last_of_month()),
        }
    }

    /// The first repeating date: the start, or for a month-end schedule the first month end on or
    /// after it.
    fn first(&self) -> Date {
        match self.frequency {
            Frequency::MonthEnd => self.start_date.last_of_month(),
            _ => self.start_date,
        }
    }

    /// Position of `d` in the repeating sequence (0 = the first date), if it is one of its dates,
    /// ignoring the end, the repeat count and include/exclude dates. For a daily schedule with
    /// interval 1 the position is computed only when the repeat count needs it (`EndRepeats`);
    /// otherwise any due date reports 0.
    #[inline]
    fn repeat_index(&self, d: Date) -> Option<i64> {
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

    /// Whether `d` is a due date, computed from the definition alone: no horizon, no cache.
    /// Inside the forecast horizon it agrees with [`get_all_dates`](Self::get_all_dates).
    #[inline]
    pub fn is_due_on(&self, d: Date) -> bool {
        if self.exclude_dates.contains(&d) {
            return false;
        }
        if self.include_dates.contains(&d) {
            return true;
        }
        let Some(n) = self.repeat_index(d) else {
            return false;
        };
        self.end().is_none_or(|e| d <= e)
            && (self.end_type != EndType::EndRepeats || n < self.number_of_repeats)
    }

    fn is_completed(&self, repeats: i64, d: Date, last: Date) -> bool {
        d > last
            || self.end().is_some_and(|e| d > e)
            || (self.end_type == EndType::EndRepeats && repeats > self.number_of_repeats)
    }

    /// All due dates up to `to`: the repeating dates in order, then include dates, without the
    /// exclude dates.
    pub fn get_all_dates(&mut self, to: Date) -> Vec<Date> {
        let mut dates = Vec::new();
        let mut repeats = 1;
        let mut d = self.first(); // business-day adjustment is not applied yet
        while !self.is_completed(repeats, d, to) {
            dates.push(d);
            if self.interval < 1 {
                break; // a schedule that does not move forward has only its start date
            }
            match self.next(repeats) {
                Some(next) => d = next,
                None => break,
            }
            repeats += 1;
        }
        for inc in &self.include_dates {
            if !dates.contains(inc) {
                dates.push(*inc);
            }
        }
        dates.retain(|d| !self.exclude_dates.contains(d));
        self.cached = Some(dates.iter().copied().collect());
        dates
    }

    /// Due flags by day offset from `origin`, for `days` days (fast path for the engine).
    pub(crate) fn due_flags(&mut self, origin: Date, days: usize) -> Vec<bool> {
        let mut flags = vec![false; days];
        let mut set = |d: Date| {
            if d >= origin {
                if let Some(f) = flags.get_mut(days_from(origin, d) as usize) {
                    *f = true;
                }
            }
        };
        if self.is_simple_daily() && self.end_type != EndType::EndRepeats {
            let end = self
                .end()
                .or_else(|| add_days(origin, days as i64))
                .unwrap_or(Date::MAX);
            let mut d = self.start_date.max(origin);
            while d <= end && (days_from(origin, d) as usize) < days {
                set(d);
                match d.tomorrow() {
                    Ok(next) => d = next,
                    Err(_) => break,
                }
            }
        } else {
            let last = self.last_date();
            for d in self.get_all_dates(last) {
                set(d);
            }
        }
        flags
    }
}
