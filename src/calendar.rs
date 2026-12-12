//! Holiday calendars and business-day calculations.
use crate::schedule::days_from;
use jiff::civil::{Date, Weekday};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// How [`Calendar::get_calculated_business_day`] moves a date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum BusinessDayCalculation {
    /// Keep the date.
    AnyDay,
    /// The date, or the business day before it.
    PreviousBusinessDay,
    /// The date, or the business day after it.
    NextBusinessDay,
    /// The closest business day; ties go to the next one.
    ClosestBusinessDayOrNext,
    /// The next business day if it is in the same month, otherwise the previous one.
    NextBusinessDayThisMonthOrPrevious,
}

/// A named holiday.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HolidayDate {
    /// Description, e.g. `"Good Friday"`.
    pub description: String,
    /// The date.
    pub value: Date,
}

/// A holiday calendar; weekends are never business days.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(from = "CalendarData", into = "CalendarData")]
pub struct Calendar {
    /// Calendar name.
    pub name: String,
    /// Whether this is the default calendar.
    pub is_default: bool,
    holidays: Vec<HolidayDate>,
    lookup: HashSet<Date>,
}

impl PartialEq for Calendar {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.is_default == other.is_default
            && self.holidays == other.holidays
    }
}

impl Eq for Calendar {}

#[derive(Serialize, Deserialize)]
struct CalendarData {
    name: String,
    is_default: bool,
    holidays: Vec<HolidayDate>,
}

impl From<CalendarData> for Calendar {
    fn from(d: CalendarData) -> Self {
        let lookup = d.holidays.iter().map(|h| h.value).collect();
        Calendar {
            name: d.name,
            is_default: d.is_default,
            holidays: d.holidays,
            lookup,
        }
    }
}

impl From<Calendar> for CalendarData {
    fn from(c: Calendar) -> Self {
        CalendarData {
            name: c.name,
            is_default: c.is_default,
            holidays: c.holidays,
        }
    }
}

impl Calendar {
    /// An empty calendar.
    pub fn new(name: &str, is_default: bool) -> Self {
        Calendar {
            name: name.into(),
            is_default,
            holidays: Vec::new(),
            lookup: HashSet::new(),
        }
    }

    /// Add a holiday.
    pub fn add(&mut self, description: &str, value: Date) -> &mut Self {
        self.holidays.push(HolidayDate {
            description: description.into(),
            value,
        });
        self.lookup.insert(value);
        self
    }

    /// The holidays, in insertion order.
    pub fn holidays(&self) -> &[HolidayDate] {
        &self.holidays
    }

    /// Not a weekend day and not a holiday.
    pub fn is_business_day(&self, d: Date) -> bool {
        !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) && !self.lookup.contains(&d)
    }

    /// `d` if it is a business day, else the closest business day before it.
    pub fn get_previous_business_day(&self, mut d: Date) -> Date {
        while !self.is_business_day(d) {
            match d.yesterday() {
                Ok(prev) => d = prev,
                Err(_) => break,
            }
        }
        d
    }

    /// `d` if it is a business day, else the closest business day after it.
    pub fn get_next_business_day(&self, mut d: Date) -> Date {
        while !self.is_business_day(d) {
            match d.tomorrow() {
                Ok(next) => d = next,
                Err(_) => break,
            }
        }
        d
    }

    /// Move `d` according to `adjustment`.
    pub fn get_calculated_business_day(&self, d: Date, adjustment: BusinessDayCalculation) -> Date {
        use BusinessDayCalculation::*;
        match adjustment {
            AnyDay => d,
            PreviousBusinessDay => self.get_previous_business_day(d),
            NextBusinessDay => self.get_next_business_day(d),
            ClosestBusinessDayOrNext => {
                let (prev, next) = (
                    self.get_previous_business_day(d),
                    self.get_next_business_day(d),
                );
                // ties go to the next business day
                if days_from(prev, d) < days_from(d, next) {
                    prev
                } else {
                    next
                }
            }
            NextBusinessDayThisMonthOrPrevious => {
                let next = self.get_next_business_day(d);
                if next.month() == d.month() {
                    next
                } else {
                    self.get_previous_business_day(d)
                }
            }
        }
    }
}
