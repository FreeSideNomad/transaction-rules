//! Materialised schedules.
use super::{BusinessDayAdjustment, EndType, Frequency};
use chrono::{Duration, Months, NaiveDate};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// How far ahead schedules without an end are materialised (`start_date + 50 years`).
pub const HORIZON_YEARS: u32 = 50;

/// A schedule with concrete dates, built from a [`ScheduleType`](crate::ScheduleType) when an
/// account opens, or supplied in [`OpenParams::schedules`](crate::OpenParams::schedules).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Schedule {
    /// First date.
    pub start_date: NaiveDate,
    /// How it ends.
    pub end_type: EndType,
    /// Unit of the interval.
    pub frequency: Frequency,
    /// Interval in days or months.
    pub interval: i64,
    /// Business-day adjustment (not applied yet).
    #[serde(default)]
    pub adjustment: BusinessDayAdjustment,
    /// Last date (inclusive), for [`EndType::EndDate`].
    pub end_date: Option<NaiveDate>,
    /// Number of dates, for [`EndType::EndRepeats`].
    #[serde(default)]
    pub number_of_repeats: i64,
    /// Extra dates that are always due.
    #[serde(default)]
    pub include_dates: Vec<NaiveDate>,
    /// Dates that are never due.
    #[serde(default)]
    pub exclude_dates: Vec<NaiveDate>,
    #[serde(skip)]
    cached: Option<HashSet<NaiveDate>>,
}

impl Schedule {
    /// A schedule with no end date, repeats, include or exclude dates yet.
    pub fn new(
        start_date: NaiveDate,
        end_type: EndType,
        frequency: Frequency,
        interval: i64,
    ) -> Self {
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
    fn end(&self) -> Option<NaiveDate> {
        match self.end_type {
            EndType::EndDate => self.end_date,
            _ => None,
        }
    }

    fn last_date(&self) -> NaiveDate {
        self.start_date + Months::new(12 * HORIZON_YEARS)
    }

    /// Whether `d` is a due date.
    pub fn is_due(&mut self, d: NaiveDate) -> bool {
        if self.is_simple_daily() && self.end_type != EndType::EndRepeats {
            return self.start_date <= d && self.end().is_none_or(|e| d <= e);
        }
        if self.cached.is_none() {
            let last = self.last_date();
            self.get_all_dates(last);
        }
        self.cached.as_ref().is_some_and(|c| c.contains(&d))
    }

    fn next(&self, repeats: i64) -> NaiveDate {
        match self.frequency {
            Frequency::Daily => self.start_date + Duration::days(self.interval * repeats),
            // from the anchor each time, so month-end clamping does not drift
            Frequency::Monthly => self.start_date + Months::new((self.interval * repeats) as u32),
        }
    }

    fn is_completed(&self, repeats: i64, d: NaiveDate, last: NaiveDate) -> bool {
        d > last
            || self.end().is_some_and(|e| d > e)
            || (self.end_type == EndType::EndRepeats && repeats > self.number_of_repeats)
    }

    /// All due dates up to `to`: the repeating dates in order, then include dates, without the
    /// exclude dates.
    pub fn get_all_dates(&mut self, to: NaiveDate) -> Vec<NaiveDate> {
        let mut dates = Vec::new();
        let mut repeats = 1;
        let mut d = self.start_date; // business-day adjustment is not applied yet
        while !self.is_completed(repeats, d, to) {
            dates.push(d);
            if self.interval < 1 {
                break; // a schedule that does not move forward has only its start date
            }
            d = self.next(repeats);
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
    pub(crate) fn due_flags(&mut self, origin: NaiveDate, days: usize) -> Vec<bool> {
        let mut flags = vec![false; days];
        let mut set = |d: NaiveDate| {
            if d >= origin {
                if let Some(f) = flags.get_mut((d - origin).num_days() as usize) {
                    *f = true;
                }
            }
        };
        if self.is_simple_daily() && self.end_type != EndType::EndRepeats {
            let end = self.end().unwrap_or(origin + Duration::days(days as i64));
            let mut d = self.start_date.max(origin);
            while d <= end && ((d - origin).num_days() as usize) < days {
                set(d);
                d += Duration::days(1);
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
