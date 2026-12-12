//! Account terms supplied independently of the product.
use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A single account date or a series of dates that take effect over time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum DateValue {
    /// One date for the life of the account.
    Plain(Date),
    /// Date values by effective date, with an entry on or before the account's start date.
    Dated(BTreeMap<Date, Date>),
}

impl From<Date> for DateValue {
    fn from(date: Date) -> Self {
        Self::Plain(date)
    }
}
