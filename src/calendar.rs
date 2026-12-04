//! Port of Python `Calendar` / `BusinessDayCalculation`.
use chrono::{Datelike, Duration, NaiveDate, Weekday};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BusinessDayCalculation {
    AnyDay,
    PreviousBusinessDay,
    NextBusinessDay,
    ClosestBusinessDayOrNext,
    NextBusinessDayThisMonthOrPrevious,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HolidayDate {
    pub description: String,
    pub value: NaiveDate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(from = "CalendarData", into = "CalendarData")]
pub struct Calendar {
    pub name: String,
    pub is_default: bool,
    holidays: Vec<HolidayDate>,
    lookup: HashSet<NaiveDate>,
}

#[derive(Serialize, Deserialize)]
struct CalendarData {
    name: String,
    is_default: bool,
    holidays: Vec<HolidayDate>,
}

impl From<CalendarData> for Calendar {
    fn from(d: CalendarData) -> Self {
        let lookup = d.holidays.iter().map(|h| h.value).collect();
        Calendar { name: d.name, is_default: d.is_default, holidays: d.holidays, lookup }
    }
}

impl From<Calendar> for CalendarData {
    fn from(c: Calendar) -> Self {
        CalendarData { name: c.name, is_default: c.is_default, holidays: c.holidays }
    }
}

impl Calendar {
    pub fn new(name: &str, is_default: bool) -> Self {
        Calendar { name: name.into(), is_default, holidays: Vec::new(), lookup: HashSet::new() }
    }

    pub fn add(&mut self, description: &str, value: NaiveDate) -> &mut Self {
        self.holidays.push(HolidayDate { description: description.into(), value });
        self.lookup.insert(value);
        self
    }

    pub fn holidays(&self) -> &[HolidayDate] {
        &self.holidays
    }

    pub fn is_business_day(&self, d: NaiveDate) -> bool {
        !matches!(d.weekday(), Weekday::Sat | Weekday::Sun) && !self.lookup.contains(&d)
    }

    pub fn get_previous_business_day(&self, mut d: NaiveDate) -> NaiveDate {
        while !self.is_business_day(d) {
            d -= Duration::days(1);
        }
        d
    }

    pub fn get_next_business_day(&self, mut d: NaiveDate) -> NaiveDate {
        while !self.is_business_day(d) {
            d += Duration::days(1);
        }
        d
    }

    pub fn get_calculated_business_day(&self, d: NaiveDate, adjustment: BusinessDayCalculation) -> NaiveDate {
        use BusinessDayCalculation::*;
        match adjustment {
            AnyDay => d,
            PreviousBusinessDay => self.get_previous_business_day(d),
            NextBusinessDay => self.get_next_business_day(d),
            ClosestBusinessDayOrNext => {
                let (prev, next) = (self.get_previous_business_day(d), self.get_next_business_day(d));
                // ties go to the next business day
                if (d - prev) < (next - d) { prev } else { next }
            }
            NextBusinessDayThisMonthOrPrevious => {
                let next = self.get_next_business_day(d);
                if next.month() == d.month() { next } else { self.get_previous_business_day(d) }
            }
        }
    }
}
